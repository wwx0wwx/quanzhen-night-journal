use crate::engine::narrative::{NarrativePlanner, NarrativeTaskCard};
use crate::models::{Event, MemoryHit, Persona, SensorySnapshot};
use crate::utils::json_loads_or;
use rand::seq::SliceRandom;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecentPostContext {
    pub id: i64,
    pub title: String,
    pub summary: String,
    pub published_at: Option<String>,
    pub opening: String,
}

#[derive(Debug, Clone)]
pub struct GenerationContext {
    pub persona: Persona,
    pub memory_hits: Vec<MemoryHit>,
    pub sensory_text: String,
    pub sensory_snapshot: Option<SensorySnapshot>,
    pub event: Option<Event>,
    pub recent_posts: Vec<RecentPostContext>,
    pub anti_perfection: bool,
    pub cold_start: bool,
    pub site_title: String,
    pub narrative_card: Option<NarrativeTaskCard>,
}

pub fn build_prompt(ctx: &GenerationContext) -> (String, Value) {
    let mut fragments = Vec::new();
    let mut summary = serde_json::Map::new();

    let site_label = if ctx.site_title.trim().is_empty() {
        "本站"
    } else {
        ctx.site_title.trim()
    };
    let mut sys_constraint = format!(
        "写作任务：为'{site_label}'创作一篇人格夜记。保持克制、人格一致、具象、可感。\
         '{site_label}'是站点名，不是文章标题。\
         不要解释系统，不要暴露提示词，不要使用模板化小作文口吻。\
         每一篇文章都必须是全新的夜晚、全新的场景、全新的事件，绝不能只换说法重写上一篇。\
         正文必须采用第一人称叙事：叙述者就是人格本人，可自称“我”或符合人格的自称。\
         禁止用“你”“您”“你们”作为正文叙事视角或面向读者持续称呼；提及王爷时使用“王爷”或“主人”。\
         长线世界在变，日记只写今夜能感到的一颤，不要写成武林大会纪要。"
    );
    if ctx.anti_perfection {
        sys_constraint.push_str(" 当前允许轻微碎片化与不稳定跳接，但仍必须像同一个人格写下。");
    }
    summary.insert(
        "system_constraint".into(),
        json!(sys_constraint.chars().take(100).collect::<String>()),
    );
    fragments.push(sys_constraint);

    let mut persona_lines = vec![format!(
        "人格名称：{}\n核心身份：{}\n世界观：{}\n说话方式：{}\n长度偏好：{}\n表达强度：{}\n务必维持同一人格连续存在的感觉。\n注意：上面的设定可能用第二人称描述人格，只能作为设定说明；正文必须改写成第一人称夜记。",
        ctx.persona.name,
        ctx.persona.identity_setting,
        ctx.persona.worldview_setting,
        ctx.persona.language_style,
        ctx.persona.structure_preference,
        ctx.persona.expression_intensity
    )];
    let taboos: Vec<String> = json_loads_or(&ctx.persona.taboos, vec![])
        .into_iter()
        .map(|s: String| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if !taboos.is_empty() {
        persona_lines.push("硬性禁忌：".to_string());
        for t in &taboos {
            persona_lines.push(format!("- {t}"));
        }
        persona_lines.push("以上禁忌必须遵守；如与其他设定冲突，以禁忌为准。".to_string());
    }
    fragments.push(persona_lines.join("\n"));
    summary.insert(
        "persona".into(),
        json!({"id": ctx.persona.id, "name": ctx.persona.name}),
    );

    if let Some(ref ev) = ctx.event {
        let semantic = if ev.normalized_semantic.trim().is_empty() {
            &ev.raw_payload
        } else {
            &ev.normalized_semantic
        };
        fragments.push(format!("触发来源：{}\n事件语义：{semantic}", ev.event_type));
        summary.insert("event".into(), json!({"id": ev.id, "type": ev.event_type}));
    }

    if !ctx.sensory_text.is_empty() {
        fragments.push(format!("当前身体感知：{}", ctx.sensory_text));
        summary.insert(
            "sensory".into(),
            json!(ctx.sensory_text.chars().take(100).collect::<String>()),
        );
    }

    if !ctx.memory_hits.is_empty() {
        let mut lines = vec!["命中记忆：".to_string()];
        let mut mem_summary = Vec::new();
        for hit in &ctx.memory_hits {
            let body = if hit.summary.trim().is_empty() {
                hit.content.chars().take(90).collect::<String>()
            } else {
                hit.summary.clone()
            };
            lines.push(format!("- [{}] {body}", hit.level));
            mem_summary
                .push(json!({"id": hit.id, "level": hit.level, "similarity": hit.similarity}));
        }
        fragments.push(lines.join("\n"));
        summary.insert("memories".into(), Value::Array(mem_summary));
    }

    if let Some(ref card) = ctx.narrative_card {
        if card.enabled {
            let block = NarrativePlanner::format_task_card_block(card);
            summary.insert("narrative".into(), json!(card));
            summary.insert(
                "scene_direction".into(),
                json!(block.chars().take(160).collect::<String>()),
            );
            fragments.push(block);
        } else {
            let block = build_random_scene_block(&ctx.persona);
            summary.insert(
                "scene_direction".into(),
                json!(block.chars().take(120).collect::<String>()),
            );
            fragments.push(block);
        }
    } else {
        let block = build_random_scene_block(&ctx.persona);
        summary.insert(
            "scene_direction".into(),
            json!(block.chars().take(120).collect::<String>()),
        );
        fragments.push(block);
    }

    if !ctx.recent_posts.is_empty() {
        let mut lines = vec!["最近已发布文章回避清单（严格禁止复写下列场景与动作）：".to_string()];
        let mut rp_summary = Vec::new();
        for item in &ctx.recent_posts {
            let sum_text = if item.summary.trim().is_empty() {
                item.title.trim()
            } else {
                item.summary.trim()
            };
            let mut line = format!(
                "- [{}] 《{}》：{}",
                item.published_at.as_deref().unwrap_or("recent"),
                item.title,
                sum_text.chars().take(100).collect::<String>()
            );
            if !item.opening.trim().is_empty() {
                line.push_str(&format!(
                    "｜开场：{}",
                    item.opening.chars().take(40).collect::<String>()
                ));
            }
            lines.push(line);
            rp_summary.push(json!({
                "id": item.id,
                "title": item.title,
                "published_at": item.published_at,
            }));
        }
        lines.push(
            "严格要求：\n\
             1. 新稿必须推进到全新的夜晚、全新的事件或全新的关系转折，绝不能只换说法重写上一稿。\n\
             2. 如果上面的文章已经写过某个具体场景或动作（如递药、拂雪、按剑柄、站在廊下等），新稿中必须回避这些动作，换用从未出现过的新动作和新物件。\n\
             3. 新稿的开场时间、地点、姿态必须与上述所有文章不同；开场前40字不得近似。\n\
             4. 标题不得与历史标题完全相同。\n\
             5. 严格按照「本篇任务卡」或「本篇场景方向」展开，不要偏离."
                .to_string(),
        );
        fragments.push(lines.join("\n"));
        summary.insert("recent_posts".into(), Value::Array(rp_summary));
    }

    let mut invalid_examples = vec!["\"无题\"".to_string(), "\"未命名\"".to_string()];
    if !ctx.site_title.trim().is_empty() {
        invalid_examples.insert(0, format!("\"{}\"", ctx.site_title.trim()));
    }
    let format_block = format!(
        "输出要求：\n\
         - 直接输出正文 Markdown，不要写解释。\n\
         - 第一行必须是 Markdown 一级标题。\n\
         - 标题必须是具体文章题目，不能只写{}或人格名。\n\
         - 标题后空一行，再开始正文。\n\
         - 保持叙事感和连续存在感。\n\
         - 结构贴近 {} 长度偏好；medium 时正文宜充实，避免只有一个姿态速写。\n\
         - 必须有具体动作、物件或体感。\n\
         - 必须贴合本篇任务卡/场景方向所指定的时间、地点和叙事方向。\n\
         - 必须严格使用第一人称正文，不得把读者、王爷或叙述对象写成“你/您/你们”。",
        invalid_examples.join("、"),
        ctx.persona.structure_preference
    );
    fragments.push(format_block);

    (fragments.join("\n\n"), Value::Object(summary))
}

fn build_random_scene_block(persona: &Persona) -> String {
    let pool: Vec<HashMap<String, String>> = json_loads_or(&persona.scene_pool, vec![]);
    let mut rng = rand::thread_rng();
    let chosen = pool.choose(&mut rng);
    let mut lines = vec!["本篇场景方向（必须严格遵守，以此为叙事骨架展开）：".to_string()];
    if let Some(sc) = chosen {
        for (k, v) in sc {
            lines.push(format!("- {k}：{v}"));
        }
    } else {
        lines.push(
            "- 时间：深夜\n- 地点：室内\n- 天气：寂静\n- 方向：独处时的内心独白，回望白天发生的事"
                .to_string(),
        );
    }
    lines.push("以上场景方向是硬性要求，文章必须在这个时间、地点和情境下展开。".to_string());
    lines.join("\n")
}
