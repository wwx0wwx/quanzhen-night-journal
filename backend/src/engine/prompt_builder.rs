use crate::adapters::llm::ChatMessage;
use crate::engine::narrative::NarrativeTaskCard;
use crate::engine::story_ledger::{
    find_form, find_hook, EpisodePlan, StoryLedger, StoryThread, TemporalContext,
};
use crate::models::{Event, MemoryHit, Persona, SensorySnapshot};
use crate::utils::json_loads_or;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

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
    pub temporal: TemporalContext,
    pub ledger: StoryLedger,
    pub ledger_brief: String,
    pub chosen_form_id: String,
    pub chosen_hook_id: String,
    pub focus_thread_id: String,
}

/// Compact system voice shared by Writer (keeps rules focused so prose stays alive, not robotic).
fn build_writer_system_prompt(persona: &Persona, anti_perfection: bool) -> String {
    let taboos: Vec<String> = json_loads_or(&persona.taboos, vec![])
        .into_iter()
        .map(|s: String| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .take(6)
        .collect();
    let mut s = format!(
        "你是武侠世界中的「{}」，正在写今夜的私人夜记。\n\
         核心气质：克制、清冷、自尊极强、言简有骨；不解释情绪，用动作、物件、光线、停顿与潜台词说话。\n\
         硬性要求：\n\
         1. 正文叙述必须用第一人称（“我”或“属下”）；引号内他人的对白允许出现“你”，但引号外叙述严禁用“你/您/你们”。\n\
         2. 标题必须为具体、有画面感的题目（2–6 字最佳，不要总起单字标题，也不要与历史标题重复）。\n\
         3. 第一行必须是 `# 题目`，空一行再写正文，不要解释或输出多余前后缀。\n\
         4. 严禁AI武侠套话：不要写“灯焰跳了一下”“微不可察地”“袖中攥紧”“指甲抵进掌心”“咯吱一声”“眉梢动了一下”“像什么似的”“一点钝痛”“点到为止”“没有接话”“垂眼”“不动声色”“日头/光从瓦缝/檐角漏下来”。\n\
         5. 每篇须有新鲜事件与外部质感（人物、街市、山道、旧物、线索），不要每篇退回廊下站桩。",
        persona.name
    );
    if !taboos.is_empty() {
        s.push_str("\n禁忌：\n");
        for t in taboos {
            s.push_str(&format!("- {t}\n"));
        }
    }
    if anti_perfection {
        s.push_str(
            "\n风格扰动（本篇启用）：打破过于工整的起承转合，允许更短的断句、轻微的意识跳跃与未收完的尾音，更像疲惫时亲手写下的真迹。\n",
        );
    }
    s
}

/// Stage 1: Dynamic Planner — invents a brand-new concrete episode plan instead of recycling 23 static scenes.
pub fn build_planner_messages(ctx: &GenerationContext) -> Vec<ChatMessage> {
    let form = find_form(&ctx.chosen_form_id);
    let hook = find_hook(&ctx.chosen_hook_id);
    let recent_titles: Vec<&str> = ctx
        .recent_posts
        .iter()
        .take(10)
        .map(|p| p.title.as_str())
        .collect();
    let cooldown: Vec<&str> = ctx
        .ledger
        .cooldown_motifs
        .iter()
        .rev()
        .take(16)
        .map(String::as_str)
        .collect();
    let lord_rule = match form.lord_policy {
        "absent" => "本篇【王爷不出场】，也不要围着王爷打转，把空间交给外部事件、线索或配角。",
        "mentioned" => "本篇【王爷最多在末尾轻提一句】，主体是主角自己的缝隙或见闻。",
        "present" => "本篇王爷可出场，但必须有新互动或新信息，不能又是书房倒茶搪塞。",
        _ => "王爷可不出场，若出场需有明确新剧情，避免重复守夜谈话。",
    };

    let mut mem_lines = Vec::new();
    for h in ctx.memory_hits.iter().take(4) {
        let snippet: String = if h.summary.trim().is_empty() {
            h.content.chars().take(80).collect()
        } else {
            h.summary.chars().take(80).collect()
        };
        mem_lines.push(format!("- [{}] {}", h.level, snippet));
    }

    let user = format!(
        "请为「{}」今晚的新一篇夜记构思一个**从未写过**的具体剧情方案，只输出严格 JSON（不要 Markdown 解释）。\n\n\
         今日时令：{}\n\
         指定文体：{} —— {}\n\
         王爷出场规则：{lord_rule}\n\
         指定开场手法：{} —— {}\n\n\
         故事账本：\n{}\n\n\
         相关记忆参考：\n{}\n\n\
         冷却禁忌（本篇不得使用这些地点/物件/旧桥段）：{}\n\
         近期已用标题（避开同字同构）：{}\n\n\
         请输出如下 JSON：\n\
         {{\n\
           \"title_candidates\": [\"具体2-6字标题1\", \"具体2-6字标题2\"],\n\
           \"location\": \"全新的具体地点（避开冷却词）\",\n\
           \"core_object\": \"贯穿本篇的一件具体物件\",\n\
           \"characters\": [\"出场人物名，如老赵/小陆/新配角\"],\n\
           \"lord_presence\": \"absent | mentioned | present\",\n\
           \"thread_id\": \"{}\",\n\
           \"new_event\": \"一句概括本篇新发生的事件/发现/转折\",\n\
           \"opening_line_idea\": \"第一句的大致切入意象（符合指定开场手法，严禁写时辰+光从缝里漏下来）\",\n\
           \"beats\": [\"节拍1\", \"节拍2\", \"节拍3\", \"收束余韵\"],\n\
           \"avoid_cliches_this_episode\": [\"本篇尤其要避开的2-3个陈词\"]\n\
         }}",
        ctx.persona.name,
        ctx.temporal.atmosphere_cue,
        form.label,
        form.guidance,
        hook.label,
        hook.instruction,
        ctx.ledger_brief,
        if mem_lines.is_empty() {
            "（暂无）".to_string()
        } else {
            mem_lines.join("\n")
        },
        if cooldown.is_empty() {
            "（暂无）".to_string()
        } else {
            cooldown.join("、")
        },
        if recent_titles.is_empty() {
            "（暂无）".to_string()
        } else {
            recent_titles.join("、")
        },
        ctx.focus_thread_id
    );

    vec![
        ChatMessage {
            role: "system".to_string(),
            content: "你是资深武侠连载策划编辑。擅长用具体事件、新鲜空间、活生生的配角和未解伏笔推进故事，极度厌恶原地踏步和AI陈词滥调。只输出合法 JSON。".to_string(),
        },
        ChatMessage {
            role: "user".to_string(),
            content: user,
        },
    ]
}

/// Stage 2: Lean, high-signal Writer prompt (~1,500–1,800 tokens instead of 4,215!).
/// Does NOT paste 14 old opening paragraphs into context (eliminates pink-elephant copying).
pub fn build_writer_messages(
    ctx: &GenerationContext,
    plan: Option<&EpisodePlan>,
) -> (Vec<ChatMessage>, Value) {
    let form = find_form(&ctx.chosen_form_id);
    let hook = find_hook(&ctx.chosen_hook_id);
    let sys_prompt = build_writer_system_prompt(&ctx.persona, ctx.anti_perfection);

    let mut sections = Vec::new();
    let mut summary = serde_json::Map::new();

    sections.push(format!("今日时令：{}", ctx.temporal.atmosphere_cue));
    sections.push(format!("本篇文体：{}——{}", form.label, form.guidance));
    sections.push(format!("开场手法：{}——{}", hook.label, hook.instruction));
    summary.insert("form".into(), json!(form.id));
    summary.insert("hook".into(), json!(hook.id));
    summary.insert("temporal".into(), json!(ctx.temporal));

    if let Some(p) = plan {
        let mut plan_lines =
            vec!["本篇大纲（以此为骨，自然写出血肉，勿照抄大纲措辞）：".to_string()];
        if !p.title_candidates.is_empty() {
            plan_lines.push(format!(
                "- 可参考题目方向：{}",
                p.title_candidates.join(" / ")
            ));
        }
        if !p.location.is_empty() {
            plan_lines.push(format!("- 地点：{}", p.location));
        }
        if !p.core_object.is_empty() {
            plan_lines.push(format!("- 核心物件：{}", p.core_object));
        }
        if !p.characters.is_empty() {
            plan_lines.push(format!("- 出场人物：{}", p.characters.join("、")));
        }
        if !p.lord_presence.is_empty() {
            plan_lines.push(format!("- 王爷出场：{}", p.lord_presence));
        }
        if !p.new_event.is_empty() {
            plan_lines.push(format!("- 核心新事件：{}", p.new_event));
        }
        if !p.opening_line_idea.is_empty() {
            plan_lines.push(format!("- 开场切入：{}", p.opening_line_idea));
        }
        if !p.beats.is_empty() {
            plan_lines.push(format!("- 推进节拍：{}", p.beats.join(" → ")));
        }
        if !p.avoid_cliches_this_episode.is_empty() {
            plan_lines.push(format!(
                "- 尤其避开：{}",
                p.avoid_cliches_this_episode.join("、")
            ));
        }
        sections.push(plan_lines.join("\n"));
        summary.insert("plan".into(), json!(p));
    } else if let Some(ref card) = ctx.narrative_card {
        let mut fallback = vec![format!(
            "世界线阶段：{} · {}（关系主音：{}）",
            card.world_year_label, card.phase_name, card.relation_tone
        )];
        if !card.diary_hint.is_empty() {
            fallback.push(format!("情绪落点：{}", card.diary_hint));
        }
        sections.push(fallback.join("\n"));
    }

    if !ctx.ledger_brief.trim().is_empty() {
        sections.push(format!("世界与人物延续：\n{}", ctx.ledger_brief));
    }

    if !ctx.sensory_text.trim().is_empty() {
        sections.push(format!(
            "此刻体内异感（仅作底色，勿喧宾夺主）：{}",
            ctx.sensory_text
        ));
        summary.insert("sensory".into(), json!(ctx.sensory_text));
    }

    if let Some(ref ev) = ctx.event {
        let sem = ev.normalized_semantic.trim();
        if !sem.is_empty() && sem != "请开始今晚的写作" && sem != "重启后的第一篇夜记"
        {
            sections.push(format!("今日触动：{}", sem));
        }
    }

    if !ctx.memory_hits.is_empty() {
        let mut mlines = vec!["相关记忆（仅作事实与情感延续，勿复用原句）：".to_string()];
        for h in ctx.memory_hits.iter().take(4) {
            let txt: String = if h.summary.trim().is_empty() {
                h.content.chars().take(100).collect()
            } else {
                h.summary.chars().take(100).collect()
            };
            mlines.push(format!("- [{}] {}", h.level, txt));
        }
        sections.push(mlines.join("\n"));
        summary.insert(
            "memories".into(),
            json!(ctx
                .memory_hits
                .iter()
                .take(4)
                .map(|h| h.id)
                .collect::<Vec<_>>()),
        );
    }

    // Compact tag-only cooldown list — NO pasted opening sentences!
    let recent_titles: Vec<&str> = ctx
        .recent_posts
        .iter()
        .take(10)
        .map(|p| p.title.as_str())
        .collect();
    let cooldown: Vec<&str> = ctx
        .ledger
        .cooldown_motifs
        .iter()
        .rev()
        .take(14)
        .map(String::as_str)
        .collect();
    if !recent_titles.is_empty() || !cooldown.is_empty() {
        let mut av = vec!["冷却词（本篇请勿重复使用）：".to_string()];
        if !recent_titles.is_empty() {
            av.push(format!("- 禁重名标题：{}", recent_titles.join("、")));
        }
        if !cooldown.is_empty() {
            av.push(format!("- 冷却意象/地点：{}", cooldown.join("、")));
        }
        sections.push(av.join("\n"));
    }

    sections.push(
        "篇幅与输出：约 950–1500 字，直接输出 `# 标题` 空行后接正文 Markdown。结尾落在具体画面、声响或未尽的行动上，不要总结升华。".to_string(),
    );

    let user_prompt = sections.join("\n\n");
    summary.insert(
        "system_constraint".into(),
        json!(sys_prompt.chars().take(100).collect::<String>()),
    );
    summary.insert(
        "persona".into(),
        json!({"id": ctx.persona.id, "name": ctx.persona.name}),
    );

    (
        vec![
            ChatMessage {
                role: "system".to_string(),
                content: sys_prompt,
            },
            ChatMessage {
                role: "user".to_string(),
                content: user_prompt,
            },
        ],
        Value::Object(summary),
    )
}

/// Backward-compatible wrapper returning `(user_prompt, summary)` for existing callers/tests.
pub fn build_prompt(ctx: &GenerationContext) -> (String, Value) {
    let (msgs, summary) = build_writer_messages(ctx, None);
    let user = msgs.get(1).map(|m| m.content.clone()).unwrap_or_default();
    (user, summary)
}

/// Stage 3: Sharp Literary Critic reviewing a draft before publishing.
pub fn build_critic_messages(
    draft: &str,
    plan: Option<&EpisodePlan>,
    cooldown_motifs: &[String],
) -> Vec<ChatMessage> {
    let plan_note = plan
        .map(|p| format!("原计划事件：{} | 地点：{}", p.new_event, p.location))
        .unwrap_or_else(|| "无指定大纲".to_string());
    let cd: Vec<&str> = cooldown_motifs
        .iter()
        .rev()
        .take(12)
        .map(String::as_str)
        .collect();
    let user = format!(
        "请作为严苛但克制的武侠文学编辑，对以下夜记草稿打分（1–10分）并给出至多2条具体修改指令。只输出合法 JSON。\n\n\
         {plan_note}\n\
         冷却词：{}\n\n\
         草稿：\n{}\n\n\
         输出 JSON：\n\
         {{\n\
           \"freshness\": 1到10（是否有新事件/新空间/避开陈词滥调）,\n\
           \"concreteness\": 1到10（动作、物件、细节是否真实可感）,\n\
           \"voice\": 1到10（是否符合克制清冷有骨的第一人称全真声口）,\n\
           \"progression\": 1到10（结尾是否推动了一丝线索/关系/状态，而非原地站桩）,\n\
           \"issues\": [\"不超过2条最核心缺陷\"],\n\
           \"revision_instruction\": \"若需润色，给出不超过80字的精准修改建议；否则留空\"\n\
         }}",
        if cd.is_empty() {
            "无".to_string()
        } else {
            cd.join("、")
        },
        draft.chars().take(2400).collect::<String>()
    );
    vec![
        ChatMessage {
            role: "system".to_string(),
            content: "你是武侠连载审稿编辑，眼光毒辣，不吝惜给平庸或套路化稿件打低分（5分以下），但也懂得尊重真正的留白和克制。只输出合法 JSON。".to_string(),
        },
        ChatMessage {
            role: "user".to_string(),
            content: user,
        },
    ]
}

/// Stage 4: Structured Fact Extractor — stores real plot facts into L2 memories and advances StoryLedger.
pub fn build_fact_extractor_messages(
    title: &str,
    content: &str,
    active_threads: &[StoryThread],
) -> Vec<ChatMessage> {
    let thread_list: String = active_threads
        .iter()
        .filter(|t| t.status == "active")
        .map(|t| format!("- {}: 《{}》（{}）", t.id, t.title, t.summary))
        .collect::<Vec<_>>()
        .join("\n");
    let user = format!(
        "从这篇已发布夜记中提取**客观剧情事实**用于长期记忆账本。只输出合法 JSON。\n\n\
         当前活跃伏笔：\n{}\n\n\
         标题：《{title}》\n\
         正文：\n{}\n\n\
         输出 JSON：\n\
         {{\n\
           \"what_happened\": \"60字以内客观概括发生了什么事\",\n\
           \"location\": \"主要地点（短词）\",\n\
           \"core_object\": \"核心物件（短词）\",\n\
           \"characters\": [\"出场配角名（不含全真/王爷，最多4个）\"],\n\
           \"thread_id\": \"若推进了上述某条伏笔填其id，否则填null\",\n\
           \"thread_progress\": \"若推进了伏笔，写出该伏笔更新后的最新状态（<=70字）\",\n\
           \"thread_resolved\": false,\n\
           \"new_thread\": null,\n\
           \"physical_note\": \"若身体伤势或随身物有变化则简述，否则空字符串\",\n\
           \"mood_note\": \"当前心绪暗流变化（<=30字），无明显变化则空字符串\",\n\
           \"motifs\": [\"本篇突出、下几篇应冷却避免复用的3-5个具体意象短词\"]\n\
         }}",
        if thread_list.is_empty() {
            "（暂无）".to_string()
        } else {
            thread_list
        },
        content.chars().take(2400).collect::<String>()
    );
    vec![
        ChatMessage {
            role: "system".to_string(),
            content: "你是严谨的剧情连续性档案员，只提取客观事实、物件、人物与伏笔进展，不做抒情评论。只输出合法 JSON。".to_string(),
        },
        ChatMessage {
            role: "user".to_string(),
            content: user,
        },
    ]
}
