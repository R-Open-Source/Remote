//! Durable state is limited to a short-lived failed-pairing budget per account.
//! Authenticated sessions, pins, codes and data-plane keys never enter a backup.
use crate::rooms::{Device, Join, Registry, Side, Signal};
use anyhow::{Result, ensure};
use reign_service::{
    Bootstrap, ServiceDb,
    route::{self, CancellationToken, Code},
    rusqlite::{OptionalExtension, Transaction, params},
};
use serde::Deserialize;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub rooms_per_space: usize,
    pub misses_per_minute: u32,
    pub stun_server: String,
    pub allow_relay: bool,
}

impl Settings {
    pub fn load(b: &Bootstrap) -> Result<Self> {
        let settings: Self = b.config()?;
        ensure!(
            (1..=12).contains(&settings.rooms_per_space)
                && (1..=60).contains(&settings.misses_per_minute)
                && valid_endpoint(&settings.stun_server),
            "invalid Remote policy"
        );
        Ok(settings)
    }
}

// Port and host only. No URI, path, credentials, control codes or service names.
pub(super) fn valid_endpoint(text: &str) -> bool {
    if text.is_empty() {
        return true;
    }
    let Some((host, port)) = text.rsplit_once(':') else {
        return false;
    };
    !host.is_empty()
        && host.len() <= 253
        && port.bytes().all(|b| b.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|port| port >= 1024)
        && host.split('.').all(|part| {
            (1..=63).contains(&part.len())
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

fn schema(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        "CREATE TABLE pairing_budget(
           issuer TEXT NOT NULL, subject TEXT NOT NULL, space_id TEXT NOT NULL,
           started INTEGER NOT NULL, misses INTEGER NOT NULL CHECK (misses BETWEEN 1 AND 60),
           PRIMARY KEY(issuer,subject,space_id)
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

pub async fn database(b: &Bootstrap) -> Result<ServiceDb> {
    let resources = b.resources()?;
    ensure!(
        resources.data_version == 2,
        "unsupported Remote data format"
    );
    if let Some(old) = resources.previous {
        // 0.1.1 used storage=none: there is no legacy file to trust or import.
        ensure!(
            matches!(
                (old.manifest_version, old.data_version, old.schema_version),
                (1, 1, None) | (2, 2, Some(1))
            ),
            "unknown prior Remote data format"
        );
    }
    let db = b.database(&[schema]).await?;
    db.run(|c| {
        c.prepare(
            "SELECT started,misses FROM pairing_budget WHERE issuer=? AND subject=? AND space_id=?",
        )?;
        Ok(())
    })
    .await?;
    Ok(db)
}

#[derive(Clone)]
pub struct Pairing {
    pub registry: Registry,
    pub db: ServiceDb,
    pub max_misses: u32,
}

impl Pairing {
    pub async fn reserve(
        &self,
        device: Device,
        join: Join,
        cancelled: CancellationToken,
    ) -> route::Result<Signal> {
        if cancelled.is_cancelled() {
            return Err(Code::Cancelled);
        }
        if join.role == Side::Host {
            return self.registry.join(device, join);
        }
        let pairing = self.clone();
        self.db
            .transaction(move |tx| pairing.viewer(tx, device, join, cancelled))
            .await
            .map_err(|_| Code::Internal)?
    }

    // Check and reserve in one serialized operation. A new grant, connection
    // epoch, service restart or another client cannot reset a window.
    fn viewer(
        &self,
        tx: &Transaction<'_>,
        device: Device,
        join: Join,
        cancelled: CancellationToken,
    ) -> Result<route::Result<Signal>> {
        let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())?;
        let s = &device.space;
        let key = params![s.issuer, s.subject, s.id];
        let previous: Option<(i64, u32)> = tx
            .query_row(
                "SELECT started,misses FROM pairing_budget WHERE issuer=? AND subject=? AND space_id=?",
                key,
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let (started, misses) = previous
            .filter(|(t, _)| (0..60).contains(&now.saturating_sub(*t)))
            .unwrap_or((now, 0));
        if cancelled.is_cancelled() {
            return Ok(Err(Code::Cancelled));
        }
        if misses >= self.max_misses {
            return Ok(Err(Code::Busy));
        }
        let result = self.registry.join(device.clone(), join);
        if matches!(result, Err(Code::NotFound)) {
            tx.execute(
                "INSERT INTO pairing_budget(issuer,subject,space_id,started,misses) VALUES(?,?,?,?,?)
                 ON CONFLICT(issuer,subject,space_id) DO UPDATE
                 SET started=excluded.started, misses=excluded.misses",
                params![s.issuer, s.subject, s.id, started, misses + 1],
            )?;
        } else if previous.is_some() && misses == 0 {
            tx.execute(
                "DELETE FROM pairing_budget WHERE issuer=? AND subject=? AND space_id=?",
                key,
            )?;
        }
        Ok(result)
    }
}
