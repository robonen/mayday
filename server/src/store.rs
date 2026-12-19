//! SQLite persistence for incidents, registered APNs/Live Activity tokens, and
//! external watcher state.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension, params};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::domain::{
    DeviceToken, Incident, LifecycleStatus, Severity, TEST_ALERT_FINGERPRINT, Transition,
    WATCHER_FINGERPRINT, WatcherHealth, WatcherSnapshot,
};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS incidents (
    id              TEXT PRIMARY KEY,
    fingerprint     TEXT NOT NULL,
    alertname       TEXT NOT NULL,
    site            TEXT,
    instance        TEXT,
    severity        TEXT NOT NULL,
    status          TEXT NOT NULL,
    summary         TEXT NOT NULL,
    description     TEXT,
    value_text      TEXT,
    labels_json     TEXT NOT NULL,
    annotations_json TEXT NOT NULL,
    generator_url   TEXT,
    starts_at       INTEGER NOT NULL,
    ends_at         INTEGER,
    updated_at      INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_incidents_status_starts
    ON incidents (status, starts_at DESC);
CREATE INDEX IF NOT EXISTS idx_incidents_status_ends
    ON incidents (status, ends_at DESC);
CREATE INDEX IF NOT EXISTS idx_incidents_fingerprint_status
    ON incidents (fingerprint, status);

CREATE TABLE IF NOT EXISTS devices (
    id          TEXT PRIMARY KEY,
    platform    TEXT NOT NULL,
    token       TEXT NOT NULL UNIQUE,
    sandbox     INTEGER NOT NULL DEFAULT 0,
    created_at  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS watcher_state (
    singleton             INTEGER PRIMARY KEY CHECK (singleton = 1),
    state                 TEXT NOT NULL,
    since                 INTEGER NOT NULL,
    heartbeat_age_seconds INTEGER,
    updated_at            INTEGER NOT NULL
);
";

/// Errors raised by SQLite storage operations.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("corrupt timestamp in database: {0}")]
    Timestamp(i64),
}

/// Counts summary for `/api/v1/status`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StoreCounts {
    pub active: usize,
    pub resolved: usize,
    pub devices: usize,
}

/// Thread-safe embedded SQLite store.
pub struct Store {
    conn: Mutex<Connection>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store").finish_non_exhaustive()
    }
}

impl Store {
    /// Opens (or creates) the SQLite database file at `path`.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    /// Opens an isolated in-memory database for unit and HTTP tests.
    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self, StoreError> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self, StoreError> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Upserts an incoming alert occurrence and returns the resulting lifecycle
    /// [`Transition`], ensuring repeat webhooks do not emit duplicate pushes
    /// and `resolved` events match the currently open incident for `fingerprint`.
    pub fn upsert_incident(&self, mut incoming: Incident) -> Result<Transition, StoreError> {
        let conn = self.lock();

        // First look for an open firing occurrence of the same fingerprint.
        let open_existing = find_open_by_fingerprint(&conn, &incoming.fingerprint)?;

        match incoming.status {
            LifecycleStatus::Firing => {
                if let Some(existing) = open_existing {
                    // Keep the original occurrence id and start time so a live
                    // Dynamic Island / Lock Screen activity keeps receiving updates.
                    incoming.id.clone_from(&existing.id);
                    incoming.starts_at = existing.starts_at;

                    let visible_change = existing.summary != incoming.summary
                        || existing.value != incoming.value
                        || existing.alertname != incoming.alertname
                        || existing.severity != incoming.severity;

                    write_incident(&conn, &incoming)?;
                    if visible_change {
                        Ok(Transition::Updated(incoming))
                    } else {
                        Ok(Transition::Unchanged(incoming))
                    }
                } else if let Some(by_id) = find_by_id(&conn, &incoming.id)? {
                    // Already known by exact occurrence ID (e.g. out-of-order delivery after resolve).
                    Ok(Transition::Unchanged(by_id))
                } else {
                    write_incident(&conn, &incoming)?;
                    Ok(Transition::Opened(incoming))
                }
            }
            LifecycleStatus::Resolved => {
                if let Some(existing) = open_existing {
                    incoming.id = existing.id;
                    incoming.starts_at = existing.starts_at;
                    if incoming.ends_at.is_none() {
                        incoming.ends_at = Some(incoming.updated_at);
                    }
                    write_incident(&conn, &incoming)?;
                    Ok(Transition::Resolved(incoming))
                } else if let Some(by_id) = find_by_id(&conn, &incoming.id)? {
                    Ok(Transition::Unchanged(by_id))
                } else {
                    // Resolved webhook for an incident that fired before this server existed:
                    // record it in history without paging the user.
                    if incoming.ends_at.is_none() {
                        incoming.ends_at = Some(incoming.updated_at);
                    }
                    write_incident(&conn, &incoming)?;
                    Ok(Transition::Unchanged(incoming))
                }
            }
        }
    }

    /// Resolves any currently firing incident matching `fingerprint`.
    pub fn resolve_by_fingerprint(
        &self,
        fingerprint: &str,
        now: OffsetDateTime,
    ) -> Result<Option<Incident>, StoreError> {
        let conn = self.lock();
        let Some(mut existing) = find_open_by_fingerprint(&conn, fingerprint)? else {
            return Ok(None);
        };
        existing.status = LifecycleStatus::Resolved;
        existing.ends_at = Some(now);
        existing.updated_at = now;
        write_incident(&conn, &existing)?;
        Ok(Some(existing))
    }

    /// Reconciles local firing non-synthetic incidents against the authoritative
    /// set of active fingerprints returned by Alertmanager `/api/v2/alerts`.
    ///
    /// Any non-synthetic incident still marked `firing` locally whose
    /// fingerprint is absent from `live_fingerprints` is transitioned to
    /// `resolved` and returned so its Live Activity can be ended cleanly.
    pub fn reconcile_missing_live_alerts(
        &self,
        live_fingerprints: &BTreeSet<String>,
        now: OffsetDateTime,
    ) -> Result<Vec<Incident>, StoreError> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id, fingerprint, alertname, site, instance, severity, status,
                    summary, description, value_text, labels_json, annotations_json,
                    generator_url, starts_at, ends_at, updated_at
             FROM incidents
             WHERE status = 'firing'",
        )?;
        let rows = stmt
            .query_map([], read_incident_row)?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);

        let mut resolved = Vec::new();
        for row in rows {
            let mut inc = row?;
            if is_synthetic_fingerprint(&inc.fingerprint) {
                continue;
            }
            if !live_fingerprints.contains(&inc.fingerprint) {
                inc.status = LifecycleStatus::Resolved;
                inc.ends_at = Some(now);
                inc.updated_at = now;
                write_incident(&conn, &inc)?;
                resolved.push(inc);
            }
        }
        Ok(resolved)
    }

    /// Lists all currently firing incidents, optionally filtered by `site`.
    pub fn list_active(&self, site: Option<&str>) -> Result<Vec<Incident>, StoreError> {
        let conn = self.lock();
        let mut items = if let Some(site) = site {
            let mut stmt = conn.prepare(
                "SELECT id, fingerprint, alertname, site, instance, severity, status,
                        summary, description, value_text, labels_json, annotations_json,
                        generator_url, starts_at, ends_at, updated_at
                 FROM incidents
                 WHERE status = 'firing' AND site = ?1
                 ORDER BY starts_at DESC",
            )?;
            let mapped = stmt
                .query_map(params![site], read_incident_row)?
                .collect::<Result<Vec<_>, _>>()?;
            mapped.into_iter().collect::<Result<Vec<_>, _>>()?
        } else {
            let mut stmt = conn.prepare(
                "SELECT id, fingerprint, alertname, site, instance, severity, status,
                        summary, description, value_text, labels_json, annotations_json,
                        generator_url, starts_at, ends_at, updated_at
                 FROM incidents
                 WHERE status = 'firing'
                 ORDER BY starts_at DESC",
            )?;
            let mapped = stmt
                .query_map([], read_incident_row)?
                .collect::<Result<Vec<_>, _>>()?;
            mapped.into_iter().collect::<Result<Vec<_>, _>>()?
        };

        items.sort_by(|a, b| {
            a.severity
                .rank()
                .cmp(&b.severity.rank())
                .then_with(|| b.starts_at.cmp(&a.starts_at))
        });
        Ok(items)
    }

    /// Lists resolved incidents ordered by `ends_at DESC` with `has_more` pagination.
    pub fn list_history(
        &self,
        site: Option<&str>,
        limit: usize,
        offset: usize,
    ) -> Result<(Vec<Incident>, bool), StoreError> {
        let conn = self.lock();
        let fetch_limit = i64::try_from(limit.saturating_add(1)).unwrap_or(51);
        let offset_i64 = i64::try_from(offset).unwrap_or(0);

        let mut items = if let Some(site) = site {
            let mut stmt = conn.prepare(
                "SELECT id, fingerprint, alertname, site, instance, severity, status,
                        summary, description, value_text, labels_json, annotations_json,
                        generator_url, starts_at, ends_at, updated_at
                 FROM incidents
                 WHERE status = 'resolved' AND site = ?1
                 ORDER BY COALESCE(ends_at, updated_at) DESC
                 LIMIT ?2 OFFSET ?3",
            )?;
            let mapped = stmt
                .query_map(params![site, fetch_limit, offset_i64], read_incident_row)?
                .collect::<Result<Vec<_>, _>>()?;
            mapped.into_iter().collect::<Result<Vec<_>, _>>()?
        } else {
            let mut stmt = conn.prepare(
                "SELECT id, fingerprint, alertname, site, instance, severity, status,
                        summary, description, value_text, labels_json, annotations_json,
                        generator_url, starts_at, ends_at, updated_at
                 FROM incidents
                 WHERE status = 'resolved'
                 ORDER BY COALESCE(ends_at, updated_at) DESC
                 LIMIT ?1 OFFSET ?2",
            )?;
            let mapped = stmt
                .query_map(params![fetch_limit, offset_i64], read_incident_row)?
                .collect::<Result<Vec<_>, _>>()?;
            mapped.into_iter().collect::<Result<Vec<_>, _>>()?
        };

        let has_more = items.len() > limit;
        if has_more {
            items.truncate(limit);
        }
        Ok((items, has_more))
    }

    /// Lists distinct `site` values across stored incidents for filter chips.
    pub fn list_sites(&self) -> Result<Vec<String>, StoreError> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT DISTINCT site FROM incidents WHERE site IS NOT NULL AND site != '' ORDER BY site ASC",
        )?;
        let sites = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(sites)
    }

    /// Deletes resolved history older than `cutoff`.
    pub fn prune_resolved_before(&self, cutoff: OffsetDateTime) -> Result<usize, StoreError> {
        let conn = self.lock();
        let deleted = conn.execute(
            "DELETE FROM incidents WHERE status = 'resolved' AND COALESCE(ends_at, updated_at) < ?1",
            params![cutoff.unix_timestamp()],
        )?;
        Ok(deleted)
    }

    /// Registers or refreshes an APNs / Live Activity token.
    pub fn register_device(
        &self,
        token: &str,
        platform: &str,
        sandbox: bool,
        now: OffsetDateTime,
    ) -> Result<DeviceToken, StoreError> {
        let conn = self.lock();
        let existing_id: Option<String> = conn
            .query_row(
                "SELECT id FROM devices WHERE token = ?1",
                params![token],
                |r| r.get(0),
            )
            .optional()?;

        let id = existing_id
            .as_deref()
            .and_then(|s| Uuid::parse_str(s).ok())
            .unwrap_or_else(Uuid::new_v4);

        conn.execute(
            "INSERT INTO devices (id, platform, token, sandbox, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(token) DO UPDATE SET
                 platform = excluded.platform,
                 sandbox = excluded.sandbox",
            params![
                id.to_string(),
                platform,
                token,
                i32::from(sandbox),
                now.unix_timestamp()
            ],
        )?;

        Ok(DeviceToken {
            id,
            platform: platform.to_owned(),
            token: token.to_owned(),
            sandbox,
            created_at: now,
        })
    }

    /// Deletes a device token by its raw hex string.
    pub fn unregister_device_by_token(&self, token: &str) -> Result<bool, StoreError> {
        let conn = self.lock();
        let n = conn.execute("DELETE FROM devices WHERE token = ?1", params![token])?;
        Ok(n > 0)
    }

    /// Deletes a device token by its UUID.
    pub fn unregister_device_by_id(&self, id: Uuid) -> Result<bool, StoreError> {
        let conn = self.lock();
        let n = conn.execute("DELETE FROM devices WHERE id = ?1", params![id.to_string()])?;
        Ok(n > 0)
    }

    /// Returns all registered device tokens.
    pub fn list_devices(&self) -> Result<Vec<DeviceToken>, StoreError> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id, platform, token, sandbox, created_at FROM devices ORDER BY created_at ASC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                let id_str: String = row.get(0)?;
                let platform: String = row.get(1)?;
                let token: String = row.get(2)?;
                let sandbox: i32 = row.get(3)?;
                let created_ts: i64 = row.get(4)?;
                Ok((id_str, platform, token, sandbox != 0, created_ts))
            })?
            .collect::<Result<Vec<_>, _>>()?;

        let mut out = Vec::with_capacity(rows.len());
        for (id_str, platform, token, sandbox, created_ts) in rows {
            let id = Uuid::parse_str(&id_str).unwrap_or_else(|_| Uuid::nil());
            let created_at = OffsetDateTime::from_unix_timestamp(created_ts)
                .map_err(|_| StoreError::Timestamp(created_ts))?;
            out.push(DeviceToken {
                id,
                platform,
                token,
                sandbox,
                created_at,
            });
        }
        Ok(out)
    }

    /// Reads the latest external watcher snapshot.
    pub fn load_watcher(&self) -> Result<WatcherSnapshot, StoreError> {
        let conn = self.lock();
        let row = conn
            .query_row(
                "SELECT state, since, heartbeat_age_seconds, updated_at
                 FROM watcher_state WHERE singleton = 1",
                [],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, Option<i64>>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                },
            )
            .optional()?;

        let Some((state_raw, since_ts, age_opt, updated_ts)) = row else {
            return Ok(WatcherSnapshot::default());
        };
        let state = WatcherHealth::parse(&state_raw).unwrap_or(WatcherHealth::Ok);
        let since = OffsetDateTime::from_unix_timestamp(since_ts)
            .map_err(|_| StoreError::Timestamp(since_ts))?;
        let updated_at = OffsetDateTime::from_unix_timestamp(updated_ts)
            .map_err(|_| StoreError::Timestamp(updated_ts))?;
        let heartbeat_age_seconds = age_opt.and_then(|v| u64::try_from(v).ok());
        Ok(WatcherSnapshot {
            state,
            since,
            heartbeat_age_seconds,
            updated_at,
        })
    }

    /// Persists the external watcher snapshot.
    pub fn save_watcher(&self, snapshot: &WatcherSnapshot) -> Result<(), StoreError> {
        let conn = self.lock();
        let age = snapshot
            .heartbeat_age_seconds
            .and_then(|v| i64::try_from(v).ok());
        conn.execute(
            "INSERT INTO watcher_state (singleton, state, since, heartbeat_age_seconds, updated_at)
             VALUES (1, ?1, ?2, ?3, ?4)
             ON CONFLICT(singleton) DO UPDATE SET
                 state = excluded.state,
                 since = excluded.since,
                 heartbeat_age_seconds = excluded.heartbeat_age_seconds,
                 updated_at = excluded.updated_at",
            params![
                snapshot.state.as_str(),
                snapshot.since.unix_timestamp(),
                age,
                snapshot.updated_at.unix_timestamp()
            ],
        )?;
        Ok(())
    }

    /// Returns aggregate row counts for `/api/v1/status`.
    pub fn counts(&self) -> Result<StoreCounts, StoreError> {
        let conn = self.lock();
        let active: i64 = conn.query_row(
            "SELECT COUNT(*) FROM incidents WHERE status = 'firing'",
            [],
            |r| r.get(0),
        )?;
        let resolved: i64 = conn.query_row(
            "SELECT COUNT(*) FROM incidents WHERE status = 'resolved'",
            [],
            |r| r.get(0),
        )?;
        let devices: i64 = conn.query_row("SELECT COUNT(*) FROM devices", [], |r| r.get(0))?;
        Ok(StoreCounts {
            active: usize::try_from(active).unwrap_or(0),
            resolved: usize::try_from(resolved).unwrap_or(0),
            devices: usize::try_from(devices).unwrap_or(0),
        })
    }
}

const fn is_synthetic_fingerprint(fp: &str) -> bool {
    const_str_eq(fp, WATCHER_FINGERPRINT) || const_str_eq(fp, TEST_ALERT_FINGERPRINT)
}

const fn const_str_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut i = 0;
    while i < ab.len() {
        if ab[i] != bb[i] {
            return false;
        }
        i += 1;
    }
    true
}

fn find_open_by_fingerprint(
    conn: &Connection,
    fingerprint: &str,
) -> Result<Option<Incident>, StoreError> {
    let row = conn
        .query_row(
            "SELECT id, fingerprint, alertname, site, instance, severity, status,
                    summary, description, value_text, labels_json, annotations_json,
                    generator_url, starts_at, ends_at, updated_at
             FROM incidents
             WHERE fingerprint = ?1 AND status = 'firing'
             ORDER BY starts_at DESC
             LIMIT 1",
            params![fingerprint],
            read_incident_row,
        )
        .optional()?;
    row.transpose()
}

fn find_by_id(conn: &Connection, id: &str) -> Result<Option<Incident>, StoreError> {
    let row = conn
        .query_row(
            "SELECT id, fingerprint, alertname, site, instance, severity, status,
                    summary, description, value_text, labels_json, annotations_json,
                    generator_url, starts_at, ends_at, updated_at
             FROM incidents
             WHERE id = ?1",
            params![id],
            read_incident_row,
        )
        .optional()?;
    row.transpose()
}

fn write_incident(conn: &Connection, inc: &Incident) -> Result<(), StoreError> {
    let labels_json = serde_json::to_string(&inc.labels).unwrap_or_else(|_| "{}".to_owned());
    let annotations_json =
        serde_json::to_string(&inc.annotations).unwrap_or_else(|_| "{}".to_owned());
    conn.execute(
        "INSERT INTO incidents (
            id, fingerprint, alertname, site, instance, severity, status,
            summary, description, value_text, labels_json, annotations_json,
            generator_url, starts_at, ends_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
         ON CONFLICT(id) DO UPDATE SET
            alertname = excluded.alertname,
            site = excluded.site,
            instance = excluded.instance,
            severity = excluded.severity,
            status = excluded.status,
            summary = excluded.summary,
            description = excluded.description,
            value_text = excluded.value_text,
            labels_json = excluded.labels_json,
            annotations_json = excluded.annotations_json,
            generator_url = excluded.generator_url,
            ends_at = excluded.ends_at,
            updated_at = excluded.updated_at",
        params![
            inc.id,
            inc.fingerprint,
            inc.alertname,
            inc.site,
            inc.instance,
            inc.severity.as_str(),
            inc.status.as_str(),
            inc.summary,
            inc.description,
            inc.value,
            labels_json,
            annotations_json,
            inc.generator_url,
            inc.starts_at.unix_timestamp(),
            inc.ends_at.map(OffsetDateTime::unix_timestamp),
            inc.updated_at.unix_timestamp(),
        ],
    )?;
    Ok(())
}

fn read_incident_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<Incident, StoreError>> {
    let id: String = row.get(0)?;
    let fingerprint: String = row.get(1)?;
    let alertname: String = row.get(2)?;
    let site: Option<String> = row.get(3)?;
    let instance: Option<String> = row.get(4)?;
    let severity_raw: String = row.get(5)?;
    let status_raw: String = row.get(6)?;
    let summary: String = row.get(7)?;
    let description: Option<String> = row.get(8)?;
    let value: Option<String> = row.get(9)?;
    let labels_json: String = row.get(10)?;
    let annotations_json: String = row.get(11)?;
    let generator_url: Option<String> = row.get(12)?;
    let starts_ts: i64 = row.get(13)?;
    let ends_ts: Option<i64> = row.get(14)?;
    let updated_ts: i64 = row.get(15)?;

    let Ok(starts_at) = OffsetDateTime::from_unix_timestamp(starts_ts) else {
        return Ok(Err(StoreError::Timestamp(starts_ts)));
    };
    let ends_at = match ends_ts {
        Some(ts) => match OffsetDateTime::from_unix_timestamp(ts) {
            Ok(dt) => Some(dt),
            Err(_) => return Ok(Err(StoreError::Timestamp(ts))),
        },
        None => None,
    };
    let Ok(updated_at) = OffsetDateTime::from_unix_timestamp(updated_ts) else {
        return Ok(Err(StoreError::Timestamp(updated_ts)));
    };

    let labels: BTreeMap<String, String> = serde_json::from_str(&labels_json).unwrap_or_default();
    let annotations: BTreeMap<String, String> =
        serde_json::from_str(&annotations_json).unwrap_or_default();

    Ok(Ok(Incident {
        id,
        fingerprint,
        alertname,
        site,
        instance,
        severity: Severity::from_label(Some(&severity_raw)),
        status: LifecycleStatus::parse(&status_raw),
        summary,
        description,
        value,
        labels,
        annotations,
        generator_url,
        silenced_by: Vec::new(),
        inhibited_by: Vec::new(),
        starts_at,
        ends_at,
        updated_at,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::synthetic_test_incident;

    fn sample_incident(fp: &str, status: LifecycleStatus, summary: &str, ts: i64) -> Incident {
        let starts_at = OffsetDateTime::from_unix_timestamp(ts).unwrap();
        let mut labels = BTreeMap::new();
        labels.insert("alertname".to_owned(), "HostDown".to_owned());
        labels.insert("site".to_owned(), "home".to_owned());
        Incident {
            id: Incident::make_id(fp, starts_at),
            fingerprint: fp.to_owned(),
            alertname: "HostDown".to_owned(),
            site: Some("home".to_owned()),
            instance: Some("192.168.3.6".to_owned()),
            severity: Severity::Critical,
            status,
            summary: summary.to_owned(),
            description: None,
            value: Some("192.168.3.6".to_owned()),
            labels,
            annotations: BTreeMap::new(),
            generator_url: None,
            silenced_by: Vec::new(),
            inhibited_by: Vec::new(),
            starts_at,
            ends_at: (status == LifecycleStatus::Resolved).then_some(starts_at),
            updated_at: starts_at,
        }
    }

    #[test]
    fn lifecycle_open_repeat_update_resolve_and_reopen() {
        let store = Store::open_in_memory().unwrap();

        // 1. Initial firing -> Opened
        let t1 = store
            .upsert_incident(sample_incident(
                "fp-1",
                LifecycleStatus::Firing,
                "home: 192.168.3.6 down",
                1_700_000_000,
            ))
            .unwrap();
        let opened_id = match t1 {
            Transition::Opened(inc) => inc.id,
            other => panic!("expected Opened, got {other:?}"),
        };

        // 2. Identical repeat webhook -> Unchanged
        let t2 = store
            .upsert_incident(sample_incident(
                "fp-1",
                LifecycleStatus::Firing,
                "home: 192.168.3.6 down",
                1_700_000_000,
            ))
            .unwrap();
        assert!(matches!(t2, Transition::Unchanged(_)));

        // 3. Summary changes while firing -> Updated with preserved ID
        let t3 = store
            .upsert_incident(sample_incident(
                "fp-1",
                LifecycleStatus::Firing,
                "home: 192.168.3.6 down (5m)",
                1_700_000_300,
            ))
            .unwrap();
        match t3 {
            Transition::Updated(inc) => assert_eq!(inc.id, opened_id),
            other => panic!("expected Updated, got {other:?}"),
        }

        // 4. Resolved -> transitions open incident & preserves ID
        let t4 = store
            .upsert_incident(sample_incident(
                "fp-1",
                LifecycleStatus::Resolved,
                "home: 192.168.3.6 down (5m)",
                1_700_000_600,
            ))
            .unwrap();
        match t4 {
            Transition::Resolved(inc) => {
                assert_eq!(inc.id, opened_id);
                assert_eq!(inc.status, LifecycleStatus::Resolved);
            }
            other => panic!("expected Resolved, got {other:?}"),
        }

        // 5. Same fingerprint fires again an hour later -> brand-new occurrence, keeping old one in history!
        let t5 = store
            .upsert_incident(sample_incident(
                "fp-1",
                LifecycleStatus::Firing,
                "home: 192.168.3.6 down again",
                1_700_003_600,
            ))
            .unwrap();
        match t5 {
            Transition::Opened(inc) => assert_ne!(inc.id, opened_id),
            other => panic!("expected Opened for new occurrence, got {other:?}"),
        }

        assert_eq!(store.list_active(None).unwrap().len(), 1);
        assert_eq!(store.list_history(None, 50, 0).unwrap().0.len(), 1);
    }

    #[test]
    fn reconcile_preserves_synthetic_watcher_and_test_incidents() {
        let store = Store::open_in_memory().unwrap();
        let now = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();

        store
            .upsert_incident(sample_incident(
                "real-am-fp",
                LifecycleStatus::Firing,
                "HostDown",
                1_700_000_000,
            ))
            .unwrap();
        store
            .upsert_incident(synthetic_test_incident(Severity::Critical, now))
            .unwrap();

        let resolved = store
            .reconcile_missing_live_alerts(&BTreeSet::new(), now)
            .unwrap();
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].fingerprint, "real-am-fp");

        let still_active = store.list_active(None).unwrap();
        assert_eq!(still_active.len(), 1);
        assert_eq!(still_active[0].fingerprint, TEST_ALERT_FINGERPRINT);
    }
}
