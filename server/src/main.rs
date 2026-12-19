//! Mayday Alertmanager bridge & APNs / Live Activity gateway.
//!
//! Runs on `vpn/moscow` behind Angie (`https://net.robonen.ru/...`), storing
//! incident history and device tokens in SQLite, forwarding Alertmanager
//! lifecycle transitions to APNs + `ActivityKit` Push-to-Start, and proxying
//! silence operations back to home Alertmanager.

#![forbid(unsafe_code)]

mod alertmanager;
mod apns;
mod domain;
mod http;
mod settings;
mod store;

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use time::OffsetDateTime;
use tokio::net::TcpListener;
use tokio::sync::broadcast;

use crate::alertmanager::AlertmanagerClient;
use crate::apns::ApnsSender;
use crate::http::{AppState, router};
use crate::settings::Settings;
use crate::store::Store;

#[tokio::main]
async fn main() -> ExitCode {
    let shipper = match init_logging() {
        Ok(shipper) => shipper,
        Err(err) => {
            lib_runtime::init_tracing();
            tracing::error!("VLOGS_*: {err}");
            return ExitCode::FAILURE;
        }
    };

    let code = match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            tracing::error!("{err}");
            ExitCode::FAILURE
        }
    };

    if let Some(shipper) = shipper {
        shipper.shutdown(Duration::from_secs(5)).await;
    }
    code
}

fn init_logging() -> Result<Option<lib_vlogs::Shipper>, lib_vlogs::Error> {
    let Some(config) = lib_vlogs::Config::from_env(env!("CARGO_PKG_NAME"))? else {
        lib_runtime::init_tracing();
        return Ok(None);
    };
    let (layer, shipper) = lib_vlogs::start(config)?;
    lib_runtime::init_tracing_with(layer);
    tracing::info!("shipping logs to VictoriaLogs");
    Ok(Some(shipper))
}

async fn run() -> Result<(), String> {
    let settings = Settings::from_env()?;
    let store = Arc::new(
        Store::open(&settings.db_path)
            .map_err(|e| format!("open sqlite {}: {e}", settings.db_path.display()))?,
    );

    let apns = if let Some(cfg) = settings.apns {
        let sender = ApnsSender::new(cfg)?;
        tracing::info!("APNs & Live Activity delivery enabled");
        Some(Arc::new(sender))
    } else {
        tracing::warn!("APNs credentials not configured; push delivery disabled");
        None
    };

    let alertmanager = if let Some(cfg) = &settings.alertmanager {
        let client = AlertmanagerClient::new(cfg)?;
        tracing::info!(url = %cfg.base_url, "upstream Alertmanager configured");
        Some(Arc::new(client))
    } else {
        tracing::warn!("MAYDAY_ALERTMANAGER_URL not set; silence management disabled");
        None
    };

    let (shutdown_tx, _) = broadcast::channel::<()>(2);
    lib_runtime::spawn_signal_listener(shutdown_tx.clone());

    // Daily history retention pruning.
    {
        let store = store.clone();
        let retention_days = i64::from(settings.retention_days);
        lib_runtime::spawn_periodic(
            Duration::from_hours(6),
            shutdown_tx.subscribe(),
            move || {
                let store = store.clone();
                async move {
                    let cutoff = OffsetDateTime::now_utc() - time::Duration::days(retention_days);
                    match store.prune_resolved_before(cutoff) {
                        Ok(n) if n > 0 => tracing::info!(pruned = n, "pruned old resolved alerts"),
                        Ok(_) => {}
                        Err(err) => tracing::warn!(error = %err, "failed to prune alert history"),
                    }
                }
            },
        );
    }

    let app = router(AppState {
        store,
        apns,
        alertmanager,
        api_token: Arc::new(settings.api_token),
        webhook_token: settings.webhook_token.map(Arc::new),
        grafana_url: Arc::new(settings.grafana_url),
    });

    let listener = TcpListener::bind(settings.listen)
        .await
        .map_err(|e| format!("bind {}: {e}", settings.listen))?;
    tracing::info!(listen = %settings.listen, "mayday-server listening");

    let mut shutdown_rx = shutdown_tx.subscribe();
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            let _ = shutdown_rx.recv().await;
        })
        .await
        .map_err(|e| format!("http server error: {e}"))
}
