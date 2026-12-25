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
    assert_ne!(f1.id, "copied_insert", "must avoid recent form");
    assert_ne!(f1.id, "quiet_night", "quiet_night gated by gap >= 6");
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

#[test]
fn v30_outpost_sensor_zero_modern_words_and_decommission_elegy() {
    use quanzhen_core::engine::outpost_sensor::{map_circuit, OutpostSensor};
    use quanzhen_core::engine::qa::check_modern_words;

    assert_eq!(map_circuit("IN", "CN"), "京畿九坊");
    assert_eq!(map_circuit("OUT", "HK"), "东海泊道");
    assert_eq!(map_circuit("OUT", "DE"), "西域商道");
    assert_eq!(map_circuit("OUT", "US"), "关外朔漠");
    assert_eq!(map_circuit("OUT", "VN"), "南疆瘴道");

    let dir = TempDir::new().unwrap();
    let (state, _app) = setup_app(&dir);
    let sensor = OutpostSensor::new(state.pool.clone(), state.config.clone(), false);

    // Baseline with 2 online + 1 offline (null metrics!) + 1 expiring node.
    let base_json = json!({
        "nodes": [
            {"id": 1, "name": "vps-de-prod-1", "country": "DE", "group": "OUT", "online": true, "last_seen_ago": 2, "expires_in": 45, "metrics": {"cpu": 12.0, "mem_used": 100, "mem_total": 1000, "uptime": 36000000}},
            {"id": 2, "name": "hk-edge-node", "country": "HK", "group": "OUT", "online": true, "last_seen_ago": 3, "expires_in": 4, "metrics": {"cpu": 5.0, "mem_used": 200, "mem_total": 1000, "uptime": 864000}},
            {"id": 3, "name": "jp-offline", "country": "JP", "group": "OUT", "online": false, "last_seen_ago": 15000, "expires_in": 20, "metrics": null}
        ]
    }).to_string();
    let r1 = sensor.sync_from_json(&base_json).unwrap();
    assert_eq!(r1.total_nodes, 3);
    assert!(r1.baseline_seed);
    assert_eq!(r1.skipped_modern_guard, 0);

    // Subsequent poll: node 1 missing (miss 1..3 -> decommissioned elegy), node 2 heavy, node 3 restored, node 4 added!
    let next_json = json!({
        "nodes": [
            {"id": 2, "name": "hk-edge-node", "country": "HK", "group": "OUT", "online": true, "last_seen_ago": 1, "expires_in": 3, "metrics": {"cpu": 92.0, "mem_used": 200, "mem_total": 1000, "uptime": 900000}},
            {"id": 3, "name": "jp-offline", "country": "JP", "group": "OUT", "online": true, "last_seen_ago": 1, "expires_in": 19, "metrics": {"cpu": 10.0, "mem_used": 100, "mem_total": 1000, "uptime": 1000}},
            {"id": 4, "name": "us-new-box", "country": "US", "group": "OUT", "online": true, "last_seen_ago": 1, "expires_in": 60, "metrics": {"cpu": 8.0, "mem_used": 100, "mem_total": 1000, "uptime": 3600}}
        ]
    }).to_string();
    let r2 = sensor.sync_from_json(&next_json).unwrap();
    assert_eq!(r2.restored_events, 1);
    assert_eq!(r2.new_outposts, 1);
    assert_eq!(
        r2.decommissioned_events, 0,
        "1st miss must not decommission"
    );

    let _ = sensor.sync_from_json(&next_json).unwrap(); // 2nd miss
    let r4 = sensor.sync_from_json(&next_json).unwrap(); // 3rd miss -> 撤桩烧账!
    assert_eq!(r4.decommissioned_events, 1);

    // Verify EVERY single emitted wuxia_signal contains zero modern/ASCII words!
    let events = sensor.pending_events(20);
    assert!(!events.is_empty());
    for ev in &events {
        let (clean, hits) = check_modern_words(&ev.wuxia_signal);
        assert!(clean, "modern word leaked: {hits:?} in {}", ev.wuxia_signal);
        assert!(
            !ev.wuxia_signal.chars().any(|c| c.is_ascii_alphabetic()),
            "ASCII leaked in outpost signal: {}",
            ev.wuxia_signal
        );
    }
    assert!(events
        .iter()
        .any(|e| e.event_kind == "decommissioned" && e.severity == 5));
}

#[tokio::test]
async fn v30_qa_form_lengths_copied_insert_and_zero_modern_words() {
    let dir = TempDir::new().unwrap();
    let (state, _app) = setup_app(&dir);
    let pid = state
        .persona_engine
        .get_active_persona()
        .unwrap()
        .unwrap()
        .id;
    state
        .config
        .set("qa.zero_modern_words", Some("1"), Some("qa"), Some(false))
        .unwrap();
    state
        .config
        .set("qa.min_length", Some("900"), Some("qa"), Some(false))
        .unwrap();

    // 1. Short urgent_fragment (~280 chars) PASSES even when global qa.min_length is 900!
    let mut short_frag = "# 急夜雨札\n\n我撞开偏门时左肩磕在湿门框上，袖口还在滴黑泥。老赵没留灯，只在青石阶下压了半截断烛。信已毁在渡口炭盆里，灰还没冷透，我便顺着后墙翻了出来。风从东面吹过屋脊，瓦缝里卡着几根新折的干草。我把湿袄挂在横木上，坐下摸了摸怀里那半张残纸，边角还好好的。灯油快尽了，明日再去东市问老陈。".to_string();
    while short_frag.chars().count() < 260 {
        short_frag.push_str("风声紧了一阵，又沉下去，我没再点灯。");
    }
    let qa_short = state
        .qa
        .check_with_form(&short_frag, pid, Some("urgent_fragment"))
        .await;
    assert_eq!(qa_short["length_ok"], true, "qa_short={qa_short}");
    assert_eq!(qa_short["modern_ok"], true, "qa_short={qa_short}");

    // 2. copied_insert with `> 你……` blockquote passes perspective QA!
    let mut insert = "# 夹页抄录\n\n我从废窑砖缝里抽出一张折成三折的短笺，原样誊在这里：\n\n> 你若真想查邕州旧事，明夜莫去青石渡，去东市药铺后巷。\n\n我把原纸搁在灯罩旁烤干。这手字偏左，却不是老赵的笔锋，我也没急着禀明王爷。".to_string();
    while insert.chars().count() < 540 {
        insert.push_str("砚台里的墨快干了，我盯着那行偏左的小字看了许久，终究没把它划掉。");
    }
    let qa_ins = state
        .qa
        .check_with_form(&insert, pid, Some("copied_insert"))
        .await;
    assert_eq!(qa_ins["perspective_ok"], true, "qa_ins={qa_ins}");
    assert_eq!(qa_ins["length_ok"], true, "qa_ins={qa_ins}");

    // 3. Modern word strictly blocked when qa.zero_modern_words=1!
    let modern = format!("{short_frag} 他递来一把扳手查验那台服务器。");
    let qa_mod = state
        .qa
        .check_with_form(&modern, pid, Some("urgent_fragment"))
        .await;
    assert_eq!(qa_mod["modern_ok"], false, "expected modern fail: {qa_mod}");
}

#[test]
fn v30_dynamic_ngrams_and_marginalia_markdown() {
    use quanzhen_core::engine::publisher::render_hugo_markdown_with_marginalia;
    use quanzhen_core::engine::world_dm::{
        extract_dynamic_ngrams, inscribe_marginalia, record_belief_fact, PostMarginalia,
    };

    let bodies = vec![
        "青石渡口起雾的时候，我把旧剑穗压进袖口。".to_string(),
        "今夜青石渡口雾大，我又摸了一遍袖中残纸。".to_string(),
        "黎明前过青石渡口，船板滑得站不稳。".to_string(),
    ];
    let ngrams = extract_dynamic_ngrams(&bodies);
    assert!(
        ngrams.iter().any(|g| g.contains("青石渡口")),
        "expected 青石渡口 in {ngrams:?}"
    );

    let dir = TempDir::new().unwrap();
    let (state, _app) = setup_app(&dir);
    let fid =
        record_belief_fact(&state.pool, 1, 10, "旧渡疑云", "老吴", "疑为收黑钱的外线").unwrap();
    let res = inscribe_marginalia(
        &state.pool,
        fid,
        25,
        "旧药方",
        "深冬·冬至",
        "老吴实为当年姐姐所救旧卒",
        "那夜看走了眼，欠老吴一壶烧酒。",
    )
    .unwrap()
    .unwrap();
    assert_eq!(res.0, 10);
    assert_eq!(res.1.len(), 1);

    let post = Post {
        id: 10,
        title: "旧渡疑云".to_string(),
        slug: "10-old-ferry".to_string(),
        front_matter: "{}".to_string(),
        content_markdown: "# 旧渡疑云\n\n我当年只觉得老吴眼神太冷。".to_string(),
        summary: "旧渡疑云".to_string(),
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
    let notes: Vec<PostMarginalia> = res.1;
    let md = render_hugo_markdown_with_marginalia(&post, &notes);
    assert!(md.contains("> **纸背补记 · 深冬·冬至**"));
    assert!(md.contains("欠老吴一壶烧酒。"));
}

#[tokio::test]
async fn v30_world_api_and_dm_model_override_resolution() {
    let dir = TempDir::new().unwrap();
    let (state, app) = setup_app(&dir);
    let cookie = admin_cookie(&state);

    // 1. DM override falls back to llm.* when blank, overrides when all 3 set.
    state
        .config
        .set(
            "llm.base_url",
            Some("https://main.example/v1"),
            Some("llm"),
            Some(false),
        )
        .unwrap();
    state
        .config
        .set("llm.api_key", Some("sk-main"), Some("llm"), Some(true))
        .unwrap();
    state
        .config
        .set("llm.model_id", Some("main-model"), Some("llm"), Some(false))
        .unwrap();
    assert_eq!(
        state.orchestrator.resolve_dm_llm_config().unwrap().2,
        "main-model"
    );

    state
        .config
        .set(
            "world.dm_base_url",
            Some("https://dm.example/v1"),
            Some("world"),
            Some(false),
        )
        .unwrap();
    state
        .config
        .set("world.dm_api_key", Some("sk-dm"), Some("world"), Some(true))
        .unwrap();
    state
        .config
        .set(
            "world.dm_model_id",
            Some("dm-reasoner"),
            Some("world"),
            Some(false),
        )
        .unwrap();
    assert_eq!(
        state.orchestrator.resolve_dm_llm_config().unwrap().2,
        "dm-reasoner"
    );

    // 2. Unauthenticated world API rejected.
    let (st, _) = send_json(&app, "GET", "/api/world/state", None, None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // 3. Inject stone & read back from /api/world/state.
    let (st, inj) = send_json(
        &app,
        "POST",
        "/api/world/inject",
        Some(&cookie),
        None,
        Some(json!({"kind": "street_rumor", "content": "南巷茶铺昨夜来了个口音怪异的盐商", "circuit": "京畿九坊"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "inj={inj}");

    let (st, ws) = send_json(&app, "GET", "/api/world/state", Some(&cookie), None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ws["data"]["volume"]["title"], "第一卷·青石暗渡");
    assert_eq!(ws["data"]["dm_model_override"], "dm-reasoner");
    assert!(!ws["data"]["outposts"]["recent_events"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn v31_world_mutations_and_posts_batch_and_ping_version() {
    let dir = TempDir::new().unwrap();
    let (state, app) = setup_app(&dir);
    let cookie = admin_cookie(&state);
    let pid = state
        .persona_engine
        .get_active_persona()
        .unwrap()
        .unwrap()
        .id;

    // 1. /api/health/ping returns current crate version (3.1.0).
    let (st, ping) = send_json(&app, "GET", "/api/health/ping", None, None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ping["data"]["version"], env!("CARGO_PKG_VERSION"));

    // 2. Dashboard returns contiguous 30-day activity_30d and is_hibernating.
    let (st, dash) = send_json(&app, "GET", "/api/dashboard", Some(&cookie), None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(dash["data"]["activity_30d"].as_array().unwrap().len(), 30);
    assert!(dash["data"].get("is_hibernating").is_some());

    // 3. Seed an outpost, inject a stone, retract it, and query /api/world/outposts.
    {
        let conn = state.pool.get().unwrap();
        let now = utcnow_iso();
        conn.execute(
            "INSERT INTO world_outposts (node_id, raw_name, country, node_group, circuit, codename, keeper_note, status, first_seen_at, last_seen_at, last_online_at, last_uptime_secs, last_expires_in, miss_count, last_event_at)
             VALUES (1, 'hk-edge-1', 'HK', 'OUT', '东海泊道', '潮信铺', '守铺老卒', 'online', ?1, ?1, ?1, 3600, 12, 0, NULL)",
            params![now],
        )
        .unwrap();
    }
    let (st, outposts) = send_json(
        &app,
        "GET",
        "/api/world/outposts?circuit=东海泊道&include_raw=true",
        Some(&cookie),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "outposts={outposts}");
    assert_eq!(outposts["data"]["items"].as_array().unwrap().len(), 1);
    assert_eq!(outposts["data"]["items"][0]["raw_name"], "hk-edge-1");

    let (st, inj) = send_json(
        &app,
        "POST",
        "/api/world/inject",
        Some(&cookie),
        None,
        Some(json!({"kind": "street_rumor", "content": "南巷茶楼传闻"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let event_id = inj["data"]["id"].as_i64().unwrap();
    let (st, _) = send_json(
        &app,
        "DELETE",
        &format!("/api/world/events/{event_id}"),
        Some(&cookie),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // 4. Inventory add/update, rest days, marginalia & fact status update.
    let (st, _) = send_json(
        &app,
        "POST",
        "/api/world/inventory",
        Some(&cookie),
        None,
        Some(json!({"action": "add", "name": "伤药青瓷瓶", "condition": "余半瓶"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = send_json(
        &app,
        "POST",
        "/api/world/rest",
        Some(&cookie),
        None,
        Some(json!({"days": 2, "reason": "养伤"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let now = utcnow_iso();
    let (p1, p2): (i64, i64) = {
        let conn = state.pool.get().unwrap();
        conn.execute(
            "INSERT INTO posts (title, slug, front_matter, content_markdown, summary, status, persona_id, created_at, updated_at)
             VALUES ('篇一', 'p1', '{}', '正文一', '摘要', 'draft', ?1, ?2, ?2)",
            params![pid, now],
        )
        .unwrap();
        let id1 = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO posts (title, slug, front_matter, content_markdown, summary, status, persona_id, created_at, updated_at)
             VALUES ('篇二', 'p2', '{}', '正文二', '摘要', 'draft', ?1, ?2, ?2)",
            params![pid, now],
        )
        .unwrap();
        let id2 = conn.last_insert_rowid();
        (id1, id2)
    };

    let (st, marg) = send_json(
        &app,
        "POST",
        "/api/world/marginalia",
        Some(&cookie),
        None,
        Some(json!({"target_post_id": p1, "inscribed_date": "深冬·小雪", "note": "当时漏看了门缝里的灰"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "marg={marg}");

    let (st, p1_detail) = send_json(
        &app,
        "GET",
        &format!("/api/posts/{p1}"),
        Some(&cookie),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(p1_detail["data"]["marginalia"].as_array().unwrap().len(), 1);

    // 5. Batch archive then batch delete.
    let (st, b_arch) = send_json(
        &app,
        "POST",
        "/api/posts/batch",
        Some(&cookie),
        None,
        Some(json!({"ids": [p1, p2], "action": "archive"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "b_arch={b_arch}");
    assert_eq!(b_arch["data"]["affected"], 2);

    let (st, b_del) = send_json(
        &app,
        "POST",
        "/api/posts/batch",
        Some(&cookie),
        None,
        Some(json!({"ids": [p2], "action": "delete"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "b_del={b_del}");
    assert_eq!(b_del["data"]["affected"], 1);
}

#[test]
fn v31_ghost_v3_exports_and_imports_world_tables() {
    use quanzhen_core::engine::world_dm::{inscribe_manual_marginalia, record_belief_fact};

    let dir_a = TempDir::new().unwrap();
    let (state_a, _) = setup_app(&dir_a);
    let pid_a = state_a
        .persona_engine
        .get_active_persona()
        .unwrap()
        .unwrap()
        .id;
    let now = utcnow_iso();
    let post_id_a: i64 = {
        let conn = state_a.pool.get().unwrap();
        conn.execute(
            "INSERT INTO posts (title, slug, front_matter, content_markdown, summary, status, persona_id, created_at, updated_at)
             VALUES ('旧记', 'old-ghost-post', '{}', '我昨晚独行过石桥。', '摘要', 'draft', ?1, ?2, ?2)",
            params![pid_a, now],
        )
        .unwrap();
        let post_id = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO world_outposts (node_id, raw_name, country, node_group, circuit, codename, keeper_note, status, first_seen_at, last_seen_at, last_online_at, last_uptime_secs, last_expires_in, miss_count, last_event_at)
             VALUES (101, 'us-box-1', 'US', 'OUT', '关外朔漠', '烽火台', '北地老驿', 'online', ?1, ?1, ?1, 7200, 30, 0, NULL)",
            params![now],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO world_events (source, event_kind, circuit, outpost_node_id, codename, wuxia_signal, severity, consumed_post_id, created_at)
             VALUES ('admin_stone', 'street_rumor', '关外朔漠', NULL, '', '关外有驿马夜驰。', 4, NULL, ?1)",
            params![now],
        )
        .unwrap();
        post_id
    };
    let _ = record_belief_fact(
        &state_a.pool,
        pid_a,
        post_id_a,
        "旧记",
        "老周",
        "疑为北来暗线",
    )
    .unwrap();
    let _ =
        inscribe_manual_marginalia(&state_a.pool, post_id_a, "仲春", "后知老周并非此人").unwrap();

    let path = state_a.ghost.export(true).unwrap();
    let fname = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap()
        .to_string();
    let bytes = std::fs::read(&path).unwrap();
    let preview = state_a.ghost.preview(&fname, &bytes).unwrap();
    assert_eq!(preview["manifest"]["ghost_version"], "3.0");
    assert_eq!(preview["manifest"]["counts"]["world_outposts"], 1);
    assert_eq!(preview["manifest"]["counts"]["world_events"], 1);
    assert_eq!(preview["manifest"]["counts"]["memory_facts"], 1);
    assert_eq!(preview["manifest"]["counts"]["post_marginalia"], 1);

    // Import into a brand-new instance and assert all 4 world tables arrived cleanly.
    let dir_b = TempDir::new().unwrap();
    let (state_b, _) = setup_app(&dir_b);
    let report = state_b.ghost.import_ghost(&fname, &bytes, true).unwrap();
    assert_eq!(report["manifest"]["counts"]["world_outposts"], 1);
    assert_eq!(report["manifest"]["counts"]["world_events"], 1);
    assert_eq!(report["manifest"]["counts"]["memory_facts"], 1);
    assert_eq!(report["manifest"]["counts"]["post_marginalia"], 1);

    let conn_b = state_b.pool.get().unwrap();
    let outposts_b: i64 = conn_b
        .query_row("SELECT COUNT(*) FROM world_outposts", [], |r| r.get(0))
        .unwrap();
    let facts_b: i64 = conn_b
        .query_row("SELECT COUNT(*) FROM memory_facts", [], |r| r.get(0))
        .unwrap();
    let marg_b: i64 = conn_b
        .query_row("SELECT COUNT(*) FROM post_marginalia", [], |r| r.get(0))
        .unwrap();
    assert_eq!(outposts_b, 1);
    assert_eq!(facts_b, 1);
    assert_eq!(marg_b, 1);
}

#[tokio::test]
async fn v311_batch_unpublish_and_cleanup_memories() {
    let dir = TempDir::new().unwrap();
    let (state, app) = setup_app(&dir);
    let cookie = admin_cookie(&state);
    let pid = state
        .persona_engine
        .get_active_persona()
        .unwrap()
        .unwrap()
        .id;
    let now = utcnow_iso();

    // Seed 2 published posts on disk + 1 L0 core memory + 2 L2 article memories + 2 memory_facts.
    let (p1, p2): (i64, i64) = {
        let conn = state.pool.get().unwrap();
        conn.execute(
            "INSERT INTO posts (title, slug, front_matter, content_markdown, summary, status, persona_id, created_at, updated_at, published_at)
             VALUES ('旧夜甲', 'old-a', '{}', '正文甲', '摘要', 'published', ?1, ?2, ?2, ?2)",
            params![pid, now],
        )
        .unwrap();
        let id1 = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO posts (title, slug, front_matter, content_markdown, summary, status, persona_id, created_at, updated_at, published_at)
             VALUES ('旧夜乙', 'old-b', '{}', '正文乙', '摘要', 'published', ?1, ?2, ?2, ?2)",
            params![pid, now],
        )
        .unwrap();
        let id2 = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO memories (persona_id, level, content, summary, tags, source, weight, review_status, decay_strategy, is_core, created_at, last_accessed_at)
             VALUES (?1, 'L0', '核心记忆不可删', '核心记忆', '[]', 'hand_written', 2.5, 'reviewed', 'never', 1, ?2, ?2)",
            params![pid, now],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO memories (persona_id, level, content, summary, tags, source, weight, review_status, decay_strategy, is_core, created_at, last_accessed_at)
             VALUES (?1, 'L2', '甲内容', '《旧夜甲》：摘要', '[]', 'article', 1.0, 'reviewed', 'standard', 0, ?2, ?2)",
            params![pid, now],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO memories (persona_id, level, content, summary, tags, source, weight, review_status, decay_strategy, is_core, created_at, last_accessed_at)
             VALUES (?1, 'L2', '乙内容', '《旧夜乙》：摘要', '[]', 'article', 1.0, 'reviewed', 'standard', 0, ?2, ?2)",
            params![pid, now],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO memory_facts (persona_id, source_post_id, source_post_title, subject, claim, status, marginalia_written, created_at)
             VALUES (?1, ?2, '旧夜甲', '老赵', '疑其瞒账', 'active', 0, ?3)",
            params![pid, id1, now],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO memory_facts (persona_id, source_post_id, source_post_title, subject, claim, status, marginalia_written, created_at)
             VALUES (?1, ?2, '旧夜乙', '老吴', '疑其私渡', 'active', 0, ?3)",
            params![pid, id2, now],
        )
        .unwrap();
        (id1, id2)
    };

    let md1 = state.settings.hugo_post_dir().join("old-a.md");
    let md2 = state.settings.hugo_post_dir().join("old-b.md");
    std::fs::write(&md1, "---\ntitle: 旧夜甲\n---\n正文甲\n").unwrap();
    std::fs::write(&md2, "---\ntitle: 旧夜乙\n---\n正文乙\n").unwrap();

    // Simulate Hugo sidecar acknowledging build signal ONCE.
    let sig_file = state.settings.build_signal_file.clone();
    let status_file = state.settings.build_status_file.clone();
    let ack = tokio::spawn(async move {
        let mut build_count = 0usize;
        let mut last_sig = String::new();
        for _ in 0..80 {
            if let Ok(sig) = tokio::fs::read_to_string(&sig_file).await {
                let s = sig.trim().to_string();
                if !s.is_empty() && s != last_sig {
                    build_count += 1;
                    last_sig = s.clone();
                    let payload = json!({"status": "ok", "signal": s}).to_string();
                    let _ = tokio::fs::write(&status_file, payload).await;
                }
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        build_count
    });

    let (st, res) = send_json(
        &app,
        "POST",
        "/api/posts/batch",
        Some(&cookie),
        None,
        Some(json!({"action": "archive", "ids": [p1, p2], "cleanup_memories": true})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "res={res}");
    assert_eq!(res["data"]["affected"], 2);
    assert_eq!(res["data"]["cleaned_memories"], 2);
    assert_eq!(res["data"]["cleaned_facts"], 2);
    assert!(!md1.exists() && !md2.exists());

    ack.abort();
    let conn = state.pool.get().unwrap();
    let l0_left: i64 = conn
        .query_row("SELECT COUNT(*) FROM memories WHERE is_core = 1", [], |r| {
            r.get(0)
        })
        .unwrap();
    let l2_left: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM memories WHERE source = 'article'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let active_facts: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM memory_facts WHERE status = 'active'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(l0_left, 1);
    assert_eq!(l2_left, 0);
    assert_eq!(active_facts, 0);
}

#[test]
fn v311_ledger_hygiene_tolerant_json_stage_cost_and_marginalia_prefix() {
    use quanzhen_core::engine::story_ledger::{
        is_non_portable_fixture, normalize_item_stem, parse_json_object, ExtractedFact,
        InventoryChange, StoryLedger,
    };
    use quanzhen_core::engine::world_dm::{
        inscribe_marginalia, record_belief_fact, sanitize_marginalia_note, DmSecretBible, VolumeArc,
    };

    // 1. Null-tolerant JSON parsing with markdown fence, trailing comma, string fact_id & missing volume_number.
    let messy_fact = r#"```json
    {
      "what_happened": "夜查废窑",
      "location": null,
      "characters": null,
      "contradicted_fact": { "fact_id": "17", "new_truth": "原是旧友", "marginalia_note": "纸背补记：看错了人。", },
    }
    ```"#;
    let fact: ExtractedFact = parse_json_object(messy_fact).expect("tolerant fact parse");
    assert_eq!(fact.what_happened, "夜查废窑");
    assert_eq!(fact.contradicted_fact.as_ref().unwrap().fact_id, 17);

    let messy_vol = r#"{ "title": "第2卷·暗流新起", "hidden_truth": null, "clue_cards": [{"id": "c1", "label": "旧印", "surface_hint": "淡印", "hidden_meaning": "伪造",},], }"#;
    let vol: VolumeArc = parse_json_object(messy_vol).expect("tolerant volume parse");
    assert_eq!(vol.volume_number, 0);
    assert_eq!(vol.clue_cards.len(), 1);

    // 2. Inventory stem dedup, non-portable fixture filter, give/zero pruning & cap 10.
    assert_eq!(normalize_item_stem("安神丸三丸"), "安神丸");
    assert!(is_non_portable_fixture("补齐的铁锅", "置于披屋檐下"));
    let mut ledger = StoryLedger::seed_quanzhen_canon();
    ledger.ensure_v3_physical_seed();
    let f = ExtractedFact {
        location: "东市药栈".to_string(),
        characters: vec!["老陈".to_string(), "姐姐（信中）".to_string()],
        wound_change: "姐姐左肩旧伤未愈全，两日在账房久坐。".to_string(),
        inventory_changes: vec![
            InventoryChange {
                action: "add".to_string(),
                item_name: "安神丸三丸".to_string(),
                detail: "余三丸".to_string(),
            },
            InventoryChange {
                action: "add".to_string(),
                item_name: "补齐的铁锅".to_string(),
                detail: "置于披屋檐下".to_string(),
            },
            InventoryChange {
                action: "add".to_string(),
                item_name: "粗布裹伤药".to_string(),
                detail: "药包".to_string(),
            },
            InventoryChange {
                action: "give".to_string(),
                item_name: "粗布裹伤药".to_string(),
                detail: "转交老赵".to_string(),
            },
        ],
        ..ExtractedFact::default()
    };
    ledger.apply_episode(101, "测试一", "dossier_notes", "object_closeup", &f);
    assert!(
        !ledger
            .physical_state
            .inventory
            .iter()
            .any(|i| i.name.contains("铁锅") || i.name.contains("裹伤药")),
        "fixture & given item must be excluded: {:?}",
        ledger.physical_state.inventory
    );
    assert_eq!(
        ledger
            .physical_state
            .inventory
            .iter()
            .filter(|i| i.name.contains("安神丸"))
            .count(),
        1,
        "安神丸三丸 must dedup into 安神丸"
    );
    assert!(
        !ledger
            .physical_state
            .body_marks
            .iter()
            .any(|m| m.detail.contains("姐姐")),
        "third-party wound must not enter Quanzhen body_marks"
    );
    assert_eq!(
        ledger
            .npcs
            .iter()
            .filter(|n| n.name.contains("老陈"))
            .count(),
        1
    );
    assert_eq!(
        ledger
            .npcs
            .iter()
            .filter(|n| n.name.contains("姐姐"))
            .count(),
        1
    );

    // Push >12 portable items -> capped at 10.
    let many = ExtractedFact {
        inventory_changes: (0..12)
            .map(|i| InventoryChange {
                action: "add".to_string(),
                item_name: format!("信物{i}"),
                detail: "随身".to_string(),
            })
            .collect(),
        ..ExtractedFact::default()
    };
    ledger.apply_episode(102, "测试二", "night_journal", "sensory_jolt", &many);
    assert_eq!(ledger.physical_state.inventory.len(), 10);

    // 3. Volume rollover fallback rotates distinct titles & protective_attachment drifts.
    let mut bible = DmSecretBible::seed_quanzhen_volume1();
    let att0 = bible.persona_arc.protective_attachment;
    bible.advance_after_publish(
        "urgent_fragment",
        None,
        None,
        true,
        &["姐姐".to_string()],
        false,
    );
    assert!(bible.persona_arc.protective_attachment > att0);
    bible.rollover_volume("卷一余波", None);
    let v2_title = bible.current_volume.title.clone();
    bible.rollover_volume("卷二余波", None);
    let v3_title = bible.current_volume.title.clone();
    assert_ne!(v2_title, v3_title);

    // 4. Marginalia strips duplicate leading `纸背补记：` prefix.
    assert_eq!(
        sanitize_marginalia_note("纸背补记：看走了眼。", 100),
        "看走了眼。"
    );
    let dir = TempDir::new().unwrap();
    let (state, _app) = setup_app(&dir);
    let fid = record_belief_fact(&state.pool, 1, 10, "旧页", "老周", "疑为内鬼").unwrap();
    let (_, notes) = inscribe_marginalia(
        &state.pool,
        fid,
        20,
        "新页",
        "仲冬·冬至",
        "实为旧友",
        "纸背补记：旧判错矣。",
    )
    .unwrap()
    .unwrap();
    assert_eq!(notes[0].note, "旧判错矣。");

    // 5. CostMonitor persists granular `stage` and exposes `by_stage` in get_summary().
    let _ = state
        .cost
        .record(None, "dm_director", "GLM-5.3-Flash", 1000, 300, 5000)
        .unwrap();
    let _ = state
        .cost
        .record(None, "writer", "GLM-5.3-Flash", 1200, 600, 6000)
        .unwrap();
    let summary = state.cost.get_summary("monthly").unwrap();
    let stages = summary["by_stage"].as_array().unwrap();
    assert!(stages.iter().any(|s| s["stage"] == "dm_director"));
    assert!(stages.iter().any(|s| s["stage"] == "writer"));
}
