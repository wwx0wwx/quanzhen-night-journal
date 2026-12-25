use crate::adapters::embedding::{
    cosine_similarity, decode_vector_compat, encode_vector_f32, EmbeddingAdapter,
};
use crate::db::DbPool;
use crate::engine::config_store::ConfigStore;
use crate::engine::narrative::NarrativePlanner;
use crate::engine::story_ledger::find_form;
use crate::models::{row_to_post, Post};
use crate::utils::{extract_title, json_loads_or, normalize_title, token_overlap_score};
use anyhow::Result;
use regex::Regex;
use rusqlite::params;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::OnceLock;
use tracing::warn;

const FIRST_PERSON_MARKERS: &[&str] = &["我", "属下", "在下", "末将", "卑职", "小人", "奴婢"];
const SECOND_PERSON_MARKERS: &[&str] = &["你", "您"];
const DEFAULT_OPENING_SIM_THRESHOLD: f64 = 0.85;
const OPENING_LOOKBACK_POSTS: usize = 30;

/// High-frequency AI cliché ticks observed across the 97-post Quanzhen corpus.
const WUXIA_CLICHE_PHRASES: &[&str] = &[
    "灯焰跳了一下",
    "灯火跳了一下",
    "微不可察地",
    "微不可察",
    "袖中攥紧",
    "在袖里攥紧",
    "袖里的手指",
    "指甲抵进掌心",
    "咯吱一声",
    "眉梢动了一下",
    "眉间那道",
    "像什么似的",
    "筛出一片",
    "一点钝痛",
    "点到为止",
    "没有接话",
    "没接话",
    "垂眼",
    "不动声色",
    "半步之后",
    "停了半息",
    "迟了半拍",
    "慢慢收拢",
];

/// Modern tech/server/tool terms strictly forbidden when `qa.zero_modern_words` is active
/// (and always forbidden inside `outpost_sensor` translations).
const MODERN_FORBIDDEN_WORDS: &[&str] = &[
    "vps",
    "cpu",
    "gpu",
    "ram",
    "http",
    "https",
    "api",
    "ssh",
    "docker",
    "linux",
    "debian",
    "ubuntu",
    "服务器",
    "探针",
    "节点",
    "带宽",
    "机房",
    "内存",
    "硬盘",
    "网卡",
    "延迟",
    "告警",
    "数据库",
    "脚本",
    "代码",
    "在线率",
    "端口",
    "扳手",
    "螺丝刀",
    "手电筒",
    "手机",
    "电脑",
    "塑料",
    "混凝土",
    "柏油路",
];

pub fn check_modern_words(content: &str) -> (bool, Vec<String>) {
    let lower = content.to_ascii_lowercase();
    let mut hits = Vec::new();
    for &term in MODERN_FORBIDDEN_WORDS {
        if term.is_ascii() {
            // Word-boundary match for short ASCII tokens so words like "capital" never trip "api".
            let pattern = format!(r"(?i)\b{}\b", regex::escape(term));
            if let Ok(re) = Regex::new(&pattern) {
                if re.is_match(&lower) {
                    hits.push(term.to_string());
                }
            }
        } else if content.contains(term) {
            hits.push(term.to_string());
        }
    }
    (hits.is_empty(), hits)
}

#[derive(Clone)]
pub struct QaEngine {
    pool: DbPool,
    config: ConfigStore,
    embedding: EmbeddingAdapter,
}

impl QaEngine {
    pub fn new(pool: DbPool, config: ConfigStore, embedding: EmbeddingAdapter) -> Self {
        Self {
            pool,
            config,
            embedding,
        }
    }

    pub async fn check(&self, content: &str, persona_id: i64) -> Value {
        self.check_with_form(content, persona_id, None).await
    }

    pub async fn check_with_form(
        &self,
        content: &str,
        persona_id: i64,
        form_id: Option<&str>,
    ) -> Value {
        let length_ok = self.check_length_for_form(content, form_id);
        let forbidden_ok = self.check_forbidden(content);
        let template_ok = self.check_template_phrases(content);
        let language_ok = self.check_language(content);
        let (perspective_ok, perspective_reason) =
            self.check_perspective_for_form(content, form_id);
        let (format_ok, format_reason) = self.check_format(content);
        let (title_ok, title_reason, title_clash_id) = self.check_title_unique(content, persona_id);
        let (opening_ok, opening_reason, opening_clash_id, opening_score) =
            self.check_opening_fingerprint(content, persona_id);
        let (cliche_ok, cliche_hits, cliche_reason) = check_cliches(content);
        let zero_modern = self.config.get_bool("qa.zero_modern_words", false);
        let (modern_ok, modern_hits) = if zero_modern {
            check_modern_words(content)
        } else {
            (true, vec![])
        };
        let dup = self.check_duplicate(content, persona_id).await;
        let duplicate_ok = dup
            .get("duplicate_ok")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let duplicate_review_required = dup
            .get("duplicate_review_required")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let (integrity_ok, integrity_reason) = check_content_integrity(content);

        let mut risk_level = calculate_risk(
            length_ok,
            forbidden_ok && modern_ok,
            template_ok,
            language_ok,
            perspective_ok,
            format_ok && title_ok && opening_ok && cliche_ok,
            duplicate_ok,
            integrity_ok,
            duplicate_review_required,
        );
        if (!title_ok || !opening_ok || !cliche_ok) && risk_level == "low" {
            risk_level = "medium";
        }

        let passed = length_ok
            && forbidden_ok
            && modern_ok
            && template_ok
            && language_ok
            && perspective_ok
            && format_ok
            && title_ok
            && opening_ok
            && cliche_ok
            && integrity_ok
            && !duplicate_review_required;

        json!({
            "length_ok": length_ok,
            "forbidden_ok": forbidden_ok,
            "modern_ok": modern_ok,
            "modern_hits": modern_hits,
            "template_ok": template_ok,
            "language_ok": language_ok,
            "perspective_ok": perspective_ok,
            "perspective_reason": perspective_reason,
            "format_ok": format_ok,
            "format_reason": format_reason,
            "title_ok": title_ok,
            "title_reason": title_reason,
            "title_clash_post_id": title_clash_id,
            "opening_ok": opening_ok,
            "opening_reason": opening_reason,
            "opening_clash_post_id": opening_clash_id,
            "opening_score": opening_score,
            "cliche_ok": cliche_ok,
            "cliche_hits": cliche_hits,
            "cliche_reason": cliche_reason,
            "duplicate_ok": duplicate_ok,
            "duplicate_score": dup.get("duplicate_score").cloned().unwrap_or(Value::Null),
            "duplicate_post_id": dup.get("duplicate_post_id").cloned().unwrap_or(Value::Null),
            "duplicate_method": dup.get("duplicate_method").cloned().unwrap_or(Value::Null),
            "duplicate_reason": dup.get("duplicate_reason").cloned().unwrap_or(json!("")),
            "duplicate_review_required": duplicate_review_required,
            "integrity_ok": integrity_ok,
            "integrity_reason": integrity_reason,
            "risk_level": risk_level,
            "passed": passed,
        })
    }

    pub async fn index_post(&self, post_id: i64, content: &str) -> Result<bool> {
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
            .embed(&base_url, &api_key, &model_id, &[content.to_string()], dims)
            .await
        {
            Ok(v) => v,
            Err(err) => {
                warn!("post embedding failed for post_id={post_id}: {err}");
                return Ok(false);
            }
        };
        let Some(vec) = vecs.first() else {
            return Ok(false);
        };
        let blob = encode_vector_f32(vec);
        let conn = self.pool.get()?;
        conn.execute(
            "INSERT INTO post_vectors (post_id, embedding) VALUES (?1, ?2)
             ON CONFLICT(post_id) DO UPDATE SET embedding = excluded.embedding",
            params![post_id, blob],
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

    fn check_length_for_form(&self, content: &str, form_id: Option<&str>) -> bool {
        let cfg_min = self
            .config
            .get("qa.min_length", "900")
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .unwrap_or(900);
        let cfg_max = self
            .config
            .get("qa.max_length", "5000")
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .unwrap_or(5000);
        let (min_len, max_len) = match form_id {
            Some(fid) if !fid.trim().is_empty() => {
                let spec = find_form(fid);
                // Respect micro-form breathing room while honoring strict small test overrides (< 220).
                let eff_min = if cfg_min < spec.min_chars {
                    cfg_min
                } else {
                    spec.min_chars
                };
                let eff_max = spec.max_chars.max(cfg_max);
                (eff_min, eff_max)
            }
            _ => (cfg_min, cfg_max),
        };
        let len = content.trim().chars().count();
        min_len <= len && len <= max_len
    }

    fn check_title_unique(
        &self,
        content: &str,
        persona_id: i64,
    ) -> (bool, &'static str, Option<i64>) {
        let Some(first_line) = content.lines().map(str::trim).find(|l| !l.is_empty()) else {
            return (true, "", None);
        };
        if !first_line.starts_with("# ") {
            return (true, "", None);
        }
        let title = normalize_title(first_line, 64);
        if title.is_empty() {
            return (true, "", None);
        }
        let Ok(conn) = self.pool.get() else {
            return (true, "", None);
        };
        if let Ok(mut stmt) = conn.prepare(
            "SELECT id, title FROM posts WHERE persona_id = ?1 AND status = 'published' ORDER BY id DESC LIMIT 200",
        ) {
            if let Ok(rows) = stmt.query_map(params![persona_id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            }) {
                for row in rows.flatten() {
                    if normalize_title(&row.1, 64) == title {
                        return (false, "title_duplicate", Some(row.0));
                    }
                }
            }
        }
        (true, "", None)
    }

    fn check_opening_fingerprint(
        &self,
        content: &str,
        persona_id: i64,
    ) -> (bool, &'static str, Option<i64>, Option<f64>) {
        let threshold = self
            .config
            .get("qa.opening_similarity_threshold", "0.85")
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .unwrap_or(DEFAULT_OPENING_SIM_THRESHOLD);
        let fp = NarrativePlanner::opening_fingerprint(content, 40);
        if fp.chars().count() < 12 {
            return (true, "", None, None);
        }
        let Ok(conn) = self.pool.get() else {
            return (true, "", None, None);
        };
        let mut best_score = 0.0f64;
        let mut best_id = None;
        if let Ok(mut stmt) = conn.prepare(&format!(
            "SELECT id, content_markdown FROM posts WHERE persona_id = ?1 AND status = 'published' ORDER BY id DESC LIMIT {OPENING_LOOKBACK_POSTS}"
        )) {
            if let Ok(rows) = stmt.query_map(params![persona_id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            }) {
                for (id, body) in rows.flatten() {
                    let other = NarrativePlanner::opening_fingerprint(&body, 40);
                    let score = NarrativePlanner::opening_similarity(&fp, &other);
                    if score > best_score {
                        best_score = score;
                        best_id = Some(id);
                    }
                }
            }
        }
        let rounded = (best_score * 10000.0).round() / 10000.0;
        if best_score >= threshold {
            (false, "opening_near_duplicate", best_id, Some(rounded))
        } else {
            (true, "", None, best_id.map(|_| rounded))
        }
    }

    fn check_forbidden(&self, content: &str) -> bool {
        let raw = self
            .config
            .get("qa.forbidden_words", "[]")
            .unwrap_or_else(|_| "[]".to_string());
        let words: Vec<String> = json_loads_or(&raw, vec![]);
        let lower = content.to_lowercase();
        !words
            .iter()
            .any(|w| !w.trim().is_empty() && lower.contains(&w.to_lowercase()))
    }

    fn check_template_phrases(&self, content: &str) -> bool {
        let raw = self
            .config
            .get("qa.template_phrases", "[]")
            .unwrap_or_else(|_| "[]".to_string());
        let phrases: Vec<String> = json_loads_or(&raw, vec![]);
        let hits = phrases
            .iter()
            .filter(|p| !p.trim().is_empty() && content.contains(p.as_str()))
            .count();
        hits <= 1
    }

    fn check_language(&self, content: &str) -> bool {
        let req = self
            .config
            .get("qa.required_language", "zh")
            .unwrap_or_else(|_| "zh".to_string())
            .trim()
            .to_lowercase();
        if req == "any" {
            return true;
        }
        let cjk = content
            .chars()
            .filter(|&c| ('\u{4e00}'..='\u{9fff}').contains(&c))
            .count();
        let latin = content.chars().filter(|c| c.is_ascii_alphabetic()).count();
        if req == "zh" {
            return cjk >= 20 && cjk >= latin;
        }
        if req == "en" {
            return latin >= 20 && latin >= cjk * 2;
        }
        true
    }

    fn check_perspective_for_form(
        &self,
        content: &str,
        form_id: Option<&str>,
    ) -> (bool, &'static str) {
        static EN_FIRST_RE: OnceLock<Regex> = OnceLock::new();
        static EN_SECOND_RE: OnceLock<Regex> = OnceLock::new();
        let req = self
            .config
            .get("qa.required_perspective", "first_person")
            .unwrap_or_else(|_| "first_person".to_string())
            .trim()
            .to_string();
        if req == "any" {
            return (true, "");
        }
        let body_raw = body_text(content);
        let body = if matches!(form_id, Some("copied_insert")) {
            strip_blockquotes(&body_raw)
        } else {
            body_raw
        };
        let narration = strip_quoted_dialogue(&body);
        let second_zh: usize = SECOND_PERSON_MARKERS
            .iter()
            .map(|m| narration.matches(m).count())
            .sum();
        let en_second =
            EN_SECOND_RE.get_or_init(|| Regex::new(r"(?i)\b(you|your|yours)\b").unwrap());
        if second_zh > 0 || en_second.is_match(&narration) {
            return (false, "second_person_pronoun_detected");
        }
        let first_zh: usize = FIRST_PERSON_MARKERS
            .iter()
            .map(|m| narration.matches(m).count())
            .sum();
        let en_first = EN_FIRST_RE
            .get_or_init(|| Regex::new(r"(?i)\b(i|me|my|mine|we|us|our|ours)\b").unwrap());
        if first_zh == 0 && !en_first.is_match(&narration) {
            return (false, "first_person_marker_missing");
        }
        (true, "")
    }

    fn check_format(&self, content: &str) -> (bool, &'static str) {
        let mut invalid = vec![
            "夜记".to_string(),
            "无题".to_string(),
            "未命名".to_string(),
            "未命名夜记".to_string(),
        ];
        let site_title = self
            .config
            .get("site.title", "")
            .unwrap_or_default()
            .trim()
            .to_string();
        if !site_title.is_empty() {
            invalid.push(site_title);
        }
        let lines: Vec<&str> = content.lines().collect();
        let Some(first_idx) = lines.iter().position(|l| !l.trim().is_empty()) else {
            return (false, "empty_content");
        };
        let first = lines[first_idx].trim();
        if !first.starts_with("# ") || first.starts_with("##") {
            return (false, "missing_markdown_h1");
        }
        let title = normalize_title(first, 64);
        if title.is_empty() {
            return (false, "empty_markdown_h1");
        }
        if invalid.contains(&title) {
            let derived = extract_title(content, "", 64, &invalid);
            if derived.is_empty() || invalid.contains(&normalize_title(&derived, 64)) {
                return (false, "generic_markdown_h1");
            }
        }
        if first_idx + 1 >= lines.len() || !lines[first_idx + 1].trim().is_empty() {
            return (false, "missing_blank_line_after_h1");
        }
        (true, "")
    }

    async fn check_duplicate(&self, content: &str, persona_id: i64) -> Value {
        let threshold = self
            .config
            .get("qa.duplicate_threshold", "0.85")
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .unwrap_or(0.85);
        let block_threshold = self
            .config
            .get("qa.duplicate_block_threshold", "0.92")
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .unwrap_or(0.92)
            .max(threshold);

        let published: Vec<Post> = {
            let Ok(conn) = self.pool.get() else {
                return dup_result(true, None, None, "embedding", "", false);
            };
            let mut stmt = match conn.prepare(
                "SELECT * FROM posts WHERE persona_id = ?1 AND status = 'published' ORDER BY id DESC LIMIT 20",
            ) {
                Ok(s) => s,
                Err(_) => return dup_result(true, None, None, "embedding", "", false),
            };
            stmt.query_map(params![persona_id], row_to_post)
                .ok()
                .map(|it| it.filter_map(|r| r.ok()).collect())
                .unwrap_or_default()
        };

        if published.is_empty() {
            return dup_result(true, None, None, "embedding", "", false);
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

        match self
            .embedding
            .embed(&base_url, &api_key, &model_id, &[content.to_string()], dims)
            .await
        {
            Ok(vecs) if !vecs.is_empty() => {
                let qvec = &vecs[0];
                let ids: Vec<i64> = published.iter().map(|p| p.id).collect();
                let vec_map = self.load_post_vectors(&ids);

                let mut best_post_id = None;
                let mut best_score = 0.0f64;
                let mut missing_index_count = 0usize;

                for post in &published {
                    match vec_map
                        .get(&post.id)
                        .and_then(|v| cosine_similarity(qvec, v))
                    {
                        Some(score) => {
                            if score > best_score {
                                best_score = score;
                                best_post_id = Some(post.id);
                            }
                        }
                        None => {
                            // FIX (P1-5): Missing or dim-mismatched vector is NOT 0 similarity!
                            missing_index_count += 1;
                            let overlap = token_overlap_score(content, &post.content_markdown);
                            if overlap > best_score {
                                best_score = overlap;
                                best_post_id = Some(post.id);
                            }
                        }
                    }
                }

                if missing_index_count > 0 {
                    return dup_result(
                        best_score <= threshold,
                        Some(best_score),
                        best_post_id,
                        "incomplete_index",
                        &format!("{missing_index_count} candidate post(s) missing matching vector"),
                        true,
                    );
                }

                dup_result(
                    best_score <= threshold,
                    Some(best_score),
                    best_post_id,
                    "embedding",
                    "",
                    best_score > block_threshold,
                )
            }
            Err(err) => {
                warn!("duplicate-check fallback engaged: {err}");
                let (overlap, post_id) = fallback_duplicate_score(content, &published);
                dup_result(
                    overlap <= threshold,
                    Some(overlap),
                    post_id,
                    "fallback/manual_review",
                    &err.to_string(),
                    true,
                )
            }
            Ok(_) => {
                let (overlap, post_id) = fallback_duplicate_score(content, &published);
                dup_result(
                    overlap <= threshold,
                    Some(overlap),
                    post_id,
                    "fallback/manual_review",
                    "empty_embedding_response",
                    true,
                )
            }
        }
    }

    fn load_post_vectors(&self, ids: &[i64]) -> HashMap<i64, Vec<f32>> {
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
            "SELECT post_id, embedding FROM post_vectors WHERE post_id IN ({placeholders})"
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
}

fn body_text(content: &str) -> String {
    let mut lines: Vec<&str> = content.lines().collect();
    if lines.first().map(|s| s.trim()) == Some("---") {
        if let Some(end_idx) = lines.iter().skip(1).position(|l| l.trim() == "---") {
            lines = lines.split_off(end_idx + 2);
        }
    }
    lines
        .into_iter()
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Detects overused wuxia AI cliché ticks and the repetitive "时辰 + 光/日头从……漏下来" opening template.
pub fn check_cliches(content: &str) -> (bool, Vec<String>, String) {
    static CLICHE_OPEN_RE: OnceLock<Regex> = OnceLock::new();
    let body = body_text(content);
    let mut hits = Vec::new();
    let mut total_count = 0usize;
    let mut repeated_same = false;

    for &phrase in WUXIA_CLICHE_PHRASES {
        let cnt = body.matches(phrase).count();
        if cnt > 0 {
            total_count += cnt;
            if cnt >= 2 {
                repeated_same = true;
                hits.push(format!("{phrase}×{cnt}"));
            } else {
                hits.push(phrase.to_string());
            }
        }
    }

    let opening: String = body.chars().take(65).collect();
    let open_re = CLICHE_OPEN_RE.get_or_init(|| {
        Regex::new(r"(午后|未时|巳时|巳正|申时|黄昏|入夜|天刚泛青|薄明).{0,32}(日头|日光|懒阳|光|天光|风).{0,22}(漏下来|斜下来|筛出)").unwrap()
    });
    let opening_cliche = open_re.is_match(&opening);
    if opening_cliche {
        hits.push("开场套路:时辰+光从缝里漏下来".to_string());
    }

    if opening_cliche {
        return (false, hits, "opening_cliche_template".to_string());
    }
    if total_count >= 4 || repeated_same {
        return (
            false,
            hits.clone(),
            format!("cliche_density_too_high: {}", hits.join("、")),
        );
    }
    (true, hits, String::new())
}

pub fn strip_blockquotes(text: &str) -> String {
    text.lines()
        .filter(|line| !line.trim_start().starts_with('>'))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn strip_quoted_dialogue(text: &str) -> String {
    static QUOTE_RE: OnceLock<Regex> = OnceLock::new();
    let re = QUOTE_RE.get_or_init(|| {
        Regex::new(r#"“[^”\n]{0,400}”|「[^」\n]{0,400}」|『[^』\n]{0,400}』|"[^"\n]{0,400}""#)
            .unwrap()
    });
    re.replace_all(text, " ").into_owned()
}

pub fn check_content_integrity(content: &str) -> (bool, &'static str) {
    let visible: Vec<char> = content.chars().filter(|c| !c.is_whitespace()).collect();
    if visible.is_empty() {
        return (false, "empty_content");
    }
    if content.contains('\u{fffd}') {
        return (false, "replacement_character_detected");
    }
    let placeholder_count = visible
        .iter()
        .filter(|&&c| c == '?' || c == '\u{fffd}')
        .count();
    let readable_count = visible
        .iter()
        .filter(|&&c| c.is_alphanumeric() || ('\u{4e00}'..='\u{9fff}').contains(&c))
        .count();
    let ratio = placeholder_count as f64 / visible.len().max(1) as f64;
    if placeholder_count >= 12 && ratio >= 0.25 && readable_count <= placeholder_count {
        return (false, "placeholder_question_marks_detected");
    }
    (true, "")
}

#[allow(clippy::too_many_arguments)]
fn calculate_risk(
    length_ok: bool,
    forbidden_ok: bool,
    template_ok: bool,
    language_ok: bool,
    perspective_ok: bool,
    format_ok: bool,
    duplicate_ok: bool,
    integrity_ok: bool,
    duplicate_review_required: bool,
) -> &'static str {
    if !integrity_ok
        || !language_ok
        || !perspective_ok
        || duplicate_review_required
        || !forbidden_ok
    {
        return "high";
    }
    if !format_ok || !duplicate_ok || !length_ok || !template_ok {
        return "medium";
    }
    "low"
}

fn fallback_duplicate_score(content: &str, published: &[Post]) -> (f64, Option<i64>) {
    let mut best = 0.0f64;
    let mut best_id = None;
    for p in published {
        let s = token_overlap_score(content, &p.content_markdown);
        if s > best {
            best = s;
            best_id = Some(p.id);
        }
    }
    (best, best_id)
}

fn dup_result(
    duplicate_ok: bool,
    score: Option<f64>,
    post_id: Option<i64>,
    method: &str,
    reason: &str,
    review_required: bool,
) -> Value {
    json!({
        "duplicate_ok": duplicate_ok,
        "duplicate_score": score.map(|s| (s * 10000.0).round() / 10000.0),
        "duplicate_post_id": post_id,
        "duplicate_method": method,
        "duplicate_reason": reason,
        "duplicate_review_required": review_required,
    })
}
