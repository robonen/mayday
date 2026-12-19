//! Apple Push Notification service (APNs) and `ActivityKit` Live Activity sender.
//!
//! Payload planning is pure and side-effect-free (`plan_pushes`), following the
//! same split as `ecosystem/crates/core/notification/notification-channels`.
//! Both production and sandbox device tokens are supported simultaneously per
//! registered device, so Xcode debug builds and TestFlight/Release installs
//! work side-by-side against the same `.p8` key.

use std::sync::Arc;
use std::time::{Duration, Instant};

use lib_crypto::jwt::Es256Key;
use lib_http_client::{Client, Request};
use serde::Serialize;
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::sync::RwLock;
use uuid::Uuid;

use crate::domain::{DeviceKind, DeviceToken, Incident, Severity, Transition};
use crate::settings::ApnsSettings;
use crate::store::Store;

/// Rotate provider JWT every 50 minutes (Apple enforces >=20m and <=60m).
const TOKEN_TTL: Duration = Duration::from_mins(50);

/// Kind of APNs message to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushKind {
    Alert,
    LiveActivityStart,
    LiveActivityUpdate,
    LiveActivityEnd,
}

/// One planned outbound push to a specific registered device token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedPush {
    pub device_id: Uuid,
    pub token: String,
    pub sandbox: bool,
    pub kind: PushKind,
    pub payload: Value,
    pub prune_after_send: bool,
}

/// Computes the exact set of APNs pushes to perform for an incident [`Transition`].
pub fn plan_pushes(
    tokens: &[DeviceToken],
    transition: &Transition,
    now: OffsetDateTime,
) -> Vec<PlannedPush> {
    match transition {
        Transition::Unchanged(_) => Vec::new(),
        Transition::Opened(incident) => {
            let want_live_activity = incident.severity != Severity::Info;
            let alert_body = build_alert_payload(incident, false);
            let la_start_body =
                want_live_activity.then(|| build_live_activity_start_payload(incident, now));

            let mut plan = Vec::new();
            for dev in tokens {
                match dev.kind() {
                    DeviceKind::Ios => plan.push(PlannedPush {
                        device_id: dev.id,
                        token: dev.token.clone(),
                        sandbox: dev.sandbox,
                        kind: PushKind::Alert,
                        payload: alert_body.clone(),
                        prune_after_send: false,
                    }),
                    DeviceKind::LiveActivityStart => {
                        if let Some(payload) = &la_start_body {
                            plan.push(PlannedPush {
                                device_id: dev.id,
                                token: dev.token.clone(),
                                sandbox: dev.sandbox,
                                kind: PushKind::LiveActivityStart,
                                payload: payload.clone(),
                                prune_after_send: false,
                            });
                        }
                    }
                    DeviceKind::LiveActivityUpdate(_) | DeviceKind::Unknown => {}
                }
            }
            plan
        }
        Transition::Updated(incident) => {
            let update_body = build_live_activity_update_payload(incident, now);
            tokens
                .iter()
                .filter_map(|dev| match dev.kind() {
                    DeviceKind::LiveActivityUpdate(id) if id == incident.id => Some(PlannedPush {
                        device_id: dev.id,
                        token: dev.token.clone(),
                        sandbox: dev.sandbox,
                        kind: PushKind::LiveActivityUpdate,
                        payload: update_body.clone(),
                        prune_after_send: false,
                    }),
                    _ => None,
                })
                .collect()
        }
        Transition::Resolved(incident) => {
            let alert_body = build_alert_payload(incident, true);
            let end_body = build_live_activity_end_payload(incident, now);
            let mut plan = Vec::new();
            for dev in tokens {
                match dev.kind() {
                    DeviceKind::Ios => plan.push(PlannedPush {
                        device_id: dev.id,
                        token: dev.token.clone(),
                        sandbox: dev.sandbox,
                        kind: PushKind::Alert,
                        payload: alert_body.clone(),
                        prune_after_send: false,
                    }),
                    DeviceKind::LiveActivityUpdate(id) if id == incident.id => {
                        plan.push(PlannedPush {
                            device_id: dev.id,
                            token: dev.token.clone(),
                            sandbox: dev.sandbox,
                            kind: PushKind::LiveActivityEnd,
                            payload: end_body.clone(),
                            prune_after_send: true,
                        });
                    }
                    _ => {}
                }
            }
            plan
        }
    }
}

fn push_title(incident: &Incident, resolved: bool) -> String {
    let prefix = if resolved {
        "🟢 Решено: "
    } else {
        match incident.severity {
            Severity::Critical => "🔴 ",
            Severity::Warning => "🟠 ",
            Severity::Info => "🔵 ",
        }
    };
    match &incident.site {
        Some(site) => format!("{prefix}{} @ {site}", incident.alertname),
        None => format!("{prefix}{}", incident.alertname),
    }
}

fn interruption_level(incident: &Incident, resolved: bool) -> &'static str {
    if !resolved && incident.severity == Severity::Critical {
        "time-sensitive"
    } else {
        "active"
    }
}

fn content_state(incident: &Incident, status: &str, now: OffsetDateTime) -> Value {
    let started = incident.starts_at.format(&Rfc3339).unwrap_or_default();
    let updated = now.format(&Rfc3339).unwrap_or_default();
    let mut state = json!({
        "title": incident.summary,
        "status": status,
        "startedAt": started,
        "updatedAt": updated,
    });
    if let Some(val) = incident.value.as_deref().filter(|s| !s.is_empty()) {
        state["value"] = Value::String(val.to_owned());
    }
    state
}

fn build_alert_payload(incident: &Incident, resolved: bool) -> Value {
    let title = push_title(incident, resolved);
    json!({
        "aps": {
            "alert": {
                "title": title,
                "body": incident.summary,
            },
            "sound": "default",
            "content-available": 1,
            "interruption-level": interruption_level(incident, resolved),
            "thread-id": incident.site.as_deref().unwrap_or("monitoring"),
        },
        "incidentId": incident.id,
        "fingerprint": incident.fingerprint,
        "alertname": incident.alertname,
        "site": incident.site,
        "severity": incident.severity.as_str(),
        "status": if resolved { "resolved" } else { "firing" },
    })
}

fn build_live_activity_start_payload(incident: &Incident, now: OffsetDateTime) -> Value {
    let title = push_title(incident, false);
    json!({
        "aps": {
            "timestamp": now.unix_timestamp(),
            "event": "start",
            "content-state": content_state(incident, "active", now),
            "attributes-type": "AlertAttributes",
            "attributes": {
                "topic": incident.topic(),
                "alertId": incident.id,
                "severity": incident.severity.as_str(),
            },
            "alert": {
                "title": title,
                "body": incident.summary,
            }
        }
    })
}

fn build_live_activity_update_payload(incident: &Incident, now: OffsetDateTime) -> Value {
    json!({
        "aps": {
            "timestamp": now.unix_timestamp(),
            "event": "update",
            "content-state": content_state(incident, "active", now),
        }
    })
}

fn build_live_activity_end_payload(incident: &Incident, now: OffsetDateTime) -> Value {
    // A dismissal-date in the past tells ActivityKit to remove the ended
    // Live Activity from both Dynamic Island AND Lock Screen immediately,
    // rather than leaving a stale card on the Lock Screen for minutes/hours.
    let immediate_dismissal = (now - time::Duration::seconds(10)).unix_timestamp().max(1);
    json!({
        "aps": {
            "timestamp": now.unix_timestamp(),
            "event": "end",
            "content-state": content_state(incident, "resolved", now),
            "dismissal-date": immediate_dismissal,
        }
    })
}

fn apns_headers(
    kind: PushKind,
    bundle_id: &str,
    expires_at: OffsetDateTime,
) -> Vec<(&'static str, String)> {
    let exp = expires_at.unix_timestamp().to_string();
    match kind {
        PushKind::Alert => vec![
            ("apns-topic", bundle_id.to_owned()),
            ("apns-push-type", "alert".to_owned()),
            ("apns-priority", "10".to_owned()),
            ("apns-expiration", exp),
        ],
        PushKind::LiveActivityStart | PushKind::LiveActivityUpdate | PushKind::LiveActivityEnd => {
            vec![
                ("apns-topic", format!("{bundle_id}.push-type.liveactivity")),
                ("apns-push-type", "liveactivity".to_owned()),
                ("apns-priority", "10".to_owned()),
                ("apns-expiration", exp),
            ]
        }
    }
}

#[derive(Serialize)]
struct ProviderClaims<'a> {
    iss: &'a str,
    iat: i64,
}

struct CachedJwt {
    token: String,
    minted_at: Instant,
}

/// Async APNs HTTP/2 sender backed by `lib_http_client::Client` and `Es256Key`.
pub struct ApnsSender {
    key: Es256Key,
    key_id: String,
    team_id: String,
    bundle_id: String,
    cached_jwt: RwLock<Option<CachedJwt>>,
    client: Client,
}

impl std::fmt::Debug for ApnsSender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApnsSender")
            .field("bundle_id", &self.bundle_id)
            .finish_non_exhaustive()
    }
}

impl ApnsSender {
    pub fn new(settings: ApnsSettings) -> Result<Self, String> {
        let key = Es256Key::from_pkcs8_pem(&settings.key_pem)
            .map_err(|e| format!("invalid APNs .p8 key: {e}"))?;
        let client = Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| format!("init HTTP/2 client for APNs: {e}"))?;
        Ok(Self {
            key,
            key_id: settings.key_id,
            team_id: settings.team_id,
            bundle_id: settings.bundle_id,
            cached_jwt: RwLock::const_new(None),
            client,
        })
    }

    #[allow(clippy::significant_drop_tightening)]
    async fn provider_jwt(&self) -> Result<String, String> {
        if let Some(cached) = self.cached_jwt.read().await.as_ref()
            && cached.minted_at.elapsed() < TOKEN_TTL
        {
            return Ok(cached.token.clone());
        }

        let mut guard = self.cached_jwt.write().await;
        if let Some(cached) = guard.as_ref()
            && cached.minted_at.elapsed() < TOKEN_TTL
        {
            return Ok(cached.token.clone());
        }

        let claims = ProviderClaims {
            iss: &self.team_id,
            iat: OffsetDateTime::now_utc().unix_timestamp(),
        };
        let jwt = self
            .key
            .sign(&claims, &self.key_id)
            .map_err(|e| format!("sign APNs JWT: {e}"))?;
        *guard = Some(CachedJwt {
            token: jwt.clone(),
            minted_at: Instant::now(),
        });
        Ok(jwt)
    }

    /// Plans and executes all APNs / Live Activity pushes for `transition`,
    /// pruning expired tokens from `store`.
    pub async fn dispatch(&self, store: &Arc<Store>, transition: &Transition) {
        if matches!(transition, Transition::Unchanged(_)) {
            return;
        }
        let tokens = match store.list_devices() {
            Ok(list) if !list.is_empty() => list,
            Ok(_) => return,
            Err(err) => {
                tracing::error!(error = %err, "failed to load registered devices");
                return;
            }
        };

        let now = OffsetDateTime::now_utc();
        let plan = plan_pushes(&tokens, transition, now);
        if plan.is_empty() {
            return;
        }

        let jwt = match self.provider_jwt().await {
            Ok(t) => t,
            Err(err) => {
                tracing::error!(error = %err, "failed to mint APNs provider token");
                return;
            }
        };

        let expires = now + time::Duration::hours(1);
        for push in plan {
            let Ok(body) = serde_json::to_vec(&push.payload) else {
                continue;
            };
            if body.len() > 4096 {
                tracing::warn!(kind = ?push.kind, bytes = body.len(), "APNs payload exceeds 4096 bytes");
                continue;
            }

            let host = if push.sandbox {
                "https://api.sandbox.push.apple.com"
            } else {
                "https://api.push.apple.com"
            };
            let url = format!("{host}/3/device/{}", push.token);
            let mut req = Request::post(url)
                .json_body(body)
                .header("authorization", &format!("bearer {jwt}"));
            for (k, v) in apns_headers(push.kind, &self.bundle_id, expires) {
                req = req.header(k, &v);
            }

            match self.client.send(req).await {
                Ok(resp) if resp.is_success() => {
                    tracing::info!(
                        kind = ?push.kind,
                        sandbox = push.sandbox,
                        device_id = %push.device_id,
                        "APNs push delivered"
                    );
                    if push.prune_after_send {
                        let _ = store.unregister_device_by_id(push.device_id);
                    }
                }
                Ok(resp)
                    if resp.status() == 410
                        || is_dead_token_response(resp.status(), resp.body()) =>
                {
                    tracing::info!(
                        status = resp.status(),
                        device_id = %push.device_id,
                        "pruning unregistered APNs token"
                    );
                    let _ = store.unregister_device_by_id(push.device_id);
                }
                Ok(resp) => {
                    tracing::warn!(
                        status = resp.status(),
                        kind = ?push.kind,
                        sandbox = push.sandbox,
                        body = %resp.text(),
                        "APNs rejected push"
                    );
                }
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        kind = ?push.kind,
                        sandbox = push.sandbox,
                        "APNs network error"
                    );
                }
            }
        }
    }
}

fn is_dead_token_response(status: u16, body: &[u8]) -> bool {
    if status != 400 {
        return false;
    }
    let Ok(val) = serde_json::from_slice::<Value>(body) else {
        return false;
    };
    matches!(
        val.get("reason").and_then(Value::as_str),
        Some("BadDeviceToken" | "Unregistered" | "DeviceTokenNotForTopic")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::LifecycleStatus;
    use pretty_assertions::assert_eq;
    use std::collections::BTreeMap;

    fn sample_incident(severity: Severity, status: LifecycleStatus) -> Incident {
        let starts_at = OffsetDateTime::UNIX_EPOCH;
        Incident {
            id: "fp1-0".to_owned(),
            fingerprint: "fp1".to_owned(),
            alertname: "HostDown".to_owned(),
            site: Some("home".to_owned()),
            instance: Some("192.168.3.6".to_owned()),
            severity,
            status,
            summary: "home: 192.168.3.6 is not answering".to_owned(),
            description: None,
            value: Some("192.168.3.6".to_owned()),
            labels: BTreeMap::new(),
            annotations: BTreeMap::new(),
            generator_url: None,
            silenced_by: Vec::new(),
            inhibited_by: Vec::new(),
            starts_at,
            ends_at: None,
            updated_at: starts_at,
        }
    }

    fn dev(platform: &str, token: &str, sandbox: bool) -> DeviceToken {
        DeviceToken {
            id: Uuid::nil(),
            platform: platform.to_owned(),
            token: token.to_owned(),
            sandbox,
            created_at: OffsetDateTime::UNIX_EPOCH,
        }
    }

    #[test]
    fn critical_open_plans_time_sensitive_alert_and_live_activity_start() {
        let inc = sample_incident(Severity::Critical, LifecycleStatus::Firing);
        let devices = vec![
            dev("ios", "tok-ios", true),
            dev("ios-liveactivity", "tok-start", true),
        ];
        let plan = plan_pushes(
            &devices,
            &Transition::Opened(inc),
            OffsetDateTime::UNIX_EPOCH,
        );
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].kind, PushKind::Alert);
        assert_eq!(
            plan[0].payload["aps"]["interruption-level"],
            "time-sensitive"
        );
        assert_eq!(plan[1].kind, PushKind::LiveActivityStart);
        assert_eq!(plan[1].payload["aps"]["attributes"]["alertId"], "fp1-0");
        assert_eq!(plan[1].payload["aps"]["attributes"]["topic"], "home");
    }

    #[test]
    fn resolved_ends_only_matching_activity_and_prunes_its_token() {
        let inc = sample_incident(Severity::Critical, LifecycleStatus::Resolved);
        let devices = vec![
            dev("ios", "tok-ios", false),
            dev("ios-liveactivity-fp1-0", "tok-act-1", false),
            dev("ios-liveactivity-other-0", "tok-act-2", false),
        ];
        let plan = plan_pushes(
            &devices,
            &Transition::Resolved(inc),
            OffsetDateTime::UNIX_EPOCH,
        );
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].kind, PushKind::Alert);
        assert!(!plan[0].prune_after_send);
        assert_eq!(plan[1].kind, PushKind::LiveActivityEnd);
        assert_eq!(plan[1].token, "tok-act-1");
        assert!(plan[1].prune_after_send);
    }
}
