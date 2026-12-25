use crate::engine::digital_stamp::generate_digital_stamp;
use crate::engine::orchestrator::has_qa_hard_fail;
use crate::engine::world_dm::list_marginalia_for_post;
use crate::models::{post_to_dict, row_to_post, row_to_task, GenerationTask, Post};
use crate::response::{error, paginated, success};
use crate::state::AppState;
use crate::utils::{
    derive_summary, extract_title, is_placeholder_slug, json_dumps, json_loads_or, log_audit,
    normalize_title, sanitize_plain_text, slugify, utcnow_iso,
};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list_posts).post(create_post))
        .route("/batch", post(batch_posts))
        .route(
            "/{post_id}",
            get(get_post).put(update_post).delete(delete_post),
        )
        .route("/{post_id}/publish", post(publish_post))
        .route("/{post_id}/approve", post(approve_post))
        .route("/{post_id}/archive", post(archive_post))
        .route("/{post_id}/revisions", get(get_revisions))
        .route("/{post_id}/revert/{revision}", post(revert_revision))
}

#[derive(Deserialize)]
struct ListQuery {
    status: Option<String>,
    q: Option<String>,
    #[serde(default = "default_sort")]
    sort: String,
    #[serde(default = "default_page")]
    page: i64,
    #[serde(default = "default_page_size")]
    page_size: i64,
}
fn default_sort() -> String {
    "updated_desc".to_string()
}
fn default_page() -> i64 {
    1
}
fn default_page_size() -> i64 {
    20
}

#[derive(Deserialize)]
struct PostCreateReq {
    title: String,
    slug: Option<String>,
    #[serde(default)]
    front_matter: Value,
    #[serde(default)]
    content_markdown: String,
    #[serde(default)]
    summary: String,
    #[serde(default = "default_draft")]
    status: String,
    persona_id: Option<i64>,
    #[serde(default = "default_hugo")]
    publish_target: String,
    #[serde(default)]
    review_info: Value,
}
fn default_draft() -> String {
    "draft".to_string()
}
fn default_hugo() -> String {
    "hugo".to_string()
}

#[derive(Deserialize)]
struct PostUpdateReq {
    title: Option<String>,
    slug: Option<String>,
    front_matter: Option<Value>,
    content_markdown: Option<String>,
    summary: Option<String>,
    status: Option<String>,
    review_info: Option<Value>,
}

fn load_post(state: &AppState, post_id: i64) -> Option<Post> {
    state
        .pool
        .get()
        .ok()?
        .query_row(
            "SELECT * FROM posts WHERE id = ?1",
            params![post_id],
            row_to_post,
        )
        .optional()
        .ok()?
}

fn load_task(state: &AppState, task_id: Option<i64>) -> Option<GenerationTask> {
    let tid = task_id?;
    state
        .pool
        .get()
        .ok()?
        .query_row(
            "SELECT * FROM generation_tasks WHERE id = ?1",
            params![tid],
            row_to_task,
        )
        .optional()
        .ok()?
}

fn ensure_unique_slug(state: &AppState, base: &str, exclude_id: Option<i64>) -> String {
    let Ok(conn) = state.pool.get() else {
        return base.to_string();
    };
    let mut candidate = base.to_string();
    let mut suffix = 2usize;
    loop {
        let exists: Option<i64> = match exclude_id {
            Some(eid) => conn
                .query_row(
                    "SELECT id FROM posts WHERE slug = ?1 AND id != ?2",
                    params![candidate, eid],
                    |r| r.get(0),
                )
                .optional()
                .ok()
                .flatten(),
            None => conn
                .query_row(
                    "SELECT id FROM posts WHERE slug = ?1",
                    params![candidate],
                    |r| r.get(0),
                )
                .optional()
                .ok()
                .flatten(),
        };
        if exists.is_none() {
            return candidate;
        }
        candidate = format!("{base}-{suffix}");
        suffix += 1;
    }
}

fn create_revision(conn: &rusqlite::Connection, post: &Post, reason: &str) {
    let _ = conn.execute(
        "INSERT INTO post_revisions (post_id, revision, title, content_markdown, front_matter, change_reason, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            post.id,
            post.revision,
            post.title,
            post.content_markdown,
            post.front_matter,
            reason,
            utcnow_iso(),
        ],
    );
}

async fn list_posts(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<ListQuery>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let page = q.page.max(1);
    let page_size = q.page_size.clamp(1, 100);
    let offset = (page - 1) * page_size;
    let order = match q.sort.as_str() {
        "updated_asc" => "updated_at ASC",
        "published_desc" => "published_at DESC",
        "published_asc" => "published_at ASC",
        "created_desc" => "created_at DESC",
        "created_asc" => "created_at ASC",
        _ => "updated_at DESC",
    };

    let Ok(conn) = state.pool.get() else {
        return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, "db_error", None);
    };

    let mut clauses = Vec::new();
    let mut vals: Vec<rusqlite::types::Value> = Vec::new();
    if let Some(st) = q.status.as_deref().filter(|s| !s.trim().is_empty()) {
        clauses.push("status = ?".to_string());
        vals.push(rusqlite::types::Value::Text(st.to_string()));
    }
    if let Some(kw) = q.q.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let escaped = kw
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let pat = format!("%{escaped}%");
        clauses.push(
            "(title LIKE ? ESCAPE '\\' OR slug LIKE ? ESCAPE '\\' OR summary LIKE ? ESCAPE '\\')"
                .to_string(),
        );
        vals.push(rusqlite::types::Value::Text(pat.clone()));
        vals.push(rusqlite::types::Value::Text(pat.clone()));
        vals.push(rusqlite::types::Value::Text(pat));
    }
    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", clauses.join(" AND "))
    };

    let total: i64 = conn
        .query_row(
            &format!("SELECT COUNT(*) FROM posts {where_sql}"),
            rusqlite::params_from_iter(vals.iter()),
            |r| r.get(0),
        )
        .unwrap_or(0);

    let mut page_vals = vals;
    page_vals.push(rusqlite::types::Value::Integer(page_size));
    page_vals.push(rusqlite::types::Value::Integer(offset));

    let sql = format!("SELECT * FROM posts {where_sql} ORDER BY {order}, id DESC LIMIT ? OFFSET ?");
    let posts: Vec<Post> = conn
        .prepare(&sql)
        .ok()
        .and_then(|mut s| {
            s.query_map(rusqlite::params_from_iter(page_vals.iter()), row_to_post)
                .ok()
                .map(|it| it.filter_map(|r| r.ok()).collect())
        })
        .unwrap_or_default();
    drop(conn);

    let items: Vec<Value> = posts
        .iter()
        .map(|p| {
            let task = load_task(&state, p.task_id);
            post_to_dict(p, task.as_ref())
        })
        .collect();
    paginated(items, total, page, page_size)
}

async fn create_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<PostCreateReq>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let now = utcnow_iso();
    let title_norm = normalize_title(&payload.title, 64);
    let title = if title_norm.is_empty() {
        sanitize_plain_text(
            &extract_title(&payload.content_markdown, "未命名夜记", 64, &[]),
            64,
        )
    } else {
        sanitize_plain_text(&title_norm, 64)
    };
    let req_slug = payload.slug.as_deref().unwrap_or("");
    let slug_src = if is_placeholder_slug(req_slug) {
        &title
    } else {
        req_slug
    };
    let slug = ensure_unique_slug(&state, &slugify(slug_src, "post", 80), None);
    let summary = if payload.summary.trim().is_empty() {
        sanitize_plain_text(
            &derive_summary(&payload.content_markdown, Some(&title), 180),
            180,
        )
    } else {
        sanitize_plain_text(payload.summary.trim(), 180)
    };
    let fm = if payload.front_matter.is_null() {
        json!({})
    } else {
        payload.front_matter
    };
    let rv = if payload.review_info.is_null() {
        json!({})
    } else {
        payload.review_info
    };
    let stamp = generate_digital_stamp(&payload.content_markdown, &title);

    let Ok(conn) = state.pool.get() else {
        return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, "db_error", None);
    };
    if let Err(e) = conn.execute(
        "INSERT INTO posts (title, slug, front_matter, content_markdown, summary, status, persona_id, task_id, published_at, revision, publish_target, digital_stamp, review_info, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, NULL, 1, ?8, ?9, ?10, ?11, ?11)",
        params![
            title,
            slug,
            json_dumps(&fm),
            payload.content_markdown,
            summary,
            payload.status,
            payload.persona_id,
            payload.publish_target,
            stamp,
            json_dumps(&rv),
            now,
        ],
    ) {
        return error(StatusCode::BAD_REQUEST, 1001, e.to_string(), None);
    }
    let id = conn.last_insert_rowid();
    log_audit(
        &conn,
        "user",
        "post.create",
        Some("post"),
        Some(&id.to_string()),
        None,
        None,
        "info",
    );
    drop(conn);
    match load_post(&state, id) {
        Some(p) => success(post_to_dict(&p, None)),
        None => error(StatusCode::NOT_FOUND, 1002, "文章不存在", None),
    }
}

async fn get_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(post_id): Path<i64>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let Some(post) = load_post(&state, post_id) else {
        return error(StatusCode::NOT_FOUND, 1002, "文章不存在", None);
    };
    let task = load_task(&state, post.task_id);
    let mut data = post_to_dict(&post, task.as_ref());
    if let Some(obj) = data.as_object_mut() {
        obj.insert(
            "marginalia".into(),
            json!(list_marginalia_for_post(&state.pool, post.id)),
        );
    }
    success(data)
}

#[derive(Deserialize)]
struct BatchPostReq {
    action: String,
    ids: Vec<i64>,
    #[serde(default)]
    cleanup_memories: bool,
}

async fn batch_posts(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<BatchPostReq>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let action = payload.action.trim();
    if !matches!(action, "archive" | "delete") {
        return error(
            StatusCode::BAD_REQUEST,
            1001,
            "invalid batch action; expected archive or delete",
            None,
        );
    }
    let mut unique_ids: Vec<i64> = Vec::new();
    for id in payload.ids {
        if id > 0 && !unique_ids.contains(&id) {
            unique_ids.push(id);
        }
        if unique_ids.len() >= 200 {
            break;
        }
    }
    if unique_ids.is_empty() {
        return error(StatusCode::BAD_REQUEST, 1001, "ids cannot be empty", None);
    }

    let mut targets: Vec<(i64, String, String, bool)> = Vec::new();
    for pid in &unique_ids {
        if let Some(post) = load_post(&state, *pid) {
            targets.push((
                post.id,
                post.title.clone(),
                post.slug.clone(),
                post.status == "published",
            ));
        }
    }

    // Remove all published markdown files under ONE lock and trigger ONE single Hugo rebuild.
    let published_slugs: Vec<String> = targets
        .iter()
        .filter(|(_, _, _, was_pub)| *was_pub)
        .map(|(_, _, slug, _)| slug.clone())
        .collect();
    if !published_slugs.is_empty() {
        let _ = state.publisher.unpublish_batch(&published_slugs).await;
    }

    let mut affected = 0usize;
    let mut cleaned_memories = 0usize;
    let mut cleaned_facts = 0usize;
    let now = utcnow_iso();
    if let Ok(conn) = state.pool.get() {
        for (pid, title, _, _) in &targets {
            let res = if action == "archive" {
                conn.execute(
                    "UPDATE posts SET status = 'archived', updated_at = ?2 WHERE id = ?1",
                    params![pid, now],
                )
            } else {
                conn.execute("DELETE FROM posts WHERE id = ?1", params![pid])
            };
            if res.unwrap_or(0) > 0 {
                affected += 1;
            }
            if payload.cleanup_memories {
                if !title.trim().is_empty() {
                    let prefix = format!("《{}》%", title.trim());
                    let mem_ids: Vec<i64> = conn
                        .prepare(
                            "SELECT id FROM memories WHERE level = 'L2' AND source = 'article' AND is_core = 0 AND summary LIKE ?1",
                        )
                        .ok()
                        .and_then(|mut s| {
                            s.query_map(params![prefix], |r| r.get::<_, i64>(0))
                                .ok()
                                .map(|it| it.filter_map(|r| r.ok()).collect())
                        })
                        .unwrap_or_default();
                    for mid in mem_ids {
                        let _ = conn.execute(
                            "DELETE FROM memory_vectors WHERE memory_id = ?1",
                            params![mid],
                        );
                        if conn
                            .execute("DELETE FROM memories WHERE id = ?1", params![mid])
                            .unwrap_or(0)
                            > 0
                        {
                            cleaned_memories += 1;
                        }
                    }
                }
                cleaned_facts += conn
                    .execute(
                        "UPDATE memory_facts SET status = 'superseded', superseded_note = '关联文章已归档清理', superseded_at = ?2
                         WHERE source_post_id = ?1 AND status = 'active'",
                        params![pid, now],
                    )
                    .unwrap_or(0);
            }
        }
        log_audit(
            &conn,
            "user",
            "post.batch",
            Some("post"),
            None,
            Some(json!({
                "action": action,
                "requested": unique_ids.len(),
                "affected": affected,
                "unpublished_files": published_slugs.len(),
                "cleanup_memories": payload.cleanup_memories,
                "cleaned_memories": cleaned_memories,
                "cleaned_facts": cleaned_facts,
            })),
            None,
            "info",
        );
    }
    success(json!({
        "action": action,
        "affected": affected,
        "cleaned_memories": cleaned_memories,
        "cleaned_facts": cleaned_facts,
    }))
}

async fn update_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(post_id): Path<i64>,
    Json(payload): Json<PostUpdateReq>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let Some(mut post) = load_post(&state, post_id) else {
        return error(StatusCode::NOT_FOUND, 1002, "文章不存在", None);
    };
    let old_slug = post.slug.clone();
    let was_published = post.status == "published";

    {
        let Ok(conn) = state.pool.get() else {
            return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, "db_error", None);
        };
        create_revision(&conn, &post, "manual_update");
        if let Some(v) = payload.content_markdown {
            post.content_markdown = v;
        }
        if let Some(v) = payload.title {
            let norm = normalize_title(&v, 64);
            let fallback = if norm.is_empty() {
                extract_title(&post.content_markdown, "未命名夜记", 64, &[])
            } else {
                norm
            };
            post.title = sanitize_plain_text(&fallback, 64);
        }
        if let Some(v) = payload.slug {
            let src = if is_placeholder_slug(&v) {
                &post.title
            } else {
                &v
            };
            post.slug = ensure_unique_slug(&state, &slugify(src, "post", 80), Some(post.id));
        }
        if let Some(v) = payload.front_matter {
            post.front_matter = json_dumps(&v);
        }
        if let Some(v) = payload.review_info {
            post.review_info = json_dumps(&v);
        }
        if let Some(v) = payload.summary {
            post.summary = if v.trim().is_empty() {
                sanitize_plain_text(
                    &derive_summary(&post.content_markdown, Some(&post.title), 180),
                    180,
                )
            } else {
                sanitize_plain_text(v.trim(), 180)
            };
        }
        if let Some(v) = payload.status {
            post.status = v;
        }
        post.revision += 1;
        post.updated_at = utcnow_iso();
        post.digital_stamp = Some(generate_digital_stamp(&post.content_markdown, &post.title));

        if let Err(e) = conn.execute(
            "UPDATE posts SET title=?2, slug=?3, front_matter=?4, content_markdown=?5, summary=?6, status=?7, review_info=?8, revision=?9, digital_stamp=?10, updated_at=?11 WHERE id=?1",
            params![
                post.id,
                post.title,
                post.slug,
                post.front_matter,
                post.content_markdown,
                post.summary,
                post.status,
                post.review_info,
                post.revision,
                post.digital_stamp,
                post.updated_at,
            ],
        ) {
            return error(StatusCode::BAD_REQUEST, 1001, e.to_string(), None);
        }
        log_audit(
            &conn,
            "user",
            "post.update",
            Some("post"),
            Some(&post.id.to_string()),
            None,
            None,
            "info",
        );
    }

    // FIX: Keep Hugo static output in sync when editing a published post or renaming slug!
    if was_published {
        if old_slug != post.slug {
            let _ = state.publisher.unpublish(&old_slug).await;
        }
        if post.status == "published" {
            let notes = list_marginalia_for_post(&state.pool, post.id);
            let _ = state.publisher.publish_with_marginalia(&post, &notes).await;
        } else {
            let _ = state.publisher.unpublish(&post.slug).await;
        }
    }

    let task = load_task(&state, post.task_id);
    success(post_to_dict(&post, task.as_ref()))
}

/// FIX (P1-8): Unpublish from Hugo before deleting DB row!
async fn delete_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(post_id): Path<i64>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let Some(post) = load_post(&state, post_id) else {
        return error(StatusCode::NOT_FOUND, 1002, "文章不存在", None);
    };
    if post.status == "published" {
        let _ = state.publisher.unpublish(&post.slug).await;
    }
    if let Ok(conn) = state.pool.get() {
        let _ = conn.execute("DELETE FROM posts WHERE id = ?1", params![post_id]);
        log_audit(
            &conn,
            "user",
            "post.delete",
            Some("post"),
            Some(&post_id.to_string()),
            None,
            None,
            "info",
        );
    }
    success(json!({"deleted": true}))
}

/// FIX (P1-2): Block bypassing QA / human signoff gate for posts linked to failed/circuit_open/aborted tasks!
async fn publish_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(post_id): Path<i64>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let Some(mut post) = load_post(&state, post_id) else {
        return error(StatusCode::NOT_FOUND, 1002, "文章不存在", None);
    };
    if let Some(task) = load_task(&state, post.task_id) {
        if task.status == "waiting_human_signoff" {
            let res = state.orchestrator.approve_task(task.id, true).await;
            let updated_post = load_post(&state, post_id).unwrap_or(post);
            let updated_task = match res {
                Ok(t) => t,
                Err(_) => {
                    return error(
                        StatusCode::CONFLICT,
                        1001,
                        "任务当前状态不允许人工签发",
                        None,
                    );
                }
            };
            if let Ok(c) = state.pool.get() {
                log_audit(
                    &c,
                    "user",
                    "post.publish",
                    Some("post"),
                    Some(&post_id.to_string()),
                    Some(json!({"mode": "task_linked"})),
                    None,
                    "info",
                );
            }
            return success(post_to_dict(&updated_post, updated_task.as_ref()));
        }
        // Prevent bypassing QA hard-fails or circuit_open/failed/aborted tasks!
        if matches!(task.status.as_str(), "failed" | "circuit_open" | "aborted") {
            let review: Value = json_loads_or(&post.review_info, json!({}));
            let human_approved = review
                .get("human_approved")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !human_approved {
                return error(
                    StatusCode::CONFLICT,
                    1001,
                    "关联任务未通过质量检查或已失败，禁止直接发布；请先编辑审核通过后再发布。",
                    Some(json!({"task_id": task.id, "task_status": task.status})),
                );
            }
        }
        let qa: Value = json_loads_or(&task.qa_result, json!({}));
        if has_qa_hard_fail(&qa) && task.status != "published" {
            return error(
                StatusCode::CONFLICT,
                1001,
                "关联任务存在 QA 硬性失败项，禁止直接发布。",
                Some(json!({"task_id": task.id})),
            );
        }
    }

    if post.publish_target != "hugo" {
        return error(
            StatusCode::BAD_REQUEST,
            2002,
            format!("未知发布目标: {}", post.publish_target),
            Some(json!({"known": ["hugo"]})),
        );
    }

    let now = utcnow_iso();
    if let Ok(c) = state.pool.get() {
        let _ = c.execute(
            "UPDATE posts SET status = 'publishing', updated_at = ?2 WHERE id = ?1",
            params![post.id, now],
        );
    }
    post.status = "publishing".to_string();
    post.updated_at = now;

    let notes = list_marginalia_for_post(&state.pool, post.id);
    let res = state.publisher.publish_with_marginalia(&post, &notes).await;
    if !res.success {
        if let Ok(c) = state.pool.get() {
            let _ = c.execute(
                "UPDATE posts SET status = 'publish_failed', updated_at = ?2 WHERE id = ?1",
                params![post.id, utcnow_iso()],
            );
        }
        return error(
            StatusCode::INTERNAL_SERVER_ERROR,
            4001,
            "发布失败",
            Some(json!({"detail": res.detail})),
        );
    }

    let pub_at = utcnow_iso();
    if let Ok(c) = state.pool.get() {
        let _ = c.execute(
            "UPDATE posts SET status = 'published', published_at = ?2, updated_at = ?2 WHERE id = ?1",
            params![post.id, pub_at],
        );
        log_audit(
            &c,
            "user",
            "post.publish",
            Some("post"),
            Some(&post.id.to_string()),
            None,
            None,
            "info",
        );
    }
    post.status = "published".to_string();
    post.published_at = Some(pub_at.clone());
    post.updated_at = pub_at;
    let _ = state.qa.index_post(post.id, &post.content_markdown).await;
    let task = load_task(&state, post.task_id);
    success(post_to_dict(&post, task.as_ref()))
}

async fn approve_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(post_id): Path<i64>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let Some(mut post) = load_post(&state, post_id) else {
        return error(StatusCode::NOT_FOUND, 1002, "文章不存在", None);
    };
    if let Some(task) = load_task(&state, post.task_id) {
        if task.status == "waiting_human_signoff" {
            let updated_task = match state.orchestrator.approve_task(task.id, false).await {
                Ok(t) => t,
                Err(_) => {
                    return error(
                        StatusCode::CONFLICT,
                        1001,
                        "任务当前状态不允许人工签发",
                        None,
                    );
                }
            };
            let updated_post = load_post(&state, post_id).unwrap_or(post);
            if let Ok(c) = state.pool.get() {
                log_audit(
                    &c,
                    "user",
                    "post.approve",
                    Some("post"),
                    Some(&post_id.to_string()),
                    Some(json!({"mode": "task_linked"})),
                    None,
                    "info",
                );
            }
            return success(post_to_dict(&updated_post, updated_task.as_ref()));
        }
    }
    let now = utcnow_iso();
    if let Ok(c) = state.pool.get() {
        let mut rv: serde_json::Map<String, Value> =
            match json_loads_or::<Value>(&post.review_info, json!({})) {
                Value::Object(m) => m,
                _ => serde_json::Map::new(),
            };
        rv.insert("human_approved".into(), json!(true));
        rv.insert("human_approved_at".into(), json!(now));
        let rv_str = json_dumps(&Value::Object(rv));
        let _ = c.execute(
            "UPDATE posts SET status = 'approved', review_info = ?2, updated_at = ?3 WHERE id = ?1",
            params![post.id, rv_str, now],
        );
        post.review_info = rv_str;
        log_audit(
            &c,
            "user",
            "post.approve",
            Some("post"),
            Some(&post.id.to_string()),
            None,
            None,
            "info",
        );
    }
    post.status = "approved".to_string();
    post.updated_at = now;
    let task = load_task(&state, post.task_id);
    success(post_to_dict(&post, task.as_ref()))
}

/// FIX (P1-8): Unpublish from Hugo when archiving a published post!
async fn archive_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(post_id): Path<i64>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let Some(mut post) = load_post(&state, post_id) else {
        return error(StatusCode::NOT_FOUND, 1002, "文章不存在", None);
    };
    if post.status == "published" {
        let _ = state.publisher.unpublish(&post.slug).await;
    }
    let now = utcnow_iso();
    if let Ok(c) = state.pool.get() {
        let _ = c.execute(
            "UPDATE posts SET status = 'archived', updated_at = ?2 WHERE id = ?1",
            params![post.id, now],
        );
        log_audit(
            &c,
            "user",
            "post.archive",
            Some("post"),
            Some(&post.id.to_string()),
            None,
            None,
            "info",
        );
    }
    post.status = "archived".to_string();
    post.updated_at = now;
    let task = load_task(&state, post.task_id);
    success(post_to_dict(&post, task.as_ref()))
}

async fn get_revisions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(post_id): Path<i64>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let Ok(conn) = state.pool.get() else {
        return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, "db_error", None);
    };
    let rows: Vec<Value> = conn
        .prepare(
            "SELECT id, post_id, revision, title, content_markdown, front_matter, change_reason, created_at
             FROM post_revisions WHERE post_id = ?1 ORDER BY revision DESC",
        )
        .ok()
        .and_then(|mut s| {
            s.query_map(params![post_id], |r| {
                Ok(json!({
                    "id": r.get::<_, i64>(0)?,
                    "post_id": r.get::<_, i64>(1)?,
                    "revision": r.get::<_, i64>(2)?,
                    "title": r.get::<_, String>(3)?,
                    "content_markdown": r.get::<_, String>(4)?,
                    "front_matter": r.get::<_, String>(5)?,
                    "change_reason": r.get::<_, String>(6)?,
                    "created_at": r.get::<_, String>(7)?,
                }))
            })
            .ok()
            .map(|it| it.filter_map(|r| r.ok()).collect())
        })
        .unwrap_or_default();
    success(rows)
}

async fn revert_revision(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((post_id, revision)): Path<(i64, i64)>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let Some(mut post) = load_post(&state, post_id) else {
        return error(StatusCode::NOT_FOUND, 1002, "文章不存在", None);
    };
    let target: Option<(String, String, String)> = state.pool.get().ok().and_then(|c| {
        c.query_row(
            "SELECT title, content_markdown, front_matter FROM post_revisions WHERE post_id = ?1 AND revision = ?2",
            params![post_id, revision],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .ok()
        .flatten()
    });
    let Some((t_title, t_content, t_fm)) = target else {
        return error(StatusCode::NOT_FOUND, 1002, "修订版本不存在", None);
    };
    let now = utcnow_iso();
    {
        let Ok(conn) = state.pool.get() else {
            return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, "db_error", None);
        };
        create_revision(&conn, &post, &format!("revert_to_{revision}"));
        post.title = t_title;
        post.content_markdown = t_content;
        post.front_matter = t_fm;
        post.revision += 1;
        post.updated_at = now.clone();
        let _ = conn.execute(
            "UPDATE posts SET title=?2, content_markdown=?3, front_matter=?4, revision=?5, updated_at=?6 WHERE id=?1",
            params![post.id, post.title, post.content_markdown, post.front_matter, post.revision, now],
        );
        log_audit(
            &conn,
            "user",
            "post.revert",
            Some("post"),
            Some(&post.id.to_string()),
            Some(json!({"revision": revision})),
            None,
            "info",
        );
    }
    if post.status == "published" {
        let notes = list_marginalia_for_post(&state.pool, post.id);
        let _ = state.publisher.publish_with_marginalia(&post, &notes).await;
    }
    let task = load_task(&state, post.task_id);
    success(post_to_dict(&post, task.as_ref()))
}
