use crate::adapters::embedding::decode_vector_compat;
use crate::db::DbPool;
use crate::engine::config_store::{is_secret_key, ConfigStore};
use crate::models::{
    memory_to_dict, persona_to_dict, post_to_dict, row_to_memory, row_to_persona, row_to_post,
};
use crate::utils::{json_dumps, slugify, utcnow_iso};
use anyhow::{bail, Result};
use rusqlite::{backup::Backup, params, Connection};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub const GHOST_VERSION: &str = "3.0";
pub const MAX_ZIP_SIZE: usize = 256 * 1024 * 1024;
pub const MAX_UNCOMPRESSED_SIZE: u64 = (MAX_ZIP_SIZE as u64) * 4;

#[derive(Clone)]
pub struct GhostManager {
    pool: DbPool,
    config: ConfigStore,
    ghost_dir: PathBuf,
    backup_dir: PathBuf,
}

impl GhostManager {
    pub fn new(pool: DbPool, config: ConfigStore, ghost_dir: PathBuf, backup_dir: PathBuf) -> Self {
        Self {
            pool,
            config,
            ghost_dir,
            backup_dir,
        }
    }

    pub fn ghost_dir(&self) -> &Path {
        &self.ghost_dir
    }

    pub fn backup_dir(&self) -> &Path {
        &self.backup_dir
    }

    pub fn export(&self, include_api_keys: bool) -> Result<PathBuf> {
        fs::create_dir_all(&self.ghost_dir)?;
        let fname = format!("quanzhen-{}.ghost", utcnow_iso().replace(':', "-"));
        let target = unique_path(self.ghost_dir.join(fname));

        let conn = self.pool.get()?;
        let personas: Vec<Value> = conn
            .prepare("SELECT * FROM personas")?
            .query_map([], row_to_persona)?
            .filter_map(|r| r.ok())
            .map(|p| {
                let mut v = persona_to_dict(&p);
                if let Some(o) = v.as_object_mut() {
                    o.insert("is_default".into(), json!(0));
                }
                v
            })
            .collect();
        let memories: Vec<Value> = conn
            .prepare("SELECT * FROM memories")?
            .query_map([], row_to_memory)?
            .filter_map(|r| r.ok())
            .map(|m| memory_to_dict(&m))
            .collect();
        let posts: Vec<Value> = conn
            .prepare("SELECT * FROM posts")?
            .query_map([], row_to_post)?
            .filter_map(|r| r.ok())
            .map(|p| {
                let mut v = post_to_dict(&p, None);
                if let Some(o) = v.as_object_mut() {
                    o.insert("task_id".into(), Value::Null);
                }
                v
            })
            .collect();
        let mem_vecs: Vec<Value> = conn
            .prepare("SELECT memory_id, embedding FROM memory_vectors")?
            .query_map([], |r| {
                let id: i64 = r.get(0)?;
                let vec = decode_vector_compat(r.get_ref(1)?);
                Ok(json!({"memory_id": id, "embedding": vec}))
            })?
            .filter_map(|r| r.ok())
            .collect();
        let post_vecs: Vec<Value> = conn
            .prepare("SELECT post_id, embedding FROM post_vectors")?
            .query_map([], |r| {
                let id: i64 = r.get(0)?;
                let vec = decode_vector_compat(r.get_ref(1)?);
                Ok(json!({"post_id": id, "embedding": vec}))
            })?
            .filter_map(|r| r.ok())
            .collect();

        let world_outposts: Vec<Value> = conn
            .prepare(
                "SELECT node_id, raw_name, country, node_group, circuit, codename, keeper_note,
                        status, first_seen_at, last_seen_at, last_online_at, last_uptime_secs,
                        last_expires_in, miss_count, last_event_at
                 FROM world_outposts",
            )?
            .query_map([], |r| {
                Ok(json!({
                    "node_id": r.get::<_, i64>(0)?,
                    "raw_name": r.get::<_, String>(1)?,
                    "country": r.get::<_, String>(2)?,
                    "node_group": r.get::<_, String>(3)?,
                    "circuit": r.get::<_, String>(4)?,
                    "codename": r.get::<_, String>(5)?,
                    "keeper_note": r.get::<_, String>(6)?,
                    "status": r.get::<_, String>(7)?,
                    "first_seen_at": r.get::<_, String>(8)?,
                    "last_seen_at": r.get::<_, String>(9)?,
                    "last_online_at": r.get::<_, Option<String>>(10)?,
                    "last_uptime_secs": r.get::<_, i64>(11)?,
                    "last_expires_in": r.get::<_, Option<i64>>(12)?,
                    "miss_count": r.get::<_, i64>(13)?,
                    "last_event_at": r.get::<_, Option<String>>(14)?,
                }))
            })?
            .filter_map(|r| r.ok())
            .collect();
        let world_events: Vec<Value> = conn
            .prepare(
                "SELECT id, source, event_kind, circuit, outpost_node_id, codename, wuxia_signal,
                        severity, consumed_post_id, created_at
                 FROM world_events",
            )?
            .query_map([], |r| {
                Ok(json!({
                    "id": r.get::<_, i64>(0)?,
                    "source": r.get::<_, String>(1)?,
                    "event_kind": r.get::<_, String>(2)?,
                    "circuit": r.get::<_, String>(3)?,
                    "outpost_node_id": r.get::<_, Option<i64>>(4)?,
                    "codename": r.get::<_, String>(5)?,
                    "wuxia_signal": r.get::<_, String>(6)?,
                    "severity": r.get::<_, i64>(7)?,
                    "consumed_post_id": r.get::<_, Option<i64>>(8)?,
                    "created_at": r.get::<_, String>(9)?,
                }))
            })?
            .filter_map(|r| r.ok())
            .collect();
        let memory_facts: Vec<Value> = conn
            .prepare(
                "SELECT id, persona_id, source_post_id, source_post_title, subject, claim, status,
                        superseded_by_post, superseded_note, marginalia_written, created_at, superseded_at
                 FROM memory_facts",
            )?
            .query_map([], |r| {
                Ok(json!({
                    "id": r.get::<_, i64>(0)?,
                    "persona_id": r.get::<_, i64>(1)?,
                    "source_post_id": r.get::<_, i64>(2)?,
                    "source_post_title": r.get::<_, String>(3)?,
                    "subject": r.get::<_, String>(4)?,
                    "claim": r.get::<_, String>(5)?,
                    "status": r.get::<_, String>(6)?,
                    "superseded_by_post": r.get::<_, Option<i64>>(7)?,
                    "superseded_note": r.get::<_, Option<String>>(8)?,
                    "marginalia_written": r.get::<_, i64>(9)?,
                    "created_at": r.get::<_, String>(10)?,
                    "superseded_at": r.get::<_, Option<String>>(11)?,
                }))
            })?
            .filter_map(|r| r.ok())
            .collect();
        let post_marginalia: Vec<Value> = conn
            .prepare(
                "SELECT id, target_post_id, from_post_id, from_post_title, inscribed_date, note, created_at
                 FROM post_marginalia",
            )?
            .query_map([], |r| {
                Ok(json!({
                    "id": r.get::<_, i64>(0)?,
                    "target_post_id": r.get::<_, i64>(1)?,
                    "from_post_id": r.get::<_, i64>(2)?,
                    "from_post_title": r.get::<_, String>(3)?,
                    "inscribed_date": r.get::<_, String>(4)?,
                    "note": r.get::<_, String>(5)?,
                    "created_at": r.get::<_, String>(6)?,
                }))
            })?
            .filter_map(|r| r.ok())
            .collect();

        let mut cfg = self.config.as_public_dict(None)?;
        if include_api_keys {
            for key in [
                "llm.api_key",
                "embedding.api_key",
                "world.dm_api_key",
                "webhook.auth_token",
                "notify.bearer_token",
            ] {
                let val = self.config.get(key, "").unwrap_or_default();
                let cat = cfg
                    .get(key)
                    .and_then(|v| v.get("category"))
                    .and_then(Value::as_str)
                    .unwrap_or("general")
                    .to_string();
                cfg.insert(
                    key.to_string(),
                    json!({"value": val, "category": cat, "encrypted": true}),
                );
            }
        }

        let manifest = json!({
            "ghost_version": GHOST_VERSION,
            "created_at": utcnow_iso(),
            "key_fingerprint": self.config.encryptor().key_fingerprint(),
            "counts": {
                "personas": personas.len(),
                "memories": memories.len(),
                "posts": posts.len(),
                "memory_vectors": mem_vecs.len(),
                "post_vectors": post_vecs.len(),
                "world_outposts": world_outposts.len(),
                "world_events": world_events.len(),
                "memory_facts": memory_facts.len(),
                "post_marginalia": post_marginalia.len(),
            },
        });

        let file = fs::File::create(&target)?;
        let mut zip = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        for (name, val) in [
            ("manifest.json", manifest),
            ("personas.json", Value::Array(personas)),
            ("memories.json", Value::Array(memories)),
            ("memory_vectors.json", Value::Array(mem_vecs)),
            ("post_vectors.json", Value::Array(post_vecs)),
            ("posts_meta.json", Value::Array(posts)),
            ("world_outposts.json", Value::Array(world_outposts)),
            ("world_events.json", Value::Array(world_events)),
            ("memory_facts.json", Value::Array(memory_facts)),
            ("post_marginalia.json", Value::Array(post_marginalia)),
            ("config.json", serde_json::to_value(cfg)?),
            ("health.json", json!({"generated_at": utcnow_iso()})),
        ] {
            zip.start_file(name, opts)?;
            zip.write_all(serde_json::to_string_pretty(&val)?.as_bytes())?;
        }
        zip.finish()?;
        Ok(target)
    }

    /// FIX: Validates compressed AND uncompressed size BEFORE reading any entry in BOTH preview & import!
    pub fn preview(&self, filename: &str, payload: &[u8]) -> Result<Value> {
        let mut archive = open_validated_zip(payload)?;
        let manifest: Value = read_zip_json(&mut archive, "manifest.json")?;
        let personas: Vec<Value> = read_zip_json(&mut archive, "personas.json")?;
        let posts: Vec<Value> = read_zip_json(&mut archive, "posts_meta.json")?;

        let conn = self.pool.get()?;
        let existing_personas: std::collections::HashSet<String> = conn
            .prepare("SELECT name FROM personas")?
            .query_map([], |r| r.get(0))?
            .filter_map(|r| r.ok())
            .collect();
        let existing_slugs: std::collections::HashSet<String> = conn
            .prepare("SELECT slug FROM posts")?
            .query_map([], |r| r.get(0))?
            .filter_map(|r| r.ok())
            .collect();

        let mut conflicts = Vec::new();
        for p in &personas {
            if let Some(name) = p.get("name").and_then(Value::as_str) {
                if existing_personas.contains(name) {
                    conflicts.push(format!("persona:{name}"));
                }
            }
        }
        for p in &posts {
            if let Some(slug) = p.get("slug").and_then(Value::as_str) {
                if existing_slugs.contains(slug) {
                    conflicts.push(format!("post:{slug}"));
                }
            }
        }
        Ok(json!({
            "filename": filename,
            "manifest": manifest,
            "conflicts": conflicts,
        }))
    }

    pub fn import_ghost(&self, filename: &str, payload: &[u8], confirm: bool) -> Result<Value> {
        let preview = self.preview(filename, payload)?;
        if !confirm {
            return Ok(preview);
        }

        let mut archive = open_validated_zip(payload)?;
        let personas: Vec<Value> = read_zip_json(&mut archive, "personas.json")?;
        let memories: Vec<Value> = read_zip_json(&mut archive, "memories.json")?;
        let posts: Vec<Value> = read_zip_json(&mut archive, "posts_meta.json")?;
        let config_obj: serde_json::Map<String, Value> =
            read_zip_json(&mut archive, "config.json")?;
        let mem_vecs: Vec<Value> =
            read_zip_json(&mut archive, "memory_vectors.json").unwrap_or_default();
        let post_vecs: Vec<Value> =
            read_zip_json(&mut archive, "post_vectors.json").unwrap_or_default();
        let world_outposts: Vec<Value> =
            read_zip_json(&mut archive, "world_outposts.json").unwrap_or_default();
        let world_events: Vec<Value> =
            read_zip_json(&mut archive, "world_events.json").unwrap_or_default();
        let memory_facts: Vec<Value> =
            read_zip_json(&mut archive, "memory_facts.json").unwrap_or_default();
        let post_marginalia: Vec<Value> =
            read_zip_json(&mut archive, "post_marginalia.json").unwrap_or_default();

        let conn = self.pool.get()?;
        let mut persona_map: HashMap<i64, i64> = HashMap::new();
        let existing_personas: HashMap<String, i64> = conn
            .prepare("SELECT name, id FROM personas")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .filter_map(|r| r.ok())
            .collect();
        let existing_slugs: std::collections::HashSet<String> = conn
            .prepare("SELECT slug FROM posts")?
            .query_map([], |r| r.get(0))?
            .filter_map(|r| r.ok())
            .collect();

        let now = utcnow_iso();
        for item in &personas {
            let src_id = item.get("id").and_then(Value::as_i64);
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("imported");
            if let Some(&eid) = existing_personas.get(name) {
                if let Some(sid) = src_id {
                    persona_map.insert(sid, eid);
                }
                continue;
            }
            conn.execute(
                "INSERT INTO personas (name, description, is_active, is_default, identity_setting, worldview_setting, language_style, taboos, sensory_lexicon, structure_preference, expression_intensity, stability_params, scene_pool, created_at, updated_at)
                 VALUES (?1, ?2, ?3, 0, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)",
                params![
                    name,
                    item.get("description").and_then(Value::as_str).unwrap_or(""),
                    if item.get("is_active").and_then(Value::as_bool).unwrap_or(true) { 1i64 } else { 0i64 },
                    item.get("identity_setting").and_then(Value::as_str).unwrap_or(""),
                    item.get("worldview_setting").and_then(Value::as_str).unwrap_or(""),
                    item.get("language_style").and_then(Value::as_str).unwrap_or(""),
                    json_field_as_str(item.get("taboos"), "[]"),
                    json_field_as_str(item.get("sensory_lexicon"), "{}"),
                    item.get("structure_preference").and_then(Value::as_str).unwrap_or("medium"),
                    item.get("expression_intensity").and_then(Value::as_str).unwrap_or("moderate"),
                    json_field_as_str(item.get("stability_params"), "{}"),
                    json_field_as_str(item.get("scene_pool"), "[]"),
                    item.get("created_at").and_then(Value::as_str).unwrap_or(&now),
                ],
            )?;
            let new_id = conn.last_insert_rowid();
            if let Some(sid) = src_id {
                persona_map.insert(sid, new_id);
            }
        }

        let mut memory_map: HashMap<i64, i64> = HashMap::new();
        for item in &memories {
            let src_id = item.get("id").and_then(Value::as_i64);
            let src_pid = item.get("persona_id").and_then(Value::as_i64);
            let Some(pid) = src_pid
                .and_then(|s| persona_map.get(&s).copied())
                .or(src_pid)
            else {
                continue;
            };
            conn.execute(
                "INSERT INTO memories (persona_id, level, content, summary, tags, source, weight, time_range_start, time_range_end, review_status, decay_strategy, is_core, created_at, last_accessed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                params![
                    pid,
                    item.get("level").and_then(Value::as_str).unwrap_or("L2"),
                    item.get("content").and_then(Value::as_str).unwrap_or(""),
                    item.get("summary").and_then(Value::as_str).unwrap_or(""),
                    json_field_as_str(item.get("tags"), "[]"),
                    item.get("source").and_then(Value::as_str).unwrap_or("import"),
                    item.get("weight").and_then(Value::as_f64).unwrap_or(1.0),
                    item.get("time_range_start").and_then(Value::as_str),
                    item.get("time_range_end").and_then(Value::as_str),
                    item.get("review_status").and_then(Value::as_str).unwrap_or("unreviewed"),
                    item.get("decay_strategy").and_then(Value::as_str).unwrap_or("standard"),
                    if item.get("is_core").and_then(Value::as_bool).unwrap_or(false) { 1i64 } else { 0i64 },
                    item.get("created_at").and_then(Value::as_str).unwrap_or(&now),
                    item.get("last_accessed_at").and_then(Value::as_str),
                ],
            )?;
            let new_id = conn.last_insert_rowid();
            if let Some(sid) = src_id {
                memory_map.insert(sid, new_id);
            }
        }

        let mut post_map: HashMap<i64, i64> = HashMap::new();
        for item in &posts {
            let src_id = item.get("id").and_then(Value::as_i64);
            let raw_slug = item.get("slug").and_then(Value::as_str).unwrap_or("");
            // FIX: sanitize imported slug to prevent path traversal!
            let safe_slug = slugify(raw_slug, "import", 80);
            if existing_slugs.contains(raw_slug) || existing_slugs.contains(&safe_slug) {
                continue;
            }
            let pid = item
                .get("persona_id")
                .and_then(Value::as_i64)
                .and_then(|s| persona_map.get(&s).copied());
            conn.execute(
                "INSERT INTO posts (title, slug, front_matter, content_markdown, summary, status, persona_id, task_id, published_at, revision, publish_target, digital_stamp, review_info, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                params![
                    item.get("title").and_then(Value::as_str).unwrap_or(""),
                    safe_slug,
                    json_field_as_str(item.get("front_matter"), "{}"),
                    item.get("content_markdown").and_then(Value::as_str).unwrap_or(""),
                    item.get("summary").and_then(Value::as_str).unwrap_or(""),
                    item.get("status").and_then(Value::as_str).unwrap_or("draft"),
                    pid,
                    item.get("published_at").and_then(Value::as_str),
                    item.get("revision").and_then(Value::as_i64).unwrap_or(1),
                    item.get("publish_target").and_then(Value::as_str).unwrap_or("hugo"),
                    item.get("digital_stamp").and_then(Value::as_str),
                    json_field_as_str(item.get("review_info"), "{}"),
                    item.get("created_at").and_then(Value::as_str).unwrap_or(&now),
                    item.get("updated_at").and_then(Value::as_str).unwrap_or(&now),
                ],
            )?;
            let new_id = conn.last_insert_rowid();
            if let Some(sid) = src_id {
                post_map.insert(sid, new_id);
            }
        }

        for mv in &mem_vecs {
            if let (Some(src_mid), Some(arr)) = (
                mv.get("memory_id").and_then(Value::as_i64),
                mv.get("embedding").and_then(Value::as_array),
            ) {
                if let Some(&target_mid) = memory_map.get(&src_mid) {
                    let floats: Vec<f32> = arr
                        .iter()
                        .filter_map(|v| v.as_f64().map(|f| f as f32))
                        .collect();
                    if !floats.is_empty() {
                        let blob = crate::adapters::embedding::encode_vector_f32(&floats);
                        let _ = conn.execute(
                            "INSERT INTO memory_vectors (memory_id, embedding) VALUES (?1, ?2)
                             ON CONFLICT(memory_id) DO UPDATE SET embedding = excluded.embedding",
                            params![target_mid, blob],
                        );
                    }
                }
            }
        }

        for pv in &post_vecs {
            if let (Some(src_pid), Some(arr)) = (
                pv.get("post_id").and_then(Value::as_i64),
                pv.get("embedding").and_then(Value::as_array),
            ) {
                if let Some(&target_pid) = post_map.get(&src_pid) {
                    let floats: Vec<f32> = arr
                        .iter()
                        .filter_map(|v| v.as_f64().map(|f| f as f32))
                        .collect();
                    if !floats.is_empty() {
                        let blob = crate::adapters::embedding::encode_vector_f32(&floats);
                        let _ = conn.execute(
                            "INSERT INTO post_vectors (post_id, embedding) VALUES (?1, ?2)
                             ON CONFLICT(post_id) DO UPDATE SET embedding = excluded.embedding",
                            params![target_pid, blob],
                        );
                    }
                }
            }
        }

        // Backwards-compatible v3.0 world tables import.
        for op in &world_outposts {
            if let Some(nid) = op.get("node_id").and_then(Value::as_i64) {
                let _ = conn.execute(
                    "INSERT OR REPLACE INTO world_outposts (
                        node_id, raw_name, country, node_group, circuit, codename, keeper_note,
                        status, first_seen_at, last_seen_at, last_online_at, last_uptime_secs,
                        last_expires_in, miss_count, last_event_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                    params![
                        nid,
                        op.get("raw_name").and_then(Value::as_str).unwrap_or(""),
                        op.get("country").and_then(Value::as_str).unwrap_or(""),
                        op.get("node_group")
                            .and_then(Value::as_str)
                            .unwrap_or("OUT"),
                        op.get("circuit").and_then(Value::as_str).unwrap_or(""),
                        op.get("codename").and_then(Value::as_str).unwrap_or(""),
                        op.get("keeper_note").and_then(Value::as_str).unwrap_or(""),
                        op.get("status").and_then(Value::as_str).unwrap_or("online"),
                        op.get("first_seen_at")
                            .and_then(Value::as_str)
                            .unwrap_or(&now),
                        op.get("last_seen_at")
                            .and_then(Value::as_str)
                            .unwrap_or(&now),
                        op.get("last_online_at").and_then(Value::as_str),
                        op.get("last_uptime_secs")
                            .and_then(Value::as_i64)
                            .unwrap_or(0),
                        op.get("last_expires_in").and_then(Value::as_i64),
                        op.get("miss_count").and_then(Value::as_i64).unwrap_or(0),
                        op.get("last_event_at").and_then(Value::as_str),
                    ],
                );
            }
        }
        for ev in &world_events {
            let consumed = ev
                .get("consumed_post_id")
                .and_then(Value::as_i64)
                .and_then(|s| post_map.get(&s).copied());
            let _ = conn.execute(
                "INSERT INTO world_events (
                    source, event_kind, circuit, outpost_node_id, codename, wuxia_signal,
                    severity, consumed_post_id, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    ev.get("source")
                        .and_then(Value::as_str)
                        .unwrap_or("outpost"),
                    ev.get("event_kind").and_then(Value::as_str).unwrap_or(""),
                    ev.get("circuit").and_then(Value::as_str).unwrap_or(""),
                    ev.get("outpost_node_id").and_then(Value::as_i64),
                    ev.get("codename").and_then(Value::as_str).unwrap_or(""),
                    ev.get("wuxia_signal").and_then(Value::as_str).unwrap_or(""),
                    ev.get("severity").and_then(Value::as_i64).unwrap_or(1),
                    consumed,
                    ev.get("created_at").and_then(Value::as_str).unwrap_or(&now),
                ],
            );
        }
        for f in &memory_facts {
            let pid = f
                .get("persona_id")
                .and_then(Value::as_i64)
                .and_then(|s| persona_map.get(&s).copied())
                .unwrap_or(1);
            let src_post = f
                .get("source_post_id")
                .and_then(Value::as_i64)
                .and_then(|s| post_map.get(&s).copied())
                .or_else(|| f.get("source_post_id").and_then(Value::as_i64))
                .unwrap_or(0);
            let sup_post = f
                .get("superseded_by_post")
                .and_then(Value::as_i64)
                .and_then(|s| post_map.get(&s).copied());
            let _ = conn.execute(
                "INSERT INTO memory_facts (
                    persona_id, source_post_id, source_post_title, subject, claim, status,
                    superseded_by_post, superseded_note, marginalia_written, created_at, superseded_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    pid,
                    src_post,
                    f.get("source_post_title").and_then(Value::as_str).unwrap_or(""),
                    f.get("subject").and_then(Value::as_str).unwrap_or(""),
                    f.get("claim").and_then(Value::as_str).unwrap_or(""),
                    f.get("status").and_then(Value::as_str).unwrap_or("active"),
                    sup_post,
                    f.get("superseded_note").and_then(Value::as_str),
                    f.get("marginalia_written").and_then(Value::as_i64).unwrap_or(0),
                    f.get("created_at").and_then(Value::as_str).unwrap_or(&now),
                    f.get("superseded_at").and_then(Value::as_str),
                ],
            );
        }
        for m in &post_marginalia {
            let target_pid = m
                .get("target_post_id")
                .and_then(Value::as_i64)
                .and_then(|s| post_map.get(&s).copied())
                .or_else(|| m.get("target_post_id").and_then(Value::as_i64))
                .unwrap_or(0);
            let from_pid = m
                .get("from_post_id")
                .and_then(Value::as_i64)
                .and_then(|s| {
                    if s == 0 {
                        Some(0)
                    } else {
                        post_map.get(&s).copied()
                    }
                })
                .unwrap_or(0);
            if target_pid > 0 {
                let _ = conn.execute(
                    "INSERT INTO post_marginalia (
                        target_post_id, from_post_id, from_post_title, inscribed_date, note, created_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        target_pid,
                        from_pid,
                        m.get("from_post_title").and_then(Value::as_str).unwrap_or(""),
                        m.get("inscribed_date").and_then(Value::as_str).unwrap_or(""),
                        m.get("note").and_then(Value::as_str).unwrap_or(""),
                        m.get("created_at").and_then(Value::as_str).unwrap_or(&now),
                    ],
                );
            }
        }
        drop(conn);

        // FIX: Validate imported config entries through allowlist/validators! (Never overwrite system.* or inject Caddyfile)
        for (key, entry) in &config_obj {
            let val = entry.get("value").and_then(Value::as_str);
            if val == Some("******") {
                continue;
            }
            if self.config.validate_import_entry(key, val).is_err() {
                continue;
            }
            let enc = is_secret_key(key)
                || entry
                    .get("encrypted")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
            let cat = entry.get("category").and_then(Value::as_str);
            let _ = self.config.set(key, val, cat, Some(enc));
        }

        Ok(preview)
    }

    pub fn backup_database(&self, source_db: &Path, automatic: bool) -> Result<PathBuf> {
        fs::create_dir_all(&self.backup_dir)?;
        let prefix = if automatic {
            "auto-quanzhen-db"
        } else {
            "quanzhen-db"
        };
        let fname = format!("{prefix}-{}.sqlite3", utcnow_iso().replace(':', "-"));
        let target = unique_path(self.backup_dir.join(fname));

        let src = Connection::open(source_db)?;
        let mut dst = Connection::open(&target)?;
        {
            let backup = Backup::new(&src, &mut dst)?;
            backup.run_to_completion(100, Duration::from_millis(20), None)?;
        }
        drop(dst);
        drop(src);

        // Sidecar metadata records encryption key fingerprint (NOT the key itself!) for safe restore checks.
        let meta_path = target.with_extension("sqlite3.meta.json");
        let meta = json!({
            "filename": target.file_name().and_then(|s| s.to_str()).unwrap_or(""),
            "created_at": utcnow_iso(),
            "automatic": automatic,
            "key_fingerprint": self.config.encryptor().key_fingerprint(),
        });
        let _ = fs::write(meta_path, serde_json::to_string_pretty(&meta)?);
        Ok(target)
    }

    pub fn list_exports(&self) -> Result<Vec<Value>> {
        fs::create_dir_all(&self.ghost_dir)?;
        list_files_by_ext(&self.ghost_dir, "ghost", false)
    }

    pub fn list_database_backups(&self) -> Result<Vec<Value>> {
        fs::create_dir_all(&self.backup_dir)?;
        list_files_by_ext(&self.backup_dir, "sqlite3", true)
    }

    pub fn delete_export(&self, filename: &str) -> Option<PathBuf> {
        delete_safe(&self.ghost_dir, filename)
    }

    pub fn delete_database_backup(&self, filename: &str) -> Option<PathBuf> {
        let deleted = delete_safe(&self.backup_dir, filename)?;
        let meta = deleted.with_extension("sqlite3.meta.json");
        let _ = fs::remove_file(meta);
        Some(deleted)
    }

    pub fn prune_exports(&self, keep: usize) -> Result<Vec<String>> {
        prune_dir(&self.ghost_dir, "ghost", false, keep)
    }

    pub fn prune_database_backups(&self, keep: usize) -> Result<Vec<String>> {
        prune_dir(&self.backup_dir, "sqlite3", false, keep)
    }

    pub fn prune_auto_database_backups(&self, keep: usize) -> Result<Vec<String>> {
        prune_dir(&self.backup_dir, "sqlite3", true, keep)
    }
}

fn open_validated_zip(payload: &[u8]) -> Result<ZipArchive<Cursor<&[u8]>>> {
    if payload.len() > MAX_ZIP_SIZE {
        bail!("zip file exceeds {}MB limit", MAX_ZIP_SIZE / (1024 * 1024));
    }
    let mut archive = ZipArchive::new(Cursor::new(payload))?;
    let mut total_uncompressed = 0u64;
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        total_uncompressed = total_uncompressed.saturating_add(entry.size());
        if total_uncompressed > MAX_UNCOMPRESSED_SIZE {
            bail!("zip bomb detected: uncompressed size too large");
        }
    }
    Ok(archive)
}

fn read_zip_json<T: serde::de::DeserializeOwned>(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
) -> Result<T> {
    let mut file = archive.by_name(name)?;
    let mut buf = String::new();
    file.read_to_string(&mut buf)?;
    Ok(serde_json::from_str(&buf)?)
}

fn json_field_as_str(val: Option<&Value>, default: &str) -> String {
    match val {
        None | Some(Value::Null) => default.to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => json_dumps(other),
    }
}

fn list_files_by_ext(dir: &Path, ext: &str, include_auto_flag: bool) -> Result<Vec<Value>> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file() && p.extension().and_then(|s| s.to_str()) == Some(ext))
        .collect();
    files.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    Ok(files
        .into_iter()
        .map(|f| {
            let name = f
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            let size = fs::metadata(&f).map(|m| m.len()).unwrap_or(0);
            if include_auto_flag {
                json!({
                    "filename": name,
                    "path": f.to_string_lossy(),
                    "size": size,
                    "automatic": name.starts_with("auto-"),
                })
            } else {
                json!({
                    "filename": name,
                    "path": f.to_string_lossy(),
                    "size": size,
                })
            }
        })
        .collect())
}

fn delete_safe(dir: &Path, filename: &str) -> Option<PathBuf> {
    let safe_name = Path::new(filename).file_name()?;
    let target = dir.join(safe_name);
    if !target.exists() || !target.is_file() {
        return None;
    }
    let canon_dir = fs::canonicalize(dir).ok()?;
    let canon_target = fs::canonicalize(&target).ok()?;
    if !canon_target.starts_with(&canon_dir) {
        return None;
    }
    fs::remove_file(&canon_target).ok()?;
    Some(canon_target)
}

fn prune_dir(dir: &Path, ext: &str, auto_only: bool, keep: usize) -> Result<Vec<String>> {
    fs::create_dir_all(dir)?;
    let mut files: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.is_file()
                && p.extension().and_then(|s| s.to_str()) == Some(ext)
                && (!auto_only
                    || p.file_name()
                        .and_then(|s| s.to_str())
                        .map(|n| n.starts_with("auto-"))
                        .unwrap_or(false))
        })
        .collect();
    files.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    let mut deleted = Vec::new();
    for stale in files.into_iter().skip(keep) {
        if let Some(name) = stale.file_name().and_then(|s| s.to_str()) {
            let _ = fs::remove_file(&stale);
            if ext == "sqlite3" {
                let _ = fs::remove_file(stale.with_extension("sqlite3.meta.json"));
            }
            deleted.push(name.to_string());
        }
    }
    Ok(deleted)
}

fn unique_path(path: PathBuf) -> PathBuf {
    if !path.exists() {
        return path;
    }
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("backup");
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
    for i in 2..1000 {
        let candidate = path.with_file_name(format!("{stem}-{i}.{ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    path
}
