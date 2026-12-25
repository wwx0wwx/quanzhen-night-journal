use crate::adapters::caddy::CaddyAdapter;
use crate::adapters::embedding::EmbeddingAdapter;
use crate::adapters::llm::LlmAdapter;
use crate::config::Settings;
use crate::db::DbPool;
use crate::engine::config_store::ConfigStore;
use crate::engine::context_builder::ContextBuilder;
use crate::engine::cost_monitor::CostMonitor;
use crate::engine::event_engine::EventEngine;
use crate::engine::folder_monitor::FolderMonitorManager;
use crate::engine::ghost::GhostManager;
use crate::engine::memory::MemoryEngine;
use crate::engine::notification::NotificationManager;
use crate::engine::orchestrator::GenerationOrchestrator;
use crate::engine::outpost_sensor::OutpostSensor;
use crate::engine::persona::PersonaEngine;
use crate::engine::publisher::HugoPublisher;
use crate::engine::qa::QaEngine;
use crate::engine::sensory::SensoryEngine;
use crate::engine::site_runtime::SiteRuntimeManager;
use crate::engine::task_gate::TaskGate;
use crate::metrics::Metrics;
use crate::middleware::rate_limit::RateLimiter;
use crate::models::User;
use crate::response::fail;
use crate::scheduler::Scheduler;
use crate::security::auth::{get_optional_user, AccountLockout};
use crate::security::encryption::ConfigEncryptor;
use axum::http::HeaderMap;
use axum::response::Response;

#[derive(Clone)]
pub struct AppState {
    pub settings: Settings,
    pub pool: DbPool,
    pub encryptor: ConfigEncryptor,
    pub config: ConfigStore,
    pub persona_engine: PersonaEngine,
    pub memory: MemoryEngine,
    pub qa: QaEngine,
    pub cost: CostMonitor,
    pub sensory: SensoryEngine,
    pub outpost_sensor: OutpostSensor,
    pub event_engine: EventEngine,
    pub notifier: NotificationManager,
    pub publisher: HugoPublisher,
    pub site_runtime: SiteRuntimeManager,
    pub orchestrator: GenerationOrchestrator,
    pub ghost: GhostManager,
    pub folder_monitor: FolderMonitorManager,
    pub scheduler: Scheduler,
    pub llm: LlmAdapter,
    pub embedding: EmbeddingAdapter,
    pub task_gate: TaskGate,
    pub metrics: Metrics,
    pub rate_limiter: RateLimiter,
    pub account_lockout: AccountLockout,
}

impl AppState {
    pub fn build(settings: Settings, pool: DbPool, encryptor: ConfigEncryptor) -> Self {
        let metrics = Metrics::new();
        let config = ConfigStore::new(pool.clone(), encryptor.clone());
        let llm = LlmAdapter::new(
            settings.allow_fake_llm,
            settings.llm_request_timeout_seconds,
            settings.llm_request_retries,
            settings.llm_retry_backoff_seconds,
        );
        let embedding = EmbeddingAdapter::new();
        let caddy = CaddyAdapter::new(
            settings.caddy_reload_enabled,
            settings.caddy_reload_url.clone(),
        );
        let persona_engine = PersonaEngine::new(pool.clone());
        let cost = CostMonitor::new(pool.clone(), config.clone());
        let memory = MemoryEngine::new(
            pool.clone(),
            config.clone(),
            embedding.clone(),
            llm.clone(),
            cost.clone(),
            settings.llm_disable_thinking,
        );
        let qa = QaEngine::new(pool.clone(), config.clone(), embedding.clone());
        let outpost_sensor = OutpostSensor::new(
            pool.clone(),
            config.clone(),
            settings.allow_private_upstream_urls,
        );
        let context_builder = ContextBuilder::new(
            pool.clone(),
            config.clone(),
            memory.clone(),
            outpost_sensor.clone(),
        );
        let sensory = SensoryEngine::new(
            pool.clone(),
            config.clone(),
            settings.sensory_host_root.clone(),
        );
        let event_engine = EventEngine::new(pool.clone(), config.clone());
        let notifier = NotificationManager::new(
            pool.clone(),
            config.clone(),
            settings.allow_private_upstream_urls,
        );
        let publisher = HugoPublisher::new(settings.clone(), metrics.clone());
        let site_runtime = SiteRuntimeManager::new(settings.clone(), config.clone(), caddy);
        let task_gate = TaskGate::new();
        let orchestrator = GenerationOrchestrator {
            pool: pool.clone(),
            config: config.clone(),
            persona_engine: persona_engine.clone(),
            memory: memory.clone(),
            context_builder,
            qa: qa.clone(),
            cost: cost.clone(),
            llm: llm.clone(),
            notifier: notifier.clone(),
            publisher: publisher.clone(),
            outpost_sensor: outpost_sensor.clone(),
            task_gate: task_gate.clone(),
            disable_thinking_default: settings.llm_disable_thinking,
        };
        let ghost = GhostManager::new(
            pool.clone(),
            config.clone(),
            settings.ghost_dir.clone(),
            settings.backup_dir(),
        );
        let folder_monitor =
            FolderMonitorManager::new(pool.clone(), event_engine.clone(), orchestrator.clone());
        let scheduler = Scheduler::new(
            settings.clone(),
            pool.clone(),
            config.clone(),
            event_engine.clone(),
            orchestrator.clone(),
            sensory.clone(),
            memory.clone(),
            ghost.clone(),
            notifier.clone(),
        );

        Self {
            settings,
            pool,
            encryptor,
            config,
            persona_engine,
            memory,
            qa,
            cost,
            sensory,
            outpost_sensor,
            event_engine,
            notifier,
            publisher,
            site_runtime,
            orchestrator,
            ghost,
            folder_monitor,
            scheduler,
            llm,
            embedding,
            task_gate,
            metrics,
            rate_limiter: RateLimiter::new(),
            account_lockout: AccountLockout::new(),
        }
    }

    #[allow(clippy::result_large_err)]
    pub fn require_user(&self, headers: &HeaderMap) -> Result<User, Response> {
        get_optional_user(&self.pool, headers, &self.settings)
            .ok_or_else(|| fail("not_authenticated"))
    }
}
