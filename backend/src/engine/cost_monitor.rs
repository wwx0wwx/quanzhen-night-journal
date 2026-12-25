use crate::db::DbPool;
use crate::engine::config_store::ConfigStore;
use crate::models::CostRecord;
use crate::utils::{json_loads_or, utcnow, utcnow_iso};
use anyhow::Result;
use chrono::{Datelike, Duration, TimeZone, Utc};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;

fn default_pricing() -> HashMap<String, (f64, f64)> {
    let mut m = HashMap::new();
    m.insert("default".into(), (0.50, 1.50));
    m.insert("gpt-4o-mini".into(), (0.15, 0.60));
    m.insert("gpt-4.1-mini".into(), (0.40, 1.60));
    m.insert("gpt-4o".into(), (2.50, 10.00));
    m.insert("deepseek-chat".into(), (0.14, 0.28));
    m.insert("deepseek-flash".into(), (0.10, 0.30));
    m.insert("deepseek-v4-pro".into(), (0.55, 2.19));
    m.insert("GLM-5.3-Flash".into(), (0.05, 0.15));
    m.insert("qwen-plus".into(), (0.40, 1.20));
    m
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BudgetStatus {
    pub remaining: f64,
    pub limit: f64,
    pub daily_spent: f64,
    pub daily_limit: f64,
    pub monthly_spent: f64,
    pub monthly_limit: f64,
    pub is_hibernating: bool,
}

#[derive(Clone)]
pub struct CostMonitor {
    pool: DbPool,
    config: ConfigStore,
}

impl CostMonitor {
    pub fn new(pool: DbPool, config: ConfigStore) -> Self {
        Self { pool, config }
    }

    pub fn record(
        &self,
        task_id: Option<i64>,
        call_type: &str,
        model_id: &str,
        token_in: i64,
        token_out: i64,
        latency_ms: i64,
    ) -> Result<CostRecord> {
        let estimate = self.estimate_cost(token_in, token_out, model_id);
        let total = token_in + token_out;
        let now = utcnow_iso();
        let valid_type = match call_type {
            "generation" | "embedding" | "reflection" | "qa_enhanced" => call_type,
            _ => "generation",
        };
        let stage = if call_type.trim().is_empty() {
            valid_type
        } else {
            call_type.trim()
        };
        let conn = self.pool.get()?;
        conn.execute(
            "INSERT INTO cost_records (task_id, call_type, stage, model_id, token_input, token_output, token_total, cost_estimate, currency, created_at, response_latency_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'USD', ?9, ?10)",
            params![task_id, valid_type, stage, model_id, token_in, token_out, total, estimate, now, latency_ms],
        )?;
        let id = conn.last_insert_rowid();
        drop(conn);
        let _ = self.check_budget();
        Ok(CostRecord {
            id,
            task_id,
            call_type: valid_type.to_string(),
            stage: stage.to_string(),
            model_id: model_id.to_string(),
            token_input: token_in,
            token_output: token_out,
            token_total: total,
            cost_estimate: estimate,
            currency: "USD".to_string(),
            created_at: now,
            response_latency_ms: latency_ms,
        })
    }

    /// FIX: Enforces BOTH daily AND monthly budget limits!
    pub fn check_budget(&self) -> Result<BudgetStatus> {
        let daily_limit = self
            .config
            .get("budget.daily_limit_usd", "99999")?
            .trim()
            .parse::<f64>()
            .unwrap_or(99999.0);
        let monthly_limit = self
            .config
            .get("budget.monthly_limit_usd", "99999")?
            .trim()
            .parse::<f64>()
            .unwrap_or(99999.0);
        let manual = self.config.get_bool("budget.manual_hibernation", false);

        let (day_start, day_end) = period_window("daily");
        let (mon_start, mon_end) = period_window("monthly");
        let conn = self.pool.get()?;
        let daily_spent: f64 = conn
            .query_row(
                "SELECT COALESCE(SUM(cost_estimate), 0.0) FROM cost_records WHERE created_at >= ?1 AND created_at < ?2",
                params![day_start, day_end],
                |r| r.get(0),
            )
            .unwrap_or(0.0);
        let monthly_spent: f64 = conn
            .query_row(
                "SELECT COALESCE(SUM(cost_estimate), 0.0) FROM cost_records WHERE created_at >= ?1 AND created_at < ?2",
                params![mon_start, mon_end],
                |r| r.get(0),
            )
            .unwrap_or(0.0);
        drop(conn);

        let is_hibernating = manual || daily_spent >= daily_limit || monthly_spent >= monthly_limit;
        let _ = self.config.set(
            "budget.is_hibernating",
            Some(if is_hibernating { "1" } else { "0" }),
            Some("budget"),
            Some(false),
        );
        let daily_rem = (daily_limit - daily_spent).max(0.0);
        let monthly_rem = (monthly_limit - monthly_spent).max(0.0);
        let remaining = daily_rem.min(monthly_rem);
        Ok(BudgetStatus {
            remaining: round4(remaining),
            limit: daily_limit,
            daily_spent: round4(daily_spent),
            daily_limit,
            monthly_spent: round4(monthly_spent),
            monthly_limit,
            is_hibernating,
        })
    }

    pub fn hibernate(&self) -> Result<()> {
        self.config.set(
            "budget.manual_hibernation",
            Some("1"),
            Some("budget"),
            Some(false),
        )?;
        self.config.set(
            "budget.is_hibernating",
            Some("1"),
            Some("budget"),
            Some(false),
        )?;
        Ok(())
    }

    pub fn wake_up(&self) -> Result<()> {
        self.config.set(
            "budget.manual_hibernation",
            Some("0"),
            Some("budget"),
            Some(false),
        )?;
        let status = self.check_budget()?;
        self.config.set(
            "budget.is_hibernating",
            Some(if status.is_hibernating { "1" } else { "0" }),
            Some("budget"),
            Some(false),
        )?;
        Ok(())
    }

    pub fn estimate_cost(&self, token_in: i64, token_out: i64, model_id: &str) -> f64 {
        let mut table = default_pricing();
        if let Ok(raw) = self.config.get("budget.pricing_json", "") {
            let v: Value = json_loads_or(&raw, json!({}));
            if let Some(obj) = v.as_object() {
                for (k, arr) in obj {
                    if let Some(a) = arr.as_array() {
                        if a.len() >= 2 {
                            if let (Some(inp), Some(outp)) = (a[0].as_f64(), a[1].as_f64()) {
                                table.insert(k.clone(), (inp, outp));
                            }
                        }
                    }
                }
            }
        }
        let (in_price, out_price) = table
            .get(model_id)
            .or_else(|| table.get("default"))
            .copied()
            .unwrap_or((0.50, 1.50));
        let total = (token_in as f64 / 1_000_000.0) * in_price
            + (token_out as f64 / 1_000_000.0) * out_price;
        (total * 1_000_000.0).round() / 1_000_000.0
    }

    pub fn get_summary(&self, period: &str) -> Result<Value> {
        let period_key = match period {
            "daily" | "weekly" | "monthly" => period,
            _ => "daily",
        };
        let (start, end) = period_window(period_key);
        let conn = self.pool.get()?;
        let (cost, tokens): (f64, i64) = conn.query_row(
            "SELECT COALESCE(SUM(cost_estimate), 0.0), COALESCE(SUM(token_total), 0)
             FROM cost_records WHERE created_at >= ?1 AND created_at < ?2",
            params![start, end],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let by_stage: Vec<Value> = conn
            .prepare(
                "SELECT CASE WHEN stage != '' THEN stage ELSE call_type END AS st,
                        COUNT(*),
                        COALESCE(SUM(token_total), 0),
                        COALESCE(SUM(cost_estimate), 0.0),
                        COALESCE(AVG(response_latency_ms), 0.0)
                 FROM cost_records
                 WHERE created_at >= ?1 AND created_at < ?2
                 GROUP BY st
                 ORDER BY SUM(cost_estimate) DESC",
            )
            .ok()
            .and_then(|mut s| {
                s.query_map(params![start, end], |r| {
                    Ok(json!({
                        "stage": r.get::<_, String>(0)?,
                        "calls": r.get::<_, i64>(1)?,
                        "tokens": r.get::<_, i64>(2)?,
                        "cost": ((r.get::<_, f64>(3)?) * 1_000_000.0).round() / 1_000_000.0,
                        "avg_latency_ms": r.get::<_, f64>(4)?.round() as i64,
                    }))
                })
                .ok()
                .map(|it| it.filter_map(|r| r.ok()).collect())
            })
            .unwrap_or_default();
        Ok(json!({
            "period": period_key,
            "cost": (cost * 1_000_000.0).round() / 1_000_000.0,
            "tokens": tokens,
            "by_stage": by_stage,
        }))
    }
}

fn period_window(period: &str) -> (String, String) {
    let now = utcnow();
    let today_start = Utc
        .with_ymd_and_hms(now.year(), now.month(), now.day(), 0, 0, 0)
        .unwrap();
    let (start, end) = match period {
        "weekly" => {
            let days = now.weekday().num_days_from_monday() as i64;
            let s = today_start - Duration::days(days);
            (s, s + Duration::days(7))
        }
        "monthly" => {
            let s = Utc
                .with_ymd_and_hms(now.year(), now.month(), 1, 0, 0, 0)
                .unwrap();
            let e = if now.month() == 12 {
                Utc.with_ymd_and_hms(now.year() + 1, 1, 1, 0, 0, 0).unwrap()
            } else {
                Utc.with_ymd_and_hms(now.year(), now.month() + 1, 1, 0, 0, 0)
                    .unwrap()
            };
            (s, e)
        }
        _ => (today_start, today_start + Duration::days(1)),
    };
    (start.to_rfc3339(), end.to_rfc3339())
}

fn round4(v: f64) -> f64 {
    (v * 10000.0).round() / 10000.0
}
