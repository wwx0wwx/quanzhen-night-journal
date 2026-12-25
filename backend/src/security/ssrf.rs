use anyhow::{bail, Result};
use ipnet::IpNet;
use std::net::IpAddr;
use url::Url;

pub fn is_disallowed_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            if v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_unspecified()
            {
                return true;
            }
            let cgnat: IpNet = "100.64.0.0/10".parse().unwrap();
            cgnat.contains(&ip)
        }
        IpAddr::V6(v6) => {
            if v6.is_loopback() || v6.is_unspecified() || v6.is_multicast() {
                return true;
            }
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_disallowed_ip(IpAddr::V4(mapped));
            }
            let ula: IpNet = "fc00::/7".parse().unwrap();
            let ll: IpNet = "fe80::/10".parse().unwrap();
            ula.contains(&ip) || ll.contains(&ip)
        }
    }
}

pub async fn validate_outbound_url(raw_url: &str, allow_private: bool) -> Result<Url> {
    let parsed = Url::parse(raw_url.trim()).map_err(|_| anyhow::anyhow!("invalid_url"))?;
    match parsed.scheme() {
        "http" | "https" => {}
        _ => bail!("url_scheme_not_allowed"),
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| anyhow::anyhow!("missing_url_host"))?;
    if allow_private {
        return Ok(parsed);
    }

    // Reject obvious local hostnames immediately.
    let lower = host.to_ascii_lowercase();
    if lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower == "caddy"
        || lower == "core"
    {
        bail!("outbound_url_private_host_blocked");
    }

    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        if is_disallowed_ip(ip) {
            bail!("outbound_url_private_ip_blocked");
        }
        return Ok(parsed);
    }

    let port = parsed.port_or_known_default().unwrap_or(80);
    let addrs = tokio::net::lookup_host((host, port))
        .await
        .map_err(|e| anyhow::anyhow!("dns_lookup_failed: {e}"))?;
    let mut saw_any = false;
    for addr in addrs {
        saw_any = true;
        if is_disallowed_ip(addr.ip()) {
            bail!("outbound_url_private_ip_blocked");
        }
    }
    if !saw_any {
        bail!("dns_lookup_empty");
    }
    Ok(parsed)
}
