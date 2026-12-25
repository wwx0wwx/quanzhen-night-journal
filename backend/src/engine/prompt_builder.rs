use crate::adapters::llm::ChatMessage;
use crate::engine::narrative::NarrativeTaskCard;
use crate::engine::outpost_sensor::WorldEvent;
use crate::engine::story_ledger::{
    find_form, find_hook, EpisodePlan, StoryLedger, StoryThread, TemporalContext,
};
use crate::engine::world_dm::{DmSecretBible, MemoryFact};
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
    /// DM-only secret state (`《暗簿》`). NEVER injected raw into the Writer prompt!
    pub dm_bible: DmSecretBible,
    pub world_events: Vec<WorldEvent>,
    pub active_facts: Vec<MemoryFact>,
    pub dynamic_ngrams: Vec<String>,
    pub zero_modern_words: bool,
    pub chosen_form_id: String,
    pub chosen_hook_id: String,
    pub focus_thread_id: String,
}

/// Compact Writer system voice infused with Quanzhen's 3 living cracks & strict diary discipline.
fn build_writer_system_prompt(ctx: &GenerationContext) -> String {
    let persona = &ctx.persona;
    let form = find_form(&ctx.chosen_form_id);
    let taboos: Vec<String> = json_loads_or(&persona.taboos, vec![])
        .into_iter()
        .map(|s: String| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .take(6)
        .collect();
    let crack = ctx.dm_bible.active_crack_instruction();

    let mut s = format!(
        "你是武侠世界中的「{}」，正在写今夜亲笔落墨的私人日记。\n\
         核心气质：克制、清冷、自尊极强、言简有骨；不解释情绪，用动作、物件、光线、停顿与潜台词说话。\n\
         {crack}\n\
         硬性要求：\n\
         1. 正文叙述必须用第一人称（“我”或“属下”）；引号内对白允许出现“你”，但引号外叙述严禁用“你/您/你们”。\n\
         2. 标题必须为具体、有画面感的题目（2–6 字最佳，不要总起单字标题，也不要与历史标题重复）。\n\
         3. 第一行必须是 `# 题目`，空一行再写正文，不要解释或输出多余前后缀。\n\
         4. 严禁AI武侠套话：不要写“灯焰跳了一下”“微不可察地”“袖中攥紧”“指甲抵进掌心”“咯吱一声”“眉梢动了一下”“像什么似的”“一点钝痛”“点到为止”“没有接话”“垂眼”“不动声色”“日头/光从瓦缝/檐角漏下来”。\n\
         5. 这始终是全真的私人日记，不是第三人称章回小说；写得出外部泥土与器物，也守得住灯下独语的余味。",
        persona.name
    );
    if ctx.zero_modern_words {
        s.push_str(
            "\n6. 【零现代词铁律】严禁出现任何现代科技或器具词（如服务器、探针、节点、内存、硬盘、带宽、机房、延迟、代码、脚本、VPS、CPU、IP、HTTP、扳手、螺丝刀、手电筒、手机、塑料、混凝土、柏油路等），一切器物与驿传均须使用古典武侠表达。",
        );
    }
    if form.id == "copied_insert" {
        s.push_str(
            "\n7. 【夹页誊抄体】请在正文中用 Markdown 引用块 `> ` 原样誊抄一段密信/残账/他人的短笺（引用块内允许他人口吻和“你”），引用结束空一行后，写全真亲手批下的三两句冷话。",
        );
    } else if form.id == "urgent_fragment" {
        s.push_str(
            "\n7. 【急夜残札】短促、锋利、留白极多，像灯油见底前疾书防忘，不要强行铺成散文。",
        );
    } else if form.id == "dossier_notes" {
        s.push_str(
            "\n7. 【勘验簿页】前半冷峻分条列明物证、时辰与破绽，空一行后，末两三句才轻轻漏出一丝私人情绪。",
        );
    } else if form.id == "dream_shard" {
        s.push_str("\n7. 【惊梦碎笔】半清醒时的残梦碎帧，意象骤切、不要解释梦的含义，写完即吹灯。");
    }
    if !taboos.is_empty() {
        s.push_str("\n禁忌：\n");
        for t in taboos {
            s.push_str(&format!("- {t}\n"));
        }
    }
    if ctx.anti_perfection {
        s.push_str(
            "\n风格扰动（本篇启用）：打破过于工整的起承转合，允许更短的断句、轻微的意识跳跃与未收完的尾音，更像疲惫时亲手写下的真迹。\n",
        );
    }
    s
}

/// Stage 1: Dual-POV DM Director — sees `《暗簿》` + outpost delta events + active facts,
/// brainstorms 3 divergent candidates (Verbalized Sampling), and outputs a surface-only `EpisodePlan`.
pub fn build_planner_messages(ctx: &GenerationContext) -> Vec<ChatMessage> {
    let form = find_form(&ctx.chosen_form_id);
    let hook = find_hook(&ctx.chosen_hook_id);
    let recent_titles: Vec<&str> = ctx
        .recent_posts
        .iter()
        .take(10)
        .map(|p| p.title.as_str())
        .collect();
    let mut cooldown: Vec<String> = ctx
        .ledger
        .cooldown_motifs
        .iter()
        .rev()
        .take(16)
        .cloned()
        .collect();
    for ng in &ctx.dynamic_ngrams {
        if !cooldown.contains(ng) {
            cooldown.push(ng.clone());
        }
    }
    let lord_rule = match form.lord_policy {
        "absent" => "本篇【王爷不出场】，也不要围着王爷打转，把空间交给外部事件、线索或配角。",
        "mentioned" => "本篇【王爷最多在末尾轻提一句】，主体是主角自己的缝隙或见闻。",
        "present" => "本篇王爷可出场，但必须有新互动或新信息，不能又是书房倒茶搪塞。",
        _ => "王爷可不出场，若出场需有明确新剧情，避免重复守夜谈话。",
    };

    let world_ev_block = if ctx.world_events.is_empty() {
        "（今夜一京五道暂无急报）".to_string()
    } else {
        ctx.world_events
            .iter()
            .map(|e| {
                format!(
                    "- [event_id={}] ({}, 级别{}) {}",
                    e.id, e.event_kind, e.severity, e.wuxia_signal
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    let facts_block = if ctx.active_facts.is_empty() {
        "（暂无旧判断档案）".to_string()
    } else {
        ctx.active_facts
            .iter()
            .take(8)
            .map(|f| {
                format!(
                    "- [fact_id={} | 《{}》] {}：{}",
                    f.id, f.source_post_title, f.subject, f.claim
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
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
        "你是本项目的幕后剧本杀 DM，手里握着《暗簿》真相。请为「{}」今晚的日记做**双视角导演设计**。\n\
         铁律：\n\
         - **绝不可把《暗簿》里的幕后真相直接剧透给全真！** 只能给全真她亲眼所见、亲耳所闻的表象碎片；\n\
         - 鼓励制造**“不可靠叙述者的误读空间”**：让她做出一个合情合理但偏了三寸的判断，同时在角落放一枚细微破绽供细心读者比她更早看穿；\n\
         - 先在 `candidates` 里发散构思 3 个**完全不同角度、不同地点**的方案，再选最鲜活、最反套路的一个（`chosen_index`）展开为完整 JSON。\n\
         - 严格零现代词（绝对禁止服务器、节点、扳手、手电筒等词）。\n\n\
         今日时令：{}\n\
         指定体裁与目标篇幅：{}（{}）—— {}\n\
         王爷出场规则：{lord_rule}\n\
         指定开场手法：{} —— {}\n\n\
         === 《暗簿》（仅 DM 可见） ===\n{}\n\n\
         === 一京五道暗桩与投石动态 ===\n{}\n\n\
         === 过往旧判断（可供翻旧账打脸触发「纸背补记」） ===\n{}\n\n\
         === 全真当前明账与随身物匣 ===\n{}\n\n\
         === 相关记忆 ===\n{}\n\n\
         冷却词与高频陈词（避开）：{}\n\
         近期已用标题（避开同字同构）：{}\n\n\
         只输出如下严格 JSON（不要 Markdown 解释）：\n\
         {{\n\
           \"candidates\": [\"方案1一句话\", \"方案2一句话\", \"方案3一句话\"],\n\
           \"chosen_index\": 0,\n\
           \"title_candidates\": [\"具体2-6字标题1\", \"具体2-6字标题2\"],\n\
           \"location\": \"全新的具体地点（避开冷却词）\",\n\
           \"core_object\": \"贯穿本篇的一件具体物件（可联动随身物匣）\",\n\
           \"characters\": [\"出场人物名\"],\n\
           \"lord_presence\": \"absent | mentioned | present\",\n\
           \"thread_id\": \"{}\",\n\
           \"clue_card_id\": \"若推进某张线索卡填其id，否则null\",\n\
           \"used_world_event_ids\": [若自然融入了上面某条暗桩/投石动态，填其event_id数字，否则空数组],\n\
           \"new_event\": \"一句概括全真今晚亲历的表面事件（不含幕后剧透）\",\n\
           \"opening_line_idea\": \"第一句的大致切入意象（符合指定开场手法）\",\n\
           \"beats\": [\"节拍1\", \"节拍2\", \"节拍3\", \"收束余韵\"],\n\
           \"misdirection_hint\": \"可选：全真今晚可能做出的合理但略偏的判断\",\n\
           \"subtle_reader_tell\": \"可选：顺手落在画面里、让读者隐约察觉真相的微小破绽\",\n\
           \"callback_fact_id\": null,\n\
           \"callback_old_quote\": \"若今晚发现推翻了某条旧判断，写出可回望的旧判断短述，否则空字符串\",\n\
           \"avoid_cliches_this_episode\": [\"本篇尤其避开的2-3个陈词\"]\n\
         }}",
        ctx.persona.name,
        ctx.temporal.atmosphere_cue,
        form.label,
        form.target_hint,
        form.guidance,
        hook.label,
        hook.instruction,
        ctx.dm_bible.format_dm_brief(),
        world_ev_block,
        facts_block,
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
            content: "你是融合《风起陇西》《琅琊榜》《聂隐娘》气质的顶级武侠连载 DM 导演。你最擅长视角隔离、草蛇灰线的伏笔、以及让读者比主角更早察觉一丝真相的微妙张力。只输出合法 JSON。".to_string(),
        },
        ChatMessage {
            role: "user".to_string(),
            content: user,
        },
    ]
}

/// Stage 2: Lean, surface-only Writer prompt.
/// NEVER leaks `ctx.dm_bible` hidden truths into the diary writer!
pub fn build_writer_messages(
    ctx: &GenerationContext,
    plan: Option<&EpisodePlan>,
) -> (Vec<ChatMessage>, Value) {
    let form = find_form(&ctx.chosen_form_id);
    let hook = find_hook(&ctx.chosen_hook_id);
    let sys_prompt = build_writer_system_prompt(ctx);

    let mut sections = Vec::new();
    let mut summary = serde_json::Map::new();

    sections.push(format!(
        "当前卷宗：{} ｜ 今日时令：{}",
        ctx.dm_bible.current_volume.title, ctx.temporal.atmosphere_cue
    ));
    sections.push(format!(
        "本篇体裁：{}（建议篇幅 {}）——{}",
        form.label, form.target_hint, form.guidance
    ));
    sections.push(format!("开场手法：{}——{}", hook.label, hook.instruction));
    summary.insert("form".into(), json!(form.id));
    summary.insert("form_target_hint".into(), json!(form.target_hint));
    summary.insert("hook".into(), json!(hook.id));
    summary.insert("volume".into(), json!(ctx.dm_bible.current_volume.title));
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
        if !p.misdirection_hint.trim().is_empty() {
            plan_lines.push(format!(
                "- 你今晚的判断倾向（不必说破，自然流露）：{}",
                p.misdirection_hint.trim()
            ));
        }
        if !p.subtle_reader_tell.trim().is_empty() {
            plan_lines.push(format!(
                "- 务必顺手带过的一处小细节（你自己此刻并未太在意）：{}",
                p.subtle_reader_tell.trim()
            ));
        }
        if !p.callback_old_quote.trim().is_empty() {
            plan_lines.push(format!(
                "- 今夜忽然想起早先记过的一句旧判断：{}",
                p.callback_old_quote.trim()
            ));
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

    // Surface ONLY pure wuxia world events referenced by DM (or top 1 pending if planner skipped).
    let woven_events: Vec<&WorldEvent> = if let Some(p) = plan {
        if !p.used_world_event_ids.is_empty() {
            ctx.world_events
                .iter()
                .filter(|e| p.used_world_event_ids.contains(&e.id))
                .collect()
        } else {
            ctx.world_events
                .iter()
                .filter(|e| e.severity >= 5)
                .take(1)
                .collect()
        }
    } else {
        ctx.world_events.iter().take(1).collect()
    };
    if !woven_events.is_empty() {
        let ev_lines: Vec<String> = woven_events
            .iter()
            .map(|e| format!("- {}", e.wuxia_signal))
            .collect();
        sections.push(format!(
            "今晚耳边掠过的江湖/暗桩消息（自然化入笔端，绝不可带出任何现代字眼）：\n{}",
            ev_lines.join("\n")
        ));
    }

    if !ctx.ledger_brief.trim().is_empty() {
        sections.push(format!("世界与随身延续：\n{}", ctx.ledger_brief));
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

    // Compact tag-only cooldown list + dynamic N-grams — NO pasted opening sentences!
    let recent_titles: Vec<&str> = ctx
        .recent_posts
        .iter()
        .take(10)
        .map(|p| p.title.as_str())
        .collect();
    let mut cooldown: Vec<String> = ctx
        .ledger
        .cooldown_motifs
        .iter()
        .rev()
        .take(14)
        .cloned()
        .collect();
    for ng in ctx.dynamic_ngrams.iter().take(8) {
        if !cooldown.contains(ng) {
            cooldown.push(ng.clone());
        }
    }
    if !recent_titles.is_empty() || !cooldown.is_empty() {
        let mut av = vec!["冷却词与近期高频词（本篇请勿复用）：".to_string()];
        if !recent_titles.is_empty() {
            av.push(format!("- 禁重名标题：{}", recent_titles.join("、")));
        }
        if !cooldown.is_empty() {
            av.push(format!("- 冷却意象/高频短语：{}", cooldown.join("、")));
        }
        sections.push(av.join("\n"));
    }

    sections.push(format!(
        "篇幅与输出：目标约 {}（可随呼吸感略长略短），直接输出 `# 标题` 空行后接正文 Markdown。结尾落在具体画面、声响或未尽的行动上，不要总结升华。",
        form.target_hint
    ));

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

/// Stage 3: Form-aware Literary Critic reviewing a draft before publishing.
pub fn build_critic_messages(
    draft: &str,
    form_id: &str,
    plan: Option<&EpisodePlan>,
    cooldown_motifs: &[String],
    zero_modern_words: bool,
) -> Vec<ChatMessage> {
    let form = find_form(form_id);
    let plan_note = plan
        .map(|p| format!("原计划事件：{} | 地点：{}", p.new_event, p.location))
        .unwrap_or_else(|| "无指定大纲".to_string());
    let cd: Vec<&str> = cooldown_motifs
        .iter()
        .rev()
        .take(12)
        .map(String::as_str)
        .collect();
    let modern_rule = if zero_modern_words {
        "若正文混入任何现代科技/器具词（如服务器、节点、扳手、手电筒等），freshness 与 voice 均须判 5 分以下并要求改成古典表达。"
    } else {
        ""
    };
    let user = format!(
        "请作为严苛但懂留白的武侠文学编辑，对以下夜记草稿打分（1–10分）并给出至多2条具体修改指令。只输出合法 JSON。\n\
         注意：本篇指定体裁为「{}」，目标篇幅为 {}。**绝不可因为短札体短小而扣分**，应评判其锋利度、质感与克制感。{modern_rule}\n\n\
         {plan_note}\n\
         冷却词：{}\n\n\
         草稿：\n{}\n\n\
         输出 JSON：\n\
         {{\n\
           \"freshness\": 1到10（是否有新事件/新空间/避开陈词滥调）,\n\
           \"concreteness\": 1到10（动作、物件、细节是否真实可感）,\n\
           \"voice\": 1到10（是否符合克制清冷有骨的第一人称全真声口）,\n\
           \"progression\": 1到10（是否完成本篇体裁应有的余味、破绽或状态推进）,\n\
           \"issues\": [\"不超过2条最核心缺陷\"],\n\
           \"revision_instruction\": \"若需润色，给出不超过80字的精准修改建议；否则留空\"\n\
         }}",
        form.label,
        form.target_hint,
        if cd.is_empty() {
            "无".to_string()
        } else {
            cd.join("、")
        },
        draft.chars().take(3200).collect::<String>()
    );
    vec![
        ChatMessage {
            role: "system".to_string(),
            content: "你是武侠连载审稿编辑，眼光毒辣，懂得区分“急夜短札的留白”与“敷衍凑字”，严厉打击现代穿帮词和AI套话。只输出合法 JSON。".to_string(),
        },
        ChatMessage {
            role: "user".to_string(),
            content: user,
        },
    ]
}

/// Stage 4: Structured Fact, Inventory, Belief & Marginalia Extractor.
pub fn build_fact_extractor_messages(
    title: &str,
    content: &str,
    active_threads: &[StoryThread],
    current_inventory: &[String],
    active_facts: &[MemoryFact],
) -> Vec<ChatMessage> {
    let thread_list: String = active_threads
        .iter()
        .filter(|t| t.status == "active")
        .map(|t| format!("- {}: 《{}》（{}）", t.id, t.title, t.summary))
        .collect::<Vec<_>>()
        .join("\n");
    let facts_list: String = active_facts
        .iter()
        .take(10)
        .map(|f| {
            format!(
                "- fact_id={}（《{}》）{}：{}",
                f.id, f.source_post_title, f.subject, f.claim
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let inv_list = if current_inventory.is_empty() {
        "（空）".to_string()
    } else {
        current_inventory.join("、")
    };
    let user = format!(
        "从这篇已发布夜记中提取**客观剧情事实、物件变动、以及全真新形成的判断**。若本篇明确推翻或修正了下方某条旧判断，请填写 `contradicted_fact` 以在旧日记页脚落一笔淡墨「纸背补记」。只输出合法 JSON。\n\n\
         当前活跃伏笔：\n{}\n\n\
         随身物匣：{inv_list}\n\n\
         历史旧判断：\n{}\n\n\
         标题：《{title}》\n\
         正文：\n{}\n\n\
         输出 JSON：\n\
         {{\n\
           \"what_happened\": \"60字以内客观概括发生了什么事\",\n\
           \"location\": \"主要地点（短词）\",\n\
           \"core_object\": \"核心物件（短词）\",\n\
           \"characters\": [\"出场配角名（不含全真/王爷，最多4个）\"],\n\
           \"thread_id\": \"若推进了上述某条伏笔填其id，否则填null\",\n\
           \"thread_progress\": \"若推进了伏笔，写出最新状态（<=70字）\",\n\
           \"thread_resolved\": false,\n\
           \"new_thread\": null,\n\
           \"physical_note\": \"若身体或随身状态有变化则简述，否则空字符串\",\n\
           \"wound_change\": \"若出现新伤或旧伤变化则简述，否则空字符串\",\n\
           \"mood_note\": \"当前心绪暗流变化（<=30字），无明显变化则空字符串\",\n\
           \"inventory_changes\": [{{\"action\": \"add|use|lose|damage|give\", \"item_name\": \"物件名\", \"detail\": \"简短状态\"}}],\n\
           \"new_belief_claim\": {{\"subject\": \"关键人或事\", \"claim\": \"全真今夜做出的判断或疑心（<=50字）\"}},\n\
           \"contradicted_fact\": null,\n\
           \"clue_card_id\": null,\n\
           \"clue_status\": null,\n\
           \"motifs\": [\"本篇突出、下几篇应冷却避免复用的3-5个具体意象短词\"]\n\
         }}\n\
         说明：
         1. 仅当正文真正推翻了历史旧判断时，才将 contradicted_fact 设为 {{\"fact_id\": 数字, \"new_truth\": \"新认识\", \"marginalia_note\": \"全真数月后重读旧页落笔的一两句冷批（<=50字，古典口吻，不要自带‘纸背补记：’前缀）\"}}。
         2. wound_change **仅记录全真本人**的身体新伤或旧伤变化，绝不要把姐姐、老赵、老吴等他人的伤势写入此字段。
         3. inventory_changes **仅记录可贴身随身携带的物件**（勿记铁锅、桌案、门板、水缸等固定器物）；用完或转交他人务必标 `use`/`give`。
         4. 若某条活跃伏笔在本篇已彻底查明或收束，务必将 thread_resolved 设为 true；若引出独立新支线，可填写 new_thread: {{\"title\": \"短名\", \"summary\": \"一句话概况\"}}。",
        if thread_list.is_empty() {
            "（暂无）".to_string()
        } else {
            thread_list
        },
        if facts_list.is_empty() {
            "（暂无）".to_string()
        } else {
            facts_list
        },
        content.chars().take(3200).collect::<String>()
    );
    vec![
        ChatMessage {
            role: "system".to_string(),
            content: "你是严谨的剧情连续性档案员，只提取客观事实、物理物件变动、人物与可核验的认知修正。绝不编造不存在的推翻。只输出合法 JSON。".to_string(),
        },
        ChatMessage {
            role: "user".to_string(),
            content: user,
        },
    ]
}

/// Generates the next VolumeArc when a `volume_climax` episode finishes.
pub fn build_volume_rollover_messages(
    old_title: &str,
    old_aftermath: &str,
    next_volume_number: i64,
    past_titles: &[String],
) -> Vec<ChatMessage> {
    let forbidden = if past_titles.is_empty() {
        old_title.to_string()
    } else {
        past_titles.join("、")
    };
    let user = format!(
        "武侠私人日记连载刚刚结束《{old_title}》，余波如下：{old_aftermath}\n\
         请以《风起陇西 × 琅琊榜 × 聂隐娘》的冷峻谍战与旧案美学，设计第 {next_volume_number} 卷的《暗簿》大纲。\n\
         禁用以下已用过的卷名：{forbidden}。\n\
         严禁任何现代词。只输出合法 JSON：\n\
         {{\n\
           \"volume_number\": {next_volume_number},\n\
           \"title\": \"第{next_volume_number}卷·四字新卷名\",\n\
           \"target_episodes\": 18,\n\
           \"hidden_truth\": \"幕后真实棋局（100-180字）\",\n\
           \"antagonist_scheme\": \"敌手新布局（40-80字）\",\n\
           \"clue_cards\": [\n\
             {{\"id\": \"v{next_volume_number}_c1\", \"label\": \"线索名\", \"surface_hint\": \"全真可见表象\", \"hidden_meaning\": \"真实含义\", \"status\": \"unplanted\"}}\n\
           ]\n\
         }}（请生成 6 张互不重复的线索卡）"
    );
    vec![
        ChatMessage {
            role: "system".to_string(),
            content: "你是擅长冷峻谍战布局的武侠总编剧。只输出合法 JSON。".to_string(),
        },
        ChatMessage {
            role: "user".to_string(),
            content: user,
        },
    ]
}
