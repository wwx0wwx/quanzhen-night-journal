use crate::db::DbPool;
use crate::engine::config_store::ConfigStore;
use crate::engine::qa::check_modern_words;
use crate::security::ssrf::validate_outbound_url;
use crate::utils::{parse_iso, utcnow, utcnow_iso};
use anyhow::{bail, Context, Result};
use reqwest::Client;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::time::Duration;
use tracing::{info, warn};

const USER_AGENT: &str = "QuanzhenNightJournal/3.0";

#[derive(Debug, Deserialize)]
struct ProbeResponse {
    #[serde(default)]
    nodes: Vec<ProbeNode>,
}

#[derive(Debug, Deserialize)]
struct ProbeNode {
    id: i64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    country: Option<String>,
    #[serde(default)]
    group: Option<String>,
    #[serde(default)]
    online: Option<bool>,
    #[serde(default)]
    last_seen_ago: Option<i64>,
    #[serde(default)]
    expires_in: Option<i64>,
    /// Offline nodes legitimately return `"metrics": null`.
    #[serde(default)]
    metrics: Option<ProbeMetrics>,
}

#[derive(Debug, Deserialize)]
struct ProbeMetrics {
    #[serde(default)]
    cpu: Option<f64>,
    #[serde(default)]
    mem_used: Option<u64>,
    #[serde(default)]
    mem_total: Option<u64>,
    #[serde(default)]
    uptime: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorldEvent {
    pub id: i64,
    pub source: String,
    pub event_kind: String,
    pub circuit: String,
    pub outpost_node_id: Option<i64>,
    pub codename: String,
    pub wuxia_signal: String,
    pub severity: i64,
    pub consumed_post_id: Option<i64>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OutpostSyncReport {
    pub total_nodes: usize,
    pub baseline_seed: bool,
    pub new_outposts: usize,
    pub silent_events: usize,
    pub restored_events: usize,
    pub expiring_events: usize,
    pub heavy_traffic_events: usize,
    pub decommissioned_events: usize,
    pub emitted_events: usize,
    pub skipped_modern_guard: usize,
    pub synced_at: String,
}

#[derive(Clone)]
pub struct OutpostSensor {
    pool: DbPool,
    config: ConfigStore,
    client: Client,
    allow_private_upstream_urls: bool,
}

impl OutpostSensor {
    pub fn new(pool: DbPool, config: ConfigStore, allow_private_upstream_urls: bool) -> Self {
        let client = Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(8))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            pool,
            config,
            client,
            allow_private_upstream_urls,
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.config.get_bool("world.probe_enabled", false)
            && !self
                .config
                .get("world.probe_url", "")
                .unwrap_or_default()
                .trim()
                .is_empty()
    }

    /// Best-effort poll only when stale or table is empty (never blocks generation on transient network issues).
    pub async fn poll_if_stale(&self) -> Option<OutpostSyncReport> {
        if !self.is_enabled() {
            return None;
        }
        let poll_minutes = self
            .config
            .get("world.probe_poll_minutes", "30")
            .ok()
            .and_then(|s| s.trim().parse::<i64>().ok())
            .unwrap_or(30)
            .clamp(5, 1440);
        let outpost_count: i64 = self
            .pool
            .get()
            .ok()
            .and_then(|c| {
                c.query_row("SELECT COUNT(*) FROM world_outposts", [], |r| r.get(0))
                    .ok()
            })
            .unwrap_or(0);
        let last_sync = self
            .config
            .get("world.probe_last_sync_at", "")
            .unwrap_or_default();
        if outpost_count > 0 {
            if let Some(dt) = parse_iso(&last_sync) {
                if (utcnow() - dt).num_minutes() < poll_minutes {
                    return None;
                }
            }
        }
        match self.poll_now().await {
            Ok(report) => Some(report),
            Err(err) => {
                warn!("outpost probe sync failed (non-fatal): {err}");
                None
            }
        }
    }

    pub async fn poll_now(&self) -> Result<OutpostSyncReport> {
        let url = self
            .config
            .get("world.probe_url", "")
            .unwrap_or_default()
            .trim()
            .to_string();
        if url.is_empty() {
            bail!("world.probe_url is not configured");
        }
        validate_outbound_url(&url, self.allow_private_upstream_urls)
            .await
            .map_err(|e| anyhow::anyhow!("invalid probe url: {e}"))?;

        let resp = self
            .client
            .get(&url)
            .send()
            .await
            .context("failed to fetch probe nodes")?;
        if !resp.status().is_success() {
            bail!("probe endpoint returned HTTP {}", resp.status().as_u16());
        }
        let body = resp
            .text()
            .await
            .context("failed to read probe response body")?;
        let report = self.sync_from_json(&body)?;
        let _ = self.config.set(
            "world.probe_last_sync_at",
            Some(&report.synced_at),
            Some("world"),
            Some(false),
        );
        info!(
            total = report.total_nodes,
            baseline = report.baseline_seed,
            emitted = report.emitted_events,
            "outpost book synchronized"
        );
        Ok(report)
    }

    /// Pure deterministic DB delta sync (decoupled from HTTP for clean unit testing).
    pub fn sync_from_json(&self, raw_json: &str) -> Result<OutpostSyncReport> {
        let parsed: ProbeResponse =
            serde_json::from_str(raw_json).context("invalid probe JSON schema")?;
        let now = utcnow();
        let now_iso = now.to_rfc3339();
        let mut report = OutpostSyncReport {
            total_nodes: parsed.nodes.len(),
            synced_at: now_iso.clone(),
            ..OutpostSyncReport::default()
        };

        let mut conn = self.pool.get()?;
        let tx = conn.transaction()?;

        // Snapshot existing outposts.
        let mut existing: BTreeMap<i64, ExistingOutpost> = BTreeMap::new();
        let mut used_codenames: HashSet<String> = HashSet::new();
        {
            let mut stmt = tx.prepare(
                "SELECT node_id, circuit, codename, keeper_note, status, last_uptime_secs, miss_count, last_event_at
                 FROM world_outposts",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(ExistingOutpost {
                    node_id: r.get(0)?,
                    circuit: r.get(1)?,
                    codename: r.get(2)?,
                    keeper_note: r.get(3)?,
                    status: r.get(4)?,
                    last_uptime_secs: r.get(5)?,
                    miss_count: r.get(6)?,
                    last_event_at: r.get(7)?,
                })
            })?;
            for row in rows.flatten() {
                used_codenames.insert(row.codename.clone());
                existing.insert(row.node_id, row);
            }
        }

        let is_baseline = existing.is_empty();
        report.baseline_seed = is_baseline;
        let mut seen_ids: HashSet<i64> = HashSet::new();

        let mut baseline_silent_emitted = false;
        let mut baseline_expiring_emitted = false;
        let mut new_cap = 0usize;
        let mut silent_cap = 0usize;
        let mut restored_cap = 0usize;
        let mut expiring_cap = 0usize;
        let mut heavy_cap = 0usize;

        for node in &parsed.nodes {
            seen_ids.insert(node.id);
            let country = node.country.as_deref().unwrap_or("").trim().to_uppercase();
            let group = node.group.as_deref().unwrap_or("OUT").trim().to_uppercase();
            let circuit = map_circuit(&group, &country);
            let is_online = is_node_online(node);
            let status_now = if is_online { "online" } else { "silent" };
            let uptime = node
                .metrics
                .as_ref()
                .and_then(|m| m.uptime)
                .unwrap_or(0)
                .min(i64::MAX as u64) as i64;
            let expires_in = node.expires_in;
            let is_heavy = is_node_heavy(node);

            if let Some(prev) = existing.get(&node.id) {
                let eff_uptime = if uptime > 0 {
                    uptime
                } else {
                    prev.last_uptime_secs
                };
                let mut emitted_for_node = false;
                let hours_since_ev = prev
                    .last_event_at
                    .as_deref()
                    .and_then(parse_iso)
                    .map(|dt| (now - dt).num_hours())
                    .unwrap_or(9999);

                // Transition: online -> silent
                if prev.status == "online" && !is_online && silent_cap < 2 {
                    let sig = format!(
                        "{}的{}昨夜熄了灯，至今未回半字暗号。（{}）",
                        prev.circuit, prev.codename, prev.keeper_note
                    );
                    if insert_safe_event(
                        &tx,
                        "outpost",
                        "silent",
                        &prev.circuit,
                        Some(node.id),
                        &prev.codename,
                        &sig,
                        3,
                        &now_iso,
                    )? {
                        silent_cap += 1;
                        report.silent_events += 1;
                        report.emitted_events += 1;
                        emitted_for_node = true;
                    } else {
                        report.skipped_modern_guard += 1;
                    }
                }
                // Transition: silent/decommissioned -> online
                else if prev.status != "online" && is_online && restored_cap < 2 {
                    let sig = format!(
                        "{}的{}重燃檐灯，久断之后递回一纸短笺，火漆如旧。",
                        prev.circuit, prev.codename
                    );
                    if insert_safe_event(
                        &tx,
                        "outpost",
                        "restored",
                        &prev.circuit,
                        Some(node.id),
                        &prev.codename,
                        &sig,
                        2,
                        &now_iso,
                    )? {
                        restored_cap += 1;
                        report.restored_events += 1;
                        report.emitted_events += 1;
                        emitted_for_node = true;
                    } else {
                        report.skipped_modern_guard += 1;
                    }
                }
                // Expiring soon (1..=7 days), at most once every 6 days per node
                else if let Some(exp) = expires_in {
                    if (1..=7).contains(&exp) && hours_since_ev >= 144 && expiring_cap < 1 {
                        let sig = format!(
                            "{}的{}租契将满，不日便要退铺，府里至今未见续银的批条。",
                            prev.circuit, prev.codename
                        );
                        if insert_safe_event(
                            &tx,
                            "outpost",
                            "expiring",
                            &prev.circuit,
                            Some(node.id),
                            &prev.codename,
                            &sig,
                            3,
                            &now_iso,
                        )? {
                            expiring_cap += 1;
                            report.expiring_events += 1;
                            report.emitted_events += 1;
                            emitted_for_node = true;
                        } else {
                            report.skipped_modern_guard += 1;
                        }
                    }
                }

                // Heavy traffic (no modern words!), cooldown 12h per node
                if !emitted_for_node
                    && is_online
                    && is_heavy
                    && hours_since_ev >= 12
                    && heavy_cap < 1
                {
                    let sig = format!(
                        "{}的{}近来往来急信骤增，驿马昼夜未歇，门前车辙比往日深了一倍。",
                        prev.circuit, prev.codename
                    );
                    if insert_safe_event(
                        &tx,
                        "outpost",
                        "heavy_traffic",
                        &prev.circuit,
                        Some(node.id),
                        &prev.codename,
                        &sig,
                        2,
                        &now_iso,
                    )? {
                        heavy_cap += 1;
                        report.heavy_traffic_events += 1;
                        report.emitted_events += 1;
                        emitted_for_node = true;
                    } else {
                        report.skipped_modern_guard += 1;
                    }
                }

                tx.execute(
                    "UPDATE world_outposts SET
                        raw_name = ?2, country = ?3, node_group = ?4, circuit = ?5,
                        status = ?6, last_seen_at = ?7,
                        last_online_at = CASE WHEN ?8 = 1 THEN ?7 ELSE last_online_at END,
                        last_uptime_secs = ?9, last_expires_in = ?10, miss_count = 0,
                        last_event_at = CASE WHEN ?11 = 1 THEN ?7 ELSE last_event_at END
                     WHERE node_id = ?1",
                    params![
                        node.id,
                        node.name.trim(),
                        country,
                        group,
                        circuit,
                        status_now,
                        now_iso,
                        if is_online { 1i64 } else { 0i64 },
                        eff_uptime,
                        expires_in,
                        if emitted_for_node { 1i64 } else { 0i64 },
                    ],
                )?;
            } else {
                let (codename, keeper_note) =
                    assign_codename(node.id, circuit, &mut used_codenames);
                let mut emitted_at: Option<&str> = None;

                if is_baseline {
                    // Seed at most 1 silent + 1 expiring signal so the world wakes up gracefully.
                    if !is_online && !baseline_silent_emitted {
                        let sig = format!(
                            "{circuit}的{codename}已连日无回音，窗纸后的暗灯始终未点。（{keeper_note}）"
                        );
                        if insert_safe_event(
                            &tx,
                            "outpost",
                            "silent",
                            circuit,
                            Some(node.id),
                            &codename,
                            &sig,
                            3,
                            &now_iso,
                        )? {
                            baseline_silent_emitted = true;
                            report.silent_events += 1;
                            report.emitted_events += 1;
                            emitted_at = Some(&now_iso);
                        }
                    } else if let Some(exp) = expires_in {
                        if (1..=7).contains(&exp) && !baseline_expiring_emitted {
                            let sig = format!(
                                "{circuit}的{codename}租契只余数日，掌柜托人递话问府里可还续守。"
                            );
                            if insert_safe_event(
                                &tx,
                                "outpost",
                                "expiring",
                                circuit,
                                Some(node.id),
                                &codename,
                                &sig,
                                3,
                                &now_iso,
                            )? {
                                baseline_expiring_emitted = true;
                                report.expiring_events += 1;
                                report.emitted_events += 1;
                                emitted_at = Some(&now_iso);
                            }
                        }
                    }
                } else if new_cap < 2 {
                    let sig = format!(
                        "{circuit}近来新辟了一处暗桩，号曰{codename}，刚送来首枚对符。（{keeper_note}）"
                    );
                    if insert_safe_event(
                        &tx,
                        "outpost",
                        "new_outpost",
                        circuit,
                        Some(node.id),
                        &codename,
                        &sig,
                        2,
                        &now_iso,
                    )? {
                        new_cap += 1;
                        report.new_outposts += 1;
                        report.emitted_events += 1;
                        emitted_at = Some(&now_iso);
                    } else {
                        report.skipped_modern_guard += 1;
                    }
                }

                tx.execute(
                    "INSERT INTO world_outposts (
                        node_id, raw_name, country, node_group, circuit, codename, keeper_note,
                        status, first_seen_at, last_seen_at, last_online_at, last_uptime_secs,
                        last_expires_in, miss_count, last_event_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9, ?10, ?11, ?12, 0, ?13)",
                    params![
                        node.id,
                        node.name.trim(),
                        country,
                        group,
                        circuit,
                        codename,
                        keeper_note,
                        status_now,
                        now_iso,
                        if is_online { Some(&now_iso) } else { None },
                        uptime,
                        expires_in,
                        emitted_at,
                    ],
                )?;
            }
        }

        // Check missing nodes -> 3 consecutive misses = 撤桩烧账 (decommissioned elegy!)
        if !is_baseline {
            for (nid, prev) in &existing {
                if seen_ids.contains(nid) || prev.status == "decommissioned" {
                    continue;
                }
                let next_miss = prev.miss_count + 1;
                if next_miss >= 3 {
                    let span_phrase = classical_tenure_phrase(prev.last_uptime_secs);
                    let sig = format!(
                        "{}的{}昨夜撤了。那人{}，临走把账册烧在火盆里，只剩半盆冷灰，从此江湖再无此号。（{}）",
                        prev.circuit, prev.codename, span_phrase, prev.keeper_note
                    );
                    if insert_safe_event(
                        &tx,
                        "outpost",
                        "decommissioned",
                        &prev.circuit,
                        Some(*nid),
                        &prev.codename,
                        &sig,
                        5,
                        &now_iso,
                    )? {
                        report.decommissioned_events += 1;
                        report.emitted_events += 1;
                    } else {
                        report.skipped_modern_guard += 1;
                    }
                    tx.execute(
                        "UPDATE world_outposts SET status = 'decommissioned', miss_count = ?2, last_event_at = ?3 WHERE node_id = ?1",
                        params![nid, next_miss, now_iso],
                    )?;
                } else {
                    tx.execute(
                        "UPDATE world_outposts SET miss_count = ?2 WHERE node_id = ?1",
                        params![nid, next_miss],
                    )?;
                }
            }
        }

        tx.commit()?;
        Ok(report)
    }

    pub fn pending_events(&self, limit: usize) -> Vec<WorldEvent> {
        let Ok(conn) = self.pool.get() else {
            return vec![];
        };
        let Ok(mut stmt) = conn.prepare(
            "SELECT id, source, event_kind, circuit, outpost_node_id, codename, wuxia_signal, severity, consumed_post_id, created_at
             FROM world_events
             WHERE consumed_post_id IS NULL
             ORDER BY severity DESC, id DESC
             LIMIT ?1",
        ) else {
            return vec![];
        };
        stmt.query_map(params![limit as i64], row_to_world_event)
            .ok()
            .map(|it| it.filter_map(|r| r.ok()).collect())
            .unwrap_or_default()
    }

    pub fn mark_consumed(&self, event_ids: &[i64], post_id: i64) {
        if event_ids.is_empty() {
            return;
        }
        if let Ok(conn) = self.pool.get() {
            for id in event_ids {
                let _ = conn.execute(
                    "UPDATE world_events SET consumed_post_id = ?2 WHERE id = ?1 AND consumed_post_id IS NULL",
                    params![id, post_id],
                );
            }
        }
    }

    pub fn inject_admin_stone(
        &self,
        kind: &str,
        content: &str,
        circuit: Option<&str>,
    ) -> Result<WorldEvent> {
        let norm_kind = match kind.trim() {
            "secret_edict" | "street_rumor" | "anonymous_note" => kind.trim(),
            _ => {
                bail!("invalid event kind; expected secret_edict, street_rumor, or anonymous_note")
            }
        };
        let trimmed = content.trim();
        if trimmed.is_empty() || trimmed.chars().count() > 120 {
            bail!("content must be between 1 and 120 characters");
        }
        let label = match norm_kind {
            "secret_edict" => "王府密令",
            "street_rumor" => "茶楼风闻",
            _ => "门缝残笺",
        };
        let eff_circuit = circuit.map(str::trim).unwrap_or("");
        let sig = if eff_circuit.is_empty() {
            format!("【{label}】{trimmed}")
        } else {
            format!("【{label}·{eff_circuit}】{trimmed}")
        };
        let now_iso = utcnow_iso();
        let conn = self.pool.get()?;
        conn.execute(
            "INSERT INTO world_events (source, event_kind, circuit, outpost_node_id, codename, wuxia_signal, severity, consumed_post_id, created_at)
             VALUES ('admin_stone', ?1, ?2, NULL, ?3, ?4, 5, NULL, ?5)",
            params![norm_kind, eff_circuit, label, sig, now_iso],
        )?;
        let id = conn.last_insert_rowid();
        let ev = conn
            .query_row(
                "SELECT id, source, event_kind, circuit, outpost_node_id, codename, wuxia_signal, severity, consumed_post_id, created_at
                 FROM world_events WHERE id = ?1",
                params![id],
                row_to_world_event,
            )
            .optional()?
            .context("inserted world event missing")?;
        Ok(ev)
    }

    pub fn list_outposts(
        &self,
        circuit: Option<&str>,
        status: Option<&str>,
        q: Option<&str>,
        include_raw: bool,
        limit: usize,
    ) -> Vec<Value> {
        let Ok(conn) = self.pool.get() else {
            return vec![];
        };
        let mut clauses: Vec<String> = Vec::new();
        let mut binds: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(c) = circuit.map(str::trim).filter(|s| !s.is_empty()) {
            clauses.push("circuit = ?".to_string());
            binds.push(rusqlite::types::Value::Text(c.to_string()));
        }
        if let Some(s) = status.map(str::trim).filter(|s| !s.is_empty()) {
            clauses.push("status = ?".to_string());
            binds.push(rusqlite::types::Value::Text(s.to_string()));
        }
        if let Some(kw) = q.map(str::trim).filter(|s| !s.is_empty()) {
            let pat = format!("%{kw}%");
            if include_raw {
                clauses.push(
                    "(codename LIKE ? OR keeper_note LIKE ? OR raw_name LIKE ? OR country LIKE ?)"
                        .to_string(),
                );
                binds.push(rusqlite::types::Value::Text(pat.clone()));
                binds.push(rusqlite::types::Value::Text(pat.clone()));
                binds.push(rusqlite::types::Value::Text(pat.clone()));
                binds.push(rusqlite::types::Value::Text(pat));
            } else {
                clauses.push("(codename LIKE ? OR keeper_note LIKE ?)".to_string());
                binds.push(rusqlite::types::Value::Text(pat.clone()));
                binds.push(rusqlite::types::Value::Text(pat));
            }
        }
        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", clauses.join(" AND "))
        };
        let eff_limit = limit.clamp(1, 200) as i64;
        binds.push(rusqlite::types::Value::Integer(eff_limit));
        let sql = format!(
            "SELECT node_id, raw_name, country, node_group, circuit, codename, keeper_note,
                    status, last_expires_in, last_uptime_secs, last_seen_at
             FROM world_outposts
             {where_sql}
             ORDER BY
               CASE status WHEN 'decommissioned' THEN 0 WHEN 'silent' THEN 1 ELSE 2 END,
               COALESCE(last_expires_in, 9999) ASC,
               node_id ASC
             LIMIT ?"
        );
        let Ok(mut stmt) = conn.prepare(&sql) else {
            return vec![];
        };
        stmt.query_map(rusqlite::params_from_iter(binds), |r| {
            let mut obj = serde_json::Map::new();
            obj.insert("node_id".into(), json!(r.get::<_, i64>(0)?));
            if include_raw {
                obj.insert("raw_name".into(), json!(r.get::<_, String>(1)?));
                obj.insert("country".into(), json!(r.get::<_, String>(2)?));
                obj.insert("node_group".into(), json!(r.get::<_, String>(3)?));
            }
            obj.insert("circuit".into(), json!(r.get::<_, String>(4)?));
            obj.insert("codename".into(), json!(r.get::<_, String>(5)?));
            obj.insert("keeper_note".into(), json!(r.get::<_, String>(6)?));
            obj.insert("status".into(), json!(r.get::<_, String>(7)?));
            obj.insert("last_expires_in".into(), json!(r.get::<_, Option<i64>>(8)?));
            obj.insert("last_uptime_secs".into(), json!(r.get::<_, i64>(9)?));
            obj.insert("last_seen_at".into(), json!(r.get::<_, String>(10)?));
            Ok(Value::Object(obj))
        })
        .ok()
        .map(|it| it.filter_map(|r| r.ok()).collect())
        .unwrap_or_default()
    }

    pub fn retract_admin_stone(&self, event_id: i64) -> Result<bool> {
        let conn = self.pool.get()?;
        let n = conn.execute(
            "DELETE FROM world_events WHERE id = ?1 AND source = 'admin_stone' AND consumed_post_id IS NULL",
            params![event_id],
        )?;
        Ok(n > 0)
    }

    pub fn notable_outposts(&self, limit: usize) -> Vec<Value> {
        let Ok(conn) = self.pool.get() else {
            return vec![];
        };
        let Ok(mut stmt) = conn.prepare(
            "SELECT node_id, circuit, codename, keeper_note, status, last_expires_in, last_seen_at
             FROM world_outposts
             ORDER BY
               CASE status WHEN 'decommissioned' THEN 0 WHEN 'silent' THEN 1 ELSE 2 END,
               COALESCE(last_expires_in, 9999) ASC,
               node_id ASC
             LIMIT ?1",
        ) else {
            return vec![];
        };
        stmt.query_map(params![limit as i64], |r| {
            Ok(json!({
                "node_id": r.get::<_, i64>(0)?,
                "circuit": r.get::<_, String>(1)?,
                "codename": r.get::<_, String>(2)?,
                "keeper_note": r.get::<_, String>(3)?,
                "status": r.get::<_, String>(4)?,
                "last_expires_in": r.get::<_, Option<i64>>(5)?,
                "last_seen_at": r.get::<_, String>(6)?,
            }))
        })
        .ok()
        .map(|it| it.filter_map(|r| r.ok()).collect())
        .unwrap_or_default()
    }

    pub fn summary_stats(&self) -> Value {
        let Ok(conn) = self.pool.get() else {
            return json!({"total": 0, "online": 0, "silent": 0, "decommissioned": 0, "expiring_soon": 0, "circuits": {}, "recent_events": []});
        };
        let total: i64 = conn
            .query_row("SELECT COUNT(*) FROM world_outposts", [], |r| r.get(0))
            .unwrap_or(0);
        let online: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM world_outposts WHERE status = 'online'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let silent: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM world_outposts WHERE status = 'silent'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let decommissioned: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM world_outposts WHERE status = 'decommissioned'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let expiring_soon: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM world_outposts WHERE status != 'decommissioned' AND last_expires_in IS NOT NULL AND last_expires_in >= 0 AND last_expires_in <= 14",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let mut circuits: BTreeMap<String, i64> = BTreeMap::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT circuit, COUNT(*) FROM world_outposts WHERE status != 'decommissioned' GROUP BY circuit",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))) {
                for (c, n) in rows.flatten() {
                    circuits.insert(c, n);
                }
            }
        }
        let recent_events: Vec<WorldEvent> = conn
            .prepare(
                "SELECT id, source, event_kind, circuit, outpost_node_id, codename, wuxia_signal, severity, consumed_post_id, created_at
                 FROM world_events
                 ORDER BY id DESC
                 LIMIT 15",
            )
            .ok()
            .and_then(|mut s| {
                s.query_map([], row_to_world_event)
                    .ok()
                    .map(|it| it.filter_map(|r| r.ok()).collect())
            })
            .unwrap_or_default();
        let last_sync = self
            .config
            .get("world.probe_last_sync_at", "")
            .unwrap_or_default();

        json!({
            "total": total,
            "online": online,
            "silent": silent,
            "decommissioned": decommissioned,
            "expiring_soon": expiring_soon,
            "circuits": circuits,
            "last_sync_at": last_sync,
            "recent_events": recent_events,
        })
    }
}

struct ExistingOutpost {
    #[allow(dead_code)]
    node_id: i64,
    circuit: String,
    codename: String,
    keeper_note: String,
    status: String,
    last_uptime_secs: i64,
    miss_count: i64,
    last_event_at: Option<String>,
}

fn row_to_world_event(r: &rusqlite::Row<'_>) -> rusqlite::Result<WorldEvent> {
    Ok(WorldEvent {
        id: r.get(0)?,
        source: r.get(1)?,
        event_kind: r.get(2)?,
        circuit: r.get(3)?,
        outpost_node_id: r.get(4)?,
        codename: r.get(5)?,
        wuxia_signal: r.get(6)?,
        severity: r.get(7)?,
        consumed_post_id: r.get(8)?,
        created_at: r.get(9)?,
    })
}

#[allow(clippy::too_many_arguments)]
fn insert_safe_event(
    tx: &rusqlite::Transaction<'_>,
    source: &str,
    event_kind: &str,
    circuit: &str,
    outpost_node_id: Option<i64>,
    codename: &str,
    wuxia_signal: &str,
    severity: i64,
    created_at: &str,
) -> Result<bool> {
    // Hard invariant: zero modern/tech words allowed in any outpost-generated signal.
    let (clean, _hits) = check_modern_words(wuxia_signal);
    if !clean || wuxia_signal.chars().any(|c| c.is_ascii_alphabetic()) {
        warn!("blocked modern word leak in outpost signal: kind={event_kind}");
        return Ok(false);
    }
    tx.execute(
        "INSERT INTO world_events (source, event_kind, circuit, outpost_node_id, codename, wuxia_signal, severity, consumed_post_id, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8)",
        params![
            source,
            event_kind,
            circuit,
            outpost_node_id,
            codename,
            wuxia_signal,
            severity,
            created_at
        ],
    )?;
    Ok(true)
}

fn is_node_online(node: &ProbeNode) -> bool {
    if let Some(false) = node.online {
        return false;
    }
    if node.metrics.is_none() {
        return false;
    }
    if let Some(ago) = node.last_seen_ago {
        if ago > 600 {
            return false;
        }
    }
    true
}

fn is_node_heavy(node: &ProbeNode) -> bool {
    let Some(ref m) = node.metrics else {
        return false;
    };
    if m.cpu.unwrap_or(0.0) >= 85.0 {
        return true;
    }
    if let (Some(used), Some(total)) = (m.mem_used, m.mem_total) {
        if total > 0 && (used as f64 / total as f64) >= 0.90 {
            return true;
        }
    }
    false
}

/// Maps Komari monitor group + country code onto the five classical wuxia circuits ("一京五道").
pub fn map_circuit(group: &str, country: &str) -> &'static str {
    let c = country.trim().to_ascii_uppercase();
    if group.eq_ignore_ascii_case("IN") || c == "CN" {
        return "京畿九坊";
    }
    match c.as_str() {
        "HK" | "TW" | "SG" | "JP" | "KR" | "PH" | "ID" => "东海泊道",
        "DE" | "NL" | "GB" | "FR" | "FI" | "SE" | "CH" | "AT" | "IE" | "ES" | "GR" | "RO"
        | "BG" | "UA" | "MD" | "MK" | "TR" => "西域商道",
        "US" | "CA" | "BR" => "关外朔漠",
        _ => "南疆瘴道",
    }
}

fn classical_tenure_phrase(uptime_secs: i64) -> String {
    let days = uptime_secs / 86_400;
    if days >= 365 {
        "守此暗线逾年".to_string()
    } else if days >= 180 {
        "守了半年有余".to_string()
    } else if days >= 60 {
        "守了数月光景".to_string()
    } else if days >= 10 {
        "守了旬月".to_string()
    } else {
        "守此暗线未久".to_string()
    }
}

fn assign_codename(node_id: i64, circuit: &str, used: &mut HashSet<String>) -> (String, String) {
    let (prefixes, nouns): (&[&str], &[&str]) = match circuit {
        "京畿九坊" => (
            &[
                "听雨", "青瓦", "旧槐", "沉香", "东篱", "南巷", "西廊", "墨池", "古井", "素瓷",
            ],
            &["茶铺", "药栈", "当铺", "车行", "米号", "纸坊"],
        ),
        "东海泊道" => (
            &[
                "白鹭", "听潮", "咸水", "断帆", "青礁", "晚渡", "松涛", "薄雾", "孤篷", "苇岸",
            ],
            &["盐号", "船行", "渔棚", "货栈", "泊口", "竹埠"],
        ),
        "西域商道" => (
            &[
                "沉铁", "黄沙", "断铃", "灰石", "孤烟", "胡杨", "赤泥", "玄驹", "寒星", "石泉",
            ],
            &["驼栈", "铁铺", "毡房", "马帮", "皮货铺", "关驿"],
        ),
        "关外朔漠" => (
            &[
                "朔风", "白草", "黑榆", "冻河", "碎雪", "残烽", "孤狼", "青石", "北风", "荒坡",
            ],
            &["边驿", "烽铺", "草料场", "酒肆", "木栅", "哨棚"],
        ),
        _ => (
            &[
                "苦竹", "赤樟", "瘴烟", "野藤", "乌溪", "湿苔", "冷泉", "青螺", "老榕", "幽谷",
            ],
            &["药堂", "渡棚", "竹栈", "茶驿", "炭窑", "山舍"],
        ),
    };
    const KEEPERS: &[&str] = &[
        "守桩人字迹偏左，极少多言",
        "历来只用松烟墨，回执不过十字",
        "惯在寅时投笺，从不露面",
        "掌柜左耳微聋，只认暗号不认脸",
        "每封密报必折作三折，角上留指甲印",
        "账房老手，落款常省去末笔",
        "口音含混，唯独对府里旧符极熟",
        "性子极稳，雨雪夜从未误过一程",
    ];
    const SUFFIXES: &[&str] = &["甲", "乙", "丙", "丁", "戊", "己", "庚", "辛"];

    let mut h = Sha256::new();
    h.update(format!("qz-outpost:{node_id}:{circuit}").as_bytes());
    let d = h.finalize();
    let i1 = d[0] as usize % prefixes.len();
    let i2 = d[1] as usize % nouns.len();
    let i3 = d[2] as usize % KEEPERS.len();
    let base = format!("{}{}", prefixes[i1], nouns[i2]);
    let mut name = base.clone();
    if !used.insert(name.clone()) {
        for suf in SUFFIXES {
            let cand = format!("{base}{suf}号");
            if used.insert(cand.clone()) {
                name = cand;
                break;
            }
        }
        if name == base {
            name = format!("{base}暗字");
            used.insert(name.clone());
        }
    }
    (name, KEEPERS[i3].to_string())
}
