//! Upstream Alertmanager HTTP v2 API client (alerts, silences, health).

use std::collections::BTreeMap;

use lib_http_client::{Client, Request};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::domain::{Incident, WebhookAlert};
use crate::settings::AlertmanagerSettings;

/// Errors returned when communicating with the upstream Alertmanager API.
#[derive(Debug, thiserror::Error)]
pub enum UpstreamError {
    #[error("alertmanager is not configured")]
    NotConfigured,
    #[error("alertmanager unreachable: {0}")]
    Transport(String),
    #[error("alertmanager returned HTTP {status}: {body}")]
    Http { status: u16, body: String },
    #[error("invalid alertmanager response: {0}")]
    Decode(String),
}

/// Live suppression state for a single alert fingerprint from `/api/v2/alerts`.
#[derive(Debug, Clone, Default)]
pub struct LiveAlertMeta {
    pub silenced_by: Vec<String>,
    pub inhibited_by: Vec<String>,
}

/// Snapshot of active alerts returned by Alertmanager `/api/v2/alerts`.
#[derive(Debug, Clone)]
pub struct LiveAlertsSnapshot {
    pub incidents: Vec<Incident>,
    pub meta_by_fingerprint: BTreeMap<String, LiveAlertMeta>,
}

/// A silence rule in Alertmanager (`/api/v2/silences`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Silence {
    pub id: String,
    pub state: String,
    pub matchers: Vec<SilenceMatcher>,
    pub starts_at: String,
    pub ends_at: String,
    pub created_by: String,
    pub comment: String,
}

/// Single label matcher inside an Alertmanager silence.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SilenceMatcher {
    pub name: String,
    pub value: String,
    #[serde(default)]
    pub is_regex: bool,
    #[serde(default = "default_true")]
    pub is_equal: bool,
}

const fn default_true() -> bool {
    true
}

/// Input to create a new Alertmanager silence.
#[derive(Debug, Clone)]
pub struct CreateSilence {
    pub matchers: Vec<SilenceMatcher>,
    pub starts_at: OffsetDateTime,
    pub ends_at: OffsetDateTime,
    pub created_by: String,
    pub comment: String,
}

/// Async HTTP v2 client for Alertmanager (direct or behind `vmauth`).
pub struct AlertmanagerClient {
    base_url: String,
    bearer_token: Option<String>,
    client: Client,
}

impl std::fmt::Debug for AlertmanagerClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AlertmanagerClient")
            .field("base_url", &self.base_url)
            .finish_non_exhaustive()
    }
}

impl AlertmanagerClient {
    pub fn new(settings: &AlertmanagerSettings) -> Result<Self, String> {
        let client = Client::builder()
            .timeout(settings.timeout)
            .build()
            .map_err(|e| format!("init alertmanager HTTP client: {e}"))?;
        Ok(Self {
            base_url: settings.base_url.clone(),
            bearer_token: settings.bearer_token.clone(),
            client,
        })
    }

    fn decorate(&self, req: Request) -> Request {
        if let Some(token) = &self.bearer_token {
            req.header("authorization", &format!("Bearer {token}"))
        } else {
            req
        }
    }

    /// Probes `/api/v2/status` to check whether home Alertmanager is reachable.
    pub async fn check_reachable(&self) -> bool {
        let url = format!("{}/api/v2/status", self.base_url);
        let req = self.decorate(Request::get(url));
        self.client
            .send(req)
            .await
            .is_ok_and(|resp| resp.is_success())
    }

    /// Fetches all live alerts from `/api/v2/alerts`.
    pub async fn fetch_live_alerts(
        &self,
        now: OffsetDateTime,
    ) -> Result<LiveAlertsSnapshot, UpstreamError> {
        let url = format!("{}/api/v2/alerts", self.base_url);
        let resp = self
            .client
            .send(self.decorate(Request::get(url)))
            .await
            .map_err(|e| UpstreamError::Transport(e.to_string()))?;
        if !resp.is_success() {
            return Err(UpstreamError::Http {
                status: resp.status(),
                body: resp.text(),
            });
        }

        let raw: Vec<AmGettableAlert> = serde_json::from_slice(resp.body())
            .map_err(|e| UpstreamError::Decode(e.to_string()))?;

        let mut incidents = Vec::new();
        let mut meta_by_fingerprint = BTreeMap::new();

        for item in raw {
            let meta = LiveAlertMeta {
                silenced_by: item.status.silenced_by,
                inhibited_by: item.status.inhibited_by,
            };
            let webhook_shape = WebhookAlert {
                status: "firing".to_owned(),
                labels: item.labels,
                annotations: item.annotations,
                starts_at: item.starts_at,
                ends_at: None,
                generator_url: item.generator_url,
                fingerprint: item.fingerprint,
            };
            if let Some(mut inc) = webhook_shape.into_incident(now) {
                inc.silenced_by.clone_from(&meta.silenced_by);
                inc.inhibited_by.clone_from(&meta.inhibited_by);
                meta_by_fingerprint.insert(inc.fingerprint.clone(), meta);
                incidents.push(inc);
            }
        }

        Ok(LiveAlertsSnapshot {
            incidents,
            meta_by_fingerprint,
        })
    }

    /// Fetches active and pending silences from `/api/v2/silences`.
    pub async fn list_silences(&self) -> Result<Vec<Silence>, UpstreamError> {
        let url = format!("{}/api/v2/silences", self.base_url);
        let resp = self
            .client
            .send(self.decorate(Request::get(url)))
            .await
            .map_err(|e| UpstreamError::Transport(e.to_string()))?;
        if !resp.is_success() {
            return Err(UpstreamError::Http {
                status: resp.status(),
                body: resp.text(),
            });
        }

        let raw: Vec<AmGettableSilence> = serde_json::from_slice(resp.body())
            .map_err(|e| UpstreamError::Decode(e.to_string()))?;

        let mut out: Vec<Silence> = raw
            .into_iter()
            .filter(|s| s.status.state != "expired")
            .map(|s| Silence {
                id: s.id,
                state: s.status.state,
                matchers: s
                    .matchers
                    .into_iter()
                    .map(|m| SilenceMatcher {
                        name: m.name,
                        value: m.value,
                        is_regex: m.is_regex,
                        is_equal: m.is_equal,
                    })
                    .collect(),
                starts_at: s.starts_at,
                ends_at: s.ends_at,
                created_by: s.created_by,
                comment: s.comment,
            })
            .collect();

        out.sort_by(|a, b| a.ends_at.cmp(&b.ends_at));
        Ok(out)
    }

    /// Creates a silence via `POST /api/v2/silences`, returning its `silenceID`.
    pub async fn create_silence(&self, input: CreateSilence) -> Result<String, UpstreamError> {
        let starts_at = input.starts_at.format(&Rfc3339).unwrap_or_default();
        let ends_at = input.ends_at.format(&Rfc3339).unwrap_or_default();
        let body = AmPostableSilence {
            matchers: input
                .matchers
                .into_iter()
                .map(|m| AmMatcher {
                    name: m.name,
                    value: m.value,
                    is_regex: m.is_regex,
                    is_equal: m.is_equal,
                })
                .collect(),
            starts_at,
            ends_at,
            created_by: input.created_by,
            comment: input.comment,
        };
        let payload =
            serde_json::to_vec(&body).map_err(|e| UpstreamError::Decode(e.to_string()))?;
        let url = format!("{}/api/v2/silences", self.base_url);
        let resp = self
            .client
            .send(self.decorate(Request::post(url).json_body(payload)))
            .await
            .map_err(|e| UpstreamError::Transport(e.to_string()))?;
        if !resp.is_success() {
            return Err(UpstreamError::Http {
                status: resp.status(),
                body: resp.text(),
            });
        }

        let created: AmCreatedSilence = serde_json::from_slice(resp.body())
            .map_err(|e| UpstreamError::Decode(e.to_string()))?;
        Ok(created.silence_id)
    }

    /// Expires a silence via `DELETE /api/v2/silence/{id}`.
    pub async fn delete_silence(&self, id: &str) -> Result<(), UpstreamError> {
        let url = format!("{}/api/v2/silence/{id}", self.base_url);
        let resp = self
            .client
            .send(self.decorate(Request::delete(url)))
            .await
            .map_err(|e| UpstreamError::Transport(e.to_string()))?;
        if !resp.is_success() {
            return Err(UpstreamError::Http {
                status: resp.status(),
                body: resp.text(),
            });
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct AmGettableAlert {
    #[serde(default)]
    fingerprint: String,
    #[serde(rename = "startsAt")]
    starts_at: String,
    #[serde(rename = "generatorURL", default)]
    generator_url: Option<String>,
    #[serde(default)]
    labels: BTreeMap<String, String>,
    #[serde(default)]
    annotations: BTreeMap<String, String>,
    status: AmAlertStatus,
}

#[derive(Deserialize)]
struct AmAlertStatus {
    #[serde(rename = "silencedBy", default)]
    silenced_by: Vec<String>,
    #[serde(rename = "inhibitedBy", default)]
    inhibited_by: Vec<String>,
}

#[derive(Deserialize)]
struct AmGettableSilence {
    id: String,
    status: AmSilenceStatus,
    #[serde(default)]
    matchers: Vec<AmMatcher>,
    #[serde(rename = "startsAt")]
    starts_at: String,
    #[serde(rename = "endsAt")]
    ends_at: String,
    #[serde(rename = "createdBy", default)]
    created_by: String,
    #[serde(default)]
    comment: String,
}

#[derive(Deserialize)]
struct AmSilenceStatus {
    state: String,
}

#[derive(Serialize, Deserialize)]
struct AmMatcher {
    name: String,
    value: String,
    #[serde(rename = "isRegex", default)]
    is_regex: bool,
    #[serde(rename = "isEqual", default = "default_true")]
    is_equal: bool,
}

#[derive(Serialize)]
struct AmPostableSilence {
    matchers: Vec<AmMatcher>,
    #[serde(rename = "startsAt")]
    starts_at: String,
    #[serde(rename = "endsAt")]
    ends_at: String,
    #[serde(rename = "createdBy")]
    created_by: String,
    comment: String,
}

#[derive(Deserialize)]
struct AmCreatedSilence {
    #[serde(rename = "silenceID")]
    silence_id: String,
}
