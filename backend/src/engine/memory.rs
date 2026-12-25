use crate::adapters::embedding::{
    cosine_similarity, decode_vector_compat, encode_vector_f32, EmbeddingAdapter,
};
use crate::adapters::llm::{ChatMessage, LlmAdapter};
use crate::db::DbPool;
use crate::engine::config_store::ConfigStore;
use crate::engine::cost_monitor::CostMonitor;
use crate::engine::narrative::{NarrativePlanner, NarrativeState};
use crate::models::{row_to_memory, Memory, MemoryHit, Post};
use crate::utils::{json_dumps, json_loads_or, parse_iso, token_overlap_score, utcnow, utcnow_iso};
use anyhow::Result;
use chrono::Duration;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration as StdDuration, Instant};
use tracing::warn;

const DEFAULT_SEARCH_CANDIDATE_LIMIT: usize = 200;
const DEFAULT_RECENT_CANDIDATES: usize = 80;
const DEFAULT_CORE_CANDIDATES: usize = 40;
const ARTICLE_MEMORY_SNIPPET_LIMIT: usize = 48;

fn level_weight(level: &str) -> f64 {
    match level {
        "L0" => 4.0,
        "L1" => 3.0,
        "L2" => 2.0,
        "L3" => 1.0,
        _ => 1.0,
    }
}

fn source_weight(source: &str) -> f64 {
    match source {
        "hand_written" => 3.0,
        "reflection" => 2.5,
        "auto_summary" => 2.0,
        "article" => 1.5,
        "import" => 1.0,
        _ => 1.0,
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct MemoryCreateInput {
    pub persona_id: i64,
    #[serde(default = "default_level")]
    pub level: String,
    pub content: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default = "default_source")]
    pub source: String,
    #[serde(default = "default_weight")]
    pub weight: f64,
    #[serde(default)]
    pub time_range_start: Option<String>,
    #[serde(default)]
    pub time_range_end: Option<String>,
    #[serde(default = "default_review")]
    pub review_status: String,
    #[serde(default = "default_decay")]
    pub decay_strategy: String,
    #[serde(default)]
    pub is_core: bool,
}

fn default_level() -> String {
    "L0".to_string()
}
fn default_source() -> String {
    "hand_written".to_string()
}
fn default_weight() -> f64 {
    1.0
}
fn default_review() -> String {
    "unreviewed".to_string()
}
fn default_decay() -> String {
    "standard".to_string()
}

#[derive(Debug, Clone, Default)]
struct CoherenceCache {
    scores: HashMap<i64, (f64, Instant)>,
}

#[derive(Clone)]
pub struct MemoryEngine {
    pool: DbPool,
    config: ConfigStore,
    embedding: EmbeddingAdapter,
    llm: LlmAdapter,
    cost: CostMonitor,
    coherence_cache: Arc<Mutex<CoherenceCache>>,
    disable_thinking_default: bool,
}

impl MemoryEngine {
    pub fn new(
        pool: DbPool,
        config: ConfigStore,
        embedding: EmbeddingAdapter,
        llm: LlmAdapter,
        cost: CostMonitor,
        disable_thinking_default: bool,
    ) -> Self {
        Self {
            pool,
            config,
            embedding,
            llm,
            cost,
            coherence_cache: Arc::new(Mutex::new(CoherenceCache::default())),
            disable_thinking_default,
        }
    }

    pub fn invalidate_coherence_cache(&self) {
        if let Ok(mut guard) = self.coherence_cache.lock() {
            guard.scores.clear();
        }
    }

    pub async fn create_memory(&self, input: &MemoryCreateInput) -> Result<Memory> {
        let valid_level = match input.level.as_str() {
            "L0" | "L1" | "L2" | "L3" => input.level.as_str(),
            _ => "L2",
        };
        let valid_source = match input.source.as_str() {
            "hand_written" | "auto_summary" | "article" | "reflection" | "import" => {
                input.source.as_str()
            }
            _ => "auto_summary",
        };
        let valid_review = match input.review_status.as_str() {
            "unreviewed" | "reviewed" | "promoted" => input.review_status.as_str(),
            _ => "unreviewed",
        };
        let now = utcnow_iso();
        let id = {
            let conn = self.pool.get()?;
            conn.execute(
                "INSERT INTO memories (persona_id, level, content, summary, tags, source, weight, time_range_start, time_range_end, review_status, decay_strategy, is_core, created_at, last_accessed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, NULL)",
                params![
                    input.persona_id,
                    valid_level,
                    input.content,
                    input.summary,
                    json_dumps(&input.tags),
                    valid_source,
                    input.weight,
                    input.time_range_start,
                    input.time_range_end,
                    valid_review,
                    input.decay_strategy,
                    if input.is_core { 1i64 } else { 0i64 },
                    now,
                ],
            )?;
            conn.last_insert_rowid()
        };
        let _ = self.embed_and_store(id, &input.content).await;
        self.invalidate_coherence_cache();
        let conn = self.pool.get()?;
        Ok(conn.query_row(
            "SELECT * FROM memories WHERE id = ?1",
            params![id],
            row_to_memory,
        )?)
    }

    pub async fn embed_and_store(&self, memory_id: i64, text: &str) -> Result<bool> {
        let base_url = self.embedding_cfg("base_url");
        let api_key = self.embedding_cfg("api_key");
        let model_id = self.embedding_cfg("model_id");
        let dims = self
            .config
            .get("embedding.dimensions", "1536")
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .unwrap_or(1536);

        let vecs = match self
            .embedding
            .embed(&base_url, &api_key, &model_id, &[text.to_string()], dims)
            .await
        {
            Ok(v) => v,
            Err(err) => {
                warn!("embedding unavailable for memory {memory_id}: {err}");
                return Ok(false);
            }
        };
        let Some(vec) = vecs.first() else {
            return Ok(false);
        };
        let blob = encode_vector_f32(vec);
        let conn = self.pool.get()?;
        conn.execute(
            "INSERT INTO memory_vectors (memory_id, embedding) VALUES (?1, ?2)
             ON CONFLICT(memory_id) DO UPDATE SET embedding = excluded.embedding",
            params![memory_id, blob],
        )?;
        Ok(true)
    }

    fn embedding_cfg(&self, field: &str) -> String {
        let primary = self
            .config
            .get(&format!("embedding.{field}"), "")
            .unwrap_or_default();
        if !primary.trim().is_empty() {
            return primary;
        }
        self.config
            .get(&format!("llm.{field}"), "")
            .unwrap_or_default()
    }

    pub async fn search(
        &self,
        query: &str,
        persona_id: i64,
        top_k: usize,
        level_filter: Option<&[String]>,
        exclude_memory_ids: &[i64],
    ) -> Vec<MemoryHit> {
        let candidates = self.candidate_memories(persona_id, level_filter, exclude_memory_ids);
        if candidates.is_empty() {
            return vec![];
        }

        let base_url = self.embedding_cfg("base_url");
        let api_key = self.embedding_cfg("api_key");
        let model_id = self.embedding_cfg("model_id");
        let dims = self
            .config
            .get("embedding.dimensions", "1536")
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .unwrap_or(1536);

        let hits = match self
            .embedding
            .embed(&base_url, &api_key, &model_id, &[query.to_string()], dims)
            .await
        {
            Ok(vecs) if !vecs.is_empty() => {
                let qvec = &vecs[0];
                let ids: Vec<i64> = candidates.iter().map(|m| m.id).collect();
                let vec_map = self.load_memory_vectors(&ids);
                let mut results: Vec<MemoryHit> = candidates
                    .iter()
                    .map(|m| {
                        let sim = vec_map
                            .get(&m.id)
                            .and_then(|v| cosine_similarity(qvec, v))
                            .unwrap_or_else(|| {
                                token_overlap_score(query, &format!("{} {}", m.content, m.summary))
                            });
                        let weighted = sim * score_multiplier(m);
                        MemoryHit {
                            id: m.id,
                            level: m.level.clone(),
                            similarity: round4(sim),
                            weighted_score: round4(weighted),
                            content: m.content.clone(),
                            summary: m.summary.clone(),
                        }
                    })
                    .collect();
                results.sort_by(|a, b| {
                    b.weighted_score
                        .partial_cmp(&a.weighted_score)
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
                results.truncate(top_k);
                results
            }
            _ => self.search_fallback_keyword(query, &candidates, top_k),
        };

        // FIX: update last_accessed_at for retrieved memories.
        if !hits.is_empty() {
            let now = utcnow_iso();
            if let Ok(conn) = self.pool.get() {
                for h in &hits {
                    let _ = conn.execute(
                        "UPDATE memories SET last_accessed_at = ?2 WHERE id = ?1",
                        params![h.id, now],
                    );
                }
            }
        }
        hits
    }

    pub fn search_fallback_keyword(
        &self,
        query: &str,
        candidates: &[Memory],
        top_k: usize,
    ) -> Vec<MemoryHit> {
        if query.trim().is_empty() {
            return vec![];
        }
        let mut hits: Vec<MemoryHit> = candidates
            .iter()
            .filter_map(|m| {
                let text = format!("{} {}", m.content, m.summary);
                let overlap = token_overlap_score(query, &text);
                if overlap <= 0.0 {
                    return None;
                }
                let weighted = overlap * score_multiplier(m);
                Some(MemoryHit {
                    id: m.id,
                    level: m.level.clone(),
                    similarity: round4(overlap),
                    weighted_score: round4(weighted),
                    content: m.content.clone(),
                    summary: m.summary.clone(),
                })
            })
            .collect();
        hits.sort_by(|a, b| {
            b.weighted_score
                .partial_cmp(&a.weighted_score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        hits.truncate(top_k);
        hits
    }

    pub fn candidate_memories(
        &self,
        persona_id: i64,
        level_filter: Option<&[String]>,
        exclude_ids: &[i64],
    ) -> Vec<Memory> {
        let Ok(conn) = self.pool.get() else {
            return vec![];
        };
        let excluded: HashSet<i64> = exclude_ids.iter().copied().collect();
        let level_set: Option<HashSet<&str>> =
            level_filter.map(|lv| lv.iter().map(String::as_str).collect());

        let mut stmt = match conn.prepare(
            "SELECT * FROM memories WHERE persona_id = ?1 ORDER BY is_core DESC, weight DESC, created_at DESC, id DESC",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        let all: Vec<Memory> = stmt
            .query_map(params![persona_id], row_to_memory)
            .ok()
            .map(|it| {
                it.filter_map(|r| r.ok())
                    .filter(|m| !excluded.contains(&m.id))
                    .filter(|m| {
                        level_set
                            .as_ref()
                            .map(|ls| ls.contains(m.level.as_str()))
                            .unwrap_or(true)
                    })
                    .collect()
            })
            .unwrap_or_default();

        let mut selected: Vec<Memory> = Vec::new();
        let mut seen = HashSet::new();

        // Core / L0 / L1 first.
        for m in &all {
            if selected.len() >= DEFAULT_CORE_CANDIDATES {
                break;
            }
            if (m.is_core || m.level == "L0" || m.level == "L1") && seen.insert(m.id) {
                selected.push(m.clone());
            }
        }
        // Recent next.
        let mut recent = all.clone();
        recent.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        let mut recent_taken = 0;
        for m in &recent {
            if selected.len() >= DEFAULT_SEARCH_CANDIDATE_LIMIT
                || recent_taken >= DEFAULT_RECENT_CANDIDATES
            {
                break;
            }
            if seen.insert(m.id) {
                selected.push(m.clone());
                recent_taken += 1;
            }
        }
        // Fill remaining by weight.
        for m in all {
            if selected.len() >= DEFAULT_SEARCH_CANDIDATE_LIMIT {
                break;
            }
            if seen.insert(m.id) {
                selected.push(m);
            }
        }
        selected
    }

    fn load_memory_vectors(&self, ids: &[i64]) -> HashMap<i64, Vec<f32>> {
        let mut map = HashMap::new();
        if ids.is_empty() {
            return map;
        }
        let Ok(conn) = self.pool.get() else {
            return map;
        };
        let placeholders = std::iter::repeat_n("?", ids.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT memory_id, embedding FROM memory_vectors WHERE memory_id IN ({placeholders})"
        );
        if let Ok(mut stmt) = conn.prepare(&sql) {
            let params_iter = rusqlite::params_from_iter(ids.iter());
            if let Ok(rows) = stmt.query_map(params_iter, |r| {
                let id: i64 = r.get(0)?;
                let val = decode_vector_compat(r.get_ref(1)?);
                Ok((id, val))
            }) {
                for row in rows.flatten() {
                    if !row.1.is_empty() {
                        map.insert(row.0, row.1);
                    }
                }
            }
        }
        map
    }

    /// FIX: Respects `decay_strategy == "never"` AND `is_core == true`!
    /// Uses gentler floor (0.25 for L2) so dormant periods do not collapse all article weights to 0.05.
    pub fn decay_memories(&self) -> Result<usize> {
        let conn = self.pool.get()?;
        let mut stmt = conn.prepare("SELECT * FROM memories")?;
        let rows: Vec<Memory> = stmt
            .query_map([], row_to_memory)?
            .filter_map(|r| r.ok())
            .collect();
        drop(stmt);

        let now = utcnow();
        let mut affected = 0usize;
        for m in rows {
            if m.is_core || m.decay_strategy.eq_ignore_ascii_case("never") {
                continue;
            }
            let created = parse_iso(&m.created_at).unwrap_or(now);
            let age_days = (now - created).num_days();
            match m.level.as_str() {
                "L3" => {
                    if age_days > 60 {
                        conn.execute(
                            "DELETE FROM memory_vectors WHERE memory_id = ?1",
                            params![m.id],
                        )?;
                        conn.execute("DELETE FROM memories WHERE id = ?1", params![m.id])?;
                        affected += 1;
                    } else if age_days > 30 {
                        let new_w = (m.weight * 0.5).max(0.05);
                        if (new_w - m.weight).abs() > 1e-6 {
                            conn.execute(
                                "UPDATE memories SET weight = ?2 WHERE id = ?1",
                                params![m.id, new_w],
                            )?;
                            affected += 1;
                        }
                    }
                }
                "L2" if age_days > 90 => {
                    let new_w = (m.weight * 0.95).max(0.25);
                    if (new_w - m.weight).abs() > 1e-6 {
                        conn.execute(
                            "UPDATE memories SET weight = ?2 WHERE id = ?1",
                            params![m.id, new_w],
                        )?;
                        affected += 1;
                    }
                }
                "L1" if age_days > 365 => {
                    let new_w = (m.weight * 0.95).max(0.35);
                    if (new_w - m.weight).abs() > 1e-6 {
                        conn.execute(
                            "UPDATE memories SET weight = ?2 WHERE id = ?1",
                            params![m.id, new_w],
                        )?;
                        affected += 1;
                    }
                }
                _ => {}
            }
        }
        if affected > 0 {
            self.invalidate_coherence_cache();
        }
        Ok(affected)
    }

    /// FIX: Safe for thinking/reasoning models!
    /// - Uses max_tokens=1200 (instead of 180 which caused 19/22 empty L1 reflections in prod!)
    /// - Passes disable_thinking when enabled
    /// - Records cost with call_type="reflection"
    /// - Rejects empty or severely truncated responses instead of persisting garbage L1 memories.
    pub async fn run_reflection(&self, persona_id: i64) -> Result<Option<Memory>> {
        let (persona_name, recent_items) = {
            let conn = self.pool.get()?;
            let pname: String = conn
                .query_row(
                    "SELECT name FROM personas WHERE id = ?1",
                    params![persona_id],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or_else(|| "default".to_string());
            let mut stmt = conn.prepare(
                "SELECT * FROM memories WHERE persona_id = ?1 AND level = 'L2' ORDER BY created_at DESC LIMIT 60",
            )?;
            let cutoff = utcnow() - Duration::days(30);
            let rows: Vec<Memory> = stmt
                .query_map(params![persona_id], row_to_memory)?
                .filter_map(|r| r.ok())
                .filter(|m| {
                    parse_iso(&m.created_at)
                        .map(|t| t >= cutoff)
                        .unwrap_or(false)
                })
                .take(12)
                .collect();
            (pname, rows)
        };

        if recent_items.is_empty() {
            return Ok(None);
        }

        let prompt = recent_items
            .iter()
            .map(|m| {
                let txt = if m.summary.trim().is_empty() {
                    m.content.chars().take(80).collect::<String>()
                } else {
                    m.summary.clone()
                };
                format!("- {txt}")
            })
            .collect::<Vec<_>>()
            .join("\n");

        let base_url = self.config.get("llm.base_url", "")?;
        let api_key = self.config.get("llm.api_key", "")?;
        let model_id = self.config.get("llm.model_id", "")?;
        let disable_thinking = self
            .config
            .get_bool("llm.disable_thinking", self.disable_thinking_default);

        let messages = vec![
            ChatMessage {
                role: "system".to_string(),
                content: format!(
                    "你在为人格 {persona_name} 总结阶段性记忆。只输出摘要正文，不要解释思考过程。"
                ),
            },
            ChatMessage {
                role: "user".to_string(),
                content: format!("请把这些近 30 天记忆压缩成 120 字内阶段摘要：\n{prompt}"),
            },
        ];

        let (content, usage, latency) = self
            .llm
            .chat(
                &base_url,
                &api_key,
                &model_id,
                &messages,
                0.3,
                1200,
                disable_thinking,
            )
            .await?;

        let _ = self.cost.record(
            None,
            "reflection",
            &model_id,
            usage.prompt_tokens,
            usage.completion_tokens,
            latency,
        );

        let trimmed = content.trim();
        if trimmed.is_empty() {
            warn!(
                "reflection produced empty content persona_id={persona_id} finish_reason={} has_reasoning={}",
                usage.finish_reason, usage.has_reasoning_content
            );
            return Ok(None);
        }
        if matches!(usage.finish_reason.as_str(), "length" | "max_tokens")
            && trimmed.chars().count() < 20
        {
            warn!("reflection output truncated too short persona_id={persona_id}, skipping insert");
            return Ok(None);
        }

        let input = MemoryCreateInput {
            persona_id,
            level: "L1".to_string(),
            content: trimmed.to_string(),
            summary: trimmed.chars().take(120).collect(),
            tags: vec!["reflection".to_string()],
            source: "reflection".to_string(),
            weight: 1.0,
            time_range_start: None,
            time_range_end: None,
            review_status: "unreviewed".to_string(),
            decay_strategy: "standard".to_string(),
            is_core: false,
        };
        Ok(Some(self.create_memory(&input).await?))
    }

    pub fn promote(&self, memory_id: i64) -> Result<Option<Memory>> {
        let conn = self.pool.get()?;
        let Some(mem) = conn
            .query_row(
                "SELECT * FROM memories WHERE id = ?1",
                params![memory_id],
                row_to_memory,
            )
            .optional()?
        else {
            return Ok(None);
        };
        let next_level = match mem.level.as_str() {
            "L2" => Some("L1"),
            "L1" => Some("L0"),
            _ => None,
        };
        if let Some(nl) = next_level {
            conn.execute(
                "UPDATE memories SET level = ?2, review_status = 'promoted' WHERE id = ?1",
                params![memory_id, nl],
            )?;
            self.invalidate_coherence_cache();
        }
        Ok(conn
            .query_row(
                "SELECT * FROM memories WHERE id = ?1",
                params![memory_id],
                row_to_memory,
            )
            .optional()?)
    }

    /// FIX: Local cached coherence score computed purely from stored SQLite vectors —
    /// ZERO external Embedding API calls when opening Dashboard!
    pub fn calculate_coherence_score(&self, persona_id: i64) -> f64 {
        if let Ok(guard) = self.coherence_cache.lock() {
            if let Some(&(score, cached_at)) = guard.scores.get(&persona_id) {
                if cached_at.elapsed() < StdDuration::from_secs(900) {
                    return score;
                }
            }
        }
        let candidates = self.candidate_memories(persona_id, None, &[]);
        let ids: Vec<i64> = candidates.iter().take(24).map(|m| m.id).collect();
        let vec_map = self.load_memory_vectors(&ids);
        let vecs: Vec<&Vec<f32>> = ids.iter().filter_map(|id| vec_map.get(id)).collect();

        let score = if vecs.len() <= 1 {
            82.0
        } else {
            let mut sims = Vec::new();
            for i in 0..vecs.len() {
                for j in (i + 1)..vecs.len() {
                    if let Some(s) = cosine_similarity(vecs[i], vecs[j]) {
                        sims.push(s);
                    }
                }
            }
            if sims.is_empty() {
                82.0
            } else {
                let mean = sims.iter().sum::<f64>() / sims.len() as f64;
                let var = sims.iter().map(|s| (s - mean).powi(2)).sum::<f64>() / sims.len() as f64;
                let raw = 100.0 - (var * 100.0).min(50.0);
                (raw.clamp(0.0, 100.0) * 100.0).round() / 100.0
            }
        };

        if let Ok(mut guard) = self.coherence_cache.lock() {
            guard.scores.insert(persona_id, (score, Instant::now()));
        }
        score
    }

    pub async fn create_from_article(
        &self,
        post: &Post,
        persona_id: i64,
        narrative_meta: Option<&Value>,
    ) -> Result<Memory> {
        let content = build_article_memory_content(post, narrative_meta);
        let summary: String = if post.summary.trim().is_empty() {
            post.title.chars().take(180).collect()
        } else {
            post.summary.chars().take(180).collect()
        };
        let mut tags = vec!["article".to_string(), format!("post:{}", post.id)];
        if let Some(meta) = narrative_meta {
            if let Some(tone) = meta.get("relation_tone").and_then(Value::as_str) {
                if !tone.is_empty() {
                    tags.push(format!("tone:{tone}"));
                }
            }
            if let Some(bucket) = meta.get("scene_bucket").and_then(Value::as_str) {
                if !bucket.is_empty() {
                    tags.push(format!("bucket:{bucket}"));
                }
            }
        }
        let input = MemoryCreateInput {
            persona_id,
            level: "L2".to_string(),
            content,
            summary,
            tags,
            source: "article".to_string(),
            weight: 1.0,
            time_range_start: None,
            time_range_end: None,
            review_status: "unreviewed".to_string(),
            decay_strategy: "standard".to_string(),
            is_core: false,
        };
        self.create_memory(&input).await
    }

    /// Stores structured plot facts (event, location, object, characters, thread progress) instead of sliced opening/closing text.
    pub async fn create_from_extracted_fact(
        &self,
        post: &Post,
        persona_id: i64,
        fact: &crate::engine::story_ledger::ExtractedFact,
        form_id: &str,
    ) -> Result<Memory> {
        let mut parts = vec![
            format!("《{}》", post.title),
            format!("事件：{}", fact.what_happened.trim()),
        ];
        if !fact.location.trim().is_empty() {
            parts.push(format!("地点：{}", fact.location.trim()));
        }
        if !fact.core_object.trim().is_empty() {
            parts.push(format!("物件：{}", fact.core_object.trim()));
        }
        if !fact.characters.is_empty() {
            parts.push(format!("人物：{}", fact.characters.join("、")));
        }
        if !fact.thread_progress.trim().is_empty() {
            parts.push(format!("伏笔进展：{}", fact.thread_progress.trim()));
        }
        let content = parts.join("\n");
        let summary: String = format!(
            "《{}》：{}",
            post.title,
            fact.what_happened
                .trim()
                .chars()
                .take(120)
                .collect::<String>()
        );
        let mut tags = vec![
            "article".to_string(),
            "fact".to_string(),
            format!("post:{}", post.id),
            format!("form:{form_id}"),
        ];
        if let Some(tid) = fact.thread_id.as_deref().filter(|s| !s.trim().is_empty()) {
            tags.push(format!("thread:{tid}"));
        }
        let input = MemoryCreateInput {
            persona_id,
            level: "L2".to_string(),
            content,
            summary,
            tags,
            source: "article".to_string(),
            weight: 1.15,
            time_range_start: None,
            time_range_end: None,
            review_status: "reviewed".to_string(),
            decay_strategy: "standard".to_string(),
            is_core: false,
        };
        self.create_memory(&input).await
    }

    pub async fn upsert_worldline_memory(
        &self,
        persona_id: i64,
        state: &NarrativeState,
    ) -> Result<Memory> {
        let content = NarrativePlanner::format_worldline_memory_content(state);
        let summary = NarrativePlanner::format_worldline_memory_summary(state);
        let tags = vec![
            "worldline".to_string(),
            "关系状态".to_string(),
            "长线".to_string(),
        ];

        let existing_id: Option<i64> = {
            let conn = self.pool.get()?;
            let mut stmt = conn.prepare(
                "SELECT id, tags FROM memories WHERE persona_id = ?1 AND level = 'L1' ORDER BY id DESC LIMIT 40",
            )?;
            let found = stmt
                .query_map(params![persona_id], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                })?
                .filter_map(|r| r.ok())
                .find(|(_, tags_str)| {
                    json_loads_or::<Vec<String>>(tags_str, vec![])
                        .iter()
                        .any(|t| t == "worldline")
                })
                .map(|(id, _)| id);
            found
        };

        if let Some(id) = existing_id {
            let now = utcnow_iso();
            {
                let conn = self.pool.get()?;
                conn.execute(
                    "UPDATE memories SET content = ?2, summary = ?3, tags = ?4, source = 'auto_summary', weight = 2.2, decay_strategy = 'never', last_accessed_at = ?5 WHERE id = ?1",
                    params![id, content, summary, json_dumps(&tags), now],
                )?;
            }
            let _ = self.embed_and_store(id, &content).await;
            self.invalidate_coherence_cache();
            let conn = self.pool.get()?;
            Ok(conn.query_row(
                "SELECT * FROM memories WHERE id = ?1",
                params![id],
                row_to_memory,
            )?)
        } else {
            let input = MemoryCreateInput {
                persona_id,
                level: "L1".to_string(),
                content,
                summary,
                tags,
                source: "auto_summary".to_string(),
                weight: 2.2,
                time_range_start: None,
                time_range_end: None,
                review_status: "reviewed".to_string(),
                decay_strategy: "never".to_string(),
                is_core: false,
            };
            self.create_memory(&input).await
        }
    }

    pub fn recent_article_memory_ids(&self, persona_id: i64, limit: usize, hours: i64) -> Vec<i64> {
        let Ok(conn) = self.pool.get() else {
            return vec![];
        };
        let mut stmt = match conn.prepare(
            "SELECT id, created_at FROM memories WHERE persona_id = ?1 AND source = 'article' ORDER BY created_at DESC, id DESC LIMIT 50",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        let now = utcnow();
        let mut out = Vec::new();
        if let Ok(rows) = stmt.query_map(params![persona_id], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        }) {
            for (idx, item) in rows.flatten().enumerate() {
                let age_hours = parse_iso(&item.1)
                    .map(|dt| (now - dt).num_seconds() as f64 / 3600.0)
                    .unwrap_or(999.0);
                if idx < limit || age_hours <= hours as f64 {
                    out.push(item.0);
                }
            }
        }
        out
    }

    pub fn stats(&self) -> Result<Value> {
        let conn = self.pool.get()?;
        let mut stmt =
            conn.prepare("SELECT level, COUNT(*) FROM memories GROUP BY level ORDER BY level ASC")?;
        let mut levels = serde_json::Map::new();
        let mut total = 0i64;
        for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
            let (lvl, cnt) = row?;
            levels.insert(lvl, json!(cnt));
            total += cnt;
        }
        Ok(json!({ "levels": levels, "total": total }))
    }
}

fn score_multiplier(memory: &Memory) -> f64 {
    let created = parse_iso(&memory.created_at).unwrap_or_else(utcnow);
    let age_days = (utcnow() - created).num_days().max(0) as f64;
    let time_decay = if memory.is_core || memory.decay_strategy.eq_ignore_ascii_case("never") {
        1.0
    } else {
        let half_life = if memory.level == "L0" { 180.0 } else { 90.0 };
        (-age_days / half_life).exp()
    };
    level_weight(&memory.level)
        * time_decay
        * source_weight(&memory.source)
        * memory.weight.max(0.05)
}

fn build_article_memory_content(post: &Post, narrative_meta: Option<&Value>) -> String {
    let lines: Vec<&str> = post
        .content_markdown
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    let fallback = if post.summary.trim().is_empty() {
        &post.title
    } else {
        &post.summary
    };
    let opening: String = lines
        .first()
        .copied()
        .unwrap_or(fallback)
        .chars()
        .take(ARTICLE_MEMORY_SNIPPET_LIMIT)
        .collect();
    let closing: String = lines
        .last()
        .copied()
        .unwrap_or(&opening)
        .chars()
        .take(ARTICLE_MEMORY_SNIPPET_LIMIT)
        .collect();
    let body = lines.join("\n");
    let avoid_candidates = [
        "廊下", "剑柄", "剑穗", "窗纸", "檐角", "微雪", "残月", "药碗", "灯影", "袖中", "渡口",
        "驿站", "马厩", "西厢",
    ];
    let avoid: Vec<&str> = avoid_candidates
        .iter()
        .copied()
        .filter(|tok| body.contains(*tok))
        .take(5)
        .collect();

    let mut parts = vec![
        format!("标题：{}", post.title),
        format!(
            "发布时间：{}",
            post.published_at.as_deref().unwrap_or(&post.created_at)
        ),
        format!("摘要：{}", fallback.chars().take(180).collect::<String>()),
        format!("开场动作：{opening}"),
        format!("收束状态：{closing}"),
    ];
    if let Some(meta) = narrative_meta {
        if let Some(tone) = meta.get("relation_tone").and_then(Value::as_str) {
            if !tone.is_empty() {
                parts.push(format!("关系主音：{tone}"));
            }
        }
        if let Some(bucket) = meta.get("scene_bucket").and_then(Value::as_str) {
            if !bucket.is_empty() {
                parts.push(format!("场景大类：{bucket}"));
            }
        }
        let year_label = meta
            .get("world_year_label")
            .and_then(Value::as_str)
            .unwrap_or("");
        let phase_name = meta.get("phase_name").and_then(Value::as_str).unwrap_or("");
        let combined = format!("{year_label} {phase_name}").trim().to_string();
        if !combined.is_empty() {
            parts.push(format!("世界线：{combined}"));
        }
    }
    if !avoid.is_empty() {
        parts.push(format!("禁用下篇复用的意象：{}", avoid.join("、")));
    }
    parts
        .push("用途：用于保持长期叙事连续性，但新稿不得直接复写上述场景、动作或措辞。".to_string());
    parts.join("\n")
}

fn round4(v: f64) -> f64 {
    (v * 10000.0).round() / 10000.0
}
