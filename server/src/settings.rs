//! Typed configuration loaded from environment variables or systemd credentials.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use lib_runtime::env;

/// Complete runtime configuration for `mayday-server`.
#[derive(Clone)]
pub struct Settings {
    pub listen: SocketAddr,
    pub db_path: PathBuf,
    pub api_token: String,
    pub webhook_token: Option<String>,
    pub alertmanager: Option<AlertmanagerSettings>,
    pub grafana_url: String,
    pub apns: Option<ApnsSettings>,
    pub retention_days: u32,
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Settings")
            .field("listen", &self.listen)
            .field("db_path", &self.db_path)
            .field("has_webhook_token", &self.webhook_token.is_some())
            .field("alertmanager", &self.alertmanager)
            .field("grafana_url", &self.grafana_url)
            .field("apns", &self.apns)
            .field("retention_days", &self.retention_days)
            .finish_non_exhaustive()
    }
}

/// Upstream Alertmanager connection details.
#[derive(Clone)]
pub struct AlertmanagerSettings {
    pub base_url: String,
    pub bearer_token: Option<String>,
    pub timeout: Duration,
}

impl std::fmt::Debug for AlertmanagerSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AlertmanagerSettings")
            .field("base_url", &self.base_url)
            .field("has_bearer_token", &self.bearer_token.is_some())
            .field("timeout", &self.timeout)
            .finish()
    }
}

/// Apple Push Notification service credentials.
#[derive(Clone)]
pub struct ApnsSettings {
    pub key_pem: String,
    pub key_id: String,
    pub team_id: String,
    pub bundle_id: String,
}

impl std::fmt::Debug for ApnsSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApnsSettings")
            .field("key_id", &self.key_id)
            .field("team_id", &self.team_id)
            .field("bundle_id", &self.bundle_id)
            .finish_non_exhaustive()
    }
}

impl Settings {
    /// Reads and validates configuration from environment variables and, when
    /// running under systemd `LoadCredential=`, from `CREDENTIALS_DIRECTORY`.
    pub fn from_env() -> Result<Self, String> {
        let listen: SocketAddr =
            env::try_parse_or("MAYDAY_LISTEN", SocketAddr::from(([127, 0, 0, 1], 9588)))?;
        let db_path = PathBuf::from(env::var_or("MAYDAY_DB_PATH", "/var/lib/mayday/mayday.db"));

        let api_token = read_secret("MAYDAY_API_TOKEN", "api-token")?
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                "missing API token: set MAYDAY_API_TOKEN, MAYDAY_API_TOKEN_FILE, or systemd credential `api-token`".to_owned()
            })?;

        let webhook_token = read_secret("MAYDAY_WEBHOOK_TOKEN", "webhook-token")?
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());

        let alertmanager_url = env::var_or("MAYDAY_ALERTMANAGER_URL", "")
            .trim()
            .trim_end_matches('/')
            .to_owned();
        let alertmanager = if alertmanager_url.is_empty() {
            None
        } else {
            let bearer_token = read_secret("MAYDAY_ALERTMANAGER_TOKEN", "alertmanager-token")?
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty());
            let timeout_secs: u64 = env::try_parse_or("MAYDAY_ALERTMANAGER_TIMEOUT_SECS", 8)?;
            Some(AlertmanagerSettings {
                base_url: alertmanager_url,
                bearer_token,
                timeout: Duration::from_secs(timeout_secs.max(1)),
            })
        };

        let grafana_url = env::var_or("MAYDAY_GRAFANA_URL", "https://monitoring.robonen.ru")
            .trim()
            .trim_end_matches('/')
            .to_owned();

        let apns_key = read_secret("MAYDAY_APNS_KEY", "apns-key")?
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let apns = if let Some(key_pem) = apns_key {
            let key_id = env::var_or("MAYDAY_APNS_KEY_ID", "").trim().to_owned();
            if key_id.is_empty() {
                return Err("MAYDAY_APNS_KEY is set, but MAYDAY_APNS_KEY_ID is missing".to_owned());
            }
            let team_id = env::var_or("MAYDAY_APNS_TEAM_ID", "WA8SWY233K")
                .trim()
                .to_owned();
            let bundle_id = env::var_or("MAYDAY_APNS_BUNDLE_ID", "com.robonen.mayday")
                .trim()
                .to_owned();
            Some(ApnsSettings {
                key_pem,
                key_id,
                team_id,
                bundle_id,
            })
        } else {
            None
        };

        let retention_days: u32 = env::try_parse_or("MAYDAY_RETENTION_DAYS", 90)?;

        Ok(Self {
            listen,
            db_path,
            api_token,
            webhook_token,
            alertmanager,
            grafana_url,
            apns,
            retention_days: retention_days.max(1),
        })
    }
}

/// Reads a secret from `ENV_NAME` / `ENV_NAME_FILE`, falling back to
/// `$CREDENTIALS_DIRECTORY/<cred_name>` when provided by systemd.
fn read_secret(env_name: &str, cred_name: &str) -> Result<Option<String>, String> {
    if let Some(value) = env::inline_or_file(env_name)? {
        return Ok(Some(value));
    }
    if let Ok(dir) = std::env::var("CREDENTIALS_DIRECTORY") {
        let path = PathBuf::from(dir).join(cred_name);
        if path.exists() {
            return std::fs::read_to_string(&path)
                .map(Some)
                .map_err(|e| format!("cannot read credential {}: {e}", path.display()));
        }
    }
    Ok(None)
}
