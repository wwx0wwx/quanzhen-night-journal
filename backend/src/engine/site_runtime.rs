use crate::adapters::caddy::CaddyAdapter;
use crate::config::Settings;
use crate::engine::config_store::ConfigStore;
use crate::utils::{utcnow_iso, utcnow_nanos};
use anyhow::Result;
use serde_json::{json, Value};
use std::fs;
use std::net::{IpAddr, ToSocketAddrs};
use std::path::Path;
use tracing::warn;
use url::Url;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct DomainInspection {
    pub normalized_domain: String,
    pub enabled: bool,
    pub reason: String,
    pub resolved_ips: Vec<String>,
}

#[derive(Clone)]
pub struct SiteRuntimeManager {
    settings: Settings,
    config: ConfigStore,
    caddy: CaddyAdapter,
}

impl SiteRuntimeManager {
    pub fn new(settings: Settings, config: ConfigStore, caddy: CaddyAdapter) -> Self {
        Self {
            settings,
            config,
            caddy,
        }
    }

    pub async fn apply(&self) -> Result<Value> {
        let site_title = self
            .config
            .get("site.title", "Night Journal")
            .unwrap_or_else(|_| "Night Journal".to_string());
        let site_subtitle = self.config.get("site.subtitle", "").unwrap_or_default();
        let theme = self
            .config
            .get("hugo.theme", "PaperMod")
            .unwrap_or_else(|_| "PaperMod".to_string());
        let domain = self.config.get("site.domain", "").unwrap_or_default();
        let admin_port = self
            .config
            .get("panel.port", "5210")
            .unwrap_or_else(|_| "5210".to_string());
        let prev_enabled = self.config.get_bool("site.domain_enabled", false);

        let inspection = self.inspect_domain(&domain, prev_enabled).await;
        // FIX: Honor inspection.enabled instead of raw has_domain!
        let active_domain = if inspection.enabled && !inspection.normalized_domain.is_empty() {
            inspection.normalized_domain.as_str()
        } else {
            ""
        };
        let base_url = if !active_domain.is_empty() {
            format!("https://{active_domain}/")
        } else {
            "/".to_string()
        };

        let caddyfile = self.render_caddyfile(active_domain, &admin_port);
        let hugo_config = self.render_hugo_config(&site_title, &site_subtitle, &theme, &base_url);
        let support_changed = self.sync_support_pages(&site_title, &site_subtitle);

        write_if_changed(&self.settings.runtime_caddyfile_path(), &caddyfile)?;
        let hugo_changed =
            write_if_changed(&self.settings.runtime_hugo_config_path(), &hugo_config)?;
        if hugo_changed || support_changed {
            self.trigger_hugo_rebuild()?;
        }

        self.config.set(
            "site.domain",
            Some(&inspection.normalized_domain),
            Some("site"),
            Some(false),
        )?;
        self.config.set(
            "site.domain_enabled",
            Some(if inspection.enabled { "1" } else { "0" }),
            Some("site"),
            Some(false),
        )?;
        self.config.set(
            "site.domain_status",
            Some(if inspection.enabled {
                "enabled"
            } else {
                "disabled"
            }),
            Some("site"),
            Some(false),
        )?;
        self.config.set(
            "site.domain_reason",
            Some(&inspection.reason),
            Some("site"),
            Some(false),
        )?;
        self.config.set(
            "site.domain_checked_at",
            Some(&utcnow_iso()),
            Some("site"),
            Some(false),
        )?;
        self.config
            .set("hugo.base_url", Some(&base_url), Some("hugo"), Some(false))?;

        let (caddy_reloaded, caddy_reload_error) = match self.caddy.reload(&caddyfile).await {
            Ok(reloaded) => (reloaded, String::new()),
            Err(err) => {
                warn!("caddy reload failed: {err}");
                (false, err.to_string())
            }
        };

        Ok(json!({
            "domain": inspection.normalized_domain,
            "enabled": inspection.enabled,
            "reason": inspection.reason,
            "resolved_ips": inspection.resolved_ips,
            "base_url": base_url,
            "caddy_reloaded": caddy_reloaded,
            "caddy_reload_error": caddy_reload_error,
        }))
    }

    pub async fn inspect_domain(&self, raw_domain: &str, prev_enabled: bool) -> DomainInspection {
        let domain = normalize_domain(raw_domain);
        if domain.is_empty() {
            return DomainInspection {
                normalized_domain: String::new(),
                enabled: false,
                reason: "未配置域名，仅后台管理可用，博客公开入口未启用。".to_string(),
                resolved_ips: vec![],
            };
        }
        if domain.parse::<IpAddr>().is_ok() {
            return DomainInspection {
                normalized_domain: domain,
                enabled: false,
                reason: "检测到填写的是 IP 地址而非域名，HTTPS 自动接入不会启用。".to_string(),
                resolved_ips: vec![],
            };
        }

        let lookup_domain = domain.clone();
        let resolved: Vec<IpAddr> = tokio::task::spawn_blocking(move || {
            let mut ips = Vec::new();
            if let Ok(iter) = format!("{lookup_domain}:443").to_socket_addrs() {
                for addr in iter {
                    if !ips.contains(&addr.ip()) {
                        ips.push(addr.ip());
                    }
                }
            }
            ips
        })
        .await
        .unwrap_or_default();

        let resolved_strs: Vec<String> = resolved.iter().map(ToString::to_string).collect();
        if resolved.is_empty() {
            // Preserve last-known-good domain on transient DNS failure during boot.
            if prev_enabled {
                return DomainInspection {
                    normalized_domain: domain,
                    enabled: true,
                    reason: "DNS 暂时无解析结果，已保留上次生效的域名配置。".to_string(),
                    resolved_ips: vec![],
                };
            }
            return DomainInspection {
                normalized_domain: domain,
                enabled: false,
                reason: "域名当前没有可用的 A/AAAA 解析记录。".to_string(),
                resolved_ips: vec![],
            };
        }

        let expected: Vec<IpAddr> = self
            .settings
            .public_server_ip
            .split(',')
            .filter_map(|s| s.trim().parse::<IpAddr>().ok())
            .collect();
        if expected.is_empty() {
            return DomainInspection {
                normalized_domain: domain,
                enabled: false,
                reason: "无法确认当前服务器公网 IP，请设置 PUBLIC_SERVER_IP 后重试。".to_string(),
                resolved_ips: resolved_strs,
            };
        }

        if resolved.iter().any(|ip| expected.contains(ip)) {
            return DomainInspection {
                normalized_domain: domain,
                enabled: true,
                reason: "域名解析已对准当前服务器，可启用 HTTPS。".to_string(),
                resolved_ips: resolved_strs,
            };
        }

        if self.settings.allow_cloudflare_proxy_domain
            && resolved
                .iter()
                .all(|ip| self.settings.is_cloudflare_ip(*ip))
        {
            return DomainInspection {
                normalized_domain: domain,
                enabled: true,
                reason: "检测到 Cloudflare 代理，已按代理模式启用 HTTPS 申请。".to_string(),
                resolved_ips: resolved_strs,
            };
        }

        let expected_s = expected
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        DomainInspection {
            normalized_domain: domain,
            enabled: false,
            reason: format!(
                "DNS 解析未直连当前服务器。当前解析: {}；服务器期望: {expected_s}",
                resolved_strs.join(", ")
            ),
            resolved_ips: resolved_strs,
        }
    }

    fn render_caddyfile(&self, domain: &str, admin_port: &str) -> String {
        let email_line = if self.settings.acme_email.trim().is_empty() {
            String::new()
        } else {
            format!("    email {}\n", self.settings.acme_email.trim())
        };
        let mut out = format!(
            "{{\n    admin 0.0.0.0:2019\n{email_line}}}\n\n\
(qz_console) {{\n\
    redir /admin /admin/ 308\n\n\
    handle_path /admin/* {{\n\
        root * /srv/webui\n\
        header Cache-Control \"no-store\"\n\
        try_files {{path}} /index.html\n\
        file_server\n\
    }}\n\n\
    @api path /api /api/*\n\
    handle @api {{\n\
        reverse_proxy core:8000\n\
    }}\n\n\
    @console_root path /\n\
    redir @console_root /admin/ 308\n\n\
    handle {{\n\
        root * /srv/hugo\n\
        file_server\n\
    }}\n\
}}\n\n\
(qz_blog) {{\n\
    @telemetry path /api/telemetry/page-view\n\
    handle @telemetry {{\n\
        reverse_proxy core:8000\n\
    }}\n\n\
    @blocked path /admin /admin/* /api /api/*\n\
    respond @blocked 404\n\n\
    root * /srv/hugo\n\
    file_server\n\
}}\n\n\
:{admin_port} {{\n\
    import qz_console\n\
}}\n"
        );
        if !domain.is_empty() {
            out.push_str(&format!("\n{domain} {{\n    import qz_blog\n}}\n"));
        }
        out
    }

    fn render_hugo_config(
        &self,
        site_title: &str,
        site_subtitle: &str,
        theme: &str,
        base_url: &str,
    ) -> String {
        let description = if site_subtitle.trim().is_empty() {
            "记录深夜写作、自动生成与人工修订后的夜记。"
        } else {
            site_subtitle.trim()
        };
        let home_intro = format!(
            "{description} 这里不是批量生成内容，而是由人格、记忆、感知和人工护栏共同约束的持续写作。"
        );
        // FIX: enableRobotsTXT = true so Hugo generates /robots.txt
        format!(
            "baseURL = {}\n\
languageCode = \"zh-cn\"\n\
defaultContentLanguage = \"zh\"\n\
title = {}\n\
theme = {}\n\
hasCJKLanguage = true\n\
enableRobotsTXT = true\n\
mainSections = [\"posts\"]\n\n\
[services]\n\
[services.rss]\n\
limit = 20\n\n\
[params]\n\
ShowReadingTime = true\n\
ShowShareButtons = false\n\
ShowCodeCopyButtons = false\n\
ShowBreadCrumbs = true\n\
ShowPostNavLinks = true\n\
ShowRssButtonInSectionTermList = true\n\
defaultTheme = \"auto\"\n\
disableThemeToggle = false\n\
description = {}\n\n\
[params.label]\n\
text = {}\n\n\
[params.homeInfoParams]\n\
Title = {}\n\
Content = {}\n\n\
[markup]\n\
[markup.goldmark]\n\
[markup.goldmark.renderer]\n\
unsafe = false\n\n\
[outputs]\n\
home = [\"HTML\", \"RSS\", \"JSON\"]\n\n\
[[menu.main]]\n\
identifier = \"home\"\n\
name = \"首页\"\n\
url = \"/\"\n\
weight = 10\n\n\
[[menu.main]]\n\
identifier = \"archives\"\n\
name = \"归档\"\n\
url = \"/archives/\"\n\
weight = 20\n\n\
[[menu.main]]\n\
identifier = \"search\"\n\
name = \"搜索\"\n\
url = \"/search/\"\n\
weight = 30\n\n\
[[menu.main]]\n\
identifier = \"about\"\n\
name = \"关于\"\n\
url = \"/about/\"\n\
weight = 40\n",
            toml_string(base_url),
            toml_string(site_title),
            toml_string(theme),
            toml_string(description),
            toml_string(site_title),
            toml_string(site_title),
            toml_string(&home_intro),
        )
    }

    fn sync_support_pages(&self, site_title: &str, site_subtitle: &str) -> bool {
        let description = if site_subtitle.trim().is_empty() {
            "记录深夜写作、自动生成与人工修订后的夜记。"
        } else {
            site_subtitle.trim()
        };
        let pages = [
            (
                "about.md",
                format!(
                    "---\ntitle: \"关于\"\ndescription: {}\ndate: \"2026-04-14T00:00:00+00:00\"\n---\n\n\
这是一个持续写作的夜间博客。\n\n\
这里的每一篇文章，都由 {site_title} 的同一个写作主体写成。她记得自己写过什么，不会从零开始；她的表达有自己的风格和禁区，不会突然变成另一个人。\n\n\
如果你第一次来到这里，可以从[首页](/)看最新文章，也可以去[归档](/archives/)按时间翻阅，或直接用[搜索](/search/)查找关键词，也可以通过 [RSS](/index.xml) 订阅更新。\n",
                    toml_string(description)
                ),
            ),
            (
                "archives.md",
                "---\ntitle: \"归档\"\nlayout: \"archives\"\ndescription: \"按时间回看已经发布的夜记。\"\nsummary: \"按时间回看已经发布的夜记。\"\nsearchHidden: true\nfeedHidden: true\n---\n".to_string(),
            ),
            (
                "search.md",
                "---\ntitle: \"搜索\"\nlayout: \"search\"\ndescription: \"搜索已经发布的文章、摘要和正文内容。\"\nsummary: \"搜索已经发布的文章、摘要和正文内容。\"\nplaceholder: \"输入标题、摘要或正文关键词后回车\"\nsearchHidden: true\nfeedHidden: true\nsitemap:\n  disable: true\n---\n".to_string(),
            ),
            (
                "offline.md",
                "---\ntitle: \"离线\"\nlayout: \"offline\"\ndescription: \"当前没有网络连接。\"\nsearchHidden: true\nfeedHidden: true\nsitemap:\n  disable: true\n---\n\n你现在处于离线状态。请检查网络连接后刷新页面。\n".to_string(),
            ),
        ];
        let mut changed = false;
        for (name, content) in pages {
            if let Ok(true) = write_if_changed(&self.settings.hugo_content_dir.join(name), &content)
            {
                changed = true;
            }
        }
        changed
    }

    fn trigger_hugo_rebuild(&self) -> Result<()> {
        if let Some(p) = self.settings.build_signal_file.parent() {
            fs::create_dir_all(p)?;
        }
        let signal = format!("{}-{}", utcnow_nanos(), Uuid::new_v4());
        fs::write(&self.settings.build_signal_file, signal)?;
        Ok(())
    }
}

fn write_if_changed(path: &Path, content: &str) -> Result<bool> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    if let Ok(existing) = fs::read_to_string(path) {
        if existing == content {
            return Ok(false);
        }
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, content)?;
    fs::rename(&tmp, path)?;
    Ok(true)
}

fn normalize_domain(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let candidate = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    if let Ok(parsed) = Url::parse(&candidate) {
        if let Some(host) = parsed.host_str() {
            return host.trim().trim_matches('/').to_string();
        }
    }
    trimmed.trim_matches('/').to_string()
}

fn toml_string(value: &str) -> String {
    let escaped = value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t");
    format!("\"{escaped}\"")
}
