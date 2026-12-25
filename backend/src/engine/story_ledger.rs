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
    pub lord_policy: &'static str, // "absent" | "optional" | "present" | "mentioned"
    pub temp_offset: f64,
    pub min_chars: usize,
    pub max_chars: usize,
    pub target_hint: &'static str,
}

/// Seven diary micro-forms with natural length breathing room (220 chars -> 3,400 chars).
pub const NARRATIVE_FORMS: &[NarrativeFormSpec] = &[
    NarrativeFormSpec {
        id: "urgent_fragment",
        label: "急夜残札",
        guidance: "刚从雨夜、急差或险处脱身，灯油将尽，仓促记下数行防止忘却：短句残行、几乎零抒情，把最扎眼的一件异常与身体冷意留下即可。",
        lord_policy: "absent",
        temp_offset: 0.05,
        min_chars: 220,
        max_chars: 720,
        target_hint: "260–460 字",
    },
    NarrativeFormSpec {
        id: "night_journal",
        label: "常态夜记",
        guidance: "经典全真夜记：写出门查访或府内外一段具体事件，有空间移动、具体物件、人物停顿与留白余味，不喊口号不总结。",
        lord_policy: "optional",
        temp_offset: 0.0,
        min_chars: 750,
        max_chars: 1650,
        target_hint: "850–1300 字",
    },
    NarrativeFormSpec {
        id: "dossier_notes",
        label: "勘验簿页",
        guidance: "前半段极冷，像查案暗簿一样分条列明时辰、物证、口供破绽或脚印尺寸（可使用简短列表）；空一行后，末两三句才极轻地漏出一丝私人判断或烦闷。",
        lord_policy: "absent",
        temp_offset: -0.04,
        min_chars: 450,
        max_chars: 1200,
        target_hint: "520–850 字",
    },
    NarrativeFormSpec {
        id: "copied_insert",
        label: "夹页誊抄",
        guidance: "在日记本里用 Markdown 引用块 `> ` 原样誊抄一段截获的密信、残账、当票或他人的短笺（允许引用块里出现他人口吻及“你”），引用结束后另起段落写全真极冷、克制的三两句私批。",
        lord_policy: "optional",
        temp_offset: 0.02,
        min_chars: 500,
        max_chars: 1300,
        target_hint: "600–950 字",
    },
    NarrativeFormSpec {
        id: "quiet_night",
        label: "无事清夜",
        guidance: "刻意不推进任何阴谋主线，给长线连载留出气口：写磨刀、听雨、巷口收摊、补旧器物等寻常小事，严禁重复胭脂/发簪/缝袖/糖水/新穗/野猫等旧桥段，末句带一点极淡的自嘲或闲愁。",
        lord_policy: "mentioned",
        temp_offset: 0.07,
        min_chars: 380,
        max_chars: 1050,
        target_hint: "450–750 字",
    },
    NarrativeFormSpec {
        id: "dream_shard",
        label: "惊梦碎笔",
        guidance: "半夜惊醒，意识尚半浮半沉时匆匆记下的残梦：只抓一两帧童年学艺、邕州火光、渡口大雾或姐姐背影的碎意象，不要解释象征意义，写完即吹灯。",
        lord_policy: "absent",
        temp_offset: 0.08,
        min_chars: 280,
        max_chars: 850,
        target_hint: "350–620 字",
    },
    NarrativeFormSpec {
        id: "volume_climax",
        label: "卷末长夜",
        guidance: "一卷收束的暴风雨长夜：把前十几篇埋下的物证、暗桩异动、认知错位与人物张力集中推向一次不可逆转的局面转折。仍守第一人称克制声口，但允许写透、铺足细节与人物交锋。",
        lord_policy: "present",
        temp_offset: 0.0,
        min_chars: 1350,
        max_chars: 3400,
        target_hint: "1650–2400 字",
    },
];

pub fn find_form(id: &str) -> &'static NarrativeFormSpec {
    // Backwards-compatible mapping from v2.1 form IDs.
    let canonical = match id {
        "field_record" | "npc_profile" | "street_watch" => "night_journal",
        "artifact_clue" => "dossier_notes",
        "dialogue_slice" => "copied_insert",
        "march_fragment" => "urgent_fragment",
        "idle_crevice" => "quiet_night",
        other => other,
    };
    NARRATIVE_FORMS
        .iter()
        .find(|f| f.id == canonical)
        .unwrap_or(&NARRATIVE_FORMS[1])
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InventoryItem {
    pub name: String,
    #[serde(default)]
    pub condition: String,
    #[serde(default)]
    pub quantity: Option<i64>,
    #[serde(default)]
    pub origin_note: String,
    #[serde(default = "default_carried")]
    pub status: String, // carried | used | lost | given | damaged
}

fn default_carried() -> String {
    "carried".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BodyMark {
    pub area: String,
    pub detail: String,
    #[serde(default = "default_mild")]
    pub severity: String, // mild | healing | chronic
}

fn default_mild() -> String {
    "mild".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PhysicalState {
    #[serde(default)]
    pub wound_note: String,
    #[serde(default)]
    pub carried_items: Vec<String>,
    #[serde(default)]
    pub mood_undercurrent: String,
    #[serde(default)]
    pub inventory: Vec<InventoryItem>,
    #[serde(default)]
    pub body_marks: Vec<BodyMark>,
    #[serde(default)]
    pub purse_note: String,
    #[serde(default)]
    pub attire_note: String,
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
                carried_items: vec!["佩剑（旧穗）".to_string(), "半张邕州旧档残纸".to_string()],
                mood_undercurrent: "介意王爷缓派姐姐南行却不多解释，面上更冷更稳".to_string(),
                inventory: default_quanzhen_inventory(),
                body_marks: default_quanzhen_body_marks(),
                purse_note: "囊中散碎银二两许、几枚铜钱".to_string(),
                attire_note: "月白夹袄，袖口微磨，靴跟左偏".to_string(),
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

    pub fn ensure_v3_physical_seed(&mut self) {
        if self.physical_state.inventory.is_empty() {
            self.physical_state.inventory = default_quanzhen_inventory();
        }
        if self.physical_state.body_marks.is_empty() {
            self.physical_state.body_marks = default_quanzhen_body_marks();
        }
        if self.physical_state.purse_note.trim().is_empty() {
            self.physical_state.purse_note = "囊中散碎银二两许、几枚铜钱".to_string();
        }
        if self.physical_state.attire_note.trim().is_empty() {
            self.physical_state.attire_note = "月白夹袄，靴跟左偏".to_string();
        }
    }

    pub fn pick_next_turn_v3(
        &self,
        seed_material: &str,
        force_volume_climax: bool,
        allow_dream_shard: bool,
        prefer_urgent: bool,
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

        let chosen_form = if force_volume_climax {
            find_form("volume_climax")
        } else if allow_dream_shard && (n1 % 5 == 0) {
            find_form("dream_shard")
        } else if prefer_urgent
            && !self
                .recent_forms
                .last()
                .map(|s| s == "urgent_fragment")
                .unwrap_or(false)
        {
            find_form("urgent_fragment")
        } else {
            let recent_f: Vec<&str> = self
                .recent_forms
                .iter()
                .rev()
                .take(3)
                .map(|s| find_form(s).id)
                .collect();
            let allow_quiet = self.posts_since_idle >= 6;
            let mut pool: Vec<&'static NarrativeFormSpec> = NARRATIVE_FORMS
                .iter()
                .filter(|f| {
                    if matches!(f.id, "volume_climax" | "dream_shard") {
                        return false;
                    }
                    if f.id == "quiet_night" && !allow_quiet {
                        return false;
                    }
                    !recent_f.contains(&f.id)
                })
                .collect();
            if pool.is_empty() {
                pool = NARRATIVE_FORMS
                    .iter()
                    .filter(|f| !matches!(f.id, "volume_climax" | "dream_shard"))
                    .collect();
            }
            pool[(n1 as usize) % pool.len()]
        };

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
        let focus_thread = if chosen_form.id == "quiet_night" || active.is_empty() {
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

    pub fn pick_next_turn(
        &self,
        seed_material: &str,
    ) -> (
        &'static NarrativeFormSpec,
        &'static OpeningHookSpec,
        Option<&StoryThread>,
    ) {
        self.pick_next_turn_v3(seed_material, false, false, false)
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

        if form_id == "idle_crevice" || form_id == "quiet_night" {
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

        // Update NPC last_seen notes when characters appear (dedup aliases like 东市老陈/老陈, 姐姐/姐姐（信中）).
        if !fact.location.trim().is_empty() {
            for ch in &fact.characters {
                let norm = normalize_npc_name(ch);
                if norm.is_empty() || norm == "我" || norm == "全真" || norm == "王爷" {
                    continue;
                }
                if let Some(npc) = self
                    .npcs
                    .iter_mut()
                    .find(|n| npc_names_match(&n.name, &norm))
                {
                    npc.last_seen_note = format!(
                        "近见于《{title}》（{}）",
                        fact.location.chars().take(18).collect::<String>()
                    );
                } else if self.npcs.len() < 16 && norm.chars().count() <= 6 {
                    self.npcs.push(NpcEntry {
                        name: norm,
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
        if !fact.wound_change.trim().is_empty() {
            let w_raw = fact.wound_change.trim();
            if !is_third_party_wound(w_raw) {
                let w: String = w_raw.chars().take(60).collect();
                self.physical_state.wound_note = w.clone();
                if w.contains("左肩") || w.contains("肩") {
                    if let Some(shoulder) = self
                        .physical_state
                        .body_marks
                        .iter_mut()
                        .find(|m| m.area.contains("肩"))
                    {
                        shoulder.detail = w;
                    } else if self.physical_state.body_marks.len() < 4 {
                        self.physical_state.body_marks.push(BodyMark {
                            area: "左肩旧冻伤".to_string(),
                            detail: w,
                            severity: "chronic".to_string(),
                        });
                    }
                } else if let Some(recent) = self
                    .physical_state
                    .body_marks
                    .iter_mut()
                    .find(|m| m.area == "近伤")
                {
                    recent.detail = w;
                } else if self.physical_state.body_marks.len() < 4 {
                    self.physical_state.body_marks.push(BodyMark {
                        area: "近伤".to_string(),
                        detail: w,
                        severity: "healing".to_string(),
                    });
                } else if let Some(last) = self.physical_state.body_marks.last_mut() {
                    last.detail = w;
                }
            }
        }
        if !fact.mood_note.trim().is_empty() {
            self.physical_state.mood_undercurrent =
                fact.mood_note.trim().chars().take(60).collect();
        }
        // Apply inventory changes with portable-fixture filter, stem dedup, pruning, and hard cap of 10.
        for ch in &fact.inventory_changes {
            let name = ch.item_name.trim();
            if name.is_empty() {
                continue;
            }
            let stem = normalize_item_stem(name);
            let match_pos = self.physical_state.inventory.iter().position(|i| {
                let istem = normalize_item_stem(&i.name);
                i.name == name
                    || (!stem.is_empty() && stem == istem)
                    || (stem.chars().count() >= 2
                        && (istem.contains(&stem) || stem.contains(&istem)))
            });
            match ch.action.trim() {
                "add" => {
                    if is_non_portable_fixture(name, &ch.detail) {
                        continue;
                    }
                    if let Some(pos) = match_pos {
                        let existing = &mut self.physical_state.inventory[pos];
                        existing.status = "carried".to_string();
                        if !ch.detail.trim().is_empty() {
                            existing.condition = ch.detail.trim().chars().take(36).collect();
                        }
                        if let Some(q) = existing.quantity.as_mut() {
                            *q += 1;
                        }
                    } else {
                        self.physical_state.inventory.push(InventoryItem {
                            name: name.chars().take(24).collect(),
                            condition: ch.detail.trim().chars().take(36).collect(),
                            quantity: None,
                            origin_note: format!("得于《{title}》"),
                            status: "carried".to_string(),
                        });
                    }
                }
                "use" => {
                    if let Some(pos) = match_pos {
                        let existing = &mut self.physical_state.inventory[pos];
                        if let Some(q) = existing.quantity.as_mut() {
                            *q = (*q - 1).max(0);
                            if *q == 0 {
                                existing.status = "used".to_string();
                            }
                        } else {
                            existing.status = "used".to_string();
                        }
                    }
                }
                "lose" | "give" | "damage" => {
                    if let Some(pos) = match_pos {
                        let existing = &mut self.physical_state.inventory[pos];
                        existing.status = match ch.action.trim() {
                            "lose" => "lost",
                            "give" => "given",
                            _ => "damaged",
                        }
                        .to_string();
                        if !ch.detail.trim().is_empty() {
                            existing.condition = ch.detail.trim().chars().take(36).collect();
                        }
                    }
                }
                _ => {}
            }
        }
        // Prune consumed, lost, given-away, zero-quantity, and non-portable items; enforce cap of 10.
        self.physical_state.inventory.retain(|item| {
            item.status == "carried"
                && item.quantity != Some(0)
                && !is_non_portable_fixture(&item.name, &item.condition)
        });
        enforce_inventory_cap(&mut self.physical_state.inventory, 10);
        // Keep concise legacy carried_items synced.
        self.physical_state.carried_items = self
            .physical_state
            .inventory
            .iter()
            .filter(|i| i.status == "carried")
            .take(8)
            .map(|i| i.name.clone())
            .collect();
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
        let carried: Vec<String> = phys
            .inventory
            .iter()
            .filter(|i| i.status == "carried" || i.status == "damaged")
            .take(6)
            .map(|i| {
                let qty = i.quantity.map(|q| format!("(余{q})")).unwrap_or_default();
                let cond = if i.condition.is_empty() {
                    String::new()
                } else {
                    format!("·{}", i.condition)
                };
                format!("{}{}{}", i.name, qty, cond)
            })
            .collect();
        if !carried.is_empty() {
            lines.push(format!(
                "随身物匣（不可凭空变出或忘掉）：{}",
                carried.join("；")
            ));
        }
        let marks: Vec<String> = phys
            .body_marks
            .iter()
            .take(4)
            .map(|m| format!("{}（{}）", m.area, m.detail))
            .collect();
        if !marks.is_empty() {
            lines.push(format!("身体印记：{}", marks.join("；")));
        }
        if !phys.purse_note.is_empty() || !phys.attire_note.is_empty() {
            lines.push(format!(
                "衣候银钱：{} / {}",
                if phys.attire_note.is_empty() {
                    "常服"
                } else {
                    &phys.attire_note
                },
                if phys.purse_note.is_empty() {
                    "银钱如常"
                } else {
                    &phys.purse_note
                }
            ));
        }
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
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub candidates: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub chosen_index: usize,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub title_candidates: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub location: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub core_object: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub characters: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub lord_presence: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub thread_id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub new_event: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub opening_line_idea: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub beats: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub avoid_cliches_this_episode: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub misdirection_hint: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub subtle_reader_tell: String,
    #[serde(default)]
    pub callback_fact_id: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub callback_old_quote: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub used_world_event_ids: Vec<i64>,
    #[serde(default)]
    pub clue_card_id: Option<String>,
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
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub issues: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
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
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub title: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct InventoryChange {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub action: String, // add | use | lose | damage | give
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub item_name: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BeliefClaim {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub subject: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub claim: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FactContradiction {
    #[serde(default, deserialize_with = "deserialize_flexible_i64")]
    pub fact_id: i64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub new_truth: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub marginalia_note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ExtractedFact {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub what_happened: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub location: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub core_object: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub characters: Vec<String>,
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub thread_progress: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub thread_resolved: bool,
    #[serde(default)]
    pub new_thread: Option<NewThreadProposal>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub physical_note: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub mood_note: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub wound_change: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub inventory_changes: Vec<InventoryChange>,
    #[serde(default)]
    pub new_belief_claim: Option<BeliefClaim>,
    #[serde(default)]
    pub contradicted_fact: Option<FactContradiction>,
    #[serde(default)]
    pub clue_card_id: Option<String>,
    #[serde(default)]
    pub clue_status: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub motifs: Vec<String>,
}

fn default_quanzhen_inventory() -> Vec<InventoryItem> {
    vec![
        InventoryItem {
            name: "断穗佩剑".to_string(),
            condition: "旧穗磨毛，锋刃常新".to_string(),
            quantity: None,
            origin_note: "常年随身".to_string(),
            status: "carried".to_string(),
        },
        InventoryItem {
            name: "半张邕州旧档残纸".to_string(),
            condition: "角边焦脆，折于油纸内".to_string(),
            quantity: None,
            origin_note: "得于青石渡废砖窑".to_string(),
            status: "carried".to_string(),
        },
        InventoryItem {
            name: "安神丸".to_string(),
            condition: "蜡封小丸，微苦".to_string(),
            quantity: Some(3),
            origin_note: "东市老陈所配".to_string(),
            status: "carried".to_string(),
        },
        InventoryItem {
            name: "靛蓝旧帕".to_string(),
            condition: "边角洗得发白".to_string(),
            quantity: None,
            origin_note: "姐姐早年所留".to_string(),
            status: "carried".to_string(),
        },
        InventoryItem {
            name: "半枚邕州火漆印".to_string(),
            condition: "缺左半角".to_string(),
            quantity: None,
            origin_note: "三年前旧事遗物".to_string(),
            status: "carried".to_string(),
        },
    ]
}

fn default_quanzhen_body_marks() -> Vec<BodyMark> {
    vec![
        BodyMark {
            area: "左肩旧冻伤".to_string(),
            detail: "阴雨或深冬微紧发酸".to_string(),
            severity: "chronic".to_string(),
        },
        BodyMark {
            area: "右掌薄茧".to_string(),
            detail: "常年握剑所致，虎口微粗".to_string(),
            severity: "chronic".to_string(),
        },
    ]
}

/// Maps explicit JSON `null` to `T::default()` so LLM outputs emitting `null` instead of `""`/`[]` still parse cleanly.
pub fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Parses an integer, numeric string (e.g. `"17"`), or `null` into `i64` (defaulting to `0`).
pub fn deserialize_flexible_i64<'de, D>(deserializer: D) -> Result<i64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let val = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(match val {
        Some(serde_json::Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(serde_json::Value::String(s)) => s.trim().parse::<i64>().unwrap_or(0),
        _ => 0,
    })
}

/// Tolerantly extracts a JSON object from LLM text (handles markdown fences, prose padding, and trailing commas).
pub fn parse_json_object<T: for<'de> Deserialize<'de>>(raw: &str) -> Option<T> {
    let mut cleaned = raw.trim().to_string();
    if cleaned.is_empty() {
        return None;
    }
    if cleaned.contains("```") {
        cleaned = cleaned
            .lines()
            .filter(|l| !l.trim_start().starts_with("```"))
            .collect::<Vec<_>>()
            .join("\n");
    }
    if let Ok(v) = serde_json::from_str::<T>(cleaned.trim()) {
        return Some(v);
    }
    let start = cleaned.find('{')?;
    let end = cleaned.rfind('}')?;
    if end <= start {
        return None;
    }
    let slice = &cleaned[start..=end];
    if let Ok(v) = serde_json::from_str::<T>(slice) {
        return Some(v);
    }
    // Strip trailing commas before `}` or `]` commonly produced by smaller LLMs.
    let re = regex::Regex::new(r",\s*([}\]])").ok()?;
    let fixed = re.replace_all(slice, "$1");
    serde_json::from_str::<T>(&fixed).ok()
}

const CORE_SEED_ITEMS: &[&str] = &["断穗佩剑", "半张邕州旧档残纸", "靛蓝旧帕", "半枚邕州火漆印"];

/// Strips parenthetical suffixes and trailing Chinese quantity counters (e.g. `安神丸三丸` -> `安神丸`).
pub fn normalize_item_stem(name: &str) -> String {
    let mut s = strip_parens(name);
    for suffix in [
        "一丸", "二丸", "两丸", "三丸", "四丸", "五丸", "数丸", "半瓶", "一瓶", "两瓶", "一包",
        "两包", "三包", "一张", "两张", "三张", "半张", "一粒", "两粒", "三粒", "七粒", "数粒",
    ] {
        if s.ends_with(suffix) && s.chars().count() > suffix.chars().count() + 1 {
            let new_len = s.len() - suffix.len();
            s.truncate(new_len);
            break;
        }
    }
    s.trim().to_string()
}

pub fn is_non_portable_fixture(name: &str, detail: &str) -> bool {
    const FIXTURES: &[&str] = &[
        "铁锅",
        "门板",
        "条案",
        "柜台",
        "马车",
        "拴马石",
        "水缸",
        "石碑",
        "木桌",
        "磨盘",
        "砖窑",
    ];
    if FIXTURES.iter().any(|f| name.contains(f)) {
        return true;
    }
    if name.trim() == "锅" || name.trim() == "灶" || name.trim() == "床" {
        return true;
    }
    const IMMOBILE_HINTS: &[&str] = &["置于披屋", "放在院中", "挂在檐下", "砌在", "钉死在"];
    IMMOBILE_HINTS.iter().any(|h| detail.contains(h))
}

fn enforce_inventory_cap(inv: &mut Vec<InventoryItem>, max_len: usize) {
    while inv.len() > max_len {
        if let Some(pos) = inv
            .iter()
            .position(|item| !CORE_SEED_ITEMS.iter().any(|c| *c == item.name))
        {
            inv.remove(pos);
        } else {
            inv.remove(0);
        }
    }
}

pub fn is_third_party_wound(wound: &str) -> bool {
    const OTHERS: &[&str] = &[
        "姐姐",
        "老赵",
        "老吴",
        "小陆",
        "王爷",
        "周管事",
        "老陈",
        "掌柜",
        "信使",
        "婆子",
        "伙计",
    ];
    OTHERS.iter().any(|p| wound.contains(p)) && !wound.contains('我') && !wound.contains("全真")
}

fn strip_parens(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut depth = 0usize;
    for ch in raw.trim().chars() {
        match ch {
            '（' | '(' => depth += 1,
            '）' | ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out.trim().to_string()
}

pub fn normalize_npc_name(raw: &str) -> String {
    strip_parens(raw)
}

pub fn npc_names_match(existing: &str, candidate: &str) -> bool {
    let e = normalize_npc_name(existing);
    let c = normalize_npc_name(candidate);
    if e.is_empty() || c.is_empty() {
        return false;
    }
    if e == c {
        return true;
    }
    let min_chars = e.chars().count().min(c.chars().count());
    min_chars >= 2 && (e.ends_with(&c) || c.ends_with(&e))
}

fn trim_tail<T>(v: &mut Vec<T>, max_len: usize) {
    if v.len() > max_len {
        let drop_n = v.len() - max_len;
        v.drain(0..drop_n);
    }
}
