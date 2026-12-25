use crate::db::DbPool;
use crate::engine::event_engine::EventEngine;
use crate::engine::orchestrator::GenerationOrchestrator;
use crate::utils::json_loads_or;
use notify::{Config, EventKind, PollWatcher, RecursiveMode, Watcher};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::runtime::Handle;
use tracing::{info, warn};

#[derive(Clone)]
pub struct FolderMonitorManager {
    pool: DbPool,
    event_engine: EventEngine,
    orchestrator: GenerationOrchestrator,
    state: Arc<Mutex<MonitorState>>,
}

#[derive(Default)]
struct MonitorState {
    watcher: Option<PollWatcher>,
    started: bool,
}

impl FolderMonitorManager {
    pub fn new(
        pool: DbPool,
        event_engine: EventEngine,
        orchestrator: GenerationOrchestrator,
    ) -> Self {
        Self {
            pool,
            event_engine,
            orchestrator,
            state: Arc::new(Mutex::new(MonitorState::default())),
        }
    }

    pub fn is_running(&self) -> bool {
        self.state.lock().map(|g| g.started).unwrap_or(false)
    }

    pub fn start(&self, rt: Handle) {
        self.reload(rt);
    }

    pub fn reload(&self, rt: Handle) {
        let entries: Vec<(String, Vec<String>)> = match self.pool.get() {
            Ok(conn) => conn
                .prepare("SELECT path, file_types FROM folder_monitors WHERE is_active = 1")
                .ok()
                .and_then(|mut s| {
                    s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                        .ok()
                        .map(|it| {
                            it.filter_map(|r| r.ok())
                                .map(|(p, ft)| {
                                    let types = json_loads_or::<Vec<String>>(
                                        &ft,
                                        vec!["txt".into(), "md".into()],
                                    );
                                    (p, types)
                                })
                                .collect()
                        })
                })
                .unwrap_or_default(),
            Err(_) => vec![],
        };

        let last_seen: Arc<Mutex<HashMap<PathBuf, Instant>>> = Arc::new(Mutex::new(HashMap::new()));
        let allowed_map: Arc<HashMap<PathBuf, HashSet<String>>> = Arc::new(
            entries
                .iter()
                .map(|(p, types)| {
                    let set = types
                        .iter()
                        .map(|t| t.trim().trim_start_matches('.').to_ascii_lowercase())
                        .collect();
                    (PathBuf::from(p), set)
                })
                .collect(),
        );

        let ev_eng = self.event_engine.clone();
        let orch = self.orchestrator.clone();
        let ls = last_seen.clone();
        let am = allowed_map.clone();

        let watcher_res = PollWatcher::new(
            move |res: Result<notify::Event, notify::Error>| {
                let Ok(event) = res else {
                    return;
                };
                if !matches!(event.kind, EventKind::Create(_) | EventKind::Modify(_)) {
                    return;
                }
                for path in event.paths {
                    if !path.is_file() {
                        continue;
                    }
                    let ext = path
                        .extension()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    let monitor_dir = am.keys().find(|dir| path.starts_with(dir)).cloned();
                    let Some(dir) = monitor_dir else {
                        continue;
                    };
                    if let Some(allowed) = am.get(&dir) {
                        if !allowed.is_empty() && !allowed.contains(&ext) {
                            continue;
                        }
                    }
                    let now = Instant::now();
                    {
                        if let Ok(mut guard) = ls.lock() {
                            if guard.len() > 1024 {
                                guard
                                    .retain(|_, t| now.duration_since(*t) < Duration::from_secs(2));
                            }
                            if let Some(prev) = guard.get(&path) {
                                if now.duration_since(*prev) < Duration::from_millis(1500) {
                                    continue;
                                }
                            }
                            guard.insert(path.clone(), now);
                        }
                    }
                    let ev_c = ev_eng.clone();
                    let orch_c = orch.clone();
                    let dir_s = dir.to_string_lossy().to_string();
                    let file_s = path.to_string_lossy().to_string();
                    let file_name = path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("file")
                        .to_string();
                    rt.spawn(async move {
                        let payload = json!({"monitor_path": dir_s, "file_path": file_s});
                        if let Ok(ev) = ev_c.create_event(
                            "folder_monitor",
                            &dir_s,
                            &payload,
                            &format!("目录监控捕获文件变更：{file_name}"),
                        ) {
                            let _ = orch_c.execute(&ev, None).await;
                        }
                    });
                }
            },
            Config::default().with_poll_interval(Duration::from_secs(2)),
        );

        match watcher_res {
            Ok(mut watcher) => {
                for (p, _) in &entries {
                    let pb = PathBuf::from(p);
                    if pb.is_dir() {
                        if let Err(e) = watcher.watch(&pb, RecursiveMode::NonRecursive) {
                            warn!("folder monitor failed to watch {p}: {e}");
                        }
                    }
                }
                if let Ok(mut guard) = self.state.lock() {
                    guard.watcher = Some(watcher);
                    guard.started = true;
                }
                info!(
                    "folder monitor reloaded with {} active directory(ies)",
                    entries.len()
                );
            }
            Err(e) => {
                warn!("failed to start folder monitor PollWatcher: {e}");
            }
        }
    }

    pub fn stop(&self) {
        if let Ok(mut guard) = self.state.lock() {
            guard.watcher = None;
            guard.started = false;
        }
    }
}
