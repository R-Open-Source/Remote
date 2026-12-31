//! A room exists only while both authenticated signaling streams are alive.
//! This lock protects reservations; no network or async work runs under it.
use reign_service::route::{Bytes, CancellationToken, Code, Fragment, Result};
use serde::Deserialize;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
    },
    time::Duration,
};
use tokio::{sync::mpsc, time::Instant};

pub const INVITATION_TTL: Duration = Duration::from_secs(300);
const MAX_ROOMS: usize = 12;

#[derive(Clone, Eq, Hash, PartialEq)]
pub struct Space {
    pub issuer: String,
    pub subject: String,
    pub id: String,
    pub generation: u64,
    pub epoch: u64,
}

#[derive(Clone, Eq, PartialEq)]
pub struct Device {
    pub space: Space,
    pub session: String,
    pub grant: String,
    pub client: String,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Host,
    Viewer,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Join {
    pub role: Side,
    pub code: String,
}

pub struct Port<T> {
    pub send: mpsc::Sender<T>,
    pub recv: mpsc::Receiver<T>,
}

fn pipe<T>(size: usize) -> [Port<T>; 2] {
    let (a, recv_a) = mpsc::channel(size);
    let (b, recv_b) = mpsc::channel(size);
    [
        Port {
            send: b,
            recv: recv_a,
        },
        Port {
            send: a,
            recv: recv_b,
        },
    ]
}

// Each bit can only be set by the corresponding authenticated stream. An
// invitation never grants a data channel until both sides confirm their pins.
#[derive(Default)]
struct Agreement {
    modern: AtomicU8,
    approvals: AtomicU8,
}

struct Room {
    code: String,
    expires: Instant,
    host: Device,
    viewer: Option<Device>,
    viewer_port: Option<Port<Bytes>>,
    relay: [Option<Port<Fragment>>; 2],
    observed: [bool; 2],
    stop: Arc<CancellationToken>,
    paired: CancellationToken,
    agreement: Arc<Agreement>,
}

#[derive(Default)]
struct State {
    rooms: Vec<Room>,
}

#[derive(Clone)]
pub struct Registry {
    state: Arc<Mutex<State>>,
    per_space: usize,
}

#[cfg(test)]
impl Default for Registry {
    fn default() -> Self {
        Self::new(3)
    }
}

pub struct Membership {
    registry: Registry,
    pub stop: Arc<CancellationToken>,
}

impl Drop for Membership {
    fn drop(&mut self) {
        // Compare by allocation identity; a late close must not cancel a new
        // pairing that happens to use the same session or code.
        self.stop.cancel();
        self.registry
            .state
            .lock()
            .unwrap()
            .rooms
            .retain(|r| !Arc::ptr_eq(&r.stop, &self.stop));
    }
}

pub struct Signal {
    pub membership: Membership,
    pub paired: CancellationToken,
    pub expires: Instant,
    pub port: Port<Bytes>,
    agreement: Arc<Agreement>,
    bit: u8,
}

impl Signal {
    pub fn advertise(&self) {
        self.agreement.modern.fetch_or(self.bit, Ordering::SeqCst);
    }
    pub fn negotiated(&self) -> bool {
        self.agreement.modern.load(Ordering::SeqCst) == 3
    }
    pub fn approve(&self) {
        self.agreement
            .approvals
            .fetch_or(self.bit, Ordering::SeqCst);
    }
    pub fn approved(&self) -> bool {
        self.agreement.approvals.load(Ordering::SeqCst) == 3
    }
}

impl Registry {
    pub fn new(per_space: usize) -> Self {
        Self {
            state: Arc::new(Mutex::new(State::default())),
            per_space,
        }
    }

    pub fn join(&self, device: Device, join: Join) -> Result<Signal> {
        if join.code.len() != 8 || !join.code.bytes().all(|c| c.is_ascii_digit()) {
            return Err(Code::InvalidArgument);
        }
        let mut state = self.state.lock().unwrap();
        let now = Instant::now();
        if state.rooms.iter().any(|r| {
            r.host.session == device.session
                || r.viewer
                    .as_ref()
                    .is_some_and(|v| v.session == device.session)
        }) {
            return Err(Code::Conflict);
        }
        let same_invite = |r: &Room| r.host.space == device.space && r.code == join.code;
        let bit = if join.role == Side::Host { 1 } else { 2 };
        let (room, port) = match join.role {
            Side::Host => {
                if state.rooms.iter().any(same_invite) {
                    return Err(Code::Conflict);
                }
                if state.rooms.len() >= MAX_ROOMS
                    || state
                        .rooms
                        .iter()
                        .filter(|r| r.host.space == device.space)
                        .count()
                        >= self.per_space
                {
                    return Err(Code::Busy);
                }
                let [host, viewer] = pipe(8);
                state.rooms.push(Room {
                    code: join.code,
                    expires: now + INVITATION_TTL,
                    host: device,
                    viewer: None,
                    viewer_port: Some(viewer),
                    relay: pipe(4).map(Some),
                    observed: [false; 2],
                    stop: Arc::new(CancellationToken::new()),
                    paired: CancellationToken::new(),
                    agreement: Arc::new(Agreement::default()),
                });
                (state.rooms.last().unwrap(), host)
            }
            Side::Viewer => {
                let Some(room) = state.rooms.iter_mut().find(|r| {
                    same_invite(r)
                        && r.viewer.is_none()
                        && now < r.expires
                        && !r.stop.is_cancelled()
                }) else {
                    return Err(Code::NotFound);
                };
                let port = room.viewer_port.take().ok_or(Code::Conflict)?;
                room.viewer = Some(device);
                room.paired.cancel();
                (&*room, port)
            }
        };
        Ok(Signal {
            membership: Membership {
                registry: self.clone(),
                stop: room.stop.clone(),
            },
            paired: room.paired.clone(),
            agreement: room.agreement.clone(),
            bit,
            expires: room.expires,
            port,
        })
    }

    /// A separate QUIC probe has its own session ID, but must present the same
    /// authorization as this side's approved signalling stream. No address is
    /// stored in the registry. Only one observation per side before relay.
    pub fn observe(&self, probe: &Device, signal: &str) -> Result<CancellationToken> {
        if signal.is_empty() || signal == probe.session || signal.len() > 128 {
            return Err(Code::Forbidden);
        }
        let mut state = self.state.lock().unwrap();
        for room in &mut state.rooms {
            let Some(viewer) = &room.viewer else { continue };
            if room.stop.is_cancelled()
                || room.agreement.modern.load(Ordering::SeqCst) != 3
                || room.agreement.approvals.load(Ordering::SeqCst) != 3
                || room.relay.iter().any(Option::is_none)
            {
                continue;
            }
            for (side, owner) in [&room.host, viewer].into_iter().enumerate() {
                if owner.session == signal
                    && owner.space == probe.space
                    && owner.client == probe.client
                    && owner.grant == probe.grant
                {
                    if std::mem::replace(&mut room.observed[side], true) {
                        return Err(Code::Conflict);
                    }
                    return Ok(room.stop.child_token());
                }
            }
        }
        Err(Code::Forbidden)
    }

    /// No peer addresses, room codes or token material appear on the relay.
    /// A relay OPEN can only consume the caller's own slot in an existing pair.
    pub fn relay(&self, device: &Device) -> Result<(Membership, Port<Fragment>)> {
        let mut state = self.state.lock().unwrap();
        for room in &mut state.rooms {
            let Some(viewer) = &room.viewer else { continue };
            if room.stop.is_cancelled() || room.agreement.approvals.load(Ordering::SeqCst) != 3 {
                continue;
            }
            let index = if room.host == *device {
                0
            } else if viewer == device {
                1
            } else {
                continue;
            };
            let port = room.relay[index].take().ok_or(Code::Conflict)?;
            let member = Membership {
                registry: self.clone(),
                stop: room.stop.clone(),
            };
            return Ok((member, port));
        }
        Err(Code::Forbidden)
    }
}
