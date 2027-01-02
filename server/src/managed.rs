//! Persist the failed-pairing budget and recent device labels, never live
//! presence, invitations, credentials, codes or data-plane keys.
use crate::rooms::{Device, Dial, Registry, Signal};
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reign_service::{
    Bootstrap, PreviousData, ServiceDb,
    route::{self, CancellationToken, Code},
    sqlx,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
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

// Applied migration text is checked by the host SDK. Append new migrations.
const SCHEMA_1: &str = "CREATE TABLE pairing_budget(
    issuer TEXT NOT NULL, subject TEXT NOT NULL, space_id TEXT NOT NULL,
    started BIGINT NOT NULL CHECK (started >= 0),
    misses INTEGER NOT NULL CHECK (misses BETWEEN 1 AND 60),
    PRIMARY KEY(issuer, subject, space_id)
)";

const SCHEMA_2: &str = "CREATE TABLE remote_devices(
    issuer TEXT NOT NULL, subject TEXT NOT NULL, space_id TEXT NOT NULL,
    device_id TEXT NOT NULL, name TEXT NOT NULL, platform TEXT NOT NULL,
    last_login BIGINT NOT NULL,
    PRIMARY KEY(issuer, subject, space_id, device_id)
)";

pub(super) fn validate_version(b: &Bootstrap) -> Result<Option<PreviousData>> {
    let resources = b.resources()?;
    ensure!(
        resources.data_version == 4,
        "unsupported Remote data format"
    );
    if let Some(old) = resources.previous {
        ensure!(
            matches!(
                (old.manifest_version, old.data_version, old.schema_version),
                (2, 2, Some(1)) | (3, 3, Some(1)) | (3, 4, Some(2))
            ),
            "unknown prior Remote data format"
        );
    }
    Ok(resources.previous.filter(|old| old.manifest_version < 3))
}

pub async fn database(b: &Bootstrap) -> Result<ServiceDb> {
    let db = b.database(&[SCHEMA_1, SCHEMA_2]).await?;
    // Do not report ready if an existing generation lost its business table.
    sqlx::query("SELECT issuer,subject,space_id,started,misses FROM pairing_budget LIMIT 0")
        .execute(&db)
        .await?;
    sqlx::query("SELECT issuer,subject,space_id,device_id,name,platform,last_login FROM remote_devices LIMIT 0")
        .execute(&db)
        .await?;
    Ok(db)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyBudget {
    issuer: String,
    subject: String,
    space_id: String,
    started: i64,
    misses: i32,
}

impl LegacyBudget {
    fn parse(data: &str) -> Result<Self> {
        ensure!(data.starts_with('{'), "invalid legacy row");
        let row: Self = serde_json::from_str(data)?;
        // Reign 0.4 personal spaces are derived from issuer, service ID and sub.
        let input = format!("{}\0remote\0{}", row.issuer, row.subject);
        ensure!(
            !row.issuer.is_empty()
                && !row.subject.is_empty()
                && row.space_id == URL_SAFE_NO_PAD.encode(Sha256::digest(input.as_bytes()))
                && row.started >= 0
                && (1..=60).contains(&row.misses),
            "invalid legacy budget"
        );
        Ok(row)
    }
}

/// The legacy staging table is present on the initial upgrade from v2.
/// Nothing is consumed if validation, insertion or the final count fails.
pub async fn import_legacy(db: &ServiceDb, old: PreviousData) -> Result<()> {
    let mut tx = db.begin().await?;
    let expected: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM public.reign_legacy_rows")
        .fetch_one(&mut *tx)
        .await?;
    ensure!(old.manifest_version == 2, "unsupported migration source");
    let mut imported = 0i64;
    while imported < expected {
        let rows: Vec<(String, i64, String)> = sqlx::query_as(
            "SELECT relation, ordinal, data::text FROM public.reign_legacy_rows
             ORDER BY relation, ordinal LIMIT 256 FOR UPDATE",
        )
        .fetch_all(&mut *tx)
        .await?;
        ensure!(!rows.is_empty(), "missing legacy rows");
        let mut batch = Vec::with_capacity(rows.len());
        for (relation, ordinal, data) in rows {
            ensure!(
                relation == "pairing_budget" && ordinal == imported + 1,
                "unknown legacy layout"
            );
            batch.push(LegacyBudget::parse(&data)?);
            imported += 1;
        }
        let mut insert = sqlx::QueryBuilder::<sqlx::Postgres>::new(
            "INSERT INTO pairing_budget(issuer,subject,space_id,started,misses) ",
        );
        insert.push_values(&batch, |mut q, b| {
            q.push_bind(&b.issuer)
                .push_bind(&b.subject)
                .push_bind(&b.space_id)
                .push_bind(b.started)
                .push_bind(b.misses);
        });
        let stored = insert.build().persistent(false).execute(&mut *tx).await?;
        let consumed = sqlx::query(
            "DELETE FROM public.reign_legacy_rows WHERE relation='pairing_budget' AND ordinal <= $1")
            .bind(imported).execute(&mut *tx).await?;
        ensure!(
            stored.rows_affected() == batch.len() as u64
                && consumed.rows_affected() == stored.rows_affected(),
            "incomplete import"
        );
    }
    let remaining: bool = sqlx::query_scalar("SELECT EXISTS(SELECT FROM public.reign_legacy_rows)")
        .fetch_one(&mut *tx)
        .await?;
    ensure!(
        !remaining && imported == expected,
        "legacy row count mismatch"
    );
    tx.commit().await?;
    Ok(())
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
        dial: Dial,
        cancelled: CancellationToken,
    ) -> route::Result<Signal> {
        if cancelled.is_cancelled() {
            return Err(Code::Cancelled);
        }
        if dial.target.len() != 64 || !dial.target.bytes().all(|ch| ch.is_ascii_hexdigit()) {
            return Err(Code::InvalidArgument);
        }
        self.viewer(device, dial, cancelled)
            .await
            .map_err(|_| Code::Internal)?
    }

    async fn viewer(
        &self,
        device: Device,
        dial: Dial,
        cancelled: CancellationToken,
    ) -> Result<route::Result<Signal>> {
        let mut tx = self.db.begin().await?;
        let s = &device.space;
        // Lock the space even before the first miss creates a row. SELECT FOR
        // UPDATE alone would lose concurrent first attempts. A hash collision
        // can only serialize two transactions, never combine their counters.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(&s.id)
            .execute(&mut *tx)
            .await?;
        let previous: Option<(i64, i32)> = sqlx::query_as(
            "SELECT started,misses FROM pairing_budget
             WHERE issuer=$1 AND subject=$2 AND space_id=$3",
        )
        .bind(&s.issuer)
        .bind(&s.subject)
        .bind(&s.id)
        .fetch_optional(&mut *tx)
        .await?;
        let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())?;
        let (started, misses) = previous
            .filter(|(t, _)| (0..60).contains(&now.saturating_sub(*t)))
            .unwrap_or((now, 0));
        if cancelled.is_cancelled() {
            return Ok(Err(Code::Cancelled));
        }
        if misses >= self.max_misses as i32 {
            return Ok(Err(Code::Busy));
        }
        let result = self.registry.dial(&device, &dial.target, dial.view_only);
        if matches!(result, Err(Code::NotFound)) {
            sqlx::query(
                "INSERT INTO pairing_budget(issuer,subject,space_id,started,misses)
                 VALUES($1,$2,$3,$4,$5) ON CONFLICT(issuer,subject,space_id) DO UPDATE
                 SET started=excluded.started, misses=excluded.misses",
            )
            .bind(&s.issuer)
            .bind(&s.subject)
            .bind(&s.id)
            .bind(started)
            .bind(misses + 1)
            .execute(&mut *tx)
            .await?;
        } else if previous.is_some() && misses == 0 {
            sqlx::query(
                "DELETE FROM pairing_budget WHERE issuer=$1 AND subject=$2 AND space_id=$3",
            )
            .bind(&s.issuer)
            .bind(&s.subject)
            .bind(&s.id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(result)
    }
}
