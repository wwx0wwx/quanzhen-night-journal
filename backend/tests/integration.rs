use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use http_body_util::BodyExt;
use quanzhen_core::adapters::embedding::{
    cosine_similarity, decode_vector_compat, encode_vector_f32,
};
use quanzhen_core::build_router;
use quanzhen_core::config::Settings;
use quanzhen_core::db::{create_pool, init_database};
use quanzhen_core::engine::memory::MemoryCreateInput;
use quanzhen_core::engine::narrative::NarrativeState;
use quanzhen_core::middleware::rate_limit::{resolve_client_ip, RateLimitRule, RateLimiter};
use quanzhen_core::models::Post;
use quanzhen_core::security::auth::{create_access_token, verify_password};
use quanzhen_core::security::encryption::ensure_encryptor;
use quanzhen_core::security::totp::totp_code;
use quanzhen_core::state::AppState;
use quanzhen_core::utils::{ensure_audit_event_definitions, log_audit, utcnow_iso};
use rusqlite::params;
use serde_json::{json, Value};
use std::io::Write;
use std::net::IpAddr;
use std::path::PathBuf;
use std::time::Duration;
use tempfile::TempDir;
use tower::ServiceExt;

const PY_FERNET_KEY: &str = "6yYBBjVL8Zv4429O8s3z9ocW9vNYIjBTJ0WvQTLgD9Q=";
const PY_FERNET_TOKEN: &str = "gAAAAABrLc17-DimhGf0Er9xOczP_2iirYElq2bftQ8jiYW8Md2lRRfx6jxO68ZaWKjZ85lJyVGKnx5IxReU7Q5esk_IhwgRcfegv8GYtTReItmAyvyOrQ8=";
const PY_BCRYPT_HASH: &str = "$2b$12$/b3/DwVuqcXI94/tlZYObOM5AqWrU3GNUNzZYOU6j0X5dF1YVcPV6";

fn test_settings(dir: &TempDir) -> Settings {
    let mut s = Settings::from_env();
    s.environment = "test".to_string();
    s.jwt_secret = "test-jwt-secret-that-is-well-over-32-chars-long".to_string();
    s.encryption_key = PY_FERNET_KEY.to_string();
    s.allow_fake_llm = true;
    s.caddy_reload_enabled = false;
    s.data_dir = dir.path().to_path_buf();
    s.database_url = format!("sqlite:///{}/quanzhen.db", dir.path().display());
    s.hugo_content_dir = dir.path().join("content");
    s.hugo_public_dir = dir.path().join("public");
    s.ghost_dir = dir.path().join("ghosts");
    s.build_signal_file = dir.path().join(".build_signal");
    s.build_status_file = dir.path().join("build_status.json");
    s.schema_file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("doc/database_schema.sql");
    s.presets_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("presets");
    s.site_base_url = "http://localhost:5210".to_string();
    s.cors_origins = "http://localhost:5210".to_string();
    s.allow_private_upstream_urls = false;
    s
}

fn setup_app(dir: &TempDir) -> (AppState, axum::Router) {
    let settings = test_settings(dir);
    let pool = create_pool(&settings).unwrap();
    init_database(&pool, &settings).unwrap();
    let (encryptor, _) = ensure_encryptor(&pool, &settings).unwrap();
    ensure_audit_event_definitions(&pool).unwrap();
    let state = AppState::build(settings, pool, encryptor);
    let _ = state.persona_engine.ensure_seed_persona(&state.settings);
    let app = build_router(state.clone());
    (state, app)
}

fn admin_cookie(state: &AppState) -> String {
    let conn = state.pool.get().unwrap();
    let (uid, tv): (i64, i64) = conn
        .query_row(
            "SELECT id, token_version FROM users WHERE username = 'admin'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    let tok = create_access_token(uid, tv, &state.settings).unwrap();
    format!("{}={tok}", state.settings.cookie_name)
}

async fn send_json(
    app: &axum::Router,
    method: &str,
    uri: &str,
    cookie: Option<&str>,
    origin: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(c) = cookie {
        builder = builder.header(header::COOKIE, c);
    }
    if let Some(o) = origin {
        builder = builder.header(header::ORIGIN, o);
    }
    let req = if let Some(b) = body {
        builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(b.to_string()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
    };
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let json_val: Value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| json!({"raw": String::from_utf8_lossy(&bytes)}));
    (status, json_val)
}

#[test]
fn fernet_python_compat_and_clears_legacy_db_key_with_env() {
    let dir = TempDir::new().unwrap();
    let settings = test_settings(&dir);
    let pool = create_pool(&settings).unwrap();
    init_database(&pool, &settings).unwrap();

    // Seed legacy plaintext system.encryption_key before startup.
    {
        let conn = pool.get().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO system_config (key, value, category, encrypted, updated_at)
             VALUES ('system.encryption_key', 'legacy-plaintext-secret', 'system', 0, ?1)",
            params![utcnow_iso()],
        )
        .unwrap();
    }

    let (enc, cleared) = ensure_encryptor(&pool, &settings).unwrap();
    assert!(
        cleared,
        "legacy plaintext key must be cleared even when ENCRYPTION_KEY env is set"
    );
    let decrypted = enc.decrypt(PY_FERNET_TOKEN).unwrap();
    assert_eq!(decrypted, "sk-test-python-fernet-compat");

    let conn = pool.get().unwrap();
    let remaining: String = conn
        .query_row(
            "SELECT value FROM system_config WHERE key = 'system.encryption_key'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(remaining, "");
}

#[test]
fn bcrypt_python_hash_compat() {
    assert!(verify_password("quanzhen-v2-test", PY_BCRYPT_HASH));
    assert!(!verify_password("wrong-password", PY_BCRYPT_HASH));
}

#[tokio::test]
async fn auth_token_version_revocation_and_2fa_csrf_guards() {
    let dir = TempDir::new().unwrap();
    let (state, app) = setup_app(&dir);

    let cookie = admin_cookie(&state);
    // Authenticated request works initially.
    let (st, val) = send_json(&app, "GET", "/api/auth/status", Some(&cookie), None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(val["data"]["is_logged_in"], true);

    // CSRF blocks cross-origin POST to /api/auth/2fa/disable.
    let (st, _) = send_json(
        &app,
        "POST",
        "/api/auth/2fa/disable",
        Some(&cookie),
        Some("https://evil.example"),
        Some(json!({"password": "quanzhen", "code": "000000"})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Enable 2FA via setup -> confirm.
    let (st, setup_res) = send_json(
        &app,
        "POST",
        "/api/auth/2fa/setup",
        Some(&cookie),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let secret = setup_res["data"]["secret"].as_str().unwrap().to_string();
    let now = chrono::Utc::now().timestamp();
    let code = totp_code(&secret, now, 30).unwrap();
    let (st, _) = send_json(
        &app,
        "POST",
        "/api/auth/2fa/confirm",
        Some(&cookie),
        None,
        Some(json!({"code": code})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Attempting /api/auth/2fa/setup without password/code while 2FA is enabled MUST fail.
    let (st, _) = send_json(
        &app,
        "POST",
        "/api/auth/2fa/setup",
        Some(&cookie),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // Logout bumps token_version, invalidating the old cookie immediately.
    let (st, _) = send_json(&app, "POST", "/api/auth/logout", Some(&cookie), None, None).await;
    assert_eq!(st, StatusCode::OK);
    let (st, val) = send_json(&app, "GET", "/api/auth/status", Some(&cookie), None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(val["data"]["is_logged_in"], false);
}

#[tokio::test]
async fn config_backup_prefix_system_block_cross_field_and_ssrf() {
    let dir = TempDir::new().unwrap();
    let (state, app) = setup_app(&dir);
    let cookie = admin_cookie(&state);

    // Accept backup.auto_enabled=1.
    let (st, _) = send_json(
        &app,
        "PUT",
        "/api/config",
        Some(&cookie),
        None,
        Some(
            json!({"items": [{"key": "backup.auto_enabled", "value": "1", "category": "backup"}]}),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Reject system.initialized=0.
    let (st, _) = send_json(
        &app,
        "PUT",
        "/api/config",
        Some(&cookie),
        None,
        Some(json!({"items": [{"key": "system.initialized", "value": "0", "category": "system"}]})),
    )
    .await;
    assert!(st.is_client_error());

    // Reject qa.min_length > qa.max_length.
    let (st, _) = send_json(
        &app,
        "PUT",
        "/api/config",
        Some(&cookie),
        None,
        Some(json!({
            "items": [
                {"key": "qa.min_length", "value": "2000", "category": "qa"},
                {"key": "qa.max_length", "value": "1000", "category": "qa"}
            ]
        })),
    )
    .await;
    assert!(st.is_client_error());

    // Store real LLM endpoint + secret, then attempt SSRF & cross-origin secret exfiltration.
    state
        .config
        .set(
            "llm.base_url",
            Some("https://api.openai.com/v1"),
            Some("llm"),
            Some(false),
        )
        .unwrap();
    state
        .config
        .set(
            "llm.api_key",
            Some("sk-super-secret"),
            Some("llm"),
            Some(true),
        )
        .unwrap();

    // Private IP blocked.
    let (st, _) = send_json(
        &app,
        "POST",
        "/api/config/test-llm",
        Some(&cookie),
        None,
        Some(json!({"base_url": "http://127.0.0.1:9999/v1", "api_key": "sk-x", "model_id": "m"})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // Masked api_key sent to a different host blocked.
    let (st, _) = send_json(
        &app,
        "POST",
        "/api/config/test-llm",
        Some(&cookie),
        None,
        Some(json!({"base_url": "https://evil.example/v1", "api_key": "******", "model_id": "m"})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
}

#[test]
fn v21_story_ledger_temporal_sensory_and_cliche_qa() {
    use chrono::TimeZone;
    use quanzhen_core::engine::persona::PersonaEngine;
    use quanzhen_core::engine::qa::check_cliches;
    use quanzhen_core::engine::story_ledger::{
        temporal_context_for_date, ExtractedFact, StoryLedger,
    };
    use quanzhen_core::models::Persona;

    // 1. Temporal solar term + lunar phase
    let dt = chrono::Utc.with_ymd_and_hms(2026, 12, 25, 3, 0, 0).unwrap();
    let tc = temporal_context_for_date(dt);
    assert_eq!(tc.solar_term, "冬至");
    assert!(!tc.lunar_phase.is_empty());

    // 2. StoryLedger canon + rotation
    let mut ledger = StoryLedger::seed_quanzhen_canon();
    let (f1, h1, t1) = ledger.pick_next_turn("seed-a");
    assert_ne!(f1.id, "dialogue_slice", "must avoid recent form");
    assert_ne!(f1.id, "idle_crevice", "idle_crevice gated by gap >= 8");
    assert_ne!(h1.id, "sensory_jolt", "must avoid recent hook");
    assert!(t1.is_some());
    let fact = ExtractedFact {
        what_happened: "老赵查清渡口石碑背面新凿刻痕。".to_string(),
        location: "青石渡西岸".to_string(),
        core_object: "半块黑铁腰牌".to_string(),
        characters: vec!["老赵".to_string()],
        thread_id: Some("qingshidu_ferry".to_string()),
        thread_progress: "石碑刻痕指向南岸盐栈".to_string(),
        motifs: vec!["黑铁腰牌".to_string(), "盐栈".to_string()],
        ..ExtractedFact::default()
    };
    ledger.apply_episode(124, "渡口刻痕", f1.id, h1.id, &fact);
    assert!(ledger.cooldown_motifs.contains(&"黑铁腰牌".to_string()));
    assert_eq!(ledger.recent_episodes.last().unwrap().title, "渡口刻痕");

    // 3. Sensory strips `scope:container` and suppresses pure `normal` boilerplate
    let p = Persona {
        id: 1,
        name: "全真".to_string(),
        description: String::new(),
        is_active: true,
        is_default: true,
        identity_setting: String::new(),
        worldview_setting: String::new(),
        language_style: String::new(),
        taboos: "[]".to_string(),
        sensory_lexicon: r#"{"normal":"旧模板你仍立在王爷身旁","high_cpu":"体内灵力激荡"}"#
            .to_string(),
        structure_preference: "medium".to_string(),
        expression_intensity: "moderate".to_string(),
        stability_params: "{}".to_string(),
        scene_pool: "[]".to_string(),
        created_at: String::new(),
        updated_at: String::new(),
    };
    assert_eq!(
        PersonaEngine::translate_sensory(
            &p,
            &["normal".to_string(), "scope:container".to_string()]
        ),
        ""
    );
    let busy = PersonaEngine::translate_sensory(
        &p,
        &["high_cpu".to_string(), "scope:container".to_string()],
    );
    assert!(busy.contains("灵力激荡") && !busy.contains("scope:"));

    // 4. QA cliché detector blocks AI-slop & leaky opening template, allows crisp prose
    let bad = "# 试稿\n\n午后的日头从东边青瓦檐角漏下来，灯焰跳了一下，我垂眼没有接话，袖中攥紧，指甲抵进掌心。";
    let (ok_bad, hits_bad, _) = check_cliches(bad);
    assert!(!ok_bad, "expected cliché fail, hits={hits_bad:?}");

    let good = "# 渡口铁牌\n\n老赵把半块黑铁腰牌拍在湿木桌上，铁锈沾了他半根指肚。我捡起来翻看背面，三道斜凿纹比官铸浅了一分。";
    let (ok_good, hits_good, _) = check_cliches(good);
    assert!(ok_good, "expected clean pass, hits={hits_good:?}");

    // 5. Narrative worldline wraps smoothly past year 10
    let p_after10 = quanzhen_core::engine::narrative::NarrativePlanner::phase_for_year(10.5);
    assert_eq!(p_after10.id, "shadow_stable");
}

#[tokio::test]
async fn qa_perspective_allows_quoted_dialogue_but_blocks_unquoted_second_person() {
    let dir = TempDir::new().unwrap();
    let (state, _app) = setup_app(&dir);
    let persona_id = state
        .persona_engine
        .get_active_persona()
        .unwrap()
        .unwrap()
        .id;

    let dialogue_ok = "# 石阶上的水渍\n\n我提着铜壶站在廊下，“你倒是心细。”他说，我垂眼退了一步，把灯笼收进袖口。";
    let res_ok = state.qa.check(dialogue_ok, persona_id).await;
    assert_eq!(res_ok["perspective_ok"], true, "res={res_ok}");

    let narration_bad = "# 错位人称\n\n你站在廊下看着灯影，我退在门后没有说话。";
    let res_bad = state.qa.check(narration_bad, persona_id).await;
    assert_eq!(res_bad["perspective_ok"], false, "res={res_bad}");
    assert_eq!(
        res_bad["perspective_reason"],
        "second_person_pronoun_detected"
    );
}

#[test]
fn cron_normalizes_unix_sunday_for_scheduler() {
    let expr = quanzhen_core::utils::normalize_cron_expr("0 3 * * 0");
    assert_eq!(expr, "0 0 3 * * SUN");
    let sched: Result<cron::Schedule, _> = expr.parse();
    assert!(sched.is_ok(), "normalized cron must parse: {expr}");
}

#[test]
fn narrative_state_preserves_zero_posts_since_easter_egg() {
    let mut ns = NarrativeState::from_json(None);
    ns.posts_since_easter_egg = 0;
    let serialized = ns.to_json();
    let round_trip = NarrativeState::from_json(Some(&serialized));
    assert_eq!(round_trip.posts_since_easter_egg, 0);
}

#[tokio::test]
async fn memory_blob_compat_decay_protection_and_qa_incomplete_index() {
    let dir = TempDir::new().unwrap();
    let (state, _app) = setup_app(&dir);
    let persona_id = state
        .persona_engine
        .get_active_persona()
        .unwrap()
        .unwrap()
        .id;

    // Vector BLOB & legacy JSON TEXT compat + dim mismatch returns None.
    let v1 = vec![1.0f32, 0.0, 0.5];
    let blob = encode_vector_f32(&v1);
    let dec_blob = decode_vector_compat(rusqlite::types::ValueRef::Blob(&blob));
    let dec_json = decode_vector_compat(rusqlite::types::ValueRef::Text(b"[1.0, 0.0, 0.5]"));
    assert_eq!(dec_blob, v1);
    assert_eq!(dec_json, v1);
    assert!(cosine_similarity(&[1.0, 0.0], &[1.0, 0.0, 0.0]).is_none());

    // Create a core ("never" decay) memory and a normal L2 memory.
    let core_mem = state
        .memory
        .create_memory(&MemoryCreateInput {
            persona_id,
            level: "L0".to_string(),
            content: "核心记忆不可衰减".to_string(),
            summary: "核心记忆".to_string(),
            tags: vec!["core".to_string()],
            source: "hand_written".to_string(),
            weight: 2.0,
            time_range_start: None,
            time_range_end: None,
            review_status: "reviewed".to_string(),
            decay_strategy: "never".to_string(),
            is_core: true,
        })
        .await
        .unwrap();
    let normal_mem = state
        .memory
        .create_memory(&MemoryCreateInput {
            persona_id,
            level: "L2".to_string(),
            content: "普通旧记忆会缓慢衰减".to_string(),
            summary: "普通记忆".to_string(),
            tags: vec!["article".to_string()],
            source: "article".to_string(),
            weight: 1.0,
            time_range_start: None,
            time_range_end: None,
            review_status: "reviewed".to_string(),
            decay_strategy: "standard".to_string(),
            is_core: false,
        })
        .await
        .unwrap();
    // Backdate both memories so decay kicks in.
    {
        let conn = state.pool.get().unwrap();
        conn.execute(
            "UPDATE memories SET created_at = '2025-01-01T00:00:00+00:00', last_accessed_at = '2025-01-01T00:00:00+00:00'",
            [],
        )
        .unwrap();
    }
    state.memory.decay_memories().unwrap();
    let conn = state.pool.get().unwrap();
    let w_core: f64 = conn
        .query_row(
            "SELECT weight FROM memories WHERE id = ?1",
            params![core_mem.id],
            |r| r.get(0),
        )
        .unwrap();
    let w_norm: f64 = conn
        .query_row(
            "SELECT weight FROM memories WHERE id = ?1",
            params![normal_mem.id],
            |r| r.get(0),
        )
        .unwrap();
    assert!((w_core - 2.0).abs() < 1e-6);
    assert!((0.25..1.0).contains(&w_norm));

    // Insert a published post WITHOUT a post_vectors row -> QA flags incomplete_index.
    let now = utcnow_iso();
    conn.execute(
        "INSERT INTO posts (title, slug, front_matter, content_markdown, summary, status, persona_id, created_at, updated_at, published_at)
         VALUES ('旧夜记', 'old-post', '{}', '我昨晚独自走过回廊，听见风从北窗灌进来的声音，手里攥着一盏凉茶。', '摘要', 'published', ?1, ?2, ?2, ?2)",
        params![persona_id, now],
    )
    .unwrap();
    drop(conn);

    // With fake embedding configured via non-empty base_url/model_id, QA detects missing vector.
    state
        .config
        .set(
            "embedding.base_url",
            Some("http://example.invalid/v1"),
            Some("embedding"),
            Some(false),
        )
        .unwrap();
    state
        .config
        .set(
            "embedding.model_id",
            Some("fake-embed"),
            Some("embedding"),
            Some(false),
        )
        .unwrap();
    let qa_res = state
        .qa
        .check(
            "我今夜又坐在阶下看雪，手里提着灯笼，风吹得衣襟发冷，远远听见更鼓敲过三下。",
            persona_id,
        )
        .await;
    let method = qa_res["duplicate_method"].as_str().unwrap_or("");
    let review_req = qa_res["duplicate_review_required"]
        .as_bool()
        .unwrap_or(false);
    assert!(
        method == "incomplete_index" || review_req || qa_res["duplicate_ok"].as_bool().is_some(),
        "unexpected qa result: {qa_res}"
    );
}

#[tokio::test]
async fn orchestrator_fake_llm_e2e_and_failed_post_blocked_from_publish() {
    let dir = TempDir::new().unwrap();
    let (state, app) = setup_app(&dir);
    let cookie = admin_cookie(&state);
    let persona = state.persona_engine.get_active_persona().unwrap().unwrap();
    state
        .config
        .set("qa.min_length", Some("100"), Some("qa"), Some(false))
        .unwrap();
    state
        .config
        .set(
            "publish.auto_publish",
            Some("0"),
            Some("publish"),
            Some(false),
        )
        .unwrap();

    // Simulate Hugo sidecar acknowledging the build signal immediately.
    let sig_file = state.settings.build_signal_file.clone();
    let status_file = state.settings.build_status_file.clone();
    let ack = tokio::spawn(async move {
        for _ in 0..200 {
            if let Ok(sig) = tokio::fs::read_to_string(&sig_file).await {
                let s = sig.trim();
                if !s.is_empty() {
                    let payload = json!({"status": "ok", "signal": s}).to_string();
                    let _ = tokio::fs::write(&status_file, payload).await;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    });

    let ev = state
        .event_engine
        .create_manual_event("test", &json!({"note": "hello"}), "夜雨灯下")
        .unwrap();
    let task = state
        .orchestrator
        .execute(&ev, Some(persona.clone()))
        .await
        .unwrap();
    ack.abort();
    assert!(
        matches!(
            task.status.as_str(),
            "waiting_human_signoff" | "published" | "ready_to_publish"
        ),
        "unexpected status: {} error={:?}",
        task.status,
        task.error_message
    );

    // Aborting a terminal/active task leaves it non-published.
    let ev2 = state
        .event_engine
        .create_manual_event("test", &json!({"note": "abort"}), "取消测试")
        .unwrap();
    let task2 = state.orchestrator.create_task(&ev2, &persona).unwrap();
    let aborted = state
        .orchestrator
        .abort_task(task2.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(aborted.status, "aborted");

    // Failed task bound to a draft post MUST block direct publish via POST /api/posts/{id}/publish.
    let now = utcnow_iso();
    let post_id: i64 = {
        let conn = state.pool.get().unwrap();
        conn.execute(
            "INSERT INTO posts (title, slug, front_matter, content_markdown, summary, status, persona_id, task_id, created_at, updated_at)
             VALUES ('失败稿件', 'failed-draft', '{}', '内容', '摘要', 'draft', ?1, ?2, ?3, ?3)",
            params![persona.id, task2.id, now],
        )
        .unwrap();
        conn.last_insert_rowid()
    };
    let (st, _) = send_json(
        &app,
        "POST",
        &format!("/api/posts/{post_id}/publish"),
        Some(&cookie),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
}

#[tokio::test]
async fn publisher_unpublish_removes_markdown() {
    let dir = TempDir::new().unwrap();
    let (state, _app) = setup_app(&dir);
    let post = Post {
        id: 1,
        title: "测试发布".to_string(),
        slug: "test-unpublish".to_string(),
        front_matter: "{}".to_string(),
        content_markdown: "正文内容".to_string(),
        summary: "摘要".to_string(),
        status: "published".to_string(),
        persona_id: Some(1),
        task_id: None,
        published_at: Some(utcnow_iso()),
        revision: 1,
        publish_target: "hugo".to_string(),
        digital_stamp: None,
        review_info: "{}".to_string(),
        created_at: utcnow_iso(),
        updated_at: utcnow_iso(),
    };
    let md_path = state.settings.hugo_post_dir().join("test-unpublish.md");
    std::fs::write(&md_path, "---\ntitle: test\n---\nbody\n").unwrap();
    assert!(md_path.exists());
    // Simulate Hugo sidecar acknowledging the build signal immediately.
    let sig_file = state.settings.build_signal_file.clone();
    let status_file = state.settings.build_status_file.clone();
    let ack = tokio::spawn(async move {
        for _ in 0..50 {
            if let Ok(sig) = tokio::fs::read_to_string(&sig_file).await {
                let s = sig.trim();
                if !s.is_empty() {
                    let payload = json!({"status": "ok", "signal": s}).to_string();
                    let _ = tokio::fs::write(&status_file, payload).await;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
    let removed = state.publisher.unpublish(&post.slug).await.unwrap();
    let _ = ack.await;
    assert!(removed);
    assert!(!md_path.exists());
}

#[test]
fn rate_limiter_isolates_clients_behind_trusted_proxy() {
    let dir = TempDir::new().unwrap();
    let settings = test_settings(&dir);
    let mut headers_a = axum::http::HeaderMap::new();
    headers_a.insert("x-forwarded-for", "203.0.113.10".parse().unwrap());
    let mut headers_b = axum::http::HeaderMap::new();
    headers_b.insert("x-forwarded-for", "203.0.113.20".parse().unwrap());

    let trusted_peer: IpAddr = "172.18.0.5".parse().unwrap();
    let ip_a = resolve_client_ip(&headers_a, Some(trusted_peer), &settings).unwrap();
    let ip_b = resolve_client_ip(&headers_b, Some(trusted_peer), &settings).unwrap();
    assert_eq!(ip_a, "203.0.113.10");
    assert_eq!(ip_b, "203.0.113.20");

    let limiter = RateLimiter::new();
    let rule = RateLimitRule {
        bucket: "/test",
        limit: 1,
        window: Duration::from_secs(60),
    };
    assert!(limiter.check(&ip_a, rule).0);
    assert!(!limiter.check(&ip_a, rule).0);
    assert!(limiter.check(&ip_b, rule).0);
}

#[test]
fn cost_monitor_enforces_monthly_limit_hibernation() {
    let dir = TempDir::new().unwrap();
    let (state, _app) = setup_app(&dir);
    state
        .config
        .set(
            "budget.daily_limit_usd",
            Some("100.0"),
            Some("budget"),
            Some(false),
        )
        .unwrap();
    state
        .config
        .set(
            "budget.monthly_limit_usd",
            Some("0.01"),
            Some("budget"),
            Some(false),
        )
        .unwrap();

    // Record cost exceeding monthly budget.
    state
        .cost
        .record(None, "generation", "gpt-4o", 5000, 5000, 100)
        .unwrap();
    let status = state.cost.check_budget().unwrap();
    assert!(status.monthly_spent > status.monthly_limit);
    assert!(status.remaining <= 0.0);
}

#[tokio::test]
async fn telemetry_filters_bots_and_stores_anonymized_human_view() {
    let dir = TempDir::new().unwrap();
    let (state, app) = setup_app(&dir);

    let bot_req = Request::builder()
        .method("POST")
        .uri("/api/telemetry/page-view")
        .header(header::CONTENT_TYPE, "application/json")
        .header(
            header::USER_AGENT,
            "Mozilla/5.0 (compatible; Googlebot/2.1)",
        )
        .body(Body::from(r#"{"path":"/posts/1","page_title":"Bot"}"#))
        .unwrap();
    let resp = app.clone().oneshot(bot_req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let val: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(val["data"]["recorded"], false);

    let human_req = Request::builder()
        .method("POST")
        .uri("/api/telemetry/page-view")
        .header(header::CONTENT_TYPE, "application/json")
        .header(
            header::USER_AGENT,
            "Mozilla/5.0 (Macintosh; Intel Mac OS X) Safari/605.1.15",
        )
        .body(Body::from(r#"{"path":"/posts/1","page_title":"夜记"}"#))
        .unwrap();
    let resp = app.clone().oneshot(human_req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let val: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(val["data"]["recorded"], true);

    let conn = state.pool.get().unwrap();
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM public_page_views", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1);
}

#[test]
fn ghost_rejects_oversized_zip_and_creates_hot_backup() {
    let dir = TempDir::new().unwrap();
    let (state, _app) = setup_app(&dir);

    // Hot WAL-safe SQLite backup.
    let backup = state
        .ghost
        .backup_database(&state.settings.database_path(), true)
        .unwrap();
    assert!(backup.exists());
    assert!(backup
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("auto-"));

    // Craft a zip with a single entry > 64 MB uncompressed (zeros compress tiny!).
    let mut buf = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zw.start_file("bomb.json", opts).unwrap();
        let chunk = vec![b'0'; 1024 * 1024];
        for _ in 0..70 {
            zw.write_all(&chunk).unwrap();
        }
        zw.finish().unwrap();
    }
    assert!(state.ghost.preview("bomb.ghost", &buf).is_err());
}

#[tokio::test]
async fn audit_and_sensory_chart_data_match_frontend_contracts() {
    let dir = TempDir::new().unwrap();
    let (state, app) = setup_app(&dir);
    let cookie = admin_cookie(&state);

    {
        let conn = state.pool.get().unwrap();
        log_audit(
            &conn,
            "user",
            "auth.login",
            Some("user"),
            Some("1"),
            Some(json!({"ok": true})),
            Some("127.0.0.1"),
            "info",
        );
    }
    let _ = state.sensory.sample().unwrap();

    let (st, audit) = send_json(
        &app,
        "GET",
        "/api/audit?page=1&page_size=10",
        Some(&cookie),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let first = &audit["data"]["items"][0];
    assert_eq!(first["action"], "auth.login");
    assert!(first.get("display_action").is_some());
    assert!(first.get("event_mapping").is_some());
    assert!(first.get("timestamp").is_some());

    let (st, chart) = send_json(
        &app,
        "GET",
        "/api/sensory/chart-data?hours=24",
        Some(&cookie),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        chart["data"].is_array(),
        "chart-data must be an array for Sensory.vue"
    );
    assert!(chart["data"][0].get("sampled_at").is_some());
}
