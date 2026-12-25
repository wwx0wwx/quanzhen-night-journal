use chrono::{DateTime, Datelike, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TemporalContext {
    pub date: String,
    pub solar_term: String,
    pub season: String,
    pub lunar_phase: String,
    pub atmosphere_cue: String,
}

/// Pure local approximation of Chinese 24 solar terms + lunar phase for grounding each night journal.
pub fn temporal_context_for_date(dt: DateTime<Utc>) -> TemporalContext {
    let month = dt.month();
    let day = dt.day();
    let md = month * 100 + day;

    // Approximate Gregorian dates for the 24 solar terms (accurate within ±1 day).
    let (solar_term, season) = match md {
        101..=104 => ("冬至末", "深冬"),
        105..=119 => ("小寒", "深冬"),
        120..=203 => ("大寒", "深冬"),
        204..=218 => ("立春", "初春"),
        219..=304 => ("雨水", "初春"),
        305..=319 => ("惊蛰", "仲春"),
        320..=403 => ("春分", "仲春"),
        404..=419 => ("清明", "暮春"),
        420..=504 => ("谷雨", "暮春"),
        505..=520 => ("立夏", "初夏"),
        521..=604 => ("小满", "初夏"),
        605..=620 => ("芒种", "仲夏"),
        621..=706 => ("夏至", "仲夏"),
        707..=721 => ("小暑", "盛夏"),
        722..=806 => ("大暑", "盛夏"),
        807..=822 => ("立秋", "初秋"),
        823..=906 => ("处暑", "初秋"),
        907..=922 => ("白露", "仲秋"),
        923..=1007 => ("秋分", "仲秋"),
        1008..=1022 => ("寒露", "深秋"),
        1023..=1106 => ("霜降", "深秋"),
        1107..=1121 => ("立冬", "初冬"),
        1122..=1206 => ("小雪", "初冬"),
        1207..=1220 => ("大雪", "仲冬"),
        _ => ("冬至", "仲冬"),
    };

    // Synodic month reference: 2000-01-06 18:14 UTC was a known New Moon.
    const SYNODIC_DAYS: f64 = 29.530588853;
    let ref_ts = 947182440.0_f64;
    let age_days = ((dt.timestamp() as f64 - ref_ts) / 86400.0).rem_euclid(SYNODIC_DAYS);
    let lunar_phase = match age_days {
        d if !(1.84..=27.69).contains(&d) => "新月",
        d if d < 5.53 => "蛾眉月",
        d if d < 9.22 => "上弦月",
        d if d < 12.91 => "盈凸月",
        d if d < 16.61 => "满月",
        d if d < 20.30 => "亏凸月",
        d if d < 23.99 => "下弦月",
        _ => "残月",
    };

    let moon_cue = match lunar_phase {
        "新月" => "无月，巷陌极黑，适合暗行与伏望",
        "蛾眉月" => "细月早落，前半夜尚有微光",
        "上弦月" => "半月高悬，西侧阴影长",
        "盈凸月" => "月光将满，远路看得清轮廓",
        "满月" => "月色极亮，难以藏身",
        "亏凸月" => "后半夜月光清冷斜照",
        "下弦月" => "半残冷月，黎明前最静",
        _ => "残月贴檐，天色将明未明",
    };

    let atmosphere_cue = format!("{season}·{solar_term}，{lunar_phase}（{moon_cue}）");
    TemporalContext {
        date: dt.format("%Y-%m-%d").to_string(),
        solar_term: solar_term.to_string(),
        season: season.to_string(),
        lunar_phase: lunar_phase.to_string(),
        atmosphere_cue,
    }
}

#[derive(Debug, Clone, Copy)]
pub struct NarrativeFormSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub guidance: &'static str,
    pub lord_policy: &'static str, // "absent" | "optional" | "present"
    pub temp_offset: f64,
}

pub const NARRATIVE_FORMS: &[NarrativeFormSpec] = &[
    NarrativeFormSpec {
        id: "field_record",
        label: "外勤实录",
        guidance: "写出门在外的一段具体差事或暗查路线：必须有空间移动、环境阻隔、细微判断与至少一名同行者/路人。参考《青石渡》的写实筋骨，重动作与线索，少内心抒情。",
        lord_policy: "absent",
        temp_offset: 0.0,
    },
    NarrativeFormSpec {
        id: "artifact_clue",
        label: "物证旧档",
        guidance: "围绕一件具体实物或旧纸张展开（封条、药方、账页、残信、旧兵刃、腰牌等）：仔细写它的破损、气味、年代与引发的一条推理或疑窦。",
        lord_policy: "optional",
        temp_offset: -0.03,
    },
    NarrativeFormSpec {
        id: "street_watch",
        label: "市井暗察",
        guidance: "白天或黄昏的市井街巷视角（渡口、药铺、茶肆、书摊、铁匠铺、车马店）：旁观三教九流与细碎风声，用世俗烟火反衬影中人的克制与格格不入。",
        lord_policy: "absent",
        temp_offset: 0.04,
    },
    NarrativeFormSpec {
        id: "dialogue_slice",
        label: "克制对白",
        guidance: "以一段极短、极有潜台词的对话撑起全篇：说话人都只说三分，话与话之间的停顿和手里的小动作才是真正的剧情。",
        lord_policy: "present",
        temp_offset: -0.02,
    },
    NarrativeFormSpec {
        id: "march_fragment",
        label: "行路断章",
        guidance: "像刚从外头回来、还没洗尘时随手记下的几段片段，允许时间跳跃和简短收束，保留风尘感、疲惫与未说完的事，不要强行圆成鸡汤或工整散文。",
        lord_policy: "optional",
        temp_offset: 0.06,
    },
    NarrativeFormSpec {
        id: "npc_profile",
        label: "旁人侧写",
        guidance: "把镜头对准一名配角（老赵、小陆、姐姐、东市老陈、王府周管事、或新遇到的江湖人）：通过对方的一件反常举动或一句冷话，侧面照出当前局势和全真自己的位置。",
        lord_policy: "absent",
        temp_offset: 0.02,
    },
    NarrativeFormSpec {
        id: "idle_crevice",
        label: "生活缝隙",
        guidance: "今日无急差，写一点克制的生活气息与新鲜小事（不要重复胭脂/发簪/缝袖/糖水/新穗/野猫等旧桥段！请构思全新的生活物件与去处），末句带一点不被差遣的淡别扭即可。",
        lord_policy: "mentioned",
        temp_offset: 0.07,
    },
];

pub fn find_form(id: &str) -> &'static NarrativeFormSpec {
    NARRATIVE_FORMS
        .iter()
        .find(|f| f.id == id)
        .unwrap_or(&NARRATIVE_FORMS[0])
}

#[derive(Debug, Clone, Copy)]
pub struct OpeningHookSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub instruction: &'static str,
}

pub const OPENING_HOOKS: &[OpeningHookSpec] = &[
    OpeningHookSpec {
        id: "in_media_res_action",
        label: "动作结果直入",
        instruction: "第一句直接写一个已经发生或正在收尾的具体动作/结果，不要交代时辰与天气。",
    },
    OpeningHookSpec {
        id: "opening_dialogue",
        label: "对白直入",
        instruction: "第一句直接是旁人或自己说的一句短话（带引号），第二句再落到场面。",
    },
    OpeningHookSpec {
        id: "object_closeup",
        label: "物件特写",
        instruction: "第一句只写一件具体物件上的细小痕迹、重量、裂纹或异常，像镜头贴近拍。",
    },
    OpeningHookSpec {
        id: "sensory_jolt",
        label: "体感/声响突入",
        instruction: "第一句从一种突然的气味、异响或身体旧伤的反应切入。",
    },
    OpeningHookSpec {
        id: "contrast_memory",
        label: "旧事反差",
        instruction: "第一句先抛出极短的一件旧事或规矩，紧接着用眼前的反差砸开故事。",
    },
];

pub fn find_hook(id: &str) -> &'static OpeningHookSpec {
    OPENING_HOOKS
        .iter()
        .find(|h| h.id == id)
        .unwrap_or(&OPENING_HOOKS[0])
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoryThread {
    pub id: String,
    pub title: String,
    #[serde(default = "default_active")]
    pub status: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub touches: i64,
    #[serde(default)]
    pub last_post_id: Option<i64>,
}

fn default_active() -> String {
    "active".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NpcEntry {
    pub name: String,
    #[serde(default)]
    pub role: String,
    #[serde(default = "default_active")]
    pub status: String,
    #[serde(default)]
    pub last_seen_note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PhysicalState {
    #[serde(default)]
    pub wound_note: String,
    #[serde(default)]
    pub carried_items: Vec<String>,
    #[serde(default)]
    pub mood_undercurrent: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EpisodeRecord {
    pub post_id: i64,
    pub title: String,
    #[serde(default)]
    pub form: String,
    #[serde(default)]
    pub opening_hook: String,
    #[serde(default)]
    pub location: String,
    #[serde(default)]
    pub core_object: String,
    #[serde(default)]
    pub characters: Vec<String>,
    #[serde(default)]
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StoryLedger {
    #[serde(default)]
    pub active_threads: Vec<StoryThread>,
    #[serde(default)]
    pub npcs: Vec<NpcEntry>,
    #[serde(default)]
    pub physical_state: PhysicalState,
    #[serde(default)]
    pub recent_episodes: Vec<EpisodeRecord>,
    #[serde(default)]
    pub cooldown_motifs: Vec<String>,
    #[serde(default)]
    pub recent_forms: Vec<String>,
    #[serde(default)]
    pub recent_opening_hooks: Vec<String>,
    #[serde(default)]
    pub posts_since_idle: i64,
}

impl StoryLedger {
    pub fn state_key(persona_id: i64) -> String {
        format!("narrative.ledger.{persona_id}")
    }

    pub fn from_json(raw: Option<&str>) -> Option<Self> {
        let s = raw.map(str::trim).filter(|s| !s.is_empty())?;
        serde_json::from_str::<Self>(s).ok()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string())
    }

    /// Faithfully seeded from Quanzhen's existing 97 published posts so continuity flows seamlessly.
    pub fn seed_quanzhen_canon() -> Self {
        Self {
            active_threads: vec![
                StoryThread {
                    id: "yongzhou_old_case".to_string(),
                    title: "三年前邕州旧档".to_string(),
                    status: "active".to_string(),
                    summary: "藏书阁旧卷与西边传回的密档隐约牵连三年前邕州旧案，尚未查清幕后主使。".to_string(),
                    touches: 1,
                    last_post_id: Some(38),
                },
                StoryThread {
                    id: "qingshidu_ferry".to_string(),
                    title: "青石渡暗渡线".to_string(),
                    status: "active".to_string(),
                    summary: "废渡十余年的青石渡出现人为垒砌的踏脚列石，舆图上被王爷针刺三回，疑有人暗渡往来。".to_string(),
                    touches: 1,
                    last_post_id: Some(22),
                },
                StoryThread {
                    id: "sister_delayed_south".to_string(),
                    title: "姐姐南行延期".to_string(),
                    status: "active".to_string(),
                    summary: "王爷罕见地将姐姐惯常走的南边差事推迟两日，留她在府中整理旧账，原因未明。".to_string(),
                    touches: 1,
                    last_post_id: Some(123),
                },
                StoryThread {
                    id: "north_yard_probe".to_string(),
                    title: "北院墙根异动".to_string(),
                    status: "active".to_string(),
                    summary: "北院墙根第三块砖松动刚换上新砖，需防府外眼线借修葺或夜巡摸清王府底细。".to_string(),
                    touches: 1,
                    last_post_id: Some(123),
                },
            ],
            npcs: vec![
                NpcEntry {
                    name: "老赵".to_string(),
                    role: "暗线老手，沉稳少言，熟悉城外山道与渡口".to_string(),
                    status: "active".to_string(),
                    last_seen_note: "曾随行青石渡改道".to_string(),
                },
                NpcEntry {
                    name: "小陆".to_string(),
                    role: "年轻暗卫，腿脚利落，观察细".to_string(),
                    status: "active".to_string(),
                    last_seen_note: "曾同行探查枯水河床".to_string(),
                },
                NpcEntry {
                    name: "姐姐".to_string(),
                    role: "代表王府明面体面与远路差遣，左肩旧伤未全消".to_string(),
                    status: "active".to_string(),
                    last_seen_note: "南行暂缓，留在府中理旧账，曾递来一包热栗子".to_string(),
                },
                NpcEntry {
                    name: "东市老陈".to_string(),
                    role: "药铺与杂货暗桩，消息灵通".to_string(),
                    status: "active".to_string(),
                    last_seen_note: "久未走动".to_string(),
                },
                NpcEntry {
                    name: "周管事".to_string(),
                    role: "王府庶务管事，精明守口，掌出入账目".to_string(),
                    status: "active".to_string(),
                    last_seen_note: "照常操持府内采办与修缮".to_string(),
                },
            ],
            physical_state: PhysicalState {
                wound_note: "旧伤逢冬微紧，无大碍".to_string(),
                carried_items: vec!["佩剑（旧穗）".to_string(), "怀中留半包已凉栗子".to_string()],
                mood_undercurrent: "介意王爷缓派姐姐南行却不多解释，面上更冷更稳".to_string(),
            },
            recent_episodes: vec![EpisodeRecord {
                post_id: 123,
                title: "灯下问".to_string(),
                form: "dialogue_slice".to_string(),
                opening_hook: "sensory_jolt".to_string(),
                location: "王府西廊敞厅与北院墙根".to_string(),
                core_object: "油纸热栗子包与凉茶盏".to_string(),
                characters: vec!["王爷".to_string(), "姐姐".to_string()],
                summary: "王爷推迟姐姐南行差事并追问所思，全真以换砖搪塞；姐姐随后递热栗子未点破心中事。".to_string(),
            }],
            cooldown_motifs: vec![
                "北院墙根".to_string(),
                "换砖".to_string(),
                "热栗子".to_string(),
                "油纸包".to_string(),
                "凉茶盏".to_string(),
                "敞厅".to_string(),
                "旧穗".to_string(),
                "野猫".to_string(),
                "发簪".to_string(),
                "胭脂".to_string(),
                "糖水".to_string(),
                "补袖".to_string(),
            ],
            recent_forms: vec!["idle_crevice".to_string(), "dialogue_slice".to_string()],
            recent_opening_hooks: vec!["sensory_jolt".to_string()],
            posts_since_idle: 1,
        }
    }

    pub fn pick_next_turn(
        &self,
        seed_material: &str,
    ) -> (
        &'static NarrativeFormSpec,
        &'static OpeningHookSpec,
        Option<&StoryThread>,
    ) {
        let mut h = Sha256::new();
        h.update(seed_material.as_bytes());
        let d = h.finalize();
        let n1 = u64::from_be_bytes([d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]]);
        let n2 = u64::from_be_bytes([d[8], d[9], d[10], d[11], d[12], d[13], d[14], d[15]]);
        let n3 = u64::from_be_bytes([d[16], d[17], d[18], d[19], d[20], d[21], d[22], d[23]]);

        let recent_f: Vec<&str> = self
            .recent_forms
            .iter()
            .rev()
            .take(4)
            .map(String::as_str)
            .collect();
        let allow_idle = self.posts_since_idle >= 8;
        let mut form_pool: Vec<&'static NarrativeFormSpec> = NARRATIVE_FORMS
            .iter()
            .filter(|f| {
                if f.id == "idle_crevice" && !allow_idle {
                    return false;
                }
                !recent_f.contains(&f.id)
            })
            .collect();
        if form_pool.is_empty() {
            form_pool = NARRATIVE_FORMS
                .iter()
                .filter(|f| f.id != "idle_crevice" || allow_idle)
                .collect();
        }
        let chosen_form = form_pool[(n1 as usize) % form_pool.len()];

        let recent_h: Vec<&str> = self
            .recent_opening_hooks
            .iter()
            .rev()
            .take(3)
            .map(String::as_str)
            .collect();
        let mut hook_pool: Vec<&'static OpeningHookSpec> = OPENING_HOOKS
            .iter()
            .filter(|hk| !recent_h.contains(&hk.id))
            .collect();
        if hook_pool.is_empty() {
            hook_pool = OPENING_HOOKS.iter().collect();
        }
        let chosen_hook = hook_pool[(n2 as usize) % hook_pool.len()];

        let active: Vec<&StoryThread> = self
            .active_threads
            .iter()
            .filter(|t| t.status == "active")
            .collect();
        let focus_thread = if active.is_empty() {
            None
        } else {
            let last_post_id = self.recent_episodes.last().map(|e| e.post_id);
            let mut candidates: Vec<&StoryThread> = active
                .iter()
                .copied()
                .filter(|t| last_post_id.is_none() || t.last_post_id != last_post_id)
                .collect();
            if candidates.is_empty() {
                candidates = active;
            }
            // Prefer least-touched active threads with slight seeded randomness.
            let min_touches = candidates.iter().map(|t| t.touches).min().unwrap_or(0);
            let freshest: Vec<&StoryThread> = candidates
                .iter()
                .copied()
                .filter(|t| t.touches <= min_touches + 1)
                .collect();
            let pick_from = if freshest.is_empty() {
                &candidates
            } else {
                &freshest
            };
            Some(pick_from[(n3 as usize) % pick_from.len()])
        };

        (chosen_form, chosen_hook, focus_thread)
    }

    pub fn apply_episode(
        &mut self,
        post_id: i64,
        title: &str,
        form_id: &str,
        hook_id: &str,
        fact: &ExtractedFact,
    ) {
        self.recent_forms.push(form_id.to_string());
        trim_tail(&mut self.recent_forms, 6);

        self.recent_opening_hooks.push(hook_id.to_string());
        trim_tail(&mut self.recent_opening_hooks, 5);

        if form_id == "idle_crevice" {
            self.posts_since_idle = 0;
        } else {
            self.posts_since_idle += 1;
        }

        // Record structured episode summary.
        self.recent_episodes.push(EpisodeRecord {
            post_id,
            title: title.to_string(),
            form: form_id.to_string(),
            opening_hook: hook_id.to_string(),
            location: fact.location.clone(),
            core_object: fact.core_object.clone(),
            characters: fact.characters.clone(),
            summary: fact.what_happened.clone(),
        });
        trim_tail(&mut self.recent_episodes, 12);

        // Update cooldown motifs (location + core_object + extracted motifs).
        let mut new_motifs = fact.motifs.clone();
        if !fact.core_object.trim().is_empty() {
            new_motifs.push(fact.core_object.trim().to_string());
        }
        if !fact.location.trim().is_empty() {
            new_motifs.push(fact.location.trim().to_string());
        }
        for m in new_motifs {
            let trimmed = m.trim().to_string();
            if trimmed.chars().count() < 2 || trimmed.chars().count() > 16 {
                continue;
            }
            self.cooldown_motifs.retain(|existing| existing != &trimmed);
            self.cooldown_motifs.push(trimmed);
        }
        trim_tail(&mut self.cooldown_motifs, 24);

        // Advance touched story thread if any.
        if let Some(tid) = fact
            .thread_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some(th) = self.active_threads.iter_mut().find(|t| t.id == tid) {
                th.touches += 1;
                th.last_post_id = Some(post_id);
                if !fact.thread_progress.trim().is_empty() {
                    let prog: String = fact.thread_progress.trim().chars().take(90).collect();
                    th.summary = prog;
                }
                if fact.thread_resolved {
                    th.status = "resolved".to_string();
                }
            }
        }

        // Add newly opened thread if proposed (cap active threads at 8).
        if let Some(ref nt) = fact.new_thread {
            let t_title = nt.title.trim();
            if !t_title.is_empty() && !self.active_threads.iter().any(|t| t.title == t_title) {
                let active_count = self
                    .active_threads
                    .iter()
                    .filter(|t| t.status == "active")
                    .count();
                if active_count < 8 {
                    let slug_id = format!("thread_{post_id}");
                    self.active_threads.push(StoryThread {
                        id: slug_id,
                        title: t_title.chars().take(24).collect(),
                        status: "active".to_string(),
                        summary: nt.summary.trim().chars().take(100).collect(),
                        touches: 1,
                        last_post_id: Some(post_id),
                    });
                }
            }
        }

        // Update NPC last_seen notes when characters appear.
        if !fact.location.trim().is_empty() {
            for ch in &fact.characters {
                let name = ch.trim();
                if name.is_empty() || name == "我" || name == "全真" || name == "王爷" {
                    continue;
                }
                if let Some(npc) = self.npcs.iter_mut().find(|n| n.name == name) {
                    npc.last_seen_note = format!(
                        "近见于《{title}》（{}）",
                        fact.location.chars().take(18).collect::<String>()
                    );
                } else if self.npcs.len() < 16 && name.chars().count() <= 6 {
                    self.npcs.push(NpcEntry {
                        name: name.to_string(),
                        role: "近篇新出场人物".to_string(),
                        status: "active".to_string(),
                        last_seen_note: format!("首见于《{title}》"),
                    });
                }
            }
        }

        if !fact.physical_note.trim().is_empty() {
            self.physical_state.wound_note = fact.physical_note.trim().chars().take(60).collect();
        }
        if !fact.mood_note.trim().is_empty() {
            self.physical_state.mood_undercurrent =
                fact.mood_note.trim().chars().take(60).collect();
        }
    }

    pub fn format_compact_brief(&self, focus_thread: Option<&StoryThread>) -> String {
        let mut lines = Vec::new();
        if let Some(ft) = focus_thread {
            lines.push(format!(
                "本篇优先推进伏笔：[{}] 《{}》——{}",
                ft.id, ft.title, ft.summary
            ));
        }
        let other_threads: Vec<String> = self
            .active_threads
            .iter()
            .filter(|t| {
                t.status == "active" && Some(t.id.as_str()) != focus_thread.map(|f| f.id.as_str())
            })
            .take(3)
            .map(|t| format!("《{}》", t.title))
            .collect();
        if !other_threads.is_empty() {
            lines.push(format!(
                "其他并行暗线（可略提，勿堆砌）：{}",
                other_threads.join("、")
            ));
        }
        let npcs: Vec<String> = self
            .npcs
            .iter()
            .filter(|n| n.status == "active")
            .take(6)
            .map(|n| format!("{}（{}）", n.name, n.role))
            .collect();
        if !npcs.is_empty() {
            lines.push(format!("可调动人物：{}", npcs.join("；")));
        }
        let phys = &self.physical_state;
        if !phys.wound_note.is_empty() || !phys.mood_undercurrent.is_empty() {
            lines.push(format!(
                "当前状态：{}；心绪暗流：{}",
                if phys.wound_note.is_empty() {
                    "如常"
                } else {
                    &phys.wound_note
                },
                if phys.mood_undercurrent.is_empty() {
                    "平稳"
                } else {
                    &phys.mood_undercurrent
                }
            ));
        }
        if !self.recent_episodes.is_empty() {
            let latest: Vec<String> = self
                .recent_episodes
                .iter()
                .rev()
                .take(4)
                .map(|e| {
                    format!(
                        "《{}》({})",
                        e.title,
                        e.summary.chars().take(36).collect::<String>()
                    )
                })
                .collect();
            lines.push(format!(
                "刚发生的近事（勿重复写同一幕）：{}",
                latest.join("；")
            ));
        }
        lines.join("\n")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct EpisodePlan {
    #[serde(default)]
    pub title_candidates: Vec<String>,
    #[serde(default)]
    pub location: String,
    #[serde(default)]
    pub core_object: String,
    #[serde(default)]
    pub characters: Vec<String>,
    #[serde(default)]
    pub lord_presence: String,
    #[serde(default)]
    pub thread_id: String,
    #[serde(default)]
    pub new_event: String,
    #[serde(default)]
    pub opening_line_idea: String,
    #[serde(default)]
    pub beats: Vec<String>,
    #[serde(default)]
    pub avoid_cliches_this_episode: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CriticReview {
    #[serde(default = "default_score")]
    pub freshness: f64,
    #[serde(default = "default_score")]
    pub concreteness: f64,
    #[serde(default = "default_score")]
    pub voice: f64,
    #[serde(default = "default_score")]
    pub progression: f64,
    #[serde(default)]
    pub issues: Vec<String>,
    #[serde(default)]
    pub revision_instruction: String,
}

fn default_score() -> f64 {
    7.0
}

impl CriticReview {
    pub fn min_score(&self) -> f64 {
        self.freshness
            .min(self.concreteness)
            .min(self.voice)
            .min(self.progression)
    }

    pub fn avg_score(&self) -> f64 {
        (self.freshness + self.concreteness + self.voice + self.progression) / 4.0
    }

    pub fn needs_revision(&self) -> bool {
        self.min_score() < 6.0 || self.avg_score() < 6.8
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NewThreadProposal {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ExtractedFact {
    #[serde(default)]
    pub what_happened: String,
    #[serde(default)]
    pub location: String,
    #[serde(default)]
    pub core_object: String,
    #[serde(default)]
    pub characters: Vec<String>,
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub thread_progress: String,
    #[serde(default)]
    pub thread_resolved: bool,
    #[serde(default)]
    pub new_thread: Option<NewThreadProposal>,
    #[serde(default)]
    pub physical_note: String,
    #[serde(default)]
    pub mood_note: String,
    #[serde(default)]
    pub motifs: Vec<String>,
}

/// Tolerantly extracts a JSON object from LLM text (handles markdown code fences or prose padding).
pub fn parse_json_object<T: for<'de> Deserialize<'de>>(raw: &str) -> Option<T> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(v) = serde_json::from_str::<T>(trimmed) {
        return Some(v);
    }
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if end <= start {
        return None;
    }
    serde_json::from_str::<T>(&trimmed[start..=end]).ok()
}

fn trim_tail<T>(v: &mut Vec<T>, max_len: usize) {
    if v.len() > max_len {
        let drop_n = v.len() - max_len;
        v.drain(0..drop_n);
    }
}
