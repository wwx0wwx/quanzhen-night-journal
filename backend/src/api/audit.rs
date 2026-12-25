use crate::response::{error, paginated};
use crate::state::AppState;
use crate::utils::json_loads_or;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use serde::Deserialize;
use serde_json::{json, Value};

pub fn router() -> Router<AppState> {
    Router::new().route("/", get(list_audit_logs))
}

#[derive(Deserialize)]
struct AuditQuery {
    severity: Option<String>,
    action: Option<String>,
    #[serde(default = "default_page")]
    page: i64,
    #[serde(default = "default_page_size")]
    page_size: i64,
}
fn default_page() -> i64 {
    1
}
fn default_page_size() -> i64 {
    30
}

fn escape_like(input: &str) -> String {
    input
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

async fn list_audit_logs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<AuditQuery>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let page = q.page.max(1);
    let page_size = q.page_size.clamp(1, 200);
    let offset = (page - 1) * page_size;
    let Ok(conn) = state.pool.get() else {
        return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, "db_error", None);
    };

    let mut clauses: Vec<String> = Vec::new();
    let mut binds: Vec<rusqlite::types::Value> = Vec::new();
    if let Some(sev) = q.severity.as_deref().filter(|s| !s.trim().is_empty()) {
        clauses.push(format!("l.severity = ?{}", binds.len() + 1));
        binds.push(rusqlite::types::Value::Text(sev.trim().to_string()));
    }
    if let Some(act) = q.action.as_deref().filter(|s| !s.trim().is_empty()) {
        let pattern = format!("%{}%", escape_like(act.trim()));
        let idx = binds.len() + 1;
        clauses.push(format!(
            "(l.action LIKE ?{idx} ESCAPE '\\' OR COALESCE(d.display_name, '') LIKE ?{idx} ESCAPE '\\')"
        ));
        binds.push(rusqlite::types::Value::Text(pattern));
    }
    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", clauses.join(" AND "))
    };

    let count_sql = format!(
        "SELECT COUNT(*) FROM audit_logs l
         LEFT JOIN audit_event_definitions d ON d.action = l.action
         {where_sql}"
    );
    let total: i64 = conn
        .query_row(&count_sql, rusqlite::params_from_iter(binds.iter()), |r| {
            r.get(0)
        })
        .unwrap_or(0);

    let mut query_binds = binds;
    query_binds.push(rusqlite::types::Value::Integer(page_size));
    query_binds.push(rusqlite::types::Value::Integer(offset));
    let data_sql = format!(
        "SELECT l.id, l.timestamp, l.actor, l.action, l.target_type, l.target_id,
                l.detail, l.ip_address, l.severity,
                d.display_name, d.target_label
         FROM audit_logs l
         LEFT JOIN audit_event_definitions d ON d.action = l.action
         {where_sql}
         ORDER BY l.id DESC
         LIMIT ?{} OFFSET ?{}",
        query_binds.len() - 1,
        query_binds.len()
    );

    let items: Vec<Value> = conn
        .prepare(&data_sql)
        .ok()
        .and_then(|mut s| {
            s.query_map(rusqlite::params_from_iter(query_binds.iter()), |r| {
                let id: i64 = r.get(0)?;
                let timestamp: String = r.get(1)?;
                let actor: String = r.get(2)?;
                let action: String = r.get(3)?;
                let target_type: Option<String> = r.get(4)?;
                let target_id: Option<String> = r.get(5)?;
                let detail_raw: String = r
                    .get::<_, Option<String>>(6)?
                    .unwrap_or_else(|| "{}".to_string());
                let ip_address: Option<String> = r.get(7)?;
                let severity: String = r.get(8)?;
                let display_name: Option<String> = r.get(9)?;
                let target_label: Option<String> = r.get(10)?;

                let display_action = display_name
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&action)
                    .to_string();
                let label = target_label
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| target_type.as_deref().filter(|s| !s.trim().is_empty()));
                let display_target =
                    match (label, target_id.as_deref().filter(|s| !s.trim().is_empty())) {
                        (Some(l), Some(tid)) => format!("{l}: {tid}"),
                        (Some(l), None) => l.to_string(),
                        (None, Some(tid)) => tid.to_string(),
                        (None, None) => "-".to_string(),
                    };
                let event_mapping = if display_action != action {
                    format!("{display_action} ({action})")
                } else {
                    action.clone()
                };
                let detail: Value = json_loads_or(&detail_raw, json!({}));

                Ok(json!({
                    "id": id,
                    "timestamp": timestamp,
                    "actor": actor,
                    "action": action,
                    "display_action": display_action,
                    "target_type": target_type,
                    "target_id": target_id,
                    "display_target": display_target,
                    "event_mapping": event_mapping,
                    "processed_event": event_mapping,
                    "ip_address": ip_address,
                    "severity": severity,
                    "detail": detail,
                }))
            })
            .ok()
            .map(|it| it.filter_map(|x| x.ok()).collect())
        })
        .unwrap_or_default();

    paginated(items, total, page, page_size)
}
