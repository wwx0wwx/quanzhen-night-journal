use crate::db::DbPool;
use crate::engine::anti_perfection;
use crate::engine::config_store::ConfigStore;
use crate::engine::memory::MemoryEngine;
use crate::engine::narrative::{
    NarrativePlanner, NarrativeState, NarrativeTaskCard, DEFAULT_POSTS_PER_WORLD_YEAR,
};
use crate::engine::persona::PersonaEngine;
use crate::engine::prompt_builder::{GenerationContext, RecentPostContext};
use crate::engine::story_ledger::{temporal_context_for_date, StoryLedger};
use crate::models::{row_to_post, row_to_sensory, Event, GenerationTask, Persona, SensorySnapshot};
use crate::utils::{json_loads_or, utcnow};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use std::collections::HashMap;

const RECENT_POST_LIMIT: usize = 8;
const RECENT_ARTICLE_MEMORY_EXCLUDE_COUNT: usize = 2;
const RECENT_ARTICLE_MEMORY_EXCLUDE_HOURS: i64 = 72;

#[derive(Clone)]
pub struct ContextBuilder {
    pool: DbPool,
    config: ConfigStore,
    memory: MemoryEngine,
}

impl ContextBuilder {
    pub fn new(pool: DbPool, config: ConfigStore, memory: MemoryEngine) -> Self {
        Self {
            pool,
            config,
            memory,
        }
    }

    pub async fn build(
        &self,
        task: &GenerationTask,
        event: Option<&Event>,
        persona: &Persona,
    ) -> (GenerationContext, Value) {
        let recent_posts = self.get_recent_posts(persona.id);
        let excluded_ids = self.memory.recent_article_memory_ids(
            persona.id,
            RECENT_ARTICLE_MEMORY_EXCLUDE_COUNT,
            RECENT_ARTICLE_MEMORY_EXCLUDE_HOURS,
        );

        let temporal = temporal_context_for_date(utcnow());
        let ledger = self.load_or_seed_ledger(persona);
        let seed_mat = format!(
            "{}:{}:{}:{}",
            persona.id,
            task.id,
            temporal.date,
            ledger.recent_episodes.len()
        );
        let (chosen_form, chosen_hook, focus_thread) = ledger.pick_next_turn(&seed_mat);

        // FIX v2.1: Dynamic memory search query built from focus thread + narrative form + event,
        // NOT the static full persona identity/worldview blob that caused echo-chamber retrieval!
        let query = build_dynamic_search_query(
            focus_thread.map(|t| (t.title.as_str(), t.summary.as_str())),
            chosen_form.label,
            event,
            task,
        );
        let memory_hits = self
            .memory
            .search(&query, persona.id, 5, None, &excluded_ids)
            .await;

        let snapshot = self.latest_valid_snapshot();
        let sensory_text = snapshot
            .as_ref()
            .filter(|s| !s.is_in_blind_zone)
            .map(|s| {
                let tags: Vec<String> = json_loads_or(&s.tags, vec![]);
                PersonaEngine::translate_sensory(persona, &tags)
            })
            .unwrap_or_default();

        let anti = anti_perfection::should_trigger(&self.pool, &self.config, snapshot.as_ref());
        let narrative_card = self.build_narrative_card(persona, &recent_posts);
        let site_title = self
            .config
            .get("site.title", "")
            .unwrap_or_default()
            .trim()
            .to_string();

        let cold_start = memory_hits.is_empty();
        let focus_thread_id = focus_thread.map(|t| t.id.clone()).unwrap_or_default();
        let focus_thread_title = focus_thread.map(|t| t.title.clone()).unwrap_or_default();
        let ledger_brief = ledger.format_compact_brief(focus_thread);

        let snap_val = json!({
            "persona_id": persona.id,
            "event_id": event.map(|e| e.id),
            "event_type": event.map(|e| e.event_type.as_str()),
            "temporal": temporal,
            "narrative_form": chosen_form.id,
            "narrative_form_label": chosen_form.label,
            "lord_policy": chosen_form.lord_policy,
            "opening_hook": chosen_hook.id,
            "opening_hook_label": chosen_hook.label,
            "focus_thread_id": focus_thread_id,
            "focus_thread_title": focus_thread_title,
            "cooldown_motifs": ledger.cooldown_motifs,
            "memory_search_query": query,
            "memory_hits": memory_hits,
            "excluded_memory_ids": excluded_ids,
            "sensory_snapshot_id": snapshot.as_ref().map(|s| s.id),
            "sensory_text": sensory_text,
            "recent_posts": recent_posts,
            "anti_perfection": anti,
            "cold_start": cold_start,
            "narrative": narrative_card,
        });

        let ctx = GenerationContext {
            persona: persona.clone(),
            memory_hits,
            sensory_text,
            sensory_snapshot: snapshot,
            event: event.cloned(),
            recent_posts,
            anti_perfection: anti,
            cold_start,
            site_title,
            narrative_card: Some(narrative_card),
            temporal,
            ledger,
            ledger_brief,
            chosen_form_id: chosen_form.id.to_string(),
            chosen_hook_id: chosen_hook.id.to_string(),
            focus_thread_id,
        };
        (ctx, snap_val)
    }

    pub fn load_or_seed_ledger(&self, persona: &Persona) -> StoryLedger {
        let key = StoryLedger::state_key(persona.id);
        let raw = self.config.get(&key, "").unwrap_or_default();
        if let Some(ledger) = StoryLedger::from_json(Some(&raw)) {
            if !ledger.active_threads.is_empty() || !ledger.recent_episodes.is_empty() {
                return ledger;
            }
        }
        let seeded = StoryLedger::seed_quanzhen_canon();
        let _ = self.config.set(
            &key,
            Some(&seeded.to_json()),
            Some("narrative"),
            Some(false),
        );
        seeded
    }

    fn build_narrative_card(
        &self,
        persona: &Persona,
        recent_posts: &[RecentPostContext],
    ) -> NarrativeTaskCard {
        let enabled = self.config.get_bool("narrative.enabled", true);
        let posts_per_year = self
            .config
            .get(
                "narrative.posts_per_world_year",
                &DEFAULT_POSTS_PER_WORLD_YEAR.to_string(),
            )
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .unwrap_or(DEFAULT_POSTS_PER_WORLD_YEAR);
        let state_raw = self
            .config
            .get(&NarrativePlanner::state_key(persona.id), "")
            .unwrap_or_default();
        let mut state = NarrativeState::from_json(Some(&state_raw));
        if state.last_titles.is_empty() && !recent_posts.is_empty() {
            state.last_titles = recent_posts
                .iter()
                .filter(|p| !p.title.is_empty())
                .map(|p| p.title.clone())
                .take(20)
                .collect();
        }
        if state.last_openings.is_empty() && !recent_posts.is_empty() {
            state.last_openings = recent_posts
                .iter()
                .filter(|p| !p.opening.is_empty())
                .map(|p| p.opening.clone())
                .take(14)
                .collect();
        }
        if state.posts_published == 0 && !recent_posts.is_empty() {
            if let Ok(conn) = self.pool.get() {
                if let Ok(total) = conn.query_row(
                    "SELECT COUNT(*) FROM posts WHERE persona_id = ?1 AND status = 'published'",
                    params![persona.id],
                    |r| r.get::<_, i64>(0),
                ) {
                    if total > 0 {
                        state.posts_published = total;
                        state.world_year = total as f64 / posts_per_year.max(6) as f64;
                        state.phase_id = NarrativePlanner::phase_for_year(state.world_year)
                            .id
                            .to_string();
                    }
                }
            }
        }

        let scene_pool: Vec<HashMap<String, String>> = json_loads_or(&persona.scene_pool, vec![]);
        let recent_titles: Vec<String> = recent_posts
            .iter()
            .filter(|p| !p.title.is_empty())
            .map(|p| p.title.clone())
            .collect();
        let recent_openings: Vec<String> = recent_posts
            .iter()
            .filter(|p| !p.opening.is_empty())
            .map(|p| p.opening.clone())
            .collect();
        let seed = format!(
            "{}:{}:{}",
            persona.id, state.posts_published, state.world_year
        );
        NarrativePlanner::build_task_card(
            persona.id,
            &scene_pool,
            &state,
            &recent_titles,
            &recent_openings,
            posts_per_year,
            enabled,
            Some(&seed),
        )
    }

    fn latest_valid_snapshot(&self) -> Option<SensorySnapshot> {
        let conn = self.pool.get().ok()?;
        conn.query_row(
            "SELECT * FROM sensory_snapshots WHERE is_in_blind_zone = 0 ORDER BY sampled_at DESC LIMIT 1",
            [],
            row_to_sensory,
        )
        .optional()
        .ok()?
    }

    fn get_recent_posts(&self, persona_id: i64) -> Vec<RecentPostContext> {
        let Ok(conn) = self.pool.get() else {
            return vec![];
        };
        let Ok(mut stmt) = conn.prepare(&format!(
            "SELECT * FROM posts WHERE persona_id = ?1 AND status = 'published' ORDER BY published_at DESC, id DESC LIMIT {RECENT_POST_LIMIT}"
        )) else {
            return vec![];
        };
        stmt.query_map(params![persona_id], row_to_post)
            .ok()
            .map(|it| {
                it.filter_map(|r| r.ok())
                    .map(|p| RecentPostContext {
                        id: p.id,
                        title: p.title,
                        summary: p.summary,
                        published_at: p.published_at,
                        opening: NarrativePlanner::opening_fingerprint(&p.content_markdown, 40),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

fn build_dynamic_search_query(
    focus_thread: Option<(&str, &str)>,
    form_label: &str,
    event: Option<&Event>,
    task: &GenerationTask,
) -> String {
    let mut pieces: Vec<String> = Vec::new();
    if let Some((title, summary)) = focus_thread {
        pieces.push(title.to_string());
        if !summary.trim().is_empty() {
            pieces.push(summary.to_string());
        }
    }
    pieces.push(form_label.to_string());
    if let Some(ev) = event {
        if !ev.normalized_semantic.trim().is_empty() {
            pieces.push(ev.normalized_semantic.clone());
        }
    }
    let snap = task.context_snapshot.trim();
    if !snap.is_empty() && snap != "{}" && snap.len() < 200 {
        pieces.push(snap.to_string());
    }
    let joined = pieces
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if joined.is_empty() {
        "暗线 伏笔 旧伤".to_string()
    } else {
        joined
    }
}
