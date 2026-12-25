use crate::db::DbPool;
use crate::engine::config_store::ConfigStore;
use crate::models::{row_to_sensory, SensorySnapshot};
use crate::utils::{json_dumps, parse_iso, utcnow, utcnow_iso};
use anyhow::Result;
use chrono::Duration;
use rusqlite::{params, OptionalExtension};
use std::fs;
use std::path::PathBuf;
use sysinfo::{Disks, Networks, System};

#[derive(Clone)]
pub struct SensoryEngine {
    pool: DbPool,
    config: ConfigStore,
    host_root: PathBuf,
}

impl SensoryEngine {
    pub fn new(pool: DbPool, config: ConfigStore, host_root: PathBuf) -> Self {
        Self {
            pool,
            config,
            host_root,
        }
    }

    pub fn sample(&self) -> Result<SensorySnapshot> {
        let configured = self
            .config
            .get("sensory.source_mode", "container")
            .unwrap_or_else(|_| "container".to_string())
            .trim()
            .to_lowercase();
        let scope = if (configured == "host" || configured == "host_preferred")
            && self.host_root.join("proc").exists()
        {
            "host"
        } else {
            "container"
        };

        let mut sys = System::new_all();
        sys.refresh_cpu_all();
        sys.refresh_memory();
        let cpu_percent = (sys.global_cpu_usage() as f64 * 100.0).round() / 100.0;

        let mem_total = sys.total_memory() as f64;
        let mem_used = sys.used_memory() as f64;
        let mut memory_percent = if mem_total > 0.0 {
            ((mem_used / mem_total) * 1000.0).round() / 10.0
        } else {
            0.0
        };
        let mut load_avg = System::load_average().one;

        if scope == "host" {
            if let Some(host_mem) = read_host_mem_percent(&self.host_root) {
                memory_percent = host_mem;
            }
            if let Some(host_load) = read_host_loadavg(&self.host_root) {
                load_avg = host_load;
            }
        }

        let disks = Disks::new_with_refreshed_list();
        let target_mount = if scope == "host" {
            self.host_root.as_path()
        } else {
            std::path::Path::new("/")
        };
        let disk_usage_percent = disks
            .iter()
            .find(|d| d.mount_point() == target_mount)
            .or_else(|| disks.first())
            .map(|d| {
                let total = d.total_space() as f64;
                if total > 0.0 {
                    (((total - d.available_space() as f64) / total) * 1000.0).round() / 10.0
                } else {
                    0.0
                }
            })
            .unwrap_or(0.0);

        let networks = Networks::new_with_refreshed_list();
        let mut rx_bytes = 0i64;
        let mut tx_bytes = 0i64;
        for (_, data) in &networks {
            rx_bytes += data.total_received() as i64;
            tx_bytes += data.total_transmitted() as i64;
        }

        let previous = self.latest_snapshot();
        let now_iso = utcnow_iso();
        let interval_secs = previous.as_ref().and_then(|prev| {
            let cur = parse_iso(&now_iso)?;
            let prv = parse_iso(&prev.sampled_at)?;
            let secs = (cur - prv).num_milliseconds() as f64 / 1000.0;
            if secs > 0.0 {
                Some((secs * 10000.0).round() / 10000.0)
            } else {
                None
            }
        });

        let (rx_delta, rx_rate) = delta_rate(
            Some(rx_bytes),
            previous.as_ref().and_then(|p| p.network_rx_bytes),
            interval_secs,
        );
        let (tx_delta, tx_rate) = delta_rate(
            Some(tx_bytes),
            previous.as_ref().and_then(|p| p.network_tx_bytes),
            interval_secs,
        );

        let cpu_thr = self
            .config
            .get("sensory.cpu_high_threshold", "80")
            .ok()
            .and_then(|v| v.trim().parse::<f64>().ok())
            .unwrap_or(80.0);
        let mem_thr = self
            .config
            .get("sensory.mem_high_threshold", "85")
            .ok()
            .and_then(|v| v.trim().parse::<f64>().ok())
            .unwrap_or(85.0);

        let mut tags = Vec::new();
        if cpu_percent > cpu_thr {
            tags.push("high_cpu".to_string());
        }
        if memory_percent > mem_thr {
            tags.push("memory_pressure".to_string());
        }
        if memory_percent > 95.0 {
            tags.push("memory_critical".to_string());
        }
        if disk_usage_percent > 90.0 {
            tags.push("disk_warning".to_string());
        }
        if rx_rate.map(|r| r > 50.0 * 1024.0 * 1024.0).unwrap_or(false) {
            tags.push("network_heavy".to_string());
        }
        if tags.is_empty() {
            tags.push("normal".to_string());
        }
        tags.push(format!("scope:{scope}"));

        let blind = self.check_blind_zone();
        let conn = self.pool.get()?;
        conn.execute(
            "INSERT INTO sensory_snapshots (
                source, sampled_at, cpu_percent, memory_percent,
                io_read_bytes, io_write_bytes, io_read_delta_bytes, io_write_delta_bytes,
                io_read_bytes_per_sec, io_write_bytes_per_sec,
                disk_usage_percent,
                network_rx_bytes, network_tx_bytes, network_rx_delta_bytes, network_tx_delta_bytes,
                network_rx_bytes_per_sec, network_tx_bytes_per_sec,
                sample_interval_seconds, load_average, api_latency_ms,
                tags, translated_text, persona_id, is_in_blind_zone
            ) VALUES (?1, ?2, ?3, ?4, NULL, NULL, NULL, NULL, NULL, NULL, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, NULL, ?14, '', NULL, ?15)",
            params![
                scope,
                now_iso,
                cpu_percent,
                memory_percent,
                disk_usage_percent,
                rx_bytes,
                tx_bytes,
                rx_delta,
                tx_delta,
                rx_rate,
                tx_rate,
                interval_secs,
                (load_avg * 10000.0).round() / 10000.0,
                json_dumps(&tags),
                if blind { 1i64 } else { 0i64 },
            ],
        )?;
        let id = conn.last_insert_rowid();
        Ok(conn.query_row(
            "SELECT * FROM sensory_snapshots WHERE id = ?1",
            params![id],
            row_to_sensory,
        )?)
    }

    pub fn history(&self, hours: i64, limit: usize) -> Result<Vec<SensorySnapshot>> {
        let cutoff = (utcnow() - Duration::hours(hours.max(0))).to_rfc3339();
        let conn = self.pool.get()?;
        let mut stmt = conn.prepare(
            "SELECT * FROM sensory_snapshots WHERE sampled_at >= ?1 ORDER BY sampled_at DESC LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![cutoff, limit as i64], row_to_sensory)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    fn latest_snapshot(&self) -> Option<SensorySnapshot> {
        let conn = self.pool.get().ok()?;
        conn.query_row(
            "SELECT * FROM sensory_snapshots ORDER BY sampled_at DESC LIMIT 1",
            [],
            row_to_sensory,
        )
        .optional()
        .ok()?
    }

    fn check_blind_zone(&self) -> bool {
        let minutes = self
            .config
            .get("sensory.blind_zone_minutes", "30")
            .ok()
            .and_then(|s| s.trim().parse::<i64>().ok())
            .unwrap_or(30);
        let Ok(conn) = self.pool.get() else {
            return false;
        };
        let pub_at: Option<String> = conn
            .query_row(
                "SELECT published_at FROM posts WHERE published_at IS NOT NULL ORDER BY published_at DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();
        if let Some(ts) = pub_at {
            if let Some(dt) = parse_iso(&ts) {
                let secs = (utcnow() - dt).num_seconds();
                return secs >= 0 && secs <= minutes * 60;
            }
        }
        false
    }
}

fn delta_rate(
    cur: Option<i64>,
    prev: Option<i64>,
    interval: Option<f64>,
) -> (Option<i64>, Option<f64>) {
    match (cur, prev, interval) {
        (Some(c), Some(p), Some(sec)) if c >= p && sec > 0.0 => {
            let d = c - p;
            let r = ((d as f64 / sec) * 10000.0).round() / 10000.0;
            (Some(d), Some(r))
        }
        _ => (None, None),
    }
}

fn read_host_mem_percent(root: &std::path::Path) -> Option<f64> {
    let text = fs::read_to_string(root.join("proc/meminfo")).ok()?;
    let mut total: Option<f64> = None;
    let mut avail: Option<f64> = None;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        match parts.next()? {
            "MemTotal:" => total = parts.next()?.parse().ok(),
            "MemAvailable:" => avail = parts.next()?.parse().ok(),
            _ => {}
        }
    }
    let (t, a) = (total?, avail?);
    if t <= 0.0 {
        return None;
    }
    Some(((1.0 - a / t) * 1000.0).round() / 10.0)
}

fn read_host_loadavg(root: &std::path::Path) -> Option<f64> {
    let text = fs::read_to_string(root.join("proc/loadavg")).ok()?;
    text.split_whitespace().next()?.parse().ok()
}
