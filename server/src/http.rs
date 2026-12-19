//! Axum HTTP router: Alertmanager webhook ingress, Moscow watcher hook, and
//! authenticated Mayday iOS REST API.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router, middleware};
use http::{HeaderMap, StatusCode};
use lib_crypto::hashing::constant_time_eq;
use lib_http::{
    AlwaysReady, api_security_headers, bearer_token, health_routes, internal_error, iso, iso_opt,
    json_error, json_rejections,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::alertmanager::{
    AlertmanagerClient, CreateSilence, Silence, SilenceMatcher, UpstreamError,
};
use crate::apns::ApnsSender;
use crate::domain::{
    EffectiveState, Incident, Severity, TEST_ALERT_FINGERPRINT, Transition, WATCHER_FINGERPRINT,
    WatcherHealth, WatcherSnapshot, WebhookPayload, parse_rfc3339, synthetic_test_incident,
    synthetic_watcher_incident,
};
use crate::store::{Store, StoreError};

/// Shared application state handed to Axum handlers.
#[derive(Clone)]
pub struct AppState {
    pub store: Arc<Store>,
    pub apns: Option<Arc<ApnsSender>>,
    pub alertmanager: Option<Arc<AlertmanagerClient>>,
    pub api_token: Arc<String>,
    pub webhook_token: Option<Arc<String>>,
    pub grafana_url: Arc<String>,
}

impl std::fmt::Debug for AppState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppState")
            .field("apns_configured", &self.apns.is_some())
            .field("alertmanager_configured", &self.alertmanager.is_some())
            .field("grafana_url", &self.grafana_url)
            .finish_non_exhaustive()
    }
}

/// Builds the full HTTP router with security headers and JSON rejection rewriting.
pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/status", get(get_status))
        .route("/alerts", get(get_alerts))
        .route("/silences", get(list_silences).post(create_silence))
        .route("/silences/{id}", delete(delete_silence))
        .route("/devices", post(register_device))
        .route("/devices/by-token", delete(unregister_device_by_token))
        .route("/test-alert", post(trigger_test_alert));

    Router::new()
        .route("/webhook", post(alertmanager_webhook))
        .route("/webhook/alertmanager", post(alertmanager_webhook))
        .route("/internal/watcher", post(watcher_hook))
        .nest("/api/v1", api)
        .with_state(state)
        .merge(health_routes(Arc::new(AlwaysReady)))
        .layer(DefaultBodyLimit::max(2 * 1024 * 1024))
        .layer(middleware::from_fn(json_rejections))
        .layer(middleware::from_fn(api_security_headers))
}

#[derive(Serialize)]
struct Envelope<T> {
    data: T,
}

fn ok_json<T: Serialize>(data: T) -> Response {
    (StatusCode::OK, Json(Envelope { data })).into_response()
}

#[allow(clippy::result_large_err)]
fn require_api_auth(state: &AppState, headers: &HeaderMap) -> Result<(), Response> {
    let Some(provided) = bearer_token(headers) else {
        return Err(json_error(StatusCode::UNAUTHORIZED, "unauthorized"));
    };
    if !constant_time_eq(provided.as_bytes(), state.api_token.as_bytes()) {
        return Err(json_error(StatusCode::UNAUTHORIZED, "unauthorized"));
    }
    Ok(())
}

#[allow(clippy::result_large_err)]
fn require_webhook_auth(state: &AppState, headers: &HeaderMap) -> Result<(), Response> {
    let Some(expected) = &state.webhook_token else {
        return Ok(());
    };
    let Some(provided) = bearer_token(headers) else {
        return Err(json_error(StatusCode::UNAUTHORIZED, "unauthorized"));
    };
    if !constant_time_eq(provided.as_bytes(), expected.as_bytes()) {
        return Err(json_error(StatusCode::UNAUTHORIZED, "unauthorized"));
    }
    Ok(())
}

fn store_err(err: &StoreError) -> Response {
    let (status, msg) = internal_error(&err.to_string());
    json_error(status, msg)
}

fn upstream_err(err: UpstreamError) -> Response {
    match err {
        UpstreamError::NotConfigured => json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Alertmanager не подключён на сервере",
        ),
        UpstreamError::Transport(detail) => {
            tracing::warn!(error = %detail, "alertmanager unreachable");
            json_error(
                StatusCode::BAD_GATEWAY,
                "Домашний Alertmanager сейчас недоступен",
            )
        }
        UpstreamError::Http { status, body } => {
            tracing::warn!(status, body = %body, "alertmanager rejected request");
            json_error(
                StatusCode::BAD_GATEWAY,
                format!("Alertmanager ответил HTTP {status}"),
            )
        }
        UpstreamError::Decode(detail) => {
            let (status, msg) = internal_error(&detail);
            json_error(status, msg)
        }
    }
}

fn dispatch_transitions(state: &AppState, transitions: Vec<Transition>) {
    let Some(apns) = state.apns.clone() else {
        return;
    };
    let store = state.store.clone();
    tokio::spawn(async move {
        for transition in transitions {
            apns.dispatch(&store, &transition).await;
        }
    });
}

// ── Inbound: Alertmanager webhook ────────────────────────────────────────────

async fn alertmanager_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<WebhookPayload>,
) -> Response {
    if let Err(resp) = require_webhook_auth(&state, &headers) {
        return resp;
    }

    let now = OffsetDateTime::now_utc();
    let mut transitions = Vec::new();

    for raw_alert in payload.alerts {
        let Some(incident) = raw_alert.into_incident(now) else {
            continue;
        };
        match state.store.upsert_incident(incident) {
            Ok(transition) => {
                if !matches!(transition, Transition::Unchanged(_)) {
                    transitions.push(transition);
                }
            }
            Err(err) => return store_err(&err),
        }
    }

    if !transitions.is_empty() {
        dispatch_transitions(&state, transitions);
    }

    StatusCode::NO_CONTENT.into_response()
}

// ── Inbound: Moscow external watcher hook ────────────────────────────────────

#[derive(Debug, Deserialize)]
struct WatcherHookBody {
    status: String,
    #[serde(default)]
    since: Option<String>,
    #[serde(default)]
    heartbeat_age_seconds: Option<u64>,
}

async fn watcher_hook(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<WatcherHookBody>,
) -> Response {
    if let Err(resp) = require_webhook_auth(&state, &headers) {
        return resp;
    }
    let Some(health) = WatcherHealth::parse(&body.status) else {
        return json_error(StatusCode::BAD_REQUEST, "invalid watcher status");
    };

    let now = OffsetDateTime::now_utc();
    let previous = state.store.load_watcher().unwrap_or_default();
    let since = body
        .since
        .as_deref()
        .and_then(parse_rfc3339)
        .unwrap_or_else(|| {
            if previous.state == health {
                previous.since
            } else {
                now
            }
        });

    let snapshot = WatcherSnapshot {
        state: health,
        since,
        heartbeat_age_seconds: body.heartbeat_age_seconds,
        updated_at: now,
    };
    if let Err(err) = state.store.save_watcher(&snapshot) {
        return store_err(&err);
    }

    let mut transitions = Vec::new();
    if let Some(incident) =
        synthetic_watcher_incident(health, since, body.heartbeat_age_seconds, now)
    {
        match state.store.upsert_incident(incident) {
            Ok(t) if !matches!(t, Transition::Unchanged(_)) => transitions.push(t),
            Ok(_) => {}
            Err(err) => return store_err(&err),
        }
    } else {
        match state.store.resolve_by_fingerprint(WATCHER_FINGERPRINT, now) {
            Ok(Some(resolved)) => transitions.push(Transition::Resolved(resolved)),
            Ok(None) => {}
            Err(err) => return store_err(&err),
        }
    }

    if !transitions.is_empty() {
        dispatch_transitions(&state, transitions);
    }

    StatusCode::NO_CONTENT.into_response()
}

// ── Client API: Status ───────────────────────────────────────────────────────

#[derive(Serialize)]
struct StatusResponse {
    version: &'static str,
    apns_configured: bool,
    alertmanager_configured: bool,
    alertmanager_reachable: bool,
    grafana_url: String,
    watcher: WatcherDto,
    counts: CountsDto,
}

#[derive(Serialize)]
struct WatcherDto {
    state: &'static str,
    since: String,
    heartbeat_age_seconds: Option<u64>,
    updated_at: String,
}

impl From<WatcherSnapshot> for WatcherDto {
    fn from(w: WatcherSnapshot) -> Self {
        Self {
            state: w.state.as_str(),
            since: iso(w.since),
            heartbeat_age_seconds: w.heartbeat_age_seconds,
            updated_at: iso(w.updated_at),
        }
    }
}

#[derive(Serialize)]
struct CountsDto {
    active: usize,
    resolved: usize,
    devices: usize,
}

async fn get_status(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(resp) = require_api_auth(&state, &headers) {
        return resp;
    }

    let counts = match state.store.counts() {
        Ok(c) => c,
        Err(err) => return store_err(&err),
    };
    let watcher = match state.store.load_watcher() {
        Ok(w) => w,
        Err(err) => return store_err(&err),
    };
    let alertmanager_reachable = if let Some(am) = &state.alertmanager {
        am.check_reachable().await
    } else {
        false
    };

    ok_json(StatusResponse {
        version: env!("CARGO_PKG_VERSION"),
        apns_configured: state.apns.is_some(),
        alertmanager_configured: state.alertmanager.is_some(),
        alertmanager_reachable,
        grafana_url: (*state.grafana_url).clone(),
        watcher: WatcherDto::from(watcher),
        counts: CountsDto {
            active: counts.active,
            resolved: counts.resolved,
            devices: counts.devices,
        },
    })
}

// ── Client API: Alerts Feed ──────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
struct AlertsQuery {
    #[serde(default = "default_limit")]
    limit: usize,
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    site: Option<String>,
}

const fn default_limit() -> usize {
    50
}

#[derive(Serialize)]
struct AlertsFeedDto {
    active: Vec<IncidentDto>,
    history: Vec<IncidentDto>,
    has_more_history: bool,
    sites: Vec<String>,
    grafana_url: String,
    alertmanager_reachable: bool,
    watcher: WatcherDto,
}

#[derive(Serialize)]
struct IncidentDto {
    id: String,
    fingerprint: String,
    alertname: String,
    site: Option<String>,
    instance: Option<String>,
    severity: &'static str,
    state: EffectiveState,
    summary: String,
    description: Option<String>,
    value: Option<String>,
    labels: std::collections::BTreeMap<String, String>,
    annotations: std::collections::BTreeMap<String, String>,
    generator_url: Option<String>,
    silenced_by: Vec<String>,
    inhibited_by: Vec<String>,
    starts_at: String,
    ends_at: Option<String>,
    updated_at: String,
}

impl From<Incident> for IncidentDto {
    fn from(inc: Incident) -> Self {
        let state = inc.effective_state();
        Self {
            id: inc.id,
            fingerprint: inc.fingerprint,
            alertname: inc.alertname,
            site: inc.site,
            instance: inc.instance,
            severity: inc.severity.as_str(),
            state,
            summary: inc.summary,
            description: inc.description,
            value: inc.value,
            labels: inc.labels,
            annotations: inc.annotations,
            generator_url: inc.generator_url,
            silenced_by: inc.silenced_by,
            inhibited_by: inc.inhibited_by,
            starts_at: iso(inc.starts_at),
            ends_at: iso_opt(inc.ends_at),
            updated_at: iso(inc.updated_at),
        }
    }
}

async fn get_alerts(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<AlertsQuery>,
) -> Response {
    if let Err(resp) = require_api_auth(&state, &headers) {
        return resp;
    }

    let now = OffsetDateTime::now_utc();
    let mut live_meta = std::collections::BTreeMap::new();
    let mut alertmanager_reachable = false;

    // Best-effort live enrichment & reconciliation with home Alertmanager.
    // If home is unreachable, we still serve everything stored in SQLite.
    if let Some(am) = &state.alertmanager
        && let Ok(snapshot) = am.fetch_live_alerts(now).await
    {
        alertmanager_reachable = true;
        let mut live_fps = BTreeSet::new();
        for live_inc in snapshot.incidents {
            live_fps.insert(live_inc.fingerprint.clone());
            // Ensure pre-existing alerts are captured in SQLite without paging.
            let _ = state.store.upsert_incident(live_inc);
        }
        if let Ok(resolved_missing) = state.store.reconcile_missing_live_alerts(&live_fps, now)
            && !resolved_missing.is_empty()
        {
            let transitions = resolved_missing
                .into_iter()
                .map(Transition::Resolved)
                .collect();
            dispatch_transitions(&state, transitions);
        }
        live_meta = snapshot.meta_by_fingerprint;
    }

    let site_filter = query
        .site
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let limit = query.limit.clamp(1, 200);

    let mut active = match state.store.list_active(site_filter) {
        Ok(list) => list,
        Err(err) => return store_err(&err),
    };
    for inc in &mut active {
        if let Some(meta) = live_meta.get(&inc.fingerprint) {
            inc.silenced_by.clone_from(&meta.silenced_by);
            inc.inhibited_by.clone_from(&meta.inhibited_by);
        }
    }

    let (history, has_more_history) =
        match state.store.list_history(site_filter, limit, query.offset) {
            Ok(res) => res,
            Err(err) => return store_err(&err),
        };
    let sites = match state.store.list_sites() {
        Ok(s) => s,
        Err(err) => return store_err(&err),
    };
    let watcher = match state.store.load_watcher() {
        Ok(w) => w,
        Err(err) => return store_err(&err),
    };

    ok_json(AlertsFeedDto {
        active: active.into_iter().map(IncidentDto::from).collect(),
        history: history.into_iter().map(IncidentDto::from).collect(),
        has_more_history,
        sites,
        grafana_url: (*state.grafana_url).clone(),
        alertmanager_reachable,
        watcher: WatcherDto::from(watcher),
    })
}

// ── Client API: Silences ─────────────────────────────────────────────────────

async fn list_silences(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(resp) = require_api_auth(&state, &headers) {
        return resp;
    }
    let Some(am) = &state.alertmanager else {
        return ok_json(Vec::<Silence>::new());
    };
    match am.list_silences().await {
        Ok(silences) => ok_json(silences),
        Err(err) => upstream_err(err),
    }
}

#[derive(Debug, Deserialize)]
struct CreateSilenceBody {
    matchers: Vec<SilenceMatcher>,
    duration_seconds: u64,
    #[serde(default)]
    comment: Option<String>,
}

#[derive(Serialize)]
struct CreatedSilenceDto {
    silence_id: String,
}

async fn create_silence(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<CreateSilenceBody>,
) -> Response {
    if let Err(resp) = require_api_auth(&state, &headers) {
        return resp;
    }
    let Some(am) = &state.alertmanager else {
        return upstream_err(UpstreamError::NotConfigured);
    };
    if body.matchers.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "at least one matcher is required");
    }
    let secs = i64::try_from(body.duration_seconds.clamp(60, 30 * 86_400)).unwrap_or(3600);
    let now = OffsetDateTime::now_utc();
    let comment = body
        .comment
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Заглушено из Mayday")
        .to_owned();

    match am
        .create_silence(CreateSilence {
            matchers: body.matchers,
            starts_at: now,
            ends_at: now + time::Duration::seconds(secs),
            created_by: "Mayday".to_owned(),
            comment,
        })
        .await
    {
        Ok(silence_id) => ok_json(CreatedSilenceDto { silence_id }),
        Err(err) => upstream_err(err),
    }
}

async fn delete_silence(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(resp) = require_api_auth(&state, &headers) {
        return resp;
    }
    let Some(am) = &state.alertmanager else {
        return upstream_err(UpstreamError::NotConfigured);
    };
    match am.delete_silence(id.trim()).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => upstream_err(err),
    }
}

// ── Client API: Devices ──────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
struct RegisterDeviceBody {
    token: String,
    platform: String,
    #[serde(default)]
    sandbox: bool,
}

#[derive(Serialize)]
struct DeviceDto {
    id: uuid::Uuid,
    platform: String,
    token: String,
    sandbox: bool,
    created_at: String,
}

async fn register_device(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<RegisterDeviceBody>,
) -> Response {
    if let Err(resp) = require_api_auth(&state, &headers) {
        return resp;
    }
    let token = body.token.trim();
    let platform = body.platform.trim();
    if token.is_empty() || platform.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "token and platform are required");
    }
    match state
        .store
        .register_device(token, platform, body.sandbox, OffsetDateTime::now_utc())
    {
        Ok(dev) => ok_json(DeviceDto {
            id: dev.id,
            platform: dev.platform,
            token: dev.token,
            sandbox: dev.sandbox,
            created_at: iso(dev.created_at),
        }),
        Err(err) => store_err(&err),
    }
}

#[derive(Debug, Deserialize)]
struct UnregisterQuery {
    token: String,
}

async fn unregister_device_by_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<UnregisterQuery>,
) -> Response {
    if let Err(resp) = require_api_auth(&state, &headers) {
        return resp;
    }
    if let Err(err) = state.store.unregister_device_by_token(query.token.trim()) {
        return store_err(&err);
    }
    StatusCode::NO_CONTENT.into_response()
}

// ── Client API: End-to-End Test Alert ────────────────────────────────────────

#[derive(Debug, Deserialize)]
struct TestAlertBody {
    #[serde(default = "default_fire")]
    action: String,
    #[serde(default)]
    severity: Option<String>,
}

fn default_fire() -> String {
    "fire".to_owned()
}

async fn trigger_test_alert(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<TestAlertBody>,
) -> Response {
    if let Err(resp) = require_api_auth(&state, &headers) {
        return resp;
    }
    let now = OffsetDateTime::now_utc();

    if body.action.eq_ignore_ascii_case("resolve") {
        match state
            .store
            .resolve_by_fingerprint(TEST_ALERT_FINGERPRINT, now)
        {
            Ok(Some(resolved)) => {
                let dto = IncidentDto::from(resolved.clone());
                dispatch_transitions(&state, vec![Transition::Resolved(resolved)]);
                ok_json(Some(dto))
            }
            Ok(None) => ok_json(Option::<IncidentDto>::None),
            Err(err) => store_err(&err),
        }
    } else {
        let sev = match body.severity.as_deref() {
            Some("warning") => Severity::Warning,
            Some("info") => Severity::Info,
            _ => Severity::Critical,
        };
        let incident = synthetic_test_incident(sev, now);
        match state.store.upsert_incident(incident) {
            Ok(transition) => {
                let current = match &transition {
                    Transition::Opened(i)
                    | Transition::Updated(i)
                    | Transition::Resolved(i)
                    | Transition::Unchanged(i) => i.clone(),
                };
                if !matches!(transition, Transition::Unchanged(_)) {
                    dispatch_transitions(&state, vec![transition]);
                }
                ok_json(Some(IncidentDto::from(current)))
            }
            Err(err) => store_err(&err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{Body, to_bytes};
    use http::Request;
    use tower::ServiceExt;

    fn test_app() -> Router {
        let store = Arc::new(Store::open_in_memory().unwrap());
        router(AppState {
            store,
            apns: None,
            alertmanager: None,
            api_token: Arc::new("secret-api-token".to_owned()),
            webhook_token: Some(Arc::new("secret-hook-token".to_owned())),
            grafana_url: Arc::new("https://monitoring.robonen.ru".to_owned()),
        })
    }

    #[tokio::test]
    async fn rejects_unauthenticated_client_requests() {
        let app = test_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/alerts")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn webhook_ingests_alert_and_surfaces_in_feed_then_history() {
        let app = test_app();

        let firing_payload = serde_json::json!({
            "version": "4",
            "status": "firing",
            "alerts": [{
                "status": "firing",
                "labels": {
                    "alertname": "HostDown",
                    "site": "home",
                    "instance": "192.168.3.6",
                    "role": "frigate",
                    "severity": "critical"
                },
                "annotations": {
                    "summary": "home: 192.168.3.6 is not answering",
                    "description": "No ICMP reply for two minutes (role frigate)."
                },
                "startsAt": "2026-12-19T12:00:00Z",
                "endsAt": "0001-01-01T00:00:00Z",
                "fingerprint": "a1b2c3d4"
            }]
        });

        let hook_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/webhook")
                    .header("authorization", "Bearer secret-hook-token")
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&firing_payload).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(hook_resp.status(), StatusCode::NO_CONTENT);

        // Fetch feed as iOS client
        let feed_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/alerts")
                    .header("authorization", "Bearer secret-api-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(feed_resp.status(), StatusCode::OK);
        let body_bytes = to_bytes(feed_resp.into_body(), 65_536).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body_bytes).unwrap();
        assert_eq!(json["data"]["active"].as_array().unwrap().len(), 1);
        assert_eq!(json["data"]["active"][0]["alertname"], "HostDown");
        assert_eq!(json["data"]["active"][0]["state"], "firing");
        assert_eq!(json["data"]["sites"][0], "home");

        // Resolve via webhook
        let resolved_payload = serde_json::json!({
            "alerts": [{
                "status": "resolved",
                "labels": {
                    "alertname": "HostDown",
                    "site": "home",
                    "instance": "192.168.3.6",
                    "severity": "critical"
                },
                "annotations": {
                    "summary": "home: 192.168.3.6 is not answering"
                },
                "startsAt": "2026-12-19T12:00:00Z",
                "endsAt": "2026-12-19T12:08:00Z",
                "fingerprint": "a1b2c3d4"
            }]
        });
        let resolve_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/webhook")
                    .header("authorization", "Bearer secret-hook-token")
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&resolved_payload).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resolve_resp.status(), StatusCode::NO_CONTENT);

        let feed_after = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/alerts")
                    .header("authorization", "Bearer secret-api-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let after_bytes = to_bytes(feed_after.into_body(), 65_536).await.unwrap();
        let after_json: serde_json::Value = serde_json::from_slice(&after_bytes).unwrap();
        assert_eq!(after_json["data"]["active"].as_array().unwrap().len(), 0);
        assert_eq!(after_json["data"]["history"].as_array().unwrap().len(), 1);
        assert_eq!(after_json["data"]["history"][0]["state"], "resolved");
    }

    #[tokio::test]
    async fn watcher_degradation_opens_and_resolves_synthetic_home_incident() {
        let app = test_app();

        let degraded = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/internal/watcher")
                    .header("authorization", "Bearer secret-hook-token")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"status":"unreachable","heartbeat_age_seconds":420}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(degraded.status(), StatusCode::NO_CONTENT);

        let feed = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/alerts")
                    .header("authorization", "Bearer secret-api-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let bytes = to_bytes(feed.into_body(), 65_536).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["data"]["watcher"]["state"], "unreachable");
        assert_eq!(json["data"]["active"][0]["alertname"], "HomeUnreachable");

        let recovered = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/internal/watcher")
                    .header("authorization", "Bearer secret-hook-token")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"status":"ok","heartbeat_age_seconds":5}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(recovered.status(), StatusCode::NO_CONTENT);

        let feed_ok = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/alerts")
                    .header("authorization", "Bearer secret-api-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let ok_bytes = to_bytes(feed_ok.into_body(), 65_536).await.unwrap();
        let ok_json: serde_json::Value = serde_json::from_slice(&ok_bytes).unwrap();
        assert_eq!(ok_json["data"]["watcher"]["state"], "ok");
        assert_eq!(ok_json["data"]["active"].as_array().unwrap().len(), 0);
        assert_eq!(ok_json["data"]["history"].as_array().unwrap().len(), 1);
    }
}
