use crate::config::Settings;
use crate::db::DbPool;
use crate::engine::config_store::ConfigStore;
use crate::engine::event_engine::EventEngine;
use crate::engine::ghost::GhostManager;
use crate::engine::memory::MemoryEngine;
use crate::engine::notification::NotificationManager;
use crate::engine::orchestrator::GenerationOrchestrator;
use crate::engine::sensory::SensoryEngine;
use crate::engine::world_dm::DmSecretBible;
use crate::utils::{log_audit, normalize_cron_expr, parse_iso, utcnow, utcnow_iso};
use chrono::{DateTime, Duration, NaiveDate, NaiveTime, TimeZone, Utc};
use cron::Schedule;
use rusqlite::params;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;
use tokio::task::JoinHandle;
use tracing::{error, info, warn};

#[derive(Clone)]
pub struct SchedulerState {
    pub running: bool,
    pub job_count: usize,
    pub last_heartbeat_at: String,
    pub next_generation_at: String,
    pub next_backup_at: String,
}

#[derive(Clone)]
pub struct Scheduler {
    settings: Settings,
    pool: DbPool,
    config: ConfigStore,
    event_engine: EventEngine,
    orchestrator: GenerationOrchestrator,
    sensory: SensoryEngine,
    memory: MemoryEngine,
    ghost: GhostManager,
    notifier: NotificationManager,
    inner: Arc<Mutex<SchedulerInner>>,
}

struct SchedulerInner {
    handles: Vec<JoinHandle<()>>,
    state: SchedulerState,
}

impl Scheduler {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        settings: Settings,
        pool: DbPool,
        config: ConfigStore,
        event_engine: EventEngine,
        orchestrator: GenerationOrchestrator,
        sensory: SensoryEngine,
        memory: MemoryEngine,
        ghost: GhostManager,
        notifier: NotificationManager,
    ) -> Self {
        Self {
            settings,
            pool,
            config,
            event_engine,
            orchestrator,
            sensory,
            memory,
            ghost,
            notifier,
            inner: Arc::new(Mutex::new(SchedulerInner {
                handles: vec![],
                state: SchedulerState {
                    running: false,
                    job_count: 0,
                    last_heartbeat_at: utcnow_iso(),
                    next_generation_at: String::new(),
                    next_backup_at: String::new(),
                },
            })),
        }
    }

    pub fn status(&self) -> SchedulerState {
        self.inner
            .lock()
            .map(|g| g.state.clone())
            .unwrap_or(SchedulerState {
                running: false,
                job_count: 0,
                last_heartbeat_at: String::new(),
                next_generation_at: String::new(),
                next_backup_at: String::new(),
            })
    }

    pub fn start(&self) {
        self.reload();
    }

    pub fn stop(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            for h in guard.handles.drain(..) {
                h.abort();
            }
            guard.state.running = false;
            guard.state.job_count = 0;
        }
    }

    pub fn reload(&self) {
        self.stop();

        let publish_time = self
            .config
            .get("schedule.publish_time", "21:02")
            .unwrap_or_else(|_| "21:02".to_string());
        let sample_minutes = self
            .config
            .get("schedule.sample_interval_minutes", "5")
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(5)
            .max(1);
        let decay_cron = self
            .config
            .get("schedule.decay_cron", "0 4 * * *")
            .unwrap_or_else(|_| "0 4 * * *".to_string());
        let review_cron = self
            .config
            .get("schedule.review_cron", "0 3 * * 0")
            .unwrap_or_else(|_| "0 3 * * 0".to_string());
        let backup_enabled = self.config.get_bool("backup.auto_enabled", false);
        let backup_cron = self
            .config
            .get("backup.auto_cron", "0 3 * * *")
            .unwrap_or_else(|_| "0 3 * * *".to_string());
        let probe_enabled = self.config.get_bool("world.probe_enabled", false);
        let probe_minutes = self
            .config
            .get("world.probe_poll_minutes", "30")
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(30)
            .clamp(5, 1440);

        let mut handles = Vec::new();
        let inner_hb = self.inner.clone();
        handles.push(tokio::spawn(async move {
            let mut interval = tokio::time::interval(StdDuration::from_secs(30));
            loop {
                interval.tick().await;
                if let Ok(mut g) = inner_hb.lock() {
                    g.state.last_heartbeat_at = utcnow_iso();
                }
            }
        }));

        // 1. Scheduled generation job (decoupled follow-up slots!)
        let (pub_h, pub_m) = parse_publish_time(&publish_time);
        let gen_cron = format!("0 {pub_m} {pub_h} * * *");
        let next_gen = next_run_iso(&gen_cron).unwrap_or_default();
        let s1 = self.clone();
        handles.push(spawn_cron_job(
            "scheduled_generation",
            gen_cron,
            move || {
                let sc = s1.clone();
                async move { sc.run_generation_dispatch().await }
            },
        ));

        // 2. Sensory sampling: TRUE interval trigger (FIX: supports 600 min = 10h accurately!)
        let s2 = self.clone();
        handles.push(tokio::spawn(async move {
            let mut interval = tokio::time::interval(StdDuration::from_secs(sample_minutes * 60));
            // Skip immediate duplicate tick at t=0.
            interval.tick().await;
            loop {
                interval.tick().await;
                if let Err(e) = s2.sensory.sample() {
                    warn!("sensory sample job failed: {e}");
                }
            }
        }));

        // 3. Memory decay job
        let s3 = self.clone();
        handles.push(spawn_cron_job(
            "memory_decay",
            normalize_cron_expr(&decay_cron),
            move || {
                let sc = s3.clone();
                async move {
                    if let Err(e) = sc.memory.decay_memories() {
                        warn!("memory decay job failed: {e}");
                    }
                }
            },
        ));

        // 4. Memory reflection job
        let s4 = self.clone();
        handles.push(spawn_cron_job(
            "memory_reflection",
            normalize_cron_expr(&review_cron),
            move || {
                let sc = s4.clone();
                async move {
                    if let Ok(Some(p)) = sc.orchestrator.persona_engine.get_active_persona() {
                        if let Err(e) = sc.memory.run_reflection(p.id).await {
                            warn!("memory reflection job failed: {e}");
                        }
                    }
                }
            },
        ));

        // 5. Daily maintenance cleanup (audit_logs, sensory_snapshots, events, public_page_views + signoff SLA reminder)
        let s5 = self.clone();
        handles.push(spawn_cron_job(
            "maintenance_cleanup",
            "0 15 5 * * *".to_string(),
            move || {
                let sc = s5.clone();
                async move { sc.run_maintenance_cleanup().await }
            },
        ));

        // 6. Auto database backup (when enabled)
        let mut next_bak = String::new();
        if backup_enabled {
            let norm = normalize_cron_expr(&backup_cron);
            next_bak = next_run_iso(&norm).unwrap_or_default();
            let s6 = self.clone();
            handles.push(spawn_cron_job("auto_database_backup", norm, move || {
                let sc = s6.clone();
                async move { sc.run_auto_backup().await }
            }));
        }

        // 7. Outpost probe delta sync (vps.gp -> 一京五道 暗桩户口簿)
        if probe_enabled {
            let s7 = self.clone();
            handles.push(tokio::spawn(async move {
                let mut interval =
                    tokio::time::interval(StdDuration::from_secs(probe_minutes * 60));
                // Wait a moment before first background tick so startup stays instantaneous.
                interval.tick().await;
                loop {
                    let _ = s7.orchestrator.outpost_sensor.poll_if_stale().await;
                    interval.tick().await;
                }
            }));
        }

        let job_count = handles.len().saturating_sub(1); // exclude internal heartbeat loop
        if let Ok(mut guard) = self.inner.lock() {
            guard.handles = handles;
            guard.state.running = true;
            guard.state.job_count = job_count;
            guard.state.last_heartbeat_at = utcnow_iso();
            guard.state.next_generation_at = next_gen;
            guard.state.next_backup_at = next_bak;
        }
        info!(
            "scheduler started with {job_count} jobs (publish_time={publish_time}, sample_interval_min={sample_minutes}, backup_enabled={backup_enabled})"
        );
    }

    async fn run_generation_dispatch(&self) {
        if !self.config.get_bool("system.initialized", false) {
            return;
        }
        let posts_per_cycle = self
            .config
            .get("schedule.posts_per_cycle", "1")
            .ok()
            .and_then(|s| s.trim().parse::<i64>().ok())
            .unwrap_or(1)
            .clamp(0, 24);
        if posts_per_cycle <= 0 || !self.should_publish_today() {
            return;
        }

        // Optional narrative breathing rest day ("剧情休笔"), strictly opt-in.
        if self.config.get_bool("world.allow_story_rest", false) {
            if let Ok(Some(persona)) = self.orchestrator.persona_engine.get_active_persona() {
                let key = DmSecretBible::state_key(persona.id);
                let raw = self.config.get(&key, "").unwrap_or_default();
                if let Some(mut bible) = DmSecretBible::from_json(Some(&raw)) {
                    if bible.rest_days_remaining > 0 {
                        bible.rest_days_remaining -= 1;
                        let reason = bible.last_rest_reason.clone();
                        let _ = self.config.set(
                            &key,
                            Some(&bible.to_json()),
                            Some("narrative"),
                            Some(false),
                        );
                        if let Ok(conn) = self.pool.get() {
                            log_audit(
                                &conn,
                                "system",
                                "narrative.story_rest",
                                Some("persona"),
                                Some(&persona.id.to_string()),
                                Some(
                                    json!({"remaining": bible.rest_days_remaining, "reason": reason}),
                                ),
                                None,
                                "info",
                            );
                        }
                        info!(
                            persona_id = persona.id,
                            remaining = bible.rest_days_remaining,
                            "skipping scheduled slot for story rest"
                        );
                        return;
                    }
                }
            }
        }

        let publish_time = self
            .config
            .get("schedule.publish_time", "21:02")
            .unwrap_or_else(|_| "21:02".to_string());

        // FIX (P1-6): Schedule follow-up slots BEFORE executing slot 0 so a slot-0 failure
        // NEVER swallows remaining posts scheduled for today!
        let extra_times = build_followup_run_times(&publish_time, (posts_per_cycle - 1) as usize);
        for (idx, run_at) in extra_times.into_iter().enumerate() {
            let sc = self.clone();
            let scheduled_iso = run_at.to_rfc3339();
            tokio::spawn(async move {
                let wait = (run_at - utcnow()).to_std().unwrap_or_default();
                if !wait.is_zero() {
                    tokio::time::sleep(wait).await;
                }
                sc.run_single_slot(idx + 1, &scheduled_iso).await;
            });
        }

        self.run_single_slot(0, &publish_time).await;
    }

    async fn run_single_slot(&self, slot_index: usize, scheduled_for: &str) {
        let hint = if slot_index == 0 {
            format!("定时发文任务触发（{scheduled_for}）")
        } else {
            format!("定时补发任务触发 #{}（{scheduled_for}）", slot_index + 1)
        };
        let payload = json!({
            "scheduled_at": utcnow_iso(),
            "scheduled_for": scheduled_for,
            "slot_index": slot_index,
        });
        match self
            .event_engine
            .create_scheduler_event("scheduler", &payload, &hint)
        {
            Ok(ev) => {
                if let Err(e) = self.orchestrator.execute(&ev, None).await {
                    error!("scheduled generation slot {slot_index} failed: {e}");
                }
            }
            Err(e) => error!("failed to create scheduler event: {e}"),
        }
    }

    fn should_publish_today(&self) -> bool {
        let days_per_cycle = self
            .config
            .get("schedule.days_per_cycle", "1")
            .ok()
            .and_then(|s| s.trim().parse::<i64>().ok())
            .unwrap_or(1)
            .clamp(1, 365);
        let today = Utc::now().date_naive();
        let anchor_raw = self
            .config
            .get("schedule.cycle_anchor_date", "")
            .unwrap_or_default();
        let anchor = NaiveDate::parse_from_str(anchor_raw.trim(), "%Y-%m-%d").ok();
        let anchor = match anchor {
            Some(d) => d,
            None => {
                let _ = self.config.set(
                    "schedule.cycle_anchor_date",
                    Some(&today.format("%Y-%m-%d").to_string()),
                    Some("schedule"),
                    Some(false),
                );
                today
            }
        };
        let delta = (today - anchor).num_days();
        delta >= 0 && delta % days_per_cycle == 0
    }

    async fn run_maintenance_cleanup(&self) {
        let now = utcnow();
        let d90 = (now - Duration::days(90)).to_rfc3339();
        let d30 = (now - Duration::days(30)).to_rfc3339();

        let overdue_signoffs: Vec<(i64, String)> = if let Ok(conn) = self.pool.get() {
            let _ = conn.execute("DELETE FROM audit_logs WHERE timestamp < ?1", params![d90]);
            let _ = conn.execute(
                "DELETE FROM public_page_views WHERE created_at < ?1",
                params![d90],
            );
            let _ = conn.execute(
                "DELETE FROM sensory_snapshots WHERE sampled_at < ?1",
                params![d30],
            );
            let _ = conn.execute(
                "DELETE FROM events WHERE created_at < ?1 AND event_type != 'webhook'",
                params![d90],
            );
            conn.prepare(
                "SELECT id, started_at FROM generation_tasks WHERE status = 'waiting_human_signoff'",
            )
            .ok()
            .and_then(|mut s| {
                s.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
                    .ok()
                    .map(|it| it.filter_map(|r| r.ok()).collect())
            })
            .unwrap_or_default()
        } else {
            vec![]
        };

        // FIX (P2-10): Periodic reminder for waiting_human_signoff tasks older than 24h!
        let stale: Vec<i64> = overdue_signoffs
            .into_iter()
            .filter(|(_, ts)| {
                parse_iso(ts)
                    .map(|dt| (now - dt).num_hours() >= 24)
                    .unwrap_or(false)
            })
            .map(|(id, _)| id)
            .collect();
        if !stale.is_empty() {
            let detail = json!({"task_ids": stale});
            if let Ok(conn) = self.pool.get() {
                log_audit(
                    &conn,
                    "system",
                    "system.signoff_reminder",
                    Some("task"),
                    None,
                    Some(detail.clone()),
                    None,
                    "warning",
                );
            }
            self.notifier
                .send(
                    "system.signoff_reminder",
                    &format!("有 {} 个任务等待人工签发超过 24 小时", stale.len()),
                    "warning",
                    detail,
                )
                .await;
        }
    }

    pub async fn run_auto_backup(&self) {
        if !self.config.get_bool("backup.auto_enabled", false) {
            return;
        }
        let keep = self
            .config
            .get("backup.keep_count", "7")
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .unwrap_or(7)
            .clamp(1, 30);
        let db_path = self.settings.database_path();
        let ghost = self.ghost.clone();
        let res = tokio::task::spawn_blocking(move || {
            let path = ghost.backup_database(&db_path, true)?;
            let deleted = ghost.prune_auto_database_backups(keep)?;
            Ok::<_, anyhow::Error>((path, deleted))
        })
        .await;

        let now = utcnow_iso();
        match res {
            Ok(Ok((path, deleted))) => {
                let fname = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                let _ = self.config.set(
                    "backup.last_auto_at",
                    Some(&now),
                    Some("backup"),
                    Some(false),
                );
                let _ = self.config.set(
                    "backup.last_auto_ok",
                    Some("1"),
                    Some("backup"),
                    Some(false),
                );
                let _ = self.config.set(
                    "backup.last_auto_filename",
                    Some(&fname),
                    Some("backup"),
                    Some(false),
                );
                if let Ok(conn) = self.pool.get() {
                    log_audit(
                        &conn,
                        "system",
                        "backup.auto",
                        Some("backup"),
                        Some(&fname),
                        Some(json!({"keep_count": keep, "deleted": deleted})),
                        None,
                        "info",
                    );
                }
            }
            other => {
                let err_msg = match other {
                    Ok(Err(e)) => e.to_string(),
                    Err(e) => e.to_string(),
                    _ => "unknown".to_string(),
                };
                let _ = self.config.set(
                    "backup.last_auto_at",
                    Some(&now),
                    Some("backup"),
                    Some(false),
                );
                let _ = self.config.set(
                    "backup.last_auto_ok",
                    Some("0"),
                    Some("backup"),
                    Some(false),
                );
                if let Ok(conn) = self.pool.get() {
                    log_audit(
                        &conn,
                        "system",
                        "backup.auto_failed",
                        Some("backup"),
                        Some("database"),
                        Some(json!({"error": err_msg})),
                        None,
                        "warning",
                    );
                }
                self.notifier
                    .send(
                        "backup.auto_failed",
                        "Automatic database backup failed",
                        "error",
                        json!({"error": err_msg}),
                    )
                    .await;
            }
        }
    }
}

fn spawn_cron_job<F, Fut>(name: &'static str, expr: String, job: F) -> JoinHandle<()>
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    tokio::spawn(async move {
        let schedule = match Schedule::from_str(&expr) {
            Ok(s) => s,
            Err(e) => {
                warn!("scheduler job '{name}' has invalid cron '{expr}': {e}");
                return;
            }
        };
        loop {
            let now = Utc::now();
            let Some(next) = schedule.upcoming(Utc).next() else {
                warn!("scheduler job '{name}' has no upcoming execution");
                return;
            };
            let sleep_dur = (next - now).to_std().unwrap_or(StdDuration::from_secs(60));
            tokio::time::sleep(sleep_dur).await;
            job().await;
        }
    })
}

fn next_run_iso(expr: &str) -> Option<String> {
    Schedule::from_str(expr)
        .ok()?
        .upcoming(Utc)
        .next()
        .map(|dt| dt.to_rfc3339())
}

fn parse_publish_time(clock: &str) -> (u32, u32) {
    if let Some((h, m)) = clock.trim().split_once(':') {
        if let (Ok(hh), Ok(mm)) = (h.parse::<u32>(), m.parse::<u32>()) {
            if hh < 24 && mm < 60 {
                return (hh, mm);
            }
        }
    }
    (21, 2)
}

fn build_followup_run_times(publish_time: &str, extra_count: usize) -> Vec<DateTime<Utc>> {
    if extra_count == 0 {
        return vec![];
    }
    let now = Utc::now();
    let today = now.date_naive();
    let (h, m) = parse_publish_time(publish_time);
    let mut start = (h * 60 + m) + 90;
    let mut end = 23 * 60 + 40;
    if start > end {
        start = ((h * 60 + m) + 10).min(23 * 60 + 55);
        end = 23 * 60 + 59;
    }
    let mut hasher = Sha256::new();
    hasher.update(format!("{today}|{extra_count}|{publish_time}").as_bytes());
    let digest = hasher.finalize();
    let mut state = u64::from_be_bytes(digest[..8].try_into().unwrap());
    let mut avail: Vec<u32> = (start..=end).collect();
    if avail.is_empty() {
        return vec![];
    }
    let mut picked = Vec::new();
    while !avail.is_empty() && picked.len() < extra_count {
        state = state.wrapping_add(0x9E3779B97F4A7C15);
        let idx = (state as usize) % avail.len();
        picked.push(avail.remove(idx));
    }
    picked.sort();
    picked
        .into_iter()
        .filter_map(|mm| {
            let t = NaiveTime::from_hms_opt(mm / 60, mm % 60, 0)?;
            let dt = Utc.from_utc_datetime(&today.and_time(t));
            if dt > now + Duration::minutes(1) {
                Some(dt)
            } else {
                None
            }
        })
        .collect()
}
