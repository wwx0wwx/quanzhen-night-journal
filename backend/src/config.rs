use anyhow::{bail, Result};
use ipnet::IpNet;
use std::env;
use std::path::{Path, PathBuf};
use tracing::warn;

pub const DEFAULT_JWT_SECRET: &str = "quanzhen-dev-secret-please-change-before-production-2026";
pub const APP_VERSION: &str = "2.1.0";

pub const CLOUDFLARE_CIDRS: &[&str] = &[
    "103.21.244.0/22",
    "103.22.200.0/22",
    "103.31.4.0/22",
    "104.16.0.0/12",
    "108.162.192.0/18",
    "131.0.72.0/22",
    "141.101.64.0/18",
    "162.158.0.0/15",
    "172.64.0.0/13",
    "173.245.48.0/20",
    "188.114.96.0/20",
    "190.93.240.0/20",
    "197.234.240.0/22",
    "198.41.128.0/17",
    "2400:cb00::/32",
    "2405:8100::/32",
    "2405:b500::/32",
    "2606:4700::/32",
    "2803:f800::/32",
    "2a06:98c0::/29",
    "2c0f:f248::/32",
];

#[derive(Debug, Clone)]
pub struct Settings {
    pub app_name: String,
    pub app_version: String,
    pub environment: String,
    pub jwt_secret: String,
    pub encryption_key: String,
    pub setup_token: String,
    pub jwt_expire_hours: i64,
    pub cookie_name: String,
    pub database_url: String,
    pub site_base_url: String,
    pub build_signal_file: PathBuf,
    pub build_status_file: PathBuf,
    pub hugo_content_dir: PathBuf,
    pub hugo_public_dir: PathBuf,
    pub seed_content_dir: PathBuf,
    pub seed_draft_dir: PathBuf,
    pub automation_dir: PathBuf,
    pub ghost_dir: PathBuf,
    pub presets_dir: PathBuf,
    pub data_dir: PathBuf,
    pub schema_file: PathBuf,
    pub allow_fake_llm: bool,
    pub llm_request_timeout_seconds: f64,
    pub llm_request_retries: u32,
    pub llm_retry_backoff_seconds: f64,
    pub llm_disable_thinking: bool,
    pub public_server_ip: String,
    pub acme_email: String,
    pub caddy_reload_url: String,
    pub caddy_reload_enabled: bool,
    pub allow_cloudflare_proxy_domain: bool,
    pub trusted_proxy_cidrs: Vec<IpNet>,
    pub allow_private_upstream_urls: bool,
    pub cors_origins: String,
    pub default_preset: String,
    pub sensory_host_root: PathBuf,
    pub bind_addr: String,
    pub port: u16,
}

impl Settings {
    pub fn from_env() -> Self {
        let _ = dotenvy::dotenv();
        let root_dir = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let data_dir = env_path("DATA_DIR", root_dir.join("data"));
        let db_default = format!(
            "sqlite+aiosqlite:///{}",
            data_dir.join("quanzhen.db").to_string_lossy()
        );
        let database_url = env_str("DATABASE_URL", &db_default);
        let database_path = parse_database_path(&database_url, &data_dir);
        let derived_data_dir = database_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| data_dir.clone());

        let schema_candidates = [
            root_dir.join("doc").join("database_schema.sql"),
            PathBuf::from("/app/doc/database_schema.sql"),
            root_dir.join("..").join("doc").join("database_schema.sql"),
        ];
        let schema_file = schema_candidates
            .into_iter()
            .find(|p| p.exists())
            .unwrap_or_else(|| root_dir.join("doc").join("database_schema.sql"));

        let trusted_raw = env_str(
            "TRUSTED_PROXY_CIDRS",
            "127.0.0.1/32,::1/128,172.16.0.0/12,10.0.0.0/8,192.168.0.0/16",
        );
        let mut trusted_proxy_cidrs: Vec<IpNet> = trusted_raw
            .split(',')
            .filter_map(|s| s.trim().parse::<IpNet>().ok())
            .collect();
        for cidr in CLOUDFLARE_CIDRS {
            if let Ok(net) = cidr.parse::<IpNet>() {
                trusted_proxy_cidrs.push(net);
            }
        }

        let ghost_dir = env_path("GHOST_DIR", derived_data_dir.join("ghosts"));
        let build_signal_file =
            env_path("BUILD_SIGNAL_FILE", derived_data_dir.join(".build_signal"));
        let build_status_file = env_path(
            "BUILD_STATUS_FILE",
            derived_data_dir.join("build_status.json"),
        );

        let presets_default = if Path::new("/seed/presets").exists() {
            PathBuf::from("/seed/presets")
        } else {
            root_dir.join("presets")
        };

        Self {
            app_name: "全真夜记 Core".to_string(),
            app_version: APP_VERSION.to_string(),
            environment: env_str("ENVIRONMENT", "development"),
            jwt_secret: env_str("JWT_SECRET", DEFAULT_JWT_SECRET),
            encryption_key: env_str("ENCRYPTION_KEY", ""),
            setup_token: env_str("SETUP_TOKEN", ""),
            jwt_expire_hours: env_parse("JWT_EXPIRE_HOURS", 24),
            cookie_name: env_str("COOKIE_NAME", "qz_token"),
            database_url,
            site_base_url: env_str("SITE_BASE_URL", "http://localhost:5210"),
            build_signal_file,
            build_status_file,
            hugo_content_dir: env_path("HUGO_CONTENT_DIR", root_dir.join("content")),
            hugo_public_dir: env_path("HUGO_PUBLIC_DIR", root_dir.join("public")),
            seed_content_dir: env_path("SEED_CONTENT_DIR", root_dir.join("content")),
            seed_draft_dir: env_path("SEED_DRAFT_DIR", root_dir.join("draft_review")),
            automation_dir: env_path("AUTOMATION_DIR", root_dir.join("automation")),
            ghost_dir,
            presets_dir: env_path("PRESETS_DIR", presets_default),
            data_dir: derived_data_dir,
            schema_file,
            allow_fake_llm: env_bool("ALLOW_FAKE_LLM", false),
            llm_request_timeout_seconds: env_parse("LLM_REQUEST_TIMEOUT_SECONDS", 60.0),
            llm_request_retries: env_parse("LLM_REQUEST_RETRIES", 2),
            llm_retry_backoff_seconds: env_parse("LLM_RETRY_BACKOFF_SECONDS", 1.0),
            llm_disable_thinking: env_bool("LLM_DISABLE_THINKING", false),
            public_server_ip: env_str("PUBLIC_SERVER_IP", ""),
            acme_email: env_str("ACME_EMAIL", ""),
            caddy_reload_url: env_str("CADDY_RELOAD_URL", "http://caddy:2019/load"),
            caddy_reload_enabled: env_bool("CADDY_RELOAD_ENABLED", false),
            allow_cloudflare_proxy_domain: env_bool("ALLOW_CLOUDFLARE_PROXY_DOMAIN", false),
            trusted_proxy_cidrs,
            allow_private_upstream_urls: env_bool("ALLOW_PRIVATE_UPSTREAM_URLS", false),
            cors_origins: env_str("CORS_ORIGINS", ""),
            default_preset: env_str("DEFAULT_PRESET", "quanzhen"),
            sensory_host_root: env_path("SENSORY_HOST_ROOT", PathBuf::from("/host")),
            bind_addr: env_str("BIND_ADDR", "0.0.0.0"),
            port: env_parse("PORT", 8000),
        }
    }

    pub fn is_production(&self) -> bool {
        matches!(
            self.environment.trim().to_ascii_lowercase().as_str(),
            "prod" | "production"
        )
    }

    pub fn database_path(&self) -> PathBuf {
        parse_database_path(&self.database_url, &self.data_dir)
    }

    pub fn hugo_post_dir(&self) -> PathBuf {
        self.hugo_content_dir.join("posts")
    }

    pub fn backup_dir(&self) -> PathBuf {
        self.database_path()
            .parent()
            .map(|p| p.join("backups"))
            .unwrap_or_else(|| self.data_dir.join("backups"))
    }

    pub fn runtime_caddyfile_path(&self) -> PathBuf {
        self.data_dir.join("Caddyfile")
    }

    pub fn runtime_hugo_config_path(&self) -> PathBuf {
        self.data_dir.join("hugo.toml")
    }

    pub fn key_file_path(&self) -> PathBuf {
        self.database_path()
            .parent()
            .map(|p| p.join(".encryption_key"))
            .unwrap_or_else(|| self.data_dir.join(".encryption_key"))
    }

    pub fn validate_runtime(&self) -> Result<()> {
        let trimmed_secret = self.jwt_secret.trim();
        if self.is_production() {
            if trimmed_secret.is_empty() || trimmed_secret == DEFAULT_JWT_SECRET {
                bail!("production environment requires a custom JWT_SECRET");
            }
            if trimmed_secret.len() < 32 {
                bail!("production JWT_SECRET must be at least 32 characters");
            }
            if self.allow_fake_llm {
                bail!("production environment forbids ALLOW_FAKE_LLM=true");
            }
        } else if trimmed_secret == DEFAULT_JWT_SECRET {
            warn!(
                "using default development JWT_SECRET; set JWT_SECRET before exposing to network"
            );
        }
        Ok(())
    }

    pub fn is_cloudflare_ip(&self, ip: std::net::IpAddr) -> bool {
        CLOUDFLARE_CIDRS
            .iter()
            .filter_map(|c| c.parse::<IpNet>().ok())
            .any(|net| net.contains(&ip))
    }

    pub fn is_trusted_proxy_ip(&self, ip: std::net::IpAddr) -> bool {
        self.trusted_proxy_cidrs.iter().any(|net| net.contains(&ip))
    }
}

pub fn parse_database_path(url: &str, fallback_dir: &Path) -> PathBuf {
    for prefix in ["sqlite+aiosqlite:///", "sqlite:///"] {
        if let Some(rest) = url.strip_prefix(prefix) {
            return PathBuf::from(rest);
        }
    }
    if url.ends_with(".db") || url.ends_with(".sqlite3") {
        return PathBuf::from(url);
    }
    fallback_dir.join("quanzhen.db")
}

fn env_str(name: &str, default: &str) -> String {
    env::var(name)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default.to_string())
}

fn env_path(name: &str, default: PathBuf) -> PathBuf {
    env::var(name)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or(default)
}

fn env_bool(name: &str, default: bool) -> bool {
    match env::var(name) {
        Ok(v) => matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ),
        Err(_) => default,
    }
}

fn env_parse<T: std::str::FromStr>(name: &str, default: T) -> T {
    env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<T>().ok())
        .unwrap_or(default)
}
