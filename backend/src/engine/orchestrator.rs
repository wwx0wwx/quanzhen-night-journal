use crate::adapters::llm::{ChatMessage, LlmAdapter, LlmError, LlmUsage, SamplingOptions};
use crate::db::DbPool;
use crate::engine::anti_perfection;
use crate::engine::config_store::ConfigStore;
use crate::engine::context_builder::ContextBuilder;
use crate::engine::cost_monitor::CostMonitor;
use crate::engine::digital_stamp::generate_digital_stamp;
use crate::engine::memory::MemoryEngine;
use crate::engine::narrative::{
    NarrativePlanner, NarrativeState, NarrativeTaskCard, DEFAULT_POSTS_PER_WORLD_YEAR,
};
use crate::engine::notification::NotificationManager;
use crate::engine::outpost_sensor::OutpostSensor;
use crate::engine::persona::PersonaEngine;
use crate::engine::prompt_builder::{
    build_critic_messages, build_fact_extractor_messages, build_planner_messages,
    build_volume_rollover_messages, build_writer_messages,
};
use crate::engine::publisher::HugoPublisher;
use crate::engine::qa::QaEngine;
use crate::engine::story_ledger::{
    find_form, parse_json_object, CriticReview, EpisodePlan, ExtractedFact, StoryLedger,
};
use crate::engine::task_gate::TaskGate;
use crate::engine::world_dm::{
    inscribe_marginalia, record_belief_fact, DmSecretBible, MemoryFact, VolumeArc,
};
use crate::models::{
    build_publish_decision, row_to_post, row_to_task, Event, GenerationTask, Persona, Post,
};
use crate::utils::{
    derive_summary, extract_title, json_dumps, json_loads_or, log_audit, sanitize_plain_text,
    slugify, utcnow_iso,
};
use anyhow::Result;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use tracing::{error, info};

pub const TERMINAL_STATUSES: &[&str] = &[
    "published",
    "failed",
    "circuit_open",
    "aborted",
    "draft_saved",
];

fn valid_transition(from: &str, to: &str) -> bool {
    if from == to {
        return true;
    }
    match from {
        "queued" => matches!(to, "preparing_context" | "failed" | "aborted"),
        "preparing_context" => matches!(to, "generating" | "failed" | "aborted"),
        "generating" => matches!(to, "qa_checking" | "rewrite_pending" | "failed" | "aborted"),
        "qa_checking" => matches!(
            to,
            "ready_to_publish"
                | "waiting_human_signoff"
                | "rewrite_pending"
                | "circuit_open"
                | "failed"
                | "aborted"
        ),
        "rewrite_pending" => matches!(to, "generating" | "failed" | "aborted"),
        "waiting_human_signoff" => matches!(to, "ready_to_publish" | "failed" | "aborted"),
        "ready_to_publish" => matches!(to, "publishing" | "failed" | "aborted"),
        "publishing" => matches!(to, "published" | "failed" | "aborted"),
        _ => false,
    }
}

#[derive(Clone)]
pub struct GenerationOrchestrator {
    pub pool: DbPool,
    pub config: ConfigStore,
    pub persona_engine: PersonaEngine,
    pub memory: MemoryEngine,
    pub context_builder: ContextBuilder,
    pub qa: QaEngine,
    pub cost: CostMonitor,
    pub llm: LlmAdapter,
    pub notifier: NotificationManager,
    pub publisher: HugoPublisher,
    pub outpost_sensor: OutpostSensor,
    pub task_gate: TaskGate,
    pub disable_thinking_default: bool,
}

impl GenerationOrchestrator {
    pub fn create_task(&self, event: &Event, persona: &Persona) -> Result<GenerationTask> {
        let max_retries = self
            .config
            .get("qa.max_retries", "3")
            .ok()
            .and_then(|s| s.trim().parse::<i64>().ok())
            .unwrap_or(3);
        let now = utcnow_iso();
        let conn = self.pool.get()?;
        conn.execute(
            "INSERT INTO generation_tasks (
                trigger_source, event_id, persona_id, context_snapshot, memory_hits,
                sensory_snapshot_id, prompt_summary, generated_content, qa_result,
                retry_count, max_retries, token_input, token_output, cost_estimate,
                status, cold_start, anti_perfection, queue_wait_ms, trace_json,
                error_code, error_message, started_at, finished_at, post_id
            ) VALUES (?1, ?2, ?3, '{}', '[]', NULL, '{}', NULL, '{}', 0, ?4, 0, 0, 0.0, 'queued', 0, 0, 0, '[]', NULL, NULL, ?5, NULL, NULL)",
            params![event.event_type, event.id, persona.id, max_retries, now],
        )?;
        let task_id = conn.last_insert_rowid();
        conn.execute(
            "UPDATE events SET task_id = ?2 WHERE id = ?1",
            params![event.id, task_id],
        )?;
        drop(conn);
        self.append_trace(
            task_id,
            "task_created",
            json!({
                "trigger_source": event.event_type,
                "persona_id": persona.id,
                "event_id": event.id,
            }),
        );
        if let Ok(c) = self.pool.get() {
            log_audit(
                &c,
                "system",
                "task.create",
                Some("task"),
                Some(&task_id.to_string()),
                Some(json!({"trigger_source": event.event_type, "persona_id": persona.id})),
                None,
                "info",
            );
        }
        self.get_task(task_id)?
            .ok_or_else(|| anyhow::anyhow!("created task missing"))
    }

    pub fn get_task(&self, task_id: i64) -> Result<Option<GenerationTask>> {
        let conn = self.pool.get()?;
        Ok(conn
            .query_row(
                "SELECT * FROM generation_tasks WHERE id = ?1",
                params![task_id],
                row_to_task,
            )
            .optional()?)
    }

    /// Full execution lifecycle for an already-created task.
    pub async fn run_existing_task(
        &self,
        task_id: i64,
        event: Option<Event>,
        persona: Persona,
    ) -> Result<GenerationTask> {
        let grant = self.task_gate.acquire(task_id).await;
        {
            if let Ok(conn) = self.pool.get() {
                let _ = conn.execute(
                    "UPDATE generation_tasks SET queue_wait_ms = ?2 WHERE id = ?1",
                    params![task_id, grant.wait_ms],
                );
            }
            self.append_trace(
                task_id,
                "queue_acquired",
                json!({"initial_position": grant.initial_position, "wait_ms": grant.wait_ms}),
            );
        }

        if let Some(t) = self.get_task(task_id)? {
            if TERMINAL_STATUSES.contains(&t.status.as_str()) || grant.cancel_token.is_cancelled() {
                self.append_trace(
                    task_id,
                    "queue_skipped",
                    json!({"reason": "task_already_terminal_or_aborted"}),
                );
                return Ok(t);
            }
        }

        let res = self
            .run_inner(task_id, event.as_ref(), &persona, &grant.cancel_token)
            .await;

        match res {
            Ok(task) => {
                if task.status == "published" {
                    self.task_gate.record_success();
                }
                Ok(task)
            }
            Err(err) => {
                let (code, msg, sev) = classify_anyhow(&err);
                error!("task execution failed task_id={task_id} code={code} message={msg}");
                self.append_trace(
                    task_id,
                    "exception",
                    json!({"error_code": code, "error_message": msg}),
                );
                let failed = self
                    .transition(task_id, "failed", Some(&msg), Some(code), Some(sev))
                    .await?;
                let consec = self.task_gate.record_infra_failure();
                if consec >= 3 {
                    let alert_detail = json!({
                        "consecutive_failures": consec,
                        "latest_task_id": task_id,
                        "error_code": code,
                        "error_message": msg,
                    });
                    if let Ok(c) = self.pool.get() {
                        log_audit(
                            &c,
                            "system",
                            "system.consecutive_failure_alert",
                            Some("system"),
                            Some("health"),
                            Some(alert_detail.clone()),
                            None,
                            "critical",
                        );
                    }
                    self.notifier
                        .send(
                            "system.consecutive_failure_alert",
                            &format!("连续 {consec} 次任务失败，请检查上游模型或配置"),
                            "critical",
                            alert_detail,
                        )
                        .await;
                }
                Ok(failed)
            }
        }
    }

    pub async fn execute(&self, event: &Event, persona: Option<Persona>) -> Result<GenerationTask> {
        let active = match persona {
            Some(p) => p,
            None => self
                .persona_engine
                .get_active_persona()?
                .ok_or_else(|| anyhow::anyhow!("no_active_persona"))?,
        };
        let task = self.create_task(event, &active)?;
        self.run_existing_task(task.id, Some(event.clone()), active)
            .await
    }

    async fn run_inner(
        &self,
        task_id: i64,
        event: Option<&Event>,
        persona: &Persona,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<GenerationTask> {
        let budget = self.cost.check_budget()?;
        if budget.is_hibernating {
            self.append_trace(
                task_id,
                "budget_blocked",
                json!({"reason": "budget_exhausted"}),
            );
            return self
                .transition(
                    task_id,
                    "failed",
                    Some("budget hibernation is active"),
                    Some("budget_exhausted"),
                    Some("warning"),
                )
                .await;
        }

        if self.is_aborted(task_id, cancel) {
            return self.finish_aborted(task_id).await;
        }

        self.transition(task_id, "preparing_context", None, None, None)
            .await?;
        // Non-fatal best-effort outpost book sync (vps.gp -> 一京五道) before preparing context.
        let _ = self.outpost_sensor.poll_if_stale().await;

        let task_snapshot = self
            .get_task(task_id)?
            .ok_or_else(|| anyhow::anyhow!("task missing"))?;
        let (context, mut snapshot_val) = self
            .context_builder
            .build(&task_snapshot, event, persona)
            .await;

        let has_dm_llm = self.resolve_dm_llm_config().is_some();
        let disable_thinking_init = self
            .config
            .get_bool("llm.disable_thinking", self.disable_thinking_default);

        // Stage 1: Dual-POV DM Director (uses world.dm_* override if configured, else main llm.*).
        let episode_plan: Option<EpisodePlan> = if has_dm_llm {
            self.run_planner(task_id, &context, disable_thinking_init)
                .await
        } else {
            None
        };

        let (writer_messages, prompt_summary) =
            build_writer_messages(&context, episode_plan.as_ref());
        let writer_system = writer_messages
            .first()
            .map(|m| m.content.clone())
            .unwrap_or_default();
        let base_prompt = writer_messages
            .get(1)
            .map(|m| m.content.clone())
            .unwrap_or_default();

        if let Some(obj) = snapshot_val.as_object_mut() {
            obj.insert("rendered_prompt".into(), json!(base_prompt));
            if let Some(ref p) = episode_plan {
                obj.insert("episode_plan".into(), json!(p));
            }
        }

        {
            let conn = self.pool.get()?;
            conn.execute(
                "UPDATE generation_tasks SET
                    context_snapshot = ?2, memory_hits = ?3, sensory_snapshot_id = ?4,
                    cold_start = ?5, anti_perfection = ?6, prompt_summary = ?7
                 WHERE id = ?1",
                params![
                    task_id,
                    json_dumps(&snapshot_val),
                    json_dumps(&context.memory_hits),
                    context.sensory_snapshot.as_ref().map(|s| s.id),
                    if context.cold_start { 1i64 } else { 0i64 },
                    if context.anti_perfection { 1i64 } else { 0i64 },
                    json_dumps(&prompt_summary),
                ],
            )?;
        }
        self.append_trace(
            task_id,
            "context_prepared",
            json!({
                "cold_start": context.cold_start,
                "anti_perfection": context.anti_perfection,
                "memory_hits": context.memory_hits.len(),
                "event_id": event.map(|e| e.id),
                "form": context.chosen_form_id,
                "hook": context.chosen_hook_id,
                "focus_thread": context.focus_thread_id,
                "planned": episode_plan.is_some(),
            }),
        );

        // Adaptive token budget for thinking models & volume climax chapters!
        let base_max_tokens = self
            .config
            .get("llm.max_tokens", "2400")
            .ok()
            .and_then(|s| s.trim().parse::<i64>().ok())
            .filter(|&v| v > 0)
            .unwrap_or(2400);
        let mut max_tokens = if context.chosen_form_id == "volume_climax" {
            base_max_tokens.max(3600)
        } else {
            base_max_tokens
        };
        let mut disable_thinking = disable_thinking_init;
        let form_temp_offset = find_form(&context.chosen_form_id).temp_offset;
        let mut prompt = base_prompt.clone();
        let mut retry_count = 0i64;
        let mut critic_polished = false;
        let max_retries = task_snapshot.max_retries;
        let final_content;
        let final_qa;

        loop {
            if self.is_aborted(task_id, cancel) {
                return self.finish_aborted(task_id).await;
            }
            self.transition(task_id, "generating", None, None, None)
                .await?;

            let (content, usage, latency) = self
                .generate_once(
                    &writer_system,
                    &prompt,
                    persona,
                    context.anti_perfection,
                    form_temp_offset,
                    max_tokens,
                    disable_thinking,
                )
                .await?;

            let model_id = self.config.get("llm.model_id", "")?;
            let cost_rec = self.cost.record(
                Some(task_id),
                "writer",
                &model_id,
                usage.prompt_tokens,
                usage.completion_tokens,
                latency,
            )?;
            {
                let conn = self.pool.get()?;
                conn.execute(
                    "UPDATE generation_tasks SET
                        generated_content = ?2,
                        token_input = token_input + ?3,
                        token_output = token_output + ?4,
                        cost_estimate = cost_estimate + ?5
                     WHERE id = ?1",
                    params![
                        task_id,
                        content,
                        usage.prompt_tokens,
                        usage.completion_tokens,
                        cost_rec.cost_estimate,
                    ],
                )?;
            }
            self.append_trace(
                task_id,
                "generation_completed",
                json!({
                    "attempt": retry_count + 1,
                    "latency_ms": latency,
                    "prompt_tokens": usage.prompt_tokens,
                    "completion_tokens": usage.completion_tokens,
                    "finish_reason": usage.finish_reason,
                    "requested_max_tokens": usage.requested_max_tokens,
                    "has_reasoning_content": usage.has_reasoning_content,
                    "disable_thinking": disable_thinking,
                    "content_preview": preview_text(&content, 120),
                }),
            );

            if self.is_aborted(task_id, cancel) {
                return self.finish_aborted(task_id).await;
            }

            if is_truncated_generation(&content, &usage) {
                self.append_trace(
                    task_id,
                    "generation_truncated",
                    json!({
                        "attempt": retry_count + 1,
                        "finish_reason": usage.finish_reason,
                        "completion_tokens": usage.completion_tokens,
                        "requested_max_tokens": usage.requested_max_tokens,
                        "empty_content": content.trim().is_empty(),
                    }),
                );
                if retry_count >= max_retries {
                    return self
                        .transition(
                            task_id,
                            "failed",
                            Some("model output was truncated by token limit"),
                            Some("llm_output_truncated"),
                            Some("warning"),
                        )
                        .await;
                }
                retry_count += 1;
                self.set_retry_count(task_id, retry_count);
                // FIX: Adaptive bump when reasoning/thinking eats the token budget!
                if content.trim().is_empty() || usage.has_reasoning_content {
                    disable_thinking = true;
                    max_tokens = (max_tokens * 2).min(16000);
                }
                self.transition(task_id, "rewrite_pending", None, None, None)
                    .await?;
                // FIX: Bound rewrite prompt against base_prompt (never compound infinitely).
                prompt = build_truncation_retry_prompt(&base_prompt, &content);
                continue;
            }

            self.transition(task_id, "qa_checking", None, None, None)
                .await?;
            let qa_result = self
                .qa
                .check_with_form(&content, persona.id, Some(&context.chosen_form_id))
                .await;
            {
                let conn = self.pool.get()?;
                conn.execute(
                    "UPDATE generation_tasks SET qa_result = ?2 WHERE id = ?1",
                    params![task_id, json_dumps(&qa_result)],
                )?;
            }
            self.append_trace(
                task_id,
                "qa_completed",
                json!({
                    "attempt": retry_count + 1,
                    "form": context.chosen_form_id,
                    "passed": qa_result.get("passed"),
                    "risk_level": qa_result.get("risk_level"),
                    "length_ok": qa_result.get("length_ok"),
                    "modern_ok": qa_result.get("modern_ok"),
                    "modern_hits": qa_result.get("modern_hits"),
                    "duplicate_ok": qa_result.get("duplicate_ok"),
                    "duplicate_method": qa_result.get("duplicate_method"),
                    "duplicate_post_id": qa_result.get("duplicate_post_id"),
                    "duplicate_score": qa_result.get("duplicate_score"),
                    "duplicate_review_required": qa_result.get("duplicate_review_required"),
                    "perspective_ok": qa_result.get("perspective_ok"),
                    "perspective_reason": qa_result.get("perspective_reason"),
                    "format_ok": qa_result.get("format_ok"),
                    "format_reason": qa_result.get("format_reason"),
                    "title_ok": qa_result.get("title_ok"),
                    "title_reason": qa_result.get("title_reason"),
                    "opening_ok": qa_result.get("opening_ok"),
                    "opening_reason": qa_result.get("opening_reason"),
                    "cliche_ok": qa_result.get("cliche_ok"),
                    "cliche_hits": qa_result.get("cliche_hits"),
                    "integrity_ok": qa_result.get("integrity_ok"),
                    "integrity_reason": qa_result.get("integrity_reason"),
                }),
            );

            if self.is_aborted(task_id, cancel) {
                return self.finish_aborted(task_id).await;
            }

            let hard_fail = has_qa_hard_fail(&qa_result);
            if hard_fail {
                let (reason, err_code) = qa_rewrite_failure(&qa_result);
                if retry_count >= max_retries {
                    return self
                        .transition(
                            task_id,
                            "failed",
                            Some(&reason),
                            Some(err_code),
                            Some("warning"),
                        )
                        .await;
                }
                retry_count += 1;
                self.set_retry_count(task_id, retry_count);
                self.transition(task_id, "rewrite_pending", None, None, None)
                    .await?;
                prompt = build_rewrite_prompt(&base_prompt, &content, &qa_result);
                continue;
            }

            if qa_result.get("risk_level").and_then(Value::as_str) == Some("high") {
                let draft = self.create_post(
                    task_id,
                    &content,
                    persona,
                    "pending_review",
                    Some("waiting_human_signoff"),
                    None,
                    None,
                    None,
                )?;
                self.set_task_post_id(task_id, draft.id);
                self.append_trace(
                    task_id,
                    "draft_saved",
                    json!({"post_id": draft.id, "reason": "waiting_human_signoff"}),
                );
                return self
                    .transition(task_id, "waiting_human_signoff", None, None, None)
                    .await;
            }

            if qa_result
                .get("passed")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                // Stage 3: Form-aware Literary Critic (max 1 targeted polish when real LLM is active).
                if has_dm_llm && !critic_polished && retry_count < max_retries {
                    if let Some(review) = self
                        .run_critic(
                            task_id,
                            &content,
                            &context.chosen_form_id,
                            episode_plan.as_ref(),
                            &context.ledger.cooldown_motifs,
                            context.zero_modern_words,
                            disable_thinking,
                        )
                        .await
                    {
                        if review.needs_revision() && !review.revision_instruction.trim().is_empty()
                        {
                            critic_polished = true;
                            retry_count += 1;
                            self.set_retry_count(task_id, retry_count);
                            self.transition(task_id, "rewrite_pending", None, None, None)
                                .await?;
                            prompt = build_critic_revision_prompt(&base_prompt, &content, &review);
                            continue;
                        }
                    }
                }
                final_content = content;
                final_qa = qa_result;
                break;
            }

            if retry_count >= max_retries {
                let draft = self.create_post(
                    task_id,
                    &content,
                    persona,
                    "pending_review",
                    Some("qa_circuit_open"),
                    None,
                    None,
                    None,
                )?;
                self.set_task_post_id(task_id, draft.id);
                self.append_trace(
                    task_id,
                    "draft_saved",
                    json!({"post_id": draft.id, "reason": "qa_circuit_open"}),
                );
                return self
                    .transition(
                        task_id,
                        "circuit_open",
                        Some("qa retries exhausted"),
                        Some("qa_circuit_open"),
                        Some("warning"),
                    )
                    .await;
            }

            retry_count += 1;
            self.set_retry_count(task_id, retry_count);
            self.transition(task_id, "rewrite_pending", None, None, None)
                .await?;
            prompt = build_rewrite_prompt(&base_prompt, &content, &qa_result);
        }

        let _ = final_qa;
        if self.is_aborted(task_id, cancel) {
            return self.finish_aborted(task_id).await;
        }

        self.transition(task_id, "ready_to_publish", None, None, None)
            .await?;
        let form_label = find_form(&context.chosen_form_id).label;
        let rich_tags = vec![
            persona.name.clone(),
            context.dm_bible.current_volume.title.clone(),
            context.temporal.solar_term.clone(),
            form_label.to_string(),
        ];
        let mut post = self.create_post(
            task_id,
            &final_content,
            persona,
            "approved",
            None,
            None,
            Some(&rich_tags),
            Some(&context.dm_bible.current_volume.title),
        )?;
        self.set_task_post_id(task_id, post.id);
        self.append_trace(
            task_id,
            "post_created",
            json!({"post_id": post.id, "slug": post.slug}),
        );

        if self.is_aborted(task_id, cancel) {
            return self.finish_aborted(task_id).await;
        }

        self.transition(task_id, "publishing", None, None, None)
            .await?;
        let pub_res = self.publisher.publish(&post).await;
        if !pub_res.success {
            if let Ok(conn) = self.pool.get() {
                let _ = conn.execute(
                    "UPDATE posts SET status = 'publish_failed', updated_at = ?2 WHERE id = ?1",
                    params![post.id, utcnow_iso()],
                );
            }
            return self
                .transition(
                    task_id,
                    "failed",
                    Some(&pub_res.detail),
                    Some("publish_failed"),
                    Some("warning"),
                )
                .await;
        }

        let pub_now = utcnow_iso();
        {
            let conn = self.pool.get()?;
            conn.execute(
                "UPDATE posts SET status = 'published', published_at = ?2, updated_at = ?2 WHERE id = ?1",
                params![post.id, pub_now],
            )?;
            post.status = "published".to_string();
            post.published_at = Some(pub_now.clone());
            post.updated_at = pub_now;
        }

        let _ = self.qa.index_post(post.id, &post.content_markdown).await;
        self.append_trace(
            task_id,
            "publish_completed",
            json!({"post_id": post.id, "publish_target": post.publish_target}),
        );
        let published_task = self
            .transition(task_id, "published", None, None, None)
            .await?;

        // Mark woven outpost/admin world events as consumed.
        // P2 #10: On `volume_climax`, do NOT fallback-consume severity>=5 (`decommissioned`) signals
        // unless DM explicitly listed them, so the elegy appears cleanly as an `urgent_fragment` next episode.
        let consumed_event_ids: Vec<i64> = episode_plan
            .as_ref()
            .map(|p| p.used_world_event_ids.clone())
            .filter(|ids| !ids.is_empty())
            .unwrap_or_else(|| {
                if context.chosen_form_id == "volume_climax" {
                    vec![]
                } else {
                    context
                        .world_events
                        .iter()
                        .filter(|e| e.severity >= 5)
                        .take(1)
                        .map(|e| e.id)
                        .collect()
                }
            });
        let had_world_event = !consumed_event_ids.is_empty();
        if had_world_event {
            self.outpost_sensor
                .mark_consumed(&consumed_event_ids, post.id);
        }

        // Stage 4: Structured Fact, Inventory, Belief & Marginalia Extraction + StoryLedger evolution.
        let inv_names: Vec<String> = context
            .ledger
            .physical_state
            .inventory
            .iter()
            .filter(|i| i.status == "carried")
            .map(|i| i.name.clone())
            .collect();
        let extracted_fact = if has_dm_llm {
            self.run_fact_extractor(
                task_id,
                &post.title,
                &post.content_markdown,
                &context.ledger.active_threads,
                &inv_names,
                &context.active_facts,
                disable_thinking,
            )
            .await
        } else {
            None
        };

        let mut clue_card_id = episode_plan.as_ref().and_then(|p| p.clue_card_id.clone());
        let mut clue_status: Option<String> = None;

        if let Some(ref fact) = extracted_fact {
            let _ = self
                .memory
                .create_from_extracted_fact(&post, persona.id, fact, &context.chosen_form_id)
                .await;
            let mut updated_ledger = context.ledger.clone();
            updated_ledger.apply_episode(
                post.id,
                &post.title,
                &context.chosen_form_id,
                &context.chosen_hook_id,
                fact,
            );
            let _ = self.config.set(
                &StoryLedger::state_key(persona.id),
                Some(&updated_ledger.to_json()),
                Some("narrative"),
                Some(false),
            );
            if fact.clue_card_id.is_some() {
                clue_card_id = fact.clue_card_id.clone();
            }
            clue_status = fact.clue_status.clone();

            // Record Quanzhen's new belief claim into bi-temporal memory_facts.
            if let Some(ref bc) = fact.new_belief_claim {
                if !bc.subject.trim().is_empty() && !bc.claim.trim().is_empty() {
                    let _ = record_belief_fact(
                        &self.pool,
                        persona.id,
                        post.id,
                        &post.title,
                        &bc.subject,
                        &bc.claim,
                    );
                }
            }

            // 「纸背补记」: if this post genuinely overturned an older belief, inscribe a marginalia note onto the older post!
            if self.config.get_bool("world.marginalia_enabled", true) {
                if let Some(ref cf) = fact.contradicted_fact {
                    if cf.fact_id > 0 && !cf.marginalia_note.trim().is_empty() {
                        let inscribed_date = format!(
                            "{}·{}",
                            context.temporal.season, context.temporal.solar_term
                        );
                        if let Ok(Some((target_post_id, all_notes))) = inscribe_marginalia(
                            &self.pool,
                            cf.fact_id,
                            post.id,
                            &post.title,
                            &inscribed_date,
                            &cf.new_truth,
                            &cf.marginalia_note,
                        ) {
                            if let Ok(Some(old_post)) = self.get_post(target_post_id) {
                                if old_post.status == "published" {
                                    let _ = self
                                        .publisher
                                        .publish_with_marginalia(&old_post, &all_notes)
                                        .await;
                                    self.append_trace(
                                        task_id,
                                        "marginalia_inscribed",
                                        json!({
                                            "target_post_id": target_post_id,
                                            "fact_id": cf.fact_id,
                                            "note": cf.marginalia_note,
                                        }),
                                    );
                                }
                            }
                        }
                    }
                }
            }
        } else {
            let narrative_val = context
                .narrative_card
                .as_ref()
                .and_then(|c| serde_json::to_value(c).ok());
            let _ = self
                .memory
                .create_from_article(&post, persona.id, narrative_val.as_ref())
                .await;
            let mut updated_ledger = context.ledger.clone();
            let fallback_fact = ExtractedFact {
                what_happened: post.summary.chars().take(60).collect(),
                thread_id: if context.focus_thread_id.is_empty() {
                    None
                } else {
                    Some(context.focus_thread_id.clone())
                },
                ..ExtractedFact::default()
            };
            updated_ledger.apply_episode(
                post.id,
                &post.title,
                &context.chosen_form_id,
                &context.chosen_hook_id,
                &fallback_fact,
            );
            let _ = self.config.set(
                &StoryLedger::state_key(persona.id),
                Some(&updated_ledger.to_json()),
                Some("narrative"),
                Some(false),
            );
        }

        // Advance DM Secret Bible (episode counter, clue card status, emotional dynamics, and volume rollover).
        let mut next_bible = context.dm_bible.clone();
        let fact_chars: Vec<String> = extracted_fact
            .as_ref()
            .map(|f| f.characters.clone())
            .unwrap_or_default();
        let had_contradiction = extracted_fact
            .as_ref()
            .and_then(|f| f.contradicted_fact.as_ref())
            .map(|cf| cf.fact_id > 0 && !cf.marginalia_note.trim().is_empty())
            .unwrap_or(false);
        next_bible.advance_after_publish(
            &context.chosen_form_id,
            clue_card_id.as_deref(),
            clue_status.as_deref(),
            had_world_event,
            &fact_chars,
            had_contradiction,
        );
        if context.chosen_form_id == "volume_climax" {
            let aftermath = extracted_fact
                .as_ref()
                .map(|f| f.what_happened.as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&post.summary);
            let next_vol_num = next_bible.current_volume.volume_number + 1;
            let mut past_titles: Vec<String> = next_bible
                .past_volumes
                .iter()
                .map(|p| p.title.clone())
                .collect();
            past_titles.push(next_bible.current_volume.title.clone());
            let generated_vol = if has_dm_llm {
                self.run_volume_rollover(
                    task_id,
                    &next_bible.current_volume.title,
                    aftermath,
                    next_vol_num,
                    &past_titles,
                    disable_thinking,
                )
                .await
            } else {
                None
            };
            let llm_generated = generated_vol.is_some();
            next_bible.rollover_volume(aftermath, generated_vol);
            // Seed a fresh StoryLedger active thread for the new volume so rotation picks it up immediately.
            let mut ledger_after: StoryLedger = self
                .config
                .get(&StoryLedger::state_key(persona.id), "")
                .ok()
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_else(|| context.ledger.clone());
            let active_cnt = ledger_after
                .active_threads
                .iter()
                .filter(|t| t.status == "active")
                .count();
            let new_title = next_bible.current_volume.title.clone();
            if active_cnt < 6
                && !ledger_after
                    .active_threads
                    .iter()
                    .any(|t| t.title == new_title)
            {
                ledger_after
                    .active_threads
                    .push(crate::engine::story_ledger::StoryThread {
                        id: format!("volume_{next_vol_num}"),
                        title: new_title.chars().take(24).collect(),
                        status: "active".to_string(),
                        summary: next_bible
                            .current_volume
                            .antagonist_scheme
                            .chars()
                            .take(100)
                            .collect(),
                        touches: 0,
                        last_post_id: Some(post.id),
                    });
                let _ = self.config.set(
                    &StoryLedger::state_key(persona.id),
                    Some(&ledger_after.to_json()),
                    Some("narrative"),
                    Some(false),
                );
            }
            self.append_trace(
                task_id,
                "volume_rolled_over",
                json!({
                    "new_volume_number": next_bible.current_volume.volume_number,
                    "new_volume_title": next_bible.current_volume.title,
                    "llm_generated": llm_generated,
                }),
            );
        }
        let _ = self.config.set(
            &DmSecretBible::state_key(persona.id),
            Some(&next_bible.to_json()),
            Some("narrative"),
            Some(false),
        );

        let _ = self
            .advance_narrative(persona.id, context.narrative_card.as_ref(), &post, task_id)
            .await;
        self.append_trace(
            task_id,
            "memory_created",
            json!({
                "post_id": post.id,
                "persona_id": persona.id,
                "structured_fact": extracted_fact.is_some(),
                "consumed_world_events": consumed_event_ids,
                "volume_number": next_bible.current_volume.volume_number,
                "volume_episode": next_bible.current_volume.episodes_in_volume,
            }),
        );
        Ok(published_task)
    }

    /// Resolves dedicated `world.dm_*` LLM config when all three fields are populated,
    /// otherwise cleanly reuses the primary `llm.*` configuration.
    pub fn resolve_dm_llm_config(&self) -> Option<(String, String, String)> {
        let dm_url = self.config.get("world.dm_base_url", "").unwrap_or_default();
        let dm_key = self.config.get("world.dm_api_key", "").unwrap_or_default();
        let dm_model = self.config.get("world.dm_model_id", "").unwrap_or_default();
        if !dm_url.trim().is_empty() && !dm_key.trim().is_empty() && !dm_model.trim().is_empty() {
            return Some((dm_url, dm_key, dm_model));
        }
        let base_url = self.config.get("llm.base_url", "").unwrap_or_default();
        let api_key = self.config.get("llm.api_key", "").unwrap_or_default();
        let model_id = self.config.get("llm.model_id", "").unwrap_or_default();
        if !base_url.trim().is_empty() && !api_key.trim().is_empty() && !model_id.trim().is_empty()
        {
            return Some((base_url, api_key, model_id));
        }
        None
    }

    async fn run_volume_rollover(
        &self,
        task_id: i64,
        old_title: &str,
        aftermath: &str,
        next_volume_number: i64,
        past_titles: &[String],
        disable_thinking: bool,
    ) -> Option<VolumeArc> {
        let (base_url, api_key, model_id) = self.resolve_dm_llm_config()?;
        let msgs =
            build_volume_rollover_messages(old_title, aftermath, next_volume_number, past_titles);
        for attempt in 0..2 {
            let temp = if attempt == 0 { 0.85 } else { 0.2 };
            let call_msgs = if attempt == 0 {
                msgs.clone()
            } else {
                let mut m = msgs.clone();
                m.push(ChatMessage {
                    role: "user".to_string(),
                    content: "上一次输出未能解析为合法 JSON。请严格只输出一个完整的 JSON 对象，不要包含任何解释文字或多余逗号。".to_string(),
                });
                m
            };
            let Ok((raw, usage, latency)) = self
                .llm
                .chat(
                    &base_url,
                    &api_key,
                    &model_id,
                    &call_msgs,
                    temp,
                    1600,
                    disable_thinking,
                )
                .await
            else {
                return None;
            };
            let _ = self.cost.record(
                Some(task_id),
                "dm_rollover",
                &model_id,
                usage.prompt_tokens,
                usage.completion_tokens,
                latency,
            );
            if let Some(parsed) = parse_json_object::<VolumeArc>(&raw) {
                return Some(parsed);
            }
        }
        None
    }

    async fn run_planner(
        &self,
        task_id: i64,
        ctx: &crate::engine::prompt_builder::GenerationContext,
        disable_thinking: bool,
    ) -> Option<EpisodePlan> {
        let (base_url, api_key, model_id) = self.resolve_dm_llm_config()?;
        let msgs = build_planner_messages(ctx);
        let mut parsed: Option<EpisodePlan> = None;
        let mut last_latency = 0i64;
        let mut last_finish = String::new();
        let mut retried = false;
        for attempt in 0..2 {
            if attempt > 0 {
                retried = true;
            }
            let sampling = SamplingOptions {
                temperature: if attempt == 0 { 0.9 } else { 0.2 },
                frequency_penalty: if attempt == 0 { Some(0.25) } else { None },
                presence_penalty: if attempt == 0 { Some(0.25) } else { None },
            };
            let call_msgs = if attempt == 0 {
                msgs.clone()
            } else {
                let mut m = msgs.clone();
                m.push(ChatMessage {
                    role: "user".to_string(),
                    content: "上一次输出未能解析为合法 JSON。请严格只输出一个完整的 JSON 对象，不要包含解释文字或多余逗号。".to_string(),
                });
                m
            };
            let (raw, usage, latency) = match self
                .llm
                .chat_with_options(
                    &base_url,
                    &api_key,
                    &model_id,
                    &call_msgs,
                    sampling,
                    2000,
                    disable_thinking,
                )
                .await
            {
                Ok(res) => res,
                Err(err) => {
                    self.append_trace(
                        task_id,
                        "planner_skipped",
                        json!({"error": err.to_string(), "attempt": attempt + 1}),
                    );
                    return None;
                }
            };
            last_latency = latency;
            last_finish = usage.finish_reason.clone();
            let _ = self.cost.record(
                Some(task_id),
                "dm_director",
                &model_id,
                usage.prompt_tokens,
                usage.completion_tokens,
                latency,
            );
            parsed = parse_json_object::<EpisodePlan>(&raw);
            if parsed.is_some() {
                break;
            }
        }
        self.append_trace(
            task_id,
            "planner_completed",
            json!({
                "ok": parsed.is_some(),
                "latency_ms": last_latency,
                "finish_reason": last_finish,
                "retried": retried,
                "model_id": model_id,
                "plan": parsed,
            }),
        );
        parsed
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_critic(
        &self,
        task_id: i64,
        draft: &str,
        form_id: &str,
        plan: Option<&EpisodePlan>,
        cooldown_motifs: &[String],
        zero_modern_words: bool,
        disable_thinking: bool,
    ) -> Option<CriticReview> {
        let (base_url, api_key, model_id) = self.resolve_dm_llm_config()?;
        let msgs = build_critic_messages(draft, form_id, plan, cooldown_motifs, zero_modern_words);
        let (raw, usage, latency) = match self
            .llm
            .chat(
                &base_url,
                &api_key,
                &model_id,
                &msgs,
                0.2,
                900,
                disable_thinking,
            )
            .await
        {
            Ok(res) => res,
            Err(err) => {
                self.append_trace(task_id, "critic_skipped", json!({"error": err.to_string()}));
                return None;
            }
        };
        let _ = self.cost.record(
            Some(task_id),
            "critic",
            &model_id,
            usage.prompt_tokens,
            usage.completion_tokens,
            latency,
        );
        let parsed = parse_json_object::<CriticReview>(&raw);
        self.append_trace(
            task_id,
            "critic_completed",
            json!({
                "ok": parsed.is_some(),
                "latency_ms": latency,
                "finish_reason": usage.finish_reason,
                "review": parsed,
                "needs_revision": parsed.as_ref().map(|r| r.needs_revision()).unwrap_or(false),
            }),
        );
        parsed
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_fact_extractor(
        &self,
        task_id: i64,
        title: &str,
        content: &str,
        active_threads: &[crate::engine::story_ledger::StoryThread],
        current_inventory: &[String],
        active_facts: &[MemoryFact],
        disable_thinking: bool,
    ) -> Option<ExtractedFact> {
        let (base_url, api_key, model_id) = self.resolve_dm_llm_config()?;
        let msgs = build_fact_extractor_messages(
            title,
            content,
            active_threads,
            current_inventory,
            active_facts,
        );
        let mut parsed: Option<ExtractedFact> = None;
        let mut last_latency = 0i64;
        let mut last_finish = String::new();
        let mut retried = false;
        for attempt in 0..2 {
            if attempt > 0 {
                retried = true;
            }
            let call_msgs = if attempt == 0 {
                msgs.clone()
            } else {
                let mut m = msgs.clone();
                m.push(ChatMessage {
                    role: "user".to_string(),
                    content: "上一次输出未能解析为合法 JSON。请严格只输出一个完整的 JSON 对象，字符串中的换行请转义，不要包含解释文字或多余逗号。".to_string(),
                });
                m
            };
            let (raw, usage, latency) = match self
                .llm
                .chat(
                    &base_url,
                    &api_key,
                    &model_id,
                    &call_msgs,
                    if attempt == 0 { 0.2 } else { 0.0 },
                    1500,
                    disable_thinking,
                )
                .await
            {
                Ok(res) => res,
                Err(err) => {
                    self.append_trace(
                        task_id,
                        "fact_extract_skipped",
                        json!({"error": err.to_string(), "attempt": attempt + 1}),
                    );
                    return None;
                }
            };
            last_latency = latency;
            last_finish = usage.finish_reason.clone();
            let _ = self.cost.record(
                Some(task_id),
                "fact_extract",
                &model_id,
                usage.prompt_tokens,
                usage.completion_tokens,
                latency,
            );
            parsed = parse_json_object::<ExtractedFact>(&raw);
            if parsed.is_some() {
                break;
            }
        }
        self.append_trace(
            task_id,
            "fact_extract_completed",
            json!({
                "ok": parsed.is_some(),
                "latency_ms": last_latency,
                "finish_reason": last_finish,
                "retried": retried,
                "fact": parsed,
            }),
        );
        parsed
    }

    #[allow(clippy::too_many_arguments)]
    async fn generate_once(
        &self,
        system_prompt: &str,
        prompt: &str,
        persona: &Persona,
        anti_perf: bool,
        form_temp_offset: f64,
        max_tokens: i64,
        disable_thinking: bool,
    ) -> Result<(String, LlmUsage, i64)> {
        let base_url = self.config.get("llm.base_url", "")?;
        let api_key = self.config.get("llm.api_key", "")?;
        let model_id = self.config.get("llm.model_id", "")?;
        let mut temperature =
            (generation_temperature(persona, anti_perf) + form_temp_offset).clamp(0.45, 1.05);
        let mut eff_max = max_tokens.max(512);
        if anti_perf {
            let ap = anti_perfection::modify_params(persona);
            temperature = ap.temperature.clamp(0.75, 1.15);
            eff_max = eff_max.max(2400);
        }
        let sampling = SamplingOptions {
            temperature,
            frequency_penalty: Some(0.35),
            presence_penalty: Some(0.35),
        };
        let messages = vec![
            ChatMessage {
                role: "system".to_string(),
                content: system_prompt.to_string(),
            },
            ChatMessage {
                role: "user".to_string(),
                content: prompt.to_string(),
            },
        ];
        Ok(self
            .llm
            .chat_with_options(
                &base_url,
                &api_key,
                &model_id,
                &messages,
                sampling,
                eff_max,
                disable_thinking,
            )
            .await?)
    }

    /// FIX (P1-3): Acquires TASK_GATE AND runs atomic conditional UPDATE from `waiting_human_signoff`
    /// so concurrent approve calls can NEVER publish twice!
    pub async fn approve_task(
        &self,
        task_id: i64,
        publish_immediately: bool,
    ) -> Result<Option<GenerationTask>, String> {
        let _grant = self.task_gate.acquire(task_id).await;
        let task = self.get_task(task_id).map_err(|e| e.to_string())?;
        let Some(task) = task else {
            return Ok(None);
        };
        if task.status != "waiting_human_signoff" {
            return Err("invalid_transition".to_string());
        }
        let qa_result: Value = json_loads_or(&task.qa_result, json!({}));
        if has_qa_hard_fail(&qa_result) {
            let (reason, err_code) = qa_rewrite_failure(&qa_result);
            self.append_trace(task_id, "approval_blocked", json!({"reason": reason}));
            let failed = self
                .transition(
                    task_id,
                    "failed",
                    Some(&reason),
                    Some(err_code),
                    Some("warning"),
                )
                .await
                .map_err(|e| e.to_string())?;
            return Ok(Some(failed));
        }

        // Atomic CAS transition.
        let changed = {
            let conn = self.pool.get().map_err(|e| e.to_string())?;
            conn.execute(
                "UPDATE generation_tasks SET status = 'ready_to_publish'
                 WHERE id = ?1 AND status = 'waiting_human_signoff'",
                params![task_id],
            )
            .map_err(|e| e.to_string())?
        };
        if changed != 1 {
            return Err("invalid_transition".to_string());
        }
        self.append_trace(
            task_id,
            "status_changed",
            json!({"from_status": "waiting_human_signoff", "to_status": "ready_to_publish"}),
        );

        let Some(post_id) = task.post_id else {
            return self.get_task(task_id).map_err(|e| e.to_string());
        };
        let post_opt = self.get_post(post_id).map_err(|e| e.to_string())?;
        let Some(mut post) = post_opt else {
            let failed = self
                .transition(
                    task_id,
                    "failed",
                    Some("post not found"),
                    Some("post_not_found"),
                    Some("warning"),
                )
                .await
                .map_err(|e| e.to_string())?;
            return Ok(Some(failed));
        };

        self.set_review_info(&post, &task, Some("waiting_human_signoff"), Some(true));
        self.append_trace(
            task_id,
            "human_approved",
            json!({"post_id": post.id, "publish_immediately": publish_immediately}),
        );

        if !publish_immediately {
            if let Ok(conn) = self.pool.get() {
                let _ = conn.execute(
                    "UPDATE posts SET status = 'approved', updated_at = ?2 WHERE id = ?1",
                    params![post.id, utcnow_iso()],
                );
            }
            return self.get_task(task_id).map_err(|e| e.to_string());
        }

        self.transition(task_id, "publishing", None, None, None)
            .await
            .map_err(|e| e.to_string())?;
        let pub_res = self.publisher.publish(&post).await;
        if !pub_res.success {
            if let Ok(conn) = self.pool.get() {
                let _ = conn.execute(
                    "UPDATE posts SET status = 'publish_failed', updated_at = ?2 WHERE id = ?1",
                    params![post.id, utcnow_iso()],
                );
            }
            let failed = self
                .transition(
                    task_id,
                    "failed",
                    Some(&pub_res.detail),
                    Some("publish_failed"),
                    Some("warning"),
                )
                .await
                .map_err(|e| e.to_string())?;
            return Ok(Some(failed));
        }

        let now = utcnow_iso();
        {
            let conn = self.pool.get().map_err(|e| e.to_string())?;
            let _ = conn.execute(
                "UPDATE posts SET status = 'published', published_at = ?2, updated_at = ?2 WHERE id = ?1",
                params![post.id, now],
            );
            post.status = "published".to_string();
            post.published_at = Some(now.clone());
            post.updated_at = now;
        }
        let _ = self.qa.index_post(post.id, &post.content_markdown).await;
        self.append_trace(
            task_id,
            "publish_completed",
            json!({"post_id": post.id, "publish_target": post.publish_target}),
        );
        let published = self
            .transition(task_id, "published", None, None, None)
            .await
            .map_err(|e| e.to_string())?;
        self.task_gate.record_success();

        let snap: Value = json_loads_or(&task.context_snapshot, json!({}));
        let nar_val = snap.get("narrative");
        let card: Option<NarrativeTaskCard> =
            nar_val.and_then(|v| serde_json::from_value(v.clone()).ok());
        let _ = self
            .memory
            .create_from_article(&post, task.persona_id, nar_val)
            .await;
        let _ = self
            .advance_narrative(task.persona_id, card.as_ref(), &post, task_id)
            .await;
        self.append_trace(
            task_id,
            "memory_created",
            json!({"post_id": post.id, "persona_id": task.persona_id}),
        );
        Ok(Some(published))
    }

    /// FIX (P1-1): Cancels in-flight CancellationToken AND atomically updates DB status.
    pub async fn abort_task(&self, task_id: i64) -> Result<Option<GenerationTask>> {
        self.task_gate.cancel_task(task_id);
        let Some(existing) = self.get_task(task_id)? else {
            return Ok(None);
        };
        if TERMINAL_STATUSES.contains(&existing.status.as_str()) {
            return Ok(Some(existing));
        }
        self.append_trace(task_id, "aborted_by_user", json!({}));
        let now = utcnow_iso();
        let changed = {
            let conn = self.pool.get()?;
            conn.execute(
                "UPDATE generation_tasks
                 SET status = 'aborted', error_code = 'task_aborted', error_message = 'aborted by user', finished_at = ?2
                 WHERE id = ?1 AND status NOT IN ('published', 'failed', 'circuit_open', 'aborted', 'draft_saved')",
                params![task_id, now],
            )?
        };
        if changed == 1 {
            if let Ok(conn) = self.pool.get() {
                log_audit(
                    &conn,
                    "system",
                    "task.status_change",
                    Some("task"),
                    Some(&task_id.to_string()),
                    Some(
                        json!({"from": existing.status, "to": "aborted", "error_code": "task_aborted"}),
                    ),
                    None,
                    "warning",
                );
            }
        }
        self.get_task(task_id)
    }

    pub fn get_trace(&self, task: &GenerationTask) -> Value {
        let post = task
            .post_id
            .and_then(|pid| self.get_post(pid).ok().flatten());
        let qa_result: Value = json_loads_or(&task.qa_result, json!({}));
        let review_info: Value = post
            .as_ref()
            .map(|p| json_loads_or(&p.review_info, json!({})))
            .unwrap_or_else(|| json!({}));
        let decision = build_publish_decision(
            &qa_result,
            &review_info,
            Some(&task.status),
            post.as_ref().map(|p| p.status.as_str()),
            true,
        );
        json!({
            "task": task.id,
            "status": task.status,
            "context_snapshot": json_loads_or::<Value>(&task.context_snapshot, json!({})),
            "memory_hits": json_loads_or::<Value>(&task.memory_hits, json!([])),
            "prompt_summary": json_loads_or::<Value>(&task.prompt_summary, json!({})),
            "qa_result": qa_result,
            "trace_events": json_loads_or::<Value>(&task.trace_json, json!([])),
            "tokens": {"input": task.token_input, "output": task.token_output},
            "cost_estimate": task.cost_estimate,
            "queue_wait_ms": task.queue_wait_ms,
            "error_code": task.error_code,
            "error_message": task.error_message,
            "publish_decision": Value::Object(decision),
        })
    }

    fn is_aborted(&self, task_id: i64, cancel: &tokio_util::sync::CancellationToken) -> bool {
        if cancel.is_cancelled() {
            return true;
        }
        self.get_task(task_id)
            .ok()
            .flatten()
            .map(|t| t.status == "aborted")
            .unwrap_or(false)
    }

    async fn finish_aborted(&self, task_id: i64) -> Result<GenerationTask> {
        let _ = self.abort_task(task_id).await;
        self.get_task(task_id)?
            .ok_or_else(|| anyhow::anyhow!("task missing after abort"))
    }

    async fn transition(
        &self,
        task_id: i64,
        new_status: &str,
        error_msg: Option<&str>,
        error_code: Option<&str>,
        severity: Option<&str>,
    ) -> Result<GenerationTask> {
        let old = self
            .get_task(task_id)?
            .ok_or_else(|| anyhow::anyhow!("task missing"))?;
        let old_status = old.status.as_str();
        if TERMINAL_STATUSES.contains(&old_status) && new_status != old_status {
            return Ok(old);
        }
        if !valid_transition(old_status, new_status) {
            anyhow::bail!("invalid_transition: {old_status} -> {new_status}");
        }
        let is_term = TERMINAL_STATUSES.contains(&new_status);
        let now = utcnow_iso();
        {
            let conn = self.pool.get()?;
            // Conditional guard ensures a concurrent abort cannot be overwritten!
            let changed = conn.execute(
                "UPDATE generation_tasks SET
                    status = ?2,
                    error_message = COALESCE(?3, error_message),
                    error_code = COALESCE(?4, error_code),
                    finished_at = CASE WHEN ?5 = 1 THEN ?6 ELSE finished_at END
                 WHERE id = ?1 AND status = ?7",
                params![
                    task_id,
                    new_status,
                    error_msg,
                    error_code,
                    if is_term { 1i64 } else { 0i64 },
                    now,
                    old_status,
                ],
            )?;
            if changed == 0 {
                // Status changed concurrently (likely aborted) — return current state without overwriting.
                drop(conn);
                return self
                    .get_task(task_id)?
                    .ok_or_else(|| anyhow::anyhow!("task missing"));
            }
            let sev = severity.unwrap_or(match new_status {
                "failed" | "circuit_open" | "aborted" => "warning",
                _ => "info",
            });
            log_audit(
                &conn,
                "system",
                "task.status_change",
                Some("task"),
                Some(&task_id.to_string()),
                Some(json!({
                    "from": old_status,
                    "to": new_status,
                    "error": error_msg,
                    "error_code": error_code,
                })),
                None,
                sev,
            );
        }
        self.append_trace(
            task_id,
            "status_changed",
            json!({
                "from_status": old_status,
                "to_status": new_status,
                "error_code": error_code,
                "error_message": error_msg,
            }),
        );
        let updated = self
            .get_task(task_id)?
            .ok_or_else(|| anyhow::anyhow!("task missing"))?;
        if matches!(
            new_status,
            "failed" | "circuit_open" | "waiting_human_signoff"
        ) {
            let sev = if matches!(new_status, "failed" | "circuit_open") {
                "error"
            } else {
                "warning"
            };
            self.notifier
                .send(
                    &format!("task.{new_status}"),
                    &format!("任务 #{task_id} 状态变更为 {new_status}"),
                    sev,
                    json!({
                        "task_id": task_id,
                        "from_status": old_status,
                        "to_status": new_status,
                        "error_code": updated.error_code,
                        "error_message": updated.error_message,
                        "persona_id": updated.persona_id,
                        "post_id": updated.post_id,
                    }),
                )
                .await;
        }
        Ok(updated)
    }

    #[allow(clippy::too_many_arguments)]
    fn create_post(
        &self,
        task_id: i64,
        content: &str,
        persona: &Persona,
        status: &str,
        reason: Option<&str>,
        human_approved: Option<bool>,
        custom_tags: Option<&[String]>,
        series_title: Option<&str>,
    ) -> Result<Post> {
        let now = utcnow_iso();
        let site_title = self
            .config
            .get("site.title", "")
            .unwrap_or_default()
            .trim()
            .to_string();
        let mut invalid = vec![
            "夜记".to_string(),
            "无题".to_string(),
            "未命名夜记".to_string(),
        ];
        if !site_title.is_empty() {
            invalid.push(site_title);
        }
        let raw_title = extract_title(content, &format!("夜记 {task_id}"), 64, &invalid);
        let title = {
            let s = sanitize_plain_text(&raw_title, 64);
            if s.is_empty() {
                format!("夜记 {task_id}")
            } else {
                s
            }
        };
        let slug = format!(
            "{task_id}-{}",
            slugify(&title, &format!("task-{task_id}"), 80)
        );
        let summary = {
            let s = sanitize_plain_text(&derive_summary(content, Some(&title), 180), 180);
            if s.is_empty() {
                title.clone()
            } else {
                s
            }
        };
        let tags: Vec<String> = custom_tags
            .map(|t| t.iter().filter(|s| !s.trim().is_empty()).cloned().collect())
            .unwrap_or_else(|| vec![persona.name.clone(), "夜札".to_string()]);
        let mut fm = serde_json::Map::new();
        fm.insert("categories".into(), json!(["night-journal"]));
        fm.insert("tags".into(), json!(tags));
        fm.insert("author".into(), json!(persona.name));
        if let Some(series) = series_title.map(str::trim).filter(|s| !s.is_empty()) {
            fm.insert("series".into(), json!([series]));
        }
        let fm = Value::Object(fm);
        let stamp = generate_digital_stamp(content, &persona.name);
        let conn = self.pool.get()?;
        conn.execute(
            "INSERT INTO posts (title, slug, front_matter, content_markdown, summary, status, persona_id, task_id, published_at, revision, publish_target, digital_stamp, review_info, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, 1, 'hugo', ?9, ?10, ?11, ?11)",
            params![
                title,
                slug,
                json_dumps(&fm),
                content,
                summary,
                status,
                persona.id,
                task_id,
                stamp,
                json_dumps(&json!({"task_id": task_id})),
                now,
            ],
        )?;
        let pid = conn.last_insert_rowid();
        let post = conn.query_row(
            "SELECT * FROM posts WHERE id = ?1",
            params![pid],
            row_to_post,
        )?;
        drop(conn);
        if let Some(task) = self.get_task(task_id)? {
            self.set_review_info(&post, &task, reason, human_approved);
        }
        Ok(self.get_post(pid)?.unwrap_or(post))
    }

    fn set_review_info(
        &self,
        post: &Post,
        task: &GenerationTask,
        reason: Option<&str>,
        human_approved: Option<bool>,
    ) {
        let mut review: serde_json::Map<String, Value> =
            match json_loads_or::<Value>(&post.review_info, json!({})) {
                Value::Object(m) => m,
                _ => serde_json::Map::new(),
            };
        review.insert("task_id".into(), json!(task.id));
        if let Some(r) = reason {
            review.insert("reason".into(), json!(r));
        }
        if human_approved == Some(true) {
            review.insert("human_approved".into(), json!(true));
            review.insert("human_approved_at".into(), json!(utcnow_iso()));
        } else if human_approved == Some(false) {
            review.insert("human_approved".into(), json!(false));
            review.remove("human_approved_at");
        }
        let qa: Value = json_loads_or(&task.qa_result, json!({}));
        let rv_val = Value::Object(review.clone());
        let decision =
            build_publish_decision(&qa, &rv_val, Some(&task.status), Some(&post.status), true);
        for k in [
            "qa_auto_passed",
            "human_approved",
            "human_approval_recorded",
            "human_approved_at",
            "final_publish_allowed",
            "publish_decision_path",
            "publish_decision_reason",
        ] {
            if let Some(v) = decision.get(k) {
                review.insert(k.into(), v.clone());
            }
        }
        if let Ok(conn) = self.pool.get() {
            let _ = conn.execute(
                "UPDATE posts SET review_info = ?2 WHERE id = ?1",
                params![post.id, json_dumps(&Value::Object(review))],
            );
        }
    }

    fn get_post(&self, post_id: i64) -> Result<Option<Post>> {
        let conn = self.pool.get()?;
        Ok(conn
            .query_row(
                "SELECT * FROM posts WHERE id = ?1",
                params![post_id],
                row_to_post,
            )
            .optional()?)
    }

    fn set_task_post_id(&self, task_id: i64, post_id: i64) {
        if let Ok(conn) = self.pool.get() {
            let _ = conn.execute(
                "UPDATE generation_tasks SET post_id = ?2 WHERE id = ?1",
                params![task_id, post_id],
            );
        }
    }

    fn set_retry_count(&self, task_id: i64, retry_count: i64) {
        if let Ok(conn) = self.pool.get() {
            let _ = conn.execute(
                "UPDATE generation_tasks SET retry_count = ?2 WHERE id = ?1",
                params![task_id, retry_count],
            );
        }
    }

    fn append_trace(&self, task_id: i64, stage: &str, detail: Value) {
        if let Ok(conn) = self.pool.get() {
            let raw: String = conn
                .query_row(
                    "SELECT trace_json FROM generation_tasks WHERE id = ?1",
                    params![task_id],
                    |r| r.get(0),
                )
                .unwrap_or_else(|_| "[]".to_string());
            let mut trace: Vec<Value> = json_loads_or(&raw, vec![]);
            trace.push(json!({
                "ts": utcnow_iso(),
                "stage": stage,
                "detail": detail,
            }));
            if trace.len() > 120 {
                let start = trace.len() - 120;
                trace.drain(0..start);
            }
            let _ = conn.execute(
                "UPDATE generation_tasks SET trace_json = ?2 WHERE id = ?1",
                params![task_id, json_dumps(&trace)],
            );
        }
    }

    async fn advance_narrative(
        &self,
        persona_id: i64,
        card: Option<&NarrativeTaskCard>,
        post: &Post,
        task_id: i64,
    ) -> Result<()> {
        if !self.config.get_bool("narrative.enabled", true) {
            return Ok(());
        }
        let posts_per_year = self
            .config
            .get(
                "narrative.posts_per_world_year",
                &DEFAULT_POSTS_PER_WORLD_YEAR.to_string(),
            )
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .unwrap_or(DEFAULT_POSTS_PER_WORLD_YEAR);
        let state_key = NarrativePlanner::state_key(persona_id);
        let raw = self.config.get(&state_key, "").unwrap_or_default();
        let state = NarrativeState::from_json(Some(&raw));
        let next = NarrativePlanner::advance_after_publish(
            &state,
            card,
            &post.title,
            &post.content_markdown,
            posts_per_year,
        );
        self.config.set(
            &state_key,
            Some(&next.to_json()),
            Some("narrative"),
            Some(false),
        )?;
        let _ = self.memory.upsert_worldline_memory(persona_id, &next).await;
        self.append_trace(
            task_id,
            "narrative_advanced",
            json!({
                "world_year": next.world_year,
                "phase_id": next.phase_id,
                "posts_published": next.posts_published,
                "relation_tone": card.map(|c| c.relation_tone.as_str()),
                "scene_bucket": card.map(|c| c.scene_bucket.as_str()),
            }),
        );
        Ok(())
    }

    /// Startup recovery classifications matching existing operational semantics.
    pub fn recover_interrupted_tasks(&self) -> Result<Value> {
        let conn = self.pool.get()?;
        let mut stmt = conn.prepare(
            "SELECT id, status, event_id FROM generation_tasks
             WHERE status NOT IN ('published', 'failed', 'circuit_open', 'aborted', 'draft_saved')",
        )?;
        let rows: Vec<(i64, String, Option<i64>)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .filter_map(|r| r.ok())
            .collect();
        drop(stmt);

        let now = utcnow_iso();
        let mut preserved = Vec::new();
        let mut failed = Vec::new();
        let mut requeue = Vec::new();

        for (id, status, event_id) in rows {
            if status == "waiting_human_signoff" {
                preserved.push(id);
                continue;
            }
            conn.execute(
                "UPDATE generation_tasks SET status = 'failed', error_code = 'container_restart', error_message = 'container_restart', finished_at = ?2 WHERE id = ?1",
                params![id, now],
            )?;
            failed.push(id);
            if status == "queued" {
                if let Some(eid) = event_id {
                    requeue.push(eid);
                }
            }
        }

        let summary = json!({
            "preserved_task_ids": preserved,
            "failed_task_ids": failed,
            "requeue_event_ids": requeue,
        });
        if !failed.is_empty() || !preserved.is_empty() {
            log_audit(
                &conn,
                "system",
                "system.restart_recovery",
                Some("system"),
                Some("startup"),
                Some(json!({
                    "failed_tasks": failed.len(),
                    "preserved_tasks": preserved.len(),
                    "requeue_events": requeue.len(),
                    "failed_task_ids": failed,
                    "preserved_task_ids": preserved,
                    "requeue_event_ids": requeue,
                })),
                None,
                "warning",
            );
        }
        info!("startup task recovery complete: {summary}");
        Ok(summary)
    }
}

pub fn has_qa_hard_fail(qa: &Value) -> bool {
    for key in [
        "integrity_ok",
        "perspective_ok",
        "format_ok",
        "title_ok",
        "opening_ok",
        "cliche_ok",
        "modern_ok",
        "length_ok",
    ] {
        if qa.get(key).and_then(Value::as_bool) == Some(false) {
            return true;
        }
    }
    false
}

pub fn qa_rewrite_failure(qa: &Value) -> (String, &'static str) {
    if qa.get("integrity_ok").and_then(Value::as_bool) == Some(false) {
        return (
            qa.get("integrity_reason")
                .and_then(Value::as_str)
                .unwrap_or("invalid generated content")
                .to_string(),
            "invalid_model_output",
        );
    }
    if qa.get("perspective_ok").and_then(Value::as_bool) == Some(false) {
        return (
            qa.get("perspective_reason")
                .and_then(Value::as_str)
                .unwrap_or("first person perspective required")
                .to_string(),
            "perspective_drift",
        );
    }
    if qa.get("format_ok").and_then(Value::as_bool) == Some(false) {
        return (
            qa.get("format_reason")
                .and_then(Value::as_str)
                .unwrap_or("markdown h1 title required")
                .to_string(),
            "format_invalid",
        );
    }
    if qa.get("title_ok").and_then(Value::as_bool) == Some(false) {
        return (
            qa.get("title_reason")
                .and_then(Value::as_str)
                .unwrap_or("title must be unique")
                .to_string(),
            "title_duplicate",
        );
    }
    if qa.get("opening_ok").and_then(Value::as_bool) == Some(false) {
        return (
            qa.get("opening_reason")
                .and_then(Value::as_str)
                .unwrap_or("opening near-duplicate")
                .to_string(),
            "opening_near_duplicate",
        );
    }
    if qa.get("cliche_ok").and_then(Value::as_bool) == Some(false) {
        return (
            qa.get("cliche_reason")
                .and_then(Value::as_str)
                .unwrap_or("wuxia cliche overuse")
                .to_string(),
            "cliche_overuse",
        );
    }
    if qa.get("modern_ok").and_then(Value::as_bool) == Some(false) {
        let hits = qa
            .get("modern_hits")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("、")
            })
            .unwrap_or_default();
        return (
            format!("modern_words_detected: {hits}"),
            "modern_words_detected",
        );
    }
    if qa.get("length_ok").and_then(Value::as_bool) == Some(false) {
        return (
            "content length outside qa.min_length/qa.max_length".to_string(),
            "length_out_of_range",
        );
    }
    (
        "generated content needs rewrite".to_string(),
        "qa_rewrite_required",
    )
}

fn is_truncated_generation(content: &str, usage: &LlmUsage) -> bool {
    let fr = usage.finish_reason.to_ascii_lowercase();
    if fr == "length" || fr == "max_tokens" {
        return true;
    }
    if usage.requested_max_tokens > 0
        && usage.completion_tokens >= (usage.requested_max_tokens as f64 * 0.98) as i64
    {
        return !has_plausible_ending(content);
    }
    false
}

fn has_plausible_ending(content: &str) -> bool {
    let trimmed = content.trim_end();
    if trimmed.is_empty() {
        return false;
    }
    trimmed.ends_with(['。', '！', '？', '.', '!', '?', '”', '」', '』', '…'])
}

fn generation_temperature(persona: &Persona, anti_perf: bool) -> f64 {
    let params: Value = json_loads_or(&persona.stability_params, json!({}));
    let (mut lower, mut upper) = (0.3f64, 1.2f64);
    if let Some(arr) = params.get("temperature_range").and_then(Value::as_array) {
        if arr.len() >= 2 {
            lower = arr[0].as_f64().unwrap_or(0.3);
            upper = arr[arr.len() - 1].as_f64().unwrap_or(1.2);
        }
    }
    if lower > upper {
        std::mem::swap(&mut lower, &mut upper);
    }
    if anti_perf {
        return ((upper.clamp(0.0, 2.0)) * 1000.0).round() / 1000.0;
    }
    let base = params
        .get("temperature_base")
        .and_then(Value::as_f64)
        .unwrap_or(0.72);
    ((base.clamp(lower, upper)) * 1000.0).round() / 1000.0
}

fn build_rewrite_prompt(base_prompt: &str, content: &str, qa_result: &Value) -> String {
    let mut issues = Vec::new();
    if let Some(obj) = qa_result.as_object() {
        for (k, v) in obj {
            if k.ends_with("_ok") && v.as_bool() == Some(false) {
                issues.push(k.clone());
            }
        }
    }
    for reason_key in [
        "integrity_reason",
        "perspective_reason",
        "format_reason",
        "title_reason",
        "opening_reason",
        "cliche_reason",
    ] {
        if let Some(r) = qa_result.get(reason_key).and_then(Value::as_str) {
            if !r.trim().is_empty() {
                issues.push(format!("{reason_key}:{r}"));
            }
        }
    }
    if let Some(hits) = qa_result.get("modern_hits").and_then(Value::as_array) {
        let list: Vec<&str> = hits.iter().filter_map(Value::as_str).collect();
        if !list.is_empty() {
            issues.push(format!("modern_words_detected:{}", list.join("、")));
        }
    }
    let issue_str = if issues.is_empty() {
        "generic_quality".to_string()
    } else {
        issues.join(", ")
    };
    let excerpt: String = content.chars().take(600).collect();
    format!(
        "{base_prompt}\n\n\
         上一版问题：{issue_str}。\n\
         上一版开头参考（严禁照抄）：{excerpt}\n\
         请从头重写一篇：保留相同的大纲与人物，但彻底更换句式、动词与开场方式，\
         删掉所有命中的套话。正文叙述严格使用第一人称（我/属下；引号内他人对白可出现“你”）。\
         首行必须是 `# 具体题目`，空一行接正文，满足篇幅要求。"
    )
}

fn build_critic_revision_prompt(base_prompt: &str, draft: &str, review: &CriticReview) -> String {
    let issues = review.issues.join("；");
    format!(
        "{base_prompt}\n\n\
         下面是初稿：\n{draft}\n\n\
         审稿编辑评分：新鲜度 {}/10、具象度 {}/10、声口 {}/10、推进感 {}/10。\n\
         核心问题：{issues}\n\
         精准修改指令：{}\n\
         请基于编辑建议**重写并润色**初稿：保留好的细节，补足具体动作与推进感，\
         剔除一切陈词滥调，不要解释改动过程，直接输出完整 `# 标题` + 正文 Markdown。",
        review.freshness,
        review.concreteness,
        review.voice,
        review.progression,
        review.revision_instruction.trim()
    )
}

fn build_truncation_retry_prompt(base_prompt: &str, content: &str) -> String {
    let tail_preview = if content.trim().is_empty() {
        "（上一版正文为空，可能思考链耗尽了 token 上限）".to_string()
    } else {
        let len = content.chars().count();
        content
            .chars()
            .skip(len.saturating_sub(240))
            .collect::<String>()
            .replace('\n', " ")
    };
    format!(
        "{base_prompt}\n\n\
         上一版生成在模型长度上限处被截断，不能使用。请重新写一版完整稿：\n\
         - 控制篇幅，避免铺得过长。\n\
         - 必须有明确收束，最后一句必须自然结束。\n\
         - 必须保持第一人称正文，自称“我”或“属下”，不得写成“你/您/你们”。\n\
         - 不要续写上一版，不要提到截断或重试。\n\
         上一版截断参考：{tail_preview}\n\
         重新输出完整 Markdown 正文，不要解释。"
    )
}

fn preview_text(content: &str, limit: usize) -> String {
    content
        .replace('\n', " ")
        .trim()
        .chars()
        .take(limit)
        .collect()
}

fn classify_anyhow(err: &anyhow::Error) -> (&'static str, String, &'static str) {
    if let Some(llm_err) = err.downcast_ref::<LlmError>() {
        return match llm_err {
            LlmError::NotConfigured => (
                "llm_not_configured",
                "LLM provider is not configured".into(),
                "critical",
            ),
            LlmError::ConnectTimeout => (
                "llm_connect_timeout",
                "upstream LLM connection timed out".into(),
                "warning",
            ),
            LlmError::ReadTimeout => (
                "llm_read_timeout",
                "upstream LLM response timed out".into(),
                "warning",
            ),
            LlmError::HttpStatus {
                status: 401 | 403,
                body,
            } => (
                "llm_auth_error",
                format!("upstream LLM authentication failed with HTTP (body: {body})"),
                "warning",
            ),
            LlmError::HttpStatus { status: 429, body } => (
                "llm_rate_limited",
                format!("upstream LLM rate limited: {body}"),
                "warning",
            ),
            LlmError::HttpStatus { status, body } if *status >= 500 => (
                "llm_upstream_5xx",
                format!("upstream LLM returned HTTP {status}: {body}"),
                "warning",
            ),
            LlmError::HttpStatus { status, body } => (
                "llm_bad_request",
                format!("upstream LLM returned HTTP {status}: {body}"),
                "warning",
            ),
            LlmError::Transport(m) => ("llm_transport_error", m.clone(), "warning"),
            LlmError::InvalidResponse(m) => ("invalid_model_output", m.clone(), "warning"),
        };
    }
    let msg = err.to_string();
    if msg.contains("no_active_persona") {
        return (
            "no_active_persona",
            "no active persona configured".into(),
            "critical",
        );
    }
    if msg.contains("invalid_transition") {
        return ("invalid_transition", msg, "critical");
    }
    ("task_exception", msg, "warning")
}
