//! A room exists only while both authenticated signaling streams are alive.
//! This lock protects reservations; no network or async work runs under it.
use reign_service::route::{Bytes, CancellationToken, Code, Fragment, Result};
use serde::Deserialize;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::mpsc, time::Instant};

pub const INVITATION_TTL: Duration = Duration::from_secs(300);
const MAX_ROOMS: usize = 12;
const MAX_PER_SPACE: usize = 3;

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

struct Room {
    code: String,
    expires: Instant,
    host: Device,
    viewer: Option<Device>,
    viewer_port: Option<Port<Bytes>>,
    relay: [Option<Port<Fragment>>; 2],
    stop: Arc<CancellationToken>,
    paired: CancellationToken,
}

#[derive(Default)]
struct State {
    rooms: Vec<Room>,
    misses: HashMap<Space, (Instant, u8)>,
}

#[derive(Clone, Default)]
pub struct Registry(Arc<Mutex<State>>);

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
            .0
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
}

impl Registry {
    pub fn join(&self, device: Device, join: Join) -> Result<Signal> {
        if join.code.len() != 8 || !join.code.bytes().all(|c| c.is_ascii_digit()) {
            return Err(Code::InvalidArgument);
        }
        let mut state = self.0.lock().unwrap();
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
                        >= MAX_PER_SPACE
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
                    stop: Arc::new(CancellationToken::new()),
                    paired: CancellationToken::new(),
                });
                (state.rooms.last().unwrap(), host)
            }
            Side::Viewer => {
                // One limit per authenticated personal space, across fresh
                // connections. Bound failed lookup state as well as live rooms.
                state.misses.retain(|_, (until, _)| now < *until);
                if state
                    .misses
                    .get(&device.space)
                    .is_some_and(|(_, n)| *n >= 10)
                {
                    return Err(Code::Busy);
                }
                let Some(room) = state.rooms.iter_mut().find(|r| {
                    same_invite(r)
                        && r.viewer.is_none()
                        && now < r.expires
                        && !r.stop.is_cancelled()
                }) else {
                    if state.misses.len() >= 4096 {
                        return Err(Code::Busy);
                    }
                    state
                        .misses
                        .entry(device.space)
                        .or_insert((now + Duration::from_secs(60), 0))
                        .1 += 1;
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
            expires: room.expires,
            port,
        })
    }

    /// No peer addresses, room codes or token material appear on the relay.
    /// A relay OPEN can only consume the caller's own slot in an existing pair.
    pub fn relay(&self, device: &Device) -> Result<(Membership, Port<Fragment>)> {
        let mut state = self.0.lock().unwrap();
        for room in &mut state.rooms {
            let Some(viewer) = &room.viewer else { continue };
            if room.stop.is_cancelled() {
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
