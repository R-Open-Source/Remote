//! The list is scoped to a Reign personal space. Saved labels never authorize
//! calls. Only a live, authenticated directory stream can place or receive one.
use super::{Device, Registry, Room, Signal, Space, State};
use reign_service::{
    ServiceDb,
    route::{Code, Result},
    sqlx,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Duration};
use tokio::{sync::Notify, time::Instant};

const MAX_DEVICES: usize = 32;
const RING_TIME: Duration = Duration::from_secs(90);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Registration {
    key: String,
    name: String,
    platform: String,
}

#[derive(Clone, Serialize)]
struct Label {
    id: String,
    name: String,
    platform: String,
}

impl Registration {
    fn label(self, owner: &Device) -> Result<Label> {
        let platform = self.platform.as_str();
        if !matches!(
            (owner.client.as_str(), platform),
            ("remote-mobile", "iOS" | "Android") | ("remote-desktop", "macOS" | "Windows")
        ) || self.key.len() != 64
            || !self.key.bytes().all(|c| c.is_ascii_hexdigit())
            || self.name.trim().is_empty()
            || self.name.chars().count() > 48
            || self.name.chars().any(|c| {
                c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
        {
            return Err(Code::InvalidArgument);
        }
        // Do not disclose the private installation handle to another client.
        let id = format!("{:x}", Sha256::digest(self.key.as_bytes()));
        Ok(Label {
            id,
            name: self.name.trim().to_owned(),
            platform: self.platform,
        })
    }
}

pub(super) struct Presence {
    owner: Device,
    label: Label,
    changed: Arc<Notify>,
    ready: bool,
}

pub(super) struct Invitation {
    request: String,
    host: Label,
    viewer: Label,
    view_only: bool,
}

pub struct Listing {
    registry: Registry,
    owner: Device,
    label: Label,
    pub changed: Arc<Notify>,
}

impl Device {
    fn same_grant(&self, other: &Device) -> bool {
        self.space == other.space && self.client == other.client && self.grant == other.grant
    }
}

impl State {
    pub(super) fn notify(&self, space: &Space) {
        for p in &self.online {
            if p.owner.space == *space && p.ready {
                p.changed.notify_one();
            }
        }
    }

    fn busy(&self, owner: &Device, id: &str) -> bool {
        self.rooms.iter().any(|r| {
            r.host.space == owner.space
                && (r.host.same_grant(owner)
                    || r.viewer.same_grant(owner)
                    || r.invitation.host.id == id
                    || r.invitation.viewer.id == id)
        })
    }

    fn status(&self, space: &Space, id: &str) -> &'static str {
        if self.rooms.iter().any(|r| {
            &r.host.space == space && (r.invitation.host.id == id || r.invitation.viewer.id == id)
        }) {
            "busy"
        } else if self
            .online
            .iter()
            .any(|p| p.ready && &p.owner.space == space && p.label.id == id)
        {
            "online"
        } else {
            "offline"
        }
    }
}

impl Drop for Listing {
    fn drop(&mut self) {
        let mut state = self.registry.state.lock().unwrap();
        state
            .online
            .retain(|p| !Arc::ptr_eq(&p.changed, &self.changed));
        // Once claimed, the two signalling streams own the session. Until
        // then leaving the directory (including an iOS decline) cancels it.
        for r in &state.rooms {
            if r.host == self.owner && r.other_port.is_some() {
                r.stop.cancel();
            }
        }
        state.notify(&self.owner.space);
    }
}

impl Registry {
    pub fn register(&self, device: &Device, input: Registration) -> Result<Listing> {
        let label = input.label(device)?;
        let mut state = self.state.lock().unwrap();
        if state.online.len() >= 512
            || state
                .online
                .iter()
                .filter(|p| p.owner.space == device.space)
                .count()
                >= MAX_DEVICES
        {
            return Err(Code::Busy);
        }
        if state.online.iter().any(|p| {
            p.owner.space == device.space && (p.label.id == label.id || p.owner.same_grant(device))
        }) {
            return Err(Code::Conflict);
        }
        let changed = Arc::new(Notify::new());
        state.online.push(Presence {
            owner: device.clone(),
            label: label.clone(),
            changed: changed.clone(),
            ready: false,
        });
        Ok(Listing {
            registry: self.clone(),
            owner: device.clone(),
            label,
            changed,
        })
    }

    pub fn dial(&self, viewer: &Device, target: &str, view_only: bool) -> Result<Signal> {
        let mut state = self.state.lock().unwrap();
        let caller = state
            .online
            .iter()
            .find(|p| p.owner == *viewer && p.ready)
            .ok_or(Code::NotFound)?;
        let host = state
            .online
            .iter()
            .find(|p| p.owner.space == viewer.space && p.label.id == target && p.ready)
            .ok_or(Code::NotFound)?;
        if host.owner.same_grant(viewer) {
            return Err(Code::Forbidden);
        }
        if state.busy(viewer, &caller.label.id) || state.busy(&host.owner, target) {
            return Err(Code::Busy);
        }
        state.check_capacity(&viewer.space, self.per_space)?;
        let invitation = Invitation {
            request: format!("{:032x}", rand::random::<u128>()),
            host: host.label.clone(),
            viewer: caller.label.clone(),
            view_only,
        };
        let (room, port) = Room::new(
            host.owner.clone(),
            viewer.clone(),
            invitation,
            Instant::now() + RING_TIME,
        );
        let signal = self.signal(&room, port, 2);
        state.rooms.push(room);
        state.notify(&viewer.space);
        Ok(signal)
    }

    pub fn answer(&self, host: &Device, ticket: &str) -> Result<Signal> {
        let mut state = self.state.lock().unwrap();
        let room = state
            .rooms
            .iter_mut()
            .find(|r| {
                // ReplayKit's upload extension opens a fresh Route session under
                // the same short-lived Reign grant as the iOS application.
                r.host.same_grant(host)
                    && !r.stop.is_cancelled()
                    && Instant::now() < r.expires
                    && r.invitation.request == ticket
                    && (r.host == *host || r.invitation.host.platform == "iOS")
            })
            .ok_or(Code::NotFound)?;
        let port = room.other_port.take().ok_or(Code::Conflict)?;
        room.host = host.clone();
        room.paired.cancel();
        let answer = self.signal(room, port, 1);
        state.notify(&host.space);
        Ok(answer)
    }
}

impl Listing {
    // Serialize writers per personal space, limit retained history and keep
    // all live devices. No device credentials, endpoints or screen data in SQL.
    pub async fn save(&self, db: &ServiceDb) -> Result<()> {
        let s = &self.owner.space;
        let mut tx = db.begin().await.map_err(|_| Code::Internal)?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 1))")
            .bind(&s.id)
            .execute(&mut *tx)
            .await
            .map_err(|_| Code::Internal)?;
        sqlx::query(
            "INSERT INTO remote_devices(issuer,subject,space_id,device_id,name,platform,last_login)
            VALUES($1,$2,$3,$4,$5,$6,EXTRACT(EPOCH FROM now())::bigint)
            ON CONFLICT(issuer,subject,space_id,device_id) DO UPDATE SET
            name=EXCLUDED.name,platform=EXCLUDED.platform,last_login=EXCLUDED.last_login",
        )
        .bind(&s.issuer)
        .bind(&s.subject)
        .bind(&s.id)
        .bind(&self.label.id)
        .bind(&self.label.name)
        .bind(&self.label.platform)
        .execute(&mut *tx)
        .await
        .map_err(|_| Code::Internal)?;
        let live: Vec<String> = self
            .registry
            .state
            .lock()
            .unwrap()
            .online
            .iter()
            .filter(|p| &p.owner.space == s)
            .map(|p| p.label.id.clone())
            .collect();
        sqlx::query("DELETE FROM remote_devices WHERE issuer=$1 AND subject=$2 AND space_id=$3 AND device_id IN (
            SELECT device_id FROM remote_devices WHERE issuer=$1 AND subject=$2 AND space_id=$3
            ORDER BY device_id=ANY($4) DESC,last_login DESC,device_id OFFSET $5)")
            .bind(&s.issuer).bind(&s.subject).bind(&s.id).bind(live).bind(MAX_DEVICES as i64)
            .execute(&mut *tx).await.map_err(|_|Code::Internal)?;
        tx.commit().await.map_err(|_| Code::Internal)?;
        self.activate();
        Ok(())
    }

    fn activate(&self) {
        let mut state = self.registry.state.lock().unwrap();
        for peer in &state.online {
            if peer.ready && peer.owner.space == self.owner.space {
                peer.changed.notify_one();
            }
        }
        if let Some(p) = state
            .online
            .iter_mut()
            .find(|p| Arc::ptr_eq(&p.changed, &self.changed))
        {
            p.ready = true;
        }
    }

    pub async fn snapshot(&self, db: &ServiceDb) -> Result<Value> {
        let s = &self.owner.space;
        let rows: Vec<(String, String, String, i64)> = sqlx::query_as(
            "SELECT device_id,name,platform,last_login FROM remote_devices
            WHERE issuer=$1 AND subject=$2 AND space_id=$3 AND device_id<>$4
            ORDER BY last_login DESC,device_id LIMIT $5",
        )
        .bind(&s.issuer)
        .bind(&s.subject)
        .bind(&s.id)
        .bind(&self.label.id)
        .bind(MAX_DEVICES as i64)
        .fetch_all(db)
        .await
        .map_err(|_| Code::Internal)?;
        let state = self.registry.state.lock().unwrap();
        let devices:Vec<Value>=rows.into_iter().map(|(id,name,platform,last)| {
            json!({"id":id,"name":name,"platform":platform,"lastLogin":last,"status":state.status(s,&id)})
        }).collect();
        let incoming = state.rooms.iter().find_map(|r| {
            let invitation = &r.invitation;
            (r.host == self.owner
                && r.other_port.is_some()
                && !r.stop.is_cancelled()
                && Instant::now() < r.expires)
                .then(|| json!({"request":invitation.request,"peer":invitation.viewer,"viewOnly":invitation.view_only}))
        });
        Ok(json!({"type":"devices","devices":devices,"local":self.label,"incoming":incoming}))
    }
}

#[cfg(test)]
fn input(index: u32) -> Registration {
    Registration {
        key: format!("{index:064x}"),
        name: format!("设备 {index}"),
        platform: "Android".into(),
    }
}

#[cfg(test)]
pub(crate) async fn check_history(db: &ServiceDb, mut device: Device) {
    let registry = Registry::default();
    let first = registry.register(&device, input(1)).unwrap();
    first.save(db).await.unwrap();
    let id = first.label.id.clone();
    let initial = first.snapshot(db).await.unwrap();
    assert_eq!(initial["devices"], json!([]));
    assert!(!initial.to_string().contains(&input(1).key));
    device.session = "second".into();
    device.grant = "second".into();
    let second = registry.register(&device, input(2)).unwrap();
    second.save(db).await.unwrap();
    assert_eq!(
        second.snapshot(db).await.unwrap()["devices"][0]["status"],
        "online"
    );
    let call = registry.dial(&device, &id, false).unwrap();
    let incoming = first.snapshot(db).await.unwrap();
    assert_eq!(incoming["incoming"]["peer"]["name"], "设备 2");
    assert_eq!(incoming["devices"][0]["status"], "busy");
    drop(call);
    assert!(first.snapshot(db).await.unwrap()["incoming"].is_null());
    drop(first);
    assert_eq!(
        second.snapshot(db).await.unwrap()["devices"][0]["status"],
        "offline"
    );
    drop(second);
    device.space.subject = "another".into();
    let isolated = registry.register(&device, input(3)).unwrap();
    isolated.save(db).await.unwrap();
    assert_eq!(isolated.snapshot(db).await.unwrap()["devices"], json!([]));
    drop(isolated);
    device.space.subject = "user1".into();
    for n in 3..=35 {
        let entry = registry.register(&device, input(n)).unwrap();
        entry.save(db).await.unwrap();
        if n == 35 {
            assert_eq!(
                entry.snapshot(db).await.unwrap()["devices"]
                    .as_array()
                    .unwrap()
                    .len(),
                MAX_DEVICES - 1
            );
        }
    }
}

#[cfg(test)]
pub(crate) fn pair(
    registry: &Registry,
    host: &Device,
    viewer: &Device,
) -> Result<(Signal, Signal)> {
    let first = registry.register(host, input(21))?;
    let second = registry.register(viewer, input(22))?;
    first.activate();
    second.activate();
    let caller = registry.dial(viewer, &first.label.id, false)?;
    let ticket = registry
        .state
        .lock()
        .unwrap()
        .rooms
        .iter()
        .find(|r| r.host == *host)
        .unwrap()
        .invitation
        .request
        .clone();
    let receiver = registry.answer(host, &ticket)?;
    Ok((receiver, caller))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn owner(n: u32) -> Device {
        Device {
            space: Space {
                issuer: "server".into(),
                subject: "user".into(),
                id: "space".into(),
                generation: 1,
                epoch: 1,
            },
            session: n.to_string(),
            grant: n.to_string(),
            client: "remote-mobile".into(),
        }
    }
    fn connect(registry: &Registry, n: u32) -> Listing {
        let contact = registry.register(&owner(n), input(n)).unwrap();
        contact.activate();
        contact
    }
    fn ticket(registry: &Registry) -> String {
        registry.state.lock().unwrap().rooms[0]
            .invitation
            .request
            .clone()
    }

    #[test]
    fn concurrent_dials_reserve_once() {
        let registry = Registry::default();
        let host = connect(&registry, 1);
        let a = connect(&registry, 2);
        let b = connect(&registry, 3);
        let ready = std::sync::Barrier::new(2);
        let results = std::thread::scope(|scope| {
            let claim = |v: &Device| {
                ready.wait();
                registry.dial(v, &host.label.id, false)
            };
            let first = scope.spawn(move || claim(&a.owner));
            let second = scope.spawn(move || claim(&b.owner));
            [first.join().unwrap(), second.join().unwrap()]
        });
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        assert_eq!(
            results.iter().find_map(|r| r.as_ref().err()),
            Some(&Code::Busy)
        );
    }

    #[test]
    fn calls_are_scoped_exclusive_and_one_shot() {
        let reg = Registry::default();
        let a = connect(&reg, 1);
        let b = connect(&reg, 2);
        let c = connect(&reg, 3);
        let id = &a.label.id;
        assert_eq!(reg.dial(&a.owner, id, false).err(), Some(Code::Forbidden));
        let mut stranger = owner(4);
        stranger.space.subject = "other".into();
        let outsider = reg.register(&stranger, input(4)).unwrap();
        outsider.activate();
        assert_eq!(reg.dial(&stranger, id, false).err(), Some(Code::NotFound));
        let viewer = reg.dial(&b.owner, id, false).unwrap();
        let request = ticket(&reg);
        assert_eq!(reg.dial(&c.owner, id, false).err(), Some(Code::Busy));
        for bad in [&stranger, &b.owner, &c.owner] {
            assert_eq!(reg.answer(bad, &request).err(), Some(Code::NotFound));
        }
        let mut replay = a.owner.clone();
        replay.session = "other".into();
        assert_eq!(reg.answer(&replay, &request).err(), Some(Code::NotFound));
        let host = reg.answer(&a.owner, &request).unwrap();
        assert!(viewer.paired.is_cancelled());
        assert_eq!(reg.answer(&a.owner, &request).err(), Some(Code::Conflict));
        drop(a);
        assert!(!viewer.membership.stop.is_cancelled());
        assert_eq!(reg.relay(&b.owner).err(), Some(Code::Forbidden));
        viewer.approve();
        assert!(!host.approved());
        host.approve();
        assert!(viewer.approved());
        drop(host);
        assert!(viewer.membership.stop.is_cancelled());
    }

    #[tokio::test(start_paused = true)]
    async fn leave_cancel_and_expiry() {
        let reg = Registry::default();
        let a = connect(&reg, 1);
        let b = connect(&reg, 2);
        let first = reg.dial(&a.owner, &b.label.id, false).unwrap();
        let old = ticket(&reg);
        tokio::time::advance(RING_TIME).await;
        assert_eq!(reg.answer(&b.owner, &old).err(), Some(Code::NotFound));
        drop(first);
        let next = reg.dial(&a.owner, &b.label.id, false).unwrap();
        assert_eq!(reg.answer(&b.owner, &old).err(), Some(Code::NotFound));
        drop(b);
        assert!(next.membership.stop.is_cancelled());
    }

    #[test]
    fn strict_registration_and_replaykit_handoff() {
        let reg = Registry::default();
        let caller = connect(&reg, 1);
        let mut info = input(2);
        info.name = "bogus\nname".into();
        assert_eq!(
            reg.register(&owner(2), info).err(),
            Some(Code::InvalidArgument)
        );
        assert_eq!(
            reg.register(&owner(2), input(1)).err(),
            Some(Code::Conflict)
        );
        let mut info = input(2);
        info.platform = "iOS".into();
        let ios = reg.register(&owner(2), info).unwrap();
        ios.activate();
        let _viewer = reg.dial(&caller.owner, &ios.label.id, false).unwrap();
        let request = ticket(&reg);
        let mut ext = owner(2);
        ext.session = "extension".into();
        assert_eq!(reg.answer(&owner(3), &request).err(), Some(Code::NotFound));
        let host = reg.answer(&ext, &request).unwrap();
        drop(ios);
        assert!(!host.membership.stop.is_cancelled());
    }
}
