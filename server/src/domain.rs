//! Pure Alertmanager & Mayday domain types and lifecycle transitions.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

/// Alert severity level understood by both Alertmanager rules and the iOS app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Warning,
    Critical,
}

impl Severity {
    pub fn from_label(raw: Option<&str>) -> Self {
        match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("critical" | "page" | "emergency") => Self::Critical,
            Some("warning" | "warn") => Self::Warning,
            _ => Self::Info,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Critical => "critical",
            Self::Warning => "warning",
            Self::Info => "info",
        }
    }

    pub const fn rank(self) -> u8 {
        match self {
            Self::Critical => 0,
            Self::Warning => 1,
            Self::Info => 2,
        }
    }
}

/// Stored lifecycle status of an incident occurrence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LifecycleStatus {
    Firing,
    Resolved,
}

impl LifecycleStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Firing => "firing",
            Self::Resolved => "resolved",
        }
    }

    pub fn parse(raw: &str) -> Self {
        if raw.eq_ignore_ascii_case("resolved") {
            Self::Resolved
        } else {
            Self::Firing
        }
    }
}

/// Effective presentation state exposed to the iOS app (`firing`, `suppressed`,
/// or `resolved`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EffectiveState {
    Firing,
    Suppressed,
    Resolved,
}

/// A single alert occurrence tracked from `starts_at` through `ends_at`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incident {
    /// Stable occurrence identifier (`"{fingerprint}-{starts_at_unix}"`), also
    /// used as `AlertAttributes.alertId` for iOS Live Activities.
    pub id: String,
    pub fingerprint: String,
    pub alertname: String,
    pub site: Option<String>,
    pub instance: Option<String>,
    pub severity: Severity,
    pub status: LifecycleStatus,
    pub summary: String,
    pub description: Option<String>,
    pub value: Option<String>,
    pub labels: BTreeMap<String, String>,
    pub annotations: BTreeMap<String, String>,
    pub generator_url: Option<String>,
    pub silenced_by: Vec<String>,
    pub inhibited_by: Vec<String>,
    pub starts_at: OffsetDateTime,
    pub ends_at: Option<OffsetDateTime>,
    pub updated_at: OffsetDateTime,
}

impl Incident {
    /// Builds deterministic occurrence ID for a fingerprint and start timestamp.
    pub fn make_id(fingerprint: &str, starts_at: OffsetDateTime) -> String {
        format!("{fingerprint}-{}", starts_at.unix_timestamp())
    }

    /// Computes effective display state, accounting for active silences or
    /// inhibition rules reported by Alertmanager.
    pub fn effective_state(&self) -> EffectiveState {
        match self.status {
            LifecycleStatus::Resolved => EffectiveState::Resolved,
            LifecycleStatus::Firing => {
                if self.silenced_by.is_empty() && self.inhibited_by.is_empty() {
                    EffectiveState::Firing
                } else {
                    EffectiveState::Suppressed
                }
            }
        }
    }

    /// Topic string shown in the Live Activity header and list subtitle.
    pub fn topic(&self) -> String {
        self.site
            .clone()
            .or_else(|| self.labels.get("job").cloned())
            .unwrap_or_else(|| "monitoring".to_owned())
    }
}

/// State transition produced when upserting an incoming alert event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transition {
    /// A brand-new firing incident was opened.
    Opened(Incident),
    /// An already-firing incident changed its summary or value.
    Updated(Incident),
    /// A firing incident transitioned to resolved.
    Resolved(Incident),
    /// Duplicate / repeat webhook with no user-visible change (or already-resolved alert).
    Unchanged(Incident),
}

/// Registered iOS push / Live Activity token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceToken {
    pub id: Uuid,
    pub platform: String,
    pub token: String,
    pub sandbox: bool,
    pub created_at: OffsetDateTime,
}

/// Parsed device token target kind (mirrors `Mayday/Services/DevicePlatform.swift`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceKind<'a> {
    Ios,
    LiveActivityStart,
    LiveActivityUpdate(&'a str),
    Unknown,
}

impl DeviceToken {
    pub fn kind(&self) -> DeviceKind<'_> {
        if self.platform == "ios" {
            DeviceKind::Ios
        } else if self.platform == "ios-liveactivity" {
            DeviceKind::LiveActivityStart
        } else if let Some(alert_id) = self.platform.strip_prefix("ios-liveactivity-")
            && !alert_id.is_empty()
        {
            DeviceKind::LiveActivityUpdate(alert_id)
        } else {
            DeviceKind::Unknown
        }
    }
}

/// State reported by the external home-monitoring watcher on Moscow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatcherHealth {
    Ok,
    Silent,
    MonitoringDown,
    Unreachable,
}

impl WatcherHealth {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Silent => "silent",
            Self::MonitoringDown => "monitoring_down",
            Self::Unreachable => "unreachable",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "ok" => Some(Self::Ok),
            "silent" => Some(Self::Silent),
            "monitoring_down" => Some(Self::MonitoringDown),
            "unreachable" => Some(Self::Unreachable),
            _ => None,
        }
    }
}

/// Snapshot of the Moscow external watcher state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatcherSnapshot {
    pub state: WatcherHealth,
    pub since: OffsetDateTime,
    pub heartbeat_age_seconds: Option<u64>,
    pub updated_at: OffsetDateTime,
}

impl Default for WatcherSnapshot {
    fn default() -> Self {
        let now = OffsetDateTime::now_utc();
        Self {
            state: WatcherHealth::Ok,
            since: now,
            heartbeat_age_seconds: None,
            updated_at: now,
        }
    }
}

/// Fingerprint reserved for synthetic incidents emitted when the home
/// monitoring stack stops sending heartbeats to Moscow.
pub const WATCHER_FINGERPRINT: &str = "vpn-watcher-home";

/// Fingerprint reserved for one-tap end-to-end APNs & Live Activity testing.
pub const TEST_ALERT_FINGERPRINT: &str = "mayday-test-alert";

/// Incoming Alertmanager v4 webhook payload.
#[derive(Debug, Clone, Deserialize)]
pub struct WebhookPayload {
    #[serde(default)]
    pub alerts: Vec<WebhookAlert>,
}

/// Single alert entry inside an Alertmanager webhook payload.
#[derive(Debug, Clone, Deserialize)]
pub struct WebhookAlert {
    pub status: String,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    #[serde(default)]
    pub annotations: BTreeMap<String, String>,
    #[serde(rename = "startsAt")]
    pub starts_at: String,
    #[serde(rename = "endsAt", default)]
    pub ends_at: Option<String>,
    #[serde(rename = "generatorURL", default)]
    pub generator_url: Option<String>,
    #[serde(default)]
    pub fingerprint: String,
}

impl WebhookAlert {
    /// Returns `true` for heartbeat-only alerts that must never surface as incidents.
    pub fn is_heartbeat(&self) -> bool {
        self.labels
            .get("alertname")
            .is_some_and(|name| name == "Watchdog")
    }

    /// Converts a webhook alert entry into a normalised [`Incident`].
    pub fn into_incident(self, now: OffsetDateTime) -> Option<Incident> {
        if self.is_heartbeat() {
            return None;
        }
        let alertname = self
            .labels
            .get("alertname")
            .cloned()
            .unwrap_or_else(|| "Alert".to_owned());
        let starts_at = parse_rfc3339(&self.starts_at).unwrap_or(now);
        let fingerprint = if self.fingerprint.trim().is_empty() {
            fallback_fingerprint(&self.labels)
        } else {
            self.fingerprint
        };

        let status = LifecycleStatus::parse(&self.status);
        let ends_at = match status {
            LifecycleStatus::Resolved => Some(
                self.ends_at
                    .as_deref()
                    .and_then(parse_rfc3339)
                    .filter(|dt| dt.unix_timestamp() > starts_at.unix_timestamp())
                    .unwrap_or(now),
            ),
            LifecycleStatus::Firing => None,
        };

        let site =
            non_empty_map(&self.labels, "site").or_else(|| non_empty_map(&self.labels, "zone"));
        let instance = non_empty_map(&self.labels, "instance")
            .or_else(|| non_empty_map(&self.labels, "host"))
            .or_else(|| non_empty_map(&self.labels, "id"));
        let severity = Severity::from_label(self.labels.get("severity").map(String::as_str));

        let summary = non_empty_map(&self.annotations, "summary").unwrap_or_else(|| {
            match (&site, &instance) {
                (Some(s), Some(i)) => format!("{s}: {alertname} ({i})"),
                (Some(s), None) => format!("{s}: {alertname}"),
                (None, Some(i)) => format!("{alertname}: {i}"),
                (None, None) => alertname.clone(),
            }
        });
        let description = non_empty_map(&self.annotations, "description");
        let value = non_empty_map(&self.annotations, "value").or_else(|| instance.clone());
        let generator_url = self.generator_url.filter(|u| !u.trim().is_empty());

        Some(Incident {
            id: Incident::make_id(&fingerprint, starts_at),
            fingerprint,
            alertname,
            site,
            instance,
            severity,
            status,
            summary,
            description,
            value,
            labels: self.labels,
            annotations: self.annotations,
            generator_url,
            silenced_by: Vec::new(),
            inhibited_by: Vec::new(),
            starts_at,
            ends_at,
            updated_at: now,
        })
    }
}

/// Builds a synthetic incident for a degraded Moscow external watcher state.
pub fn synthetic_watcher_incident(
    health: WatcherHealth,
    since: OffsetDateTime,
    heartbeat_age_seconds: Option<u64>,
    now: OffsetDateTime,
) -> Option<Incident> {
    let (alertname, severity, summary, description) = match health {
        WatcherHealth::Ok => return None,
        WatcherHealth::Unreachable => (
            "HomeUnreachable",
            Severity::Critical,
            "home: дом недоступен снаружи",
            "Из Москвы нет TLS до monitoring.robonen.ru: упал интернет, роутер или прокси дома.",
        ),
        WatcherHealth::MonitoringDown => (
            "HomeMonitoringDown",
            Severity::Critical,
            "home: контейнер мониторинга не отвечает",
            "Прокси дома отвечает, но Grafana на monitoring.robonen.ru недоступна (LXC 110).",
        ),
        WatcherHealth::Silent => (
            "HomeMonitoringSilent",
            Severity::Critical,
            "home: Alertmanager перестал слать Watchdog",
            "Дом отвечает снаружи и Grafana жива, но хартбит не приходит — встал vmalert или Alertmanager.",
        ),
    };

    let mut labels = BTreeMap::new();
    labels.insert("alertname".to_owned(), alertname.to_owned());
    labels.insert("site".to_owned(), "home".to_owned());
    labels.insert("severity".to_owned(), severity.as_str().to_owned());
    labels.insert("source".to_owned(), "vpn-watcher".to_owned());

    let mut annotations = BTreeMap::new();
    annotations.insert("summary".to_owned(), summary.to_owned());
    annotations.insert("description".to_owned(), description.to_owned());

    let value = heartbeat_age_seconds.map(|sec| format!("Без хартбита {} мин", sec / 60));

    Some(Incident {
        id: Incident::make_id(WATCHER_FINGERPRINT, since),
        fingerprint: WATCHER_FINGERPRINT.to_owned(),
        alertname: alertname.to_owned(),
        site: Some("home".to_owned()),
        instance: Some("monitoring.robonen.ru".to_owned()),
        severity,
        status: LifecycleStatus::Firing,
        summary: summary.to_owned(),
        description: Some(description.to_owned()),
        value,
        labels,
        annotations,
        generator_url: None,
        silenced_by: Vec::new(),
        inhibited_by: Vec::new(),
        starts_at: since,
        ends_at: None,
        updated_at: now,
    })
}

/// Builds a synthetic incident for end-to-end testing from the iOS app.
pub fn synthetic_test_incident(severity: Severity, now: OffsetDateTime) -> Incident {
    let mut labels = BTreeMap::new();
    labels.insert("alertname".to_owned(), "MaydayTestAlert".to_owned());
    labels.insert("site".to_owned(), "home".to_owned());
    labels.insert("instance".to_owned(), "net.robonen.ru".to_owned());
    labels.insert("severity".to_owned(), severity.as_str().to_owned());

    let summary = "Проверка связи Mayday и Live Activity".to_owned();
    let description =
        "Тестовый инцидент, запущенный вручную из настроек приложения. Нажмите «Завершить тест», чтобы проверить закрытие Live Activity."
            .to_owned();

    let mut annotations = BTreeMap::new();
    annotations.insert("summary".to_owned(), summary.clone());
    annotations.insert("description".to_owned(), description.clone());

    Incident {
        id: Incident::make_id(TEST_ALERT_FINGERPRINT, now),
        fingerprint: TEST_ALERT_FINGERPRINT.to_owned(),
        alertname: "MaydayTestAlert".to_owned(),
        site: Some("home".to_owned()),
        instance: Some("net.robonen.ru".to_owned()),
        severity,
        status: LifecycleStatus::Firing,
        summary,
        description: Some(description),
        value: Some("test · msk".to_owned()),
        labels,
        annotations,
        generator_url: None,
        silenced_by: Vec::new(),
        inhibited_by: Vec::new(),
        starts_at: now,
        ends_at: None,
        updated_at: now,
    }
}

pub fn parse_rfc3339(raw: &str) -> Option<OffsetDateTime> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with("0001-01-01") {
        return None;
    }
    OffsetDateTime::parse(trimmed, &Rfc3339).ok()
}

fn non_empty_map(map: &BTreeMap<String, String>, key: &str) -> Option<String> {
    map.get(key)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn fallback_fingerprint(labels: &BTreeMap<String, String>) -> String {
    use std::fmt::Write as _;
    let mut canonical = String::new();
    for (k, v) in labels {
        let _ = write!(canonical, "{k}={v};");
    }
    let hash = lib_crypto::hashing::sha256_hex(canonical.as_bytes());
    hash[..16].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watchdog_heartbeat_is_ignored() {
        let mut labels = BTreeMap::new();
        labels.insert("alertname".to_owned(), "Watchdog".to_owned());
        let alert = WebhookAlert {
            status: "firing".to_owned(),
            labels,
            annotations: BTreeMap::new(),
            starts_at: "2026-12-19T12:00:00Z".to_owned(),
            ends_at: None,
            generator_url: None,
            fingerprint: "abc123".to_owned(),
        };
        assert!(alert.into_incident(OffsetDateTime::UNIX_EPOCH).is_none());
    }

    #[test]
    fn zero_go_ends_at_falls_back_to_now_on_resolve() {
        let mut labels = BTreeMap::new();
        labels.insert("alertname".to_owned(), "HostDown".to_owned());
        labels.insert("site".to_owned(), "home".to_owned());
        labels.insert("severity".to_owned(), "critical".to_owned());

        let now = OffsetDateTime::parse("2026-12-19T12:10:00Z", &Rfc3339).unwrap();
        let alert = WebhookAlert {
            status: "resolved".to_owned(),
            labels,
            annotations: BTreeMap::new(),
            starts_at: "2026-12-19T12:00:00Z".to_owned(),
            ends_at: Some("0001-01-01T00:00:00Z".to_owned()),
            generator_url: None,
            fingerprint: "fp1".to_owned(),
        };
        let incident = alert.into_incident(now).unwrap();
        assert_eq!(incident.status, LifecycleStatus::Resolved);
        assert_eq!(incident.ends_at, Some(now));
        assert_eq!(incident.severity, Severity::Critical);
    }
}
