use crate::utils::json_dumps;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

pub const DEFAULT_POSTS_PER_WORLD_YEAR: usize = 15;
pub const OPENING_FINGERPRINT_CHARS: usize = 40;
pub const RECENT_BUCKET_WINDOW: usize = 5;
pub const RECENT_TONE_WINDOW: usize = 7;
pub const EASTER_EGG_MIN_GAP: i64 = 8;
pub const EASTER_EGG_FORCE_GAP: i64 = 14;
pub const EASTER_EGG_CHANCE: f64 = 0.22;

pub const RELATION_TONES: &[&str] = &["主从", "守护", "占有", "暗火"];
pub const SCENE_BUCKETS: &[&str] = &["府内夜", "江湖路", "姐姐线", "密令", "白日闲笔", "闲笔彩蛋"];

pub struct WorldPhase {
    pub id: &'static str,
    pub name: &'static str,
    pub year_start: f64,
    pub year_end: f64,
    pub pressure: &'static str,
    pub diary_hints: &'static [&'static str],
}

pub const WORLD_PHASES: &[WorldPhase] = &[
    WorldPhase {
        id: "shadow_stable",
        name: "影中位稳",
        year_start: 0.0,
        year_end: 2.0,
        pressure: "你仍站在王爷半步之后，位置看似稳固。江湖表面平静，暗线只偶尔颤一下。姐姐多在外行走，回府是例外。你把偏爱误读为「差遣在影里」，日日守着。",
        diary_hints: &["一件小事里的规矩感", "一次未被点名的守候", "远方姐姐的消息只是一句"],
    },
    WorldPhase {
        id: "misread_deepens",
        name: "误解加深",
        year_start: 2.0,
        year_end: 4.0,
        pressure: "姐姐回府更勤或带功而归，名望与体面在灯下被说起。你仍不知王爷偏爱的真相，比较与不服在夜里变重，却不许失态。",
        diary_hints: &["一句淡比较", "被误读的安排", "压住的不服"],
    },
    WorldPhase {
        id: "shadow_tightens",
        name: "暗线收紧",
        year_start: 4.0,
        year_end: 6.0,
        pressure: "武林暗潮涌动：门派合纵、密令加重、有人试探王府虚实。你被派去脏活更多，旧伤与夜路叠在一起。一统江湖的传闻只在边角掠过，你不信大话，只信刀。",
        diary_hints: &["密令途中的疲惫", "府外眼线", "局势变紧而仍守规矩"],
    },
    WorldPhase {
        id: "favor_surfaces",
        name: "偏爱渐显",
        year_start: 6.0,
        year_end: 8.0,
        pressure: "王爷的偏爱开始有可感痕迹：一句多问、一次留人、一次把姐姐的差遣推远。你仍不敢认，只当是任务需要。姐姐察觉你的伤，却说不出口。",
        diary_hints: &["一次差点被看穿的温柔", "偏爱的误读", "姐姐欲言又止"],
    },
    WorldPhase {
        id: "year_of_choice",
        name: "抉择之年",
        year_start: 8.0,
        year_end: 10.0,
        pressure: "局势逼近分岔：护王爷、护暗线、还是与姐姐正面摊开命运的不公。一统武林不是口号，是有人想借刀、借名、借府。你仍不能撒娇哭喊，只能在夜记里写清自己的位置。",
        diary_hints: &["不得不选时的冷", "位份危机的一刺", "收束回守护"],
    },
];

pub struct EasterEgg {
    pub id: &'static str,
    pub title_hint: &'static str,
    pub scene: &'static [(&'static str, &'static str)],
    pub relation_tone: &'static str,
    pub beats: &'static [&'static str],
}

pub const EASTER_EGG_CATALOG: &[EasterEgg] = &[
    EasterEgg {
        id: "rouge_market",
        title_hint: "胭脂 / 水粉 / 粉铺",
        scene: &[
            ("时间", "午后"),
            ("地点", "城中胭脂铺或香粉摊"),
            ("天气", "晴暖"),
            ("方向", "今日无差遣，独自去采买喜欢的胭脂水粉；认真挑色、问价、藏进袖里，回府后既有一点隐秘的高兴，末尾却淡淡抱怨王爷居然不给自己安排任务"),
        ],
        relation_tone: "主从",
        beats: &[
            "写具体物件（色泽、瓷盒、纸包、指尖气味），不要空喊「开心」。",
            "收束必须落到一句克制的抱怨：虽有片刻轻快，却仍介意王爷今日不派事——像被闲置。",
            "禁止撒娇哭闹；高兴要藏着写，抱怨要淡、要有骨头。",
        ],
    },
    EasterEgg {
        id: "sweet_soup",
        title_hint: "糖水 / 糕点",
        scene: &[
            ("时间", "黄昏"),
            ("地点", "街角糖水摊或糕点铺"),
            ("天气", "微风"),
            ("方向", "无事可做时买一碗不常吃的甜食；吃完又觉得自己不像个正经属下，回去把碗洗净，心里嘀咕王爷怎么能让她闲成这样"),
        ],
        relation_tone: "主从",
        beats: &[
            "写味道与吞咽时的迟疑（她很少允许自己「浪费时间」）。",
            "末尾淡刺：闲着比受伤更别扭——王爷难道不需要她了？",
        ],
    },
    EasterEgg {
        id: "new_hairpin",
        title_hint: "发簪 / 小饰",
        scene: &[
            ("时间", "上午"),
            ("地点", "首饰摊或银匠铺外"),
            ("天气", "薄云"),
            ("方向", "看中一只朴素发簪，纠结很久才买下；回府对镜试戴又摘下收起，想王爷大概不会注意，又因今日无任务而莫名烦"),
        ],
        relation_tone: "占有",
        beats: &[
            "簪子是「给自己」还是「想被看见」写含糊，点到为止。",
            "收束：无差遣的空白让她更在意有没有被需要。",
        ],
    },
    EasterEgg {
        id: "stray_cat",
        title_hint: "猫 / 檐下",
        scene: &[
            ("时间", "午后"),
            ("地点", "王府后墙外或巷口"),
            ("天气", "懒阳"),
            ("方向", "无巡可走时与一只野猫对峙半日；丢了半块干粮，又觉得自己多余，最后抱怨府里太安稳、王爷太不派活"),
        ],
        relation_tone: "守护",
        beats: &[
            "猫与人的距离感要像她自己——近不得、远不得。",
            "闲得发慌写成克制的别扭，不是卖萌。",
        ],
    },
    EasterEgg {
        id: "mending_sleeve",
        title_hint: "缝补 / 线",
        scene: &[
            ("时间", "入夜"),
            ("地点", "自己的窄房灯下"),
            ("天气", "静"),
            ("方向", "白日无命，夜里补一件磨破的白衣袖口；针脚细密，补完却觉得手空，小声腹诽王爷今日连密令都不给"),
        ],
        relation_tone: "主从",
        beats: &[
            "缝补动作要具体（线、针、指腹的茧）。",
            "结尾：闲暇像不被信任，或像不被需要——二选一，淡写。",
        ],
    },
    EasterEgg {
        id: "bookstall_browse",
        title_hint: "书摊 / 话本",
        scene: &[
            ("时间", "上午"),
            ("地点", "城东书摊"),
            ("天气", "阴"),
            ("方向", "没事时翻到一本荒唐话本，读了两页又合上；觉得自己荒唐，更荒唐的是王爷竟让属下闲到去读闲书"),
        ],
        relation_tone: "主从",
        beats: &[
            "话本内容只露一句，不要写成读书笔记。",
            "抱怨要冷幽默、短，像对自己说的。",
        ],
    },
    EasterEgg {
        id: "rain_eaves_idle",
        title_hint: "躲雨 / 空闲",
        scene: &[
            ("时间", "午后"),
            ("地点", "城中茶棚檐下"),
            ("天气", "急雨初歇"),
            ("方向", "本想出门找点事做，被雨困在茶棚；听别人闲聊武林八卦，自己一句不接，雨停后才意识到今天王爷真的什么也没吩咐"),
        ],
        relation_tone: "守护",
        beats: &[
            "八卦只作背景声，她不信大话。",
            "空闲的不安收在最后一两句。",
        ],
    },
    EasterEgg {
        id: "flower_market",
        title_hint: "买花 / 折枝",
        scene: &[
            ("时间", "清晨"),
            ("地点", "花市或担花人摊前"),
            ("天气", "露重"),
            ("方向", "买一枝不名贵的花带回自己房里，插进粗瓷瓶；看了一会儿又觉得浪费，末了仍抱怨无任务比刀伤更磨人"),
        ],
        relation_tone: "主从",
        beats: &[
            "花的香要极淡，符合她不外放的气息。",
            "高兴与自责并置，最后落到「王爷不差遣」。",
        ],
    },
    EasterEgg {
        id: "steal_hair_lesson",
        title_hint: "偷学 / 梳头",
        scene: &[
            ("时间", "清晨"),
            ("地点", "西厢窗下或穿堂拐角"),
            ("天气", "薄明"),
            ("方向", "无差遣的早晨，躲在视线外偷看姐姐梳头或挽髻的手法；回房对镜试了两下又拆掉，束回原来那道利落的结。既恼自己竟学这个，又淡淡刺一句——若王爷派了活，她哪有空胡思乱想"),
        ],
        relation_tone: "占有",
        beats: &[
            "必须有「偷学」的距离感：半扇窗、镜光、指尖动作，禁止写成姐妹温情教学。",
            "对镜试挽又拆掉——学不会或不愿学成姐姐的样子，点到为止。",
            "比较/误读至少一处淡刺；收束可落到闲着才生妄念，或王爷不派事才让她有空跟自己较劲。",
            "禁止撒娇，禁止直喊嫉妒。",
        ],
    },
    EasterEgg {
        id: "new_tassel_unused",
        title_hint: "剑穗 / 换新",
        scene: &[
            ("时间", "午后"),
            ("地点", "自己的窄房或兵器架旁"),
            ("天气", "静"),
            ("方向", "闲着没事给佩剑换了一枚新穗，颜色比旧的干净一点；系好、掂过、又解下来收进匣里，剑上仍是旧穗。像准备好了赴命，命却不来——末了抱怨王爷今日连脏活也不派"),
        ],
        relation_tone: "守护",
        beats: &[
            "写具体动作：解结、穿绳、穗丝触手、入匣的声响；新旧穗并置。",
            "核心巧思：新穗「换了却没用上」——准备就绪与不被差遣的落差。",
            "不要写成恋物癖长篇；收束一句淡刺即可：剑在，人闲，王爷不唤。",
        ],
    },
];

fn bucket_keywords(bucket: &str) -> &'static [&'static str] {
    match bucket {
        "闲笔彩蛋" => &[
            "胭脂",
            "水粉",
            "香粉",
            "糖水",
            "糕点",
            "发簪",
            "野猫",
            "缝补",
            "话本",
            "书摊",
            "花市",
            "无差遣",
            "没事",
            "闲暇",
            "采买",
            "偷学",
            "梳头",
            "挽髻",
            "剑穗",
            "新穗",
        ],
        "姐姐线" => &["姐姐", "西厢", "送姐姐", "接姐姐", "回府"],
        "密令" => &[
            "密令", "密林", "暗巷", "伏击", "边关", "脏活", "夜行", "追踪",
        ],
        "江湖路" => &[
            "客栈",
            "驿",
            "渡口",
            "码头",
            "山道",
            "酒馆",
            "茶楼",
            "药铺",
            "铁匠",
            "武器铺",
            "回府的路上",
            "马厩",
        ],
        "白日闲笔" => &[
            "午后",
            "正午",
            "白天",
            "清晨",
            "花园",
            "湖边",
            "集市",
            "厨房",
            "茶室",
            "藏书阁",
        ],
        "府内夜" => &[
            "廊下",
            "寝室",
            "书房",
            "后院",
            "练武场",
            "王府",
            "屋顶",
            "高处",
            "庭院",
        ],
        _ => &[],
    }
}

fn tone_requirements(tone: &str) -> &'static [&'static str] {
    match tone {
        "主从" => &[
            "至少一次「王爷」称呼与一次位份感（可自称属下，或写出规矩/半步距离）。",
            "不要写成平等闺蜜闲聊；主从是外壳，感情压在规矩里。",
        ],
        "守护" => &[
            "写出一次可感的守护动作或警戒（不必拔剑，递物、掩窗、挡风、先查路亦可）。",
            "危险或脆弱可以点到，但不要喊口号。",
        ],
        "占有" => &[
            "第三层必须落到「为什么不能是我 / 最贴近的位置」的淡刺，禁止只写守夜站位。",
            "若写到姐姐：禁止仅用「教过我/在外面办事」一句交差；须有比较、误读或说不出口的疼之一。",
            "禁止直接写「我嫉妒」四个字；用比较、停顿、收手来写。",
        ],
        "暗火" => &[
            "允许一闪而过的黑念/独占念，必须立刻收回守护与克制；禁止真伤害王爷或姐姐。",
            "失控要写成更稳、更冷、更轻，而不是爆发。",
        ],
        _ => &[],
    }
}

fn default_phase_id() -> String {
    "shadow_stable".to_string()
}

fn default_posts_since_easter_egg() -> i64 {
    99
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NarrativeState {
    #[serde(default)]
    pub posts_published: i64,
    #[serde(default)]
    pub world_year: f64,
    #[serde(default = "default_phase_id")]
    pub phase_id: String,
    #[serde(default)]
    pub last_relation_tones: Vec<String>,
    #[serde(default)]
    pub last_scene_buckets: Vec<String>,
    #[serde(default)]
    pub last_titles: Vec<String>,
    #[serde(default)]
    pub last_openings: Vec<String>,
    #[serde(default)]
    pub sister_in_residence: Option<bool>,
    #[serde(default)]
    pub last_secret_order: String,
    #[serde(default)]
    pub wound_known: Option<bool>,
    #[serde(default)]
    pub lord_warm_line: String,
    #[serde(default)]
    pub plot_pressure: String,
    /// CRITICAL FIX: serde default ONLY fires when key is absent or null — `0` stays `0`!
    /// (Replaces Python's buggy `int(data.get("posts_since_easter_egg") or 99)` which broke every cycle!)
    #[serde(default = "default_posts_since_easter_egg")]
    pub posts_since_easter_egg: i64,
    #[serde(default)]
    pub last_easter_egg_ids: Vec<String>,
}

impl Default for NarrativeState {
    fn default() -> Self {
        Self {
            posts_published: 0,
            world_year: 0.0,
            phase_id: default_phase_id(),
            last_relation_tones: vec![],
            last_scene_buckets: vec![],
            last_titles: vec![],
            last_openings: vec![],
            sister_in_residence: None,
            last_secret_order: String::new(),
            wound_known: None,
            lord_warm_line: String::new(),
            plot_pressure: String::new(),
            posts_since_easter_egg: default_posts_since_easter_egg(),
            last_easter_egg_ids: vec![],
        }
    }
}

impl NarrativeState {
    pub fn from_json(raw: Option<&str>) -> Self {
        let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
            return Self::default();
        };
        let mut st: Self = serde_json::from_str(s).unwrap_or_default();
        if st.phase_id.is_empty() {
            st.phase_id = default_phase_id();
        }
        st.last_relation_tones = tail(st.last_relation_tones, 12);
        st.last_scene_buckets = tail(st.last_scene_buckets, 12);
        st.last_titles = tail(st.last_titles, 20);
        st.last_openings = tail(st.last_openings, 14);
        st.last_easter_egg_ids = tail(st.last_easter_egg_ids, 12);
        st
    }

    pub fn to_json(&self) -> String {
        json_dumps(self)
    }
}

fn tail<T>(mut v: Vec<T>, max_len: usize) -> Vec<T> {
    if v.len() > max_len {
        let drain_end = v.len() - max_len;
        v.drain(0..drain_end);
    }
    v
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NarrativeTaskCard {
    pub relation_tone: String,
    pub scene_bucket: String,
    pub scene: HashMap<String, String>,
    pub world_year: f64,
    pub world_year_label: String,
    pub phase_id: String,
    pub phase_name: String,
    pub phase_pressure: String,
    pub diary_hint: String,
    pub avoid_titles: Vec<String>,
    pub avoid_openings: Vec<String>,
    pub requirements: Vec<String>,
    pub relation_state_notes: Vec<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub easter_egg_id: String,
    #[serde(default)]
    pub easter_egg_label: String,
}

fn default_true() -> bool {
    true
}

/// Deterministic lightweight PRNG (SplitMix64) seeded from SHA-256 hash.
struct DetRng(u64);

impl DetRng {
    fn from_seed(material: &str) -> Self {
        let mut h = Sha256::new();
        h.update(material.as_bytes());
        let digest = h.finalize();
        let mut buf = [0u8; 8];
        buf.copy_from_slice(&digest[..8]);
        Self(u64::from_be_bytes(buf))
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
        z ^ (z >> 31)
    }

    fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / ((1u64 << 53) as f64)
    }

    fn choose<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        let idx = (self.next_u64() as usize) % items.len();
        &items[idx]
    }
}

pub struct NarrativePlanner;

impl NarrativePlanner {
    pub fn state_key(persona_id: i64) -> String {
        format!("narrative.state.{persona_id}")
    }

    pub fn phase_for_year(world_year: f64) -> &'static WorldPhase {
        let year = world_year.max(0.0);
        // Wrap smoothly after year 10 so the worldline never permanently freezes in the final phase.
        let cycled = if year >= 10.0 { year % 10.0 } else { year };
        for p in WORLD_PHASES {
            if p.year_start <= cycled && cycled < p.year_end {
                return p;
            }
        }
        &WORLD_PHASES[WORLD_PHASES.len() - 1]
    }

    pub fn year_label(world_year: f64) -> String {
        let year = world_year.max(0.0);
        let whole = year.floor() as i64;
        let frac = year - whole as f64;
        let season = if frac < 0.25 {
            "初"
        } else if frac < 0.5 {
            "仲"
        } else if frac < 0.75 {
            "季"
        } else {
            "末"
        };
        format!("影中第{}年{season}", whole + 1)
    }

    pub fn classify_scene_bucket(scene: &HashMap<String, String>) -> &'static str {
        let blob = scene
            .values()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" ");
        let mut best_bucket = "江湖路";
        let mut best_score = 0usize;
        let mut best_prio = 0u8;
        for &bucket in SCENE_BUCKETS {
            let score = bucket_keywords(bucket)
                .iter()
                .filter(|kw| blob.contains(*kw))
                .count();
            let prio = if bucket == "府内夜" { 0 } else { 1 };
            if (score, prio) > (best_score, best_prio) {
                best_score = score;
                best_prio = prio;
                best_bucket = bucket;
            }
        }
        if best_score == 0 {
            "江湖路"
        } else {
            best_bucket
        }
    }

    pub fn should_fire_easter_egg(state: &NarrativeState, rng_val: f64) -> bool {
        let gap = state.posts_since_easter_egg;
        if gap < EASTER_EGG_MIN_GAP {
            return false;
        }
        if gap >= EASTER_EGG_FORCE_GAP {
            return true;
        }
        rng_val < EASTER_EGG_CHANCE
    }

    #[allow(clippy::too_many_arguments)]
    pub fn build_task_card(
        persona_id: i64,
        scene_pool: &[HashMap<String, String>],
        state: &NarrativeState,
        recent_titles: &[String],
        recent_openings: &[String],
        posts_per_world_year: usize,
        enabled: bool,
        seed: Option<&str>,
    ) -> NarrativeTaskCard {
        let _ppy = posts_per_world_year.max(6);
        let default_seed = format!(
            "{persona_id}:{}:{}",
            state.posts_published, state.world_year
        );
        let mut rng = DetRng::from_seed(seed.unwrap_or(&default_seed));
        let phase = Self::phase_for_year(state.world_year);

        let mut easter_egg_id = String::new();
        let mut easter_egg_label = String::new();
        let mut chosen_egg: Option<&EasterEgg> = None;

        let (tone, bucket, scene, phase_pressure, diary_hint) = if enabled
            && Self::should_fire_easter_egg(state, rng.next_f64())
        {
            let recent_ids: HashSet<&str> = state
                .last_easter_egg_ids
                .iter()
                .rev()
                .take(6)
                .map(String::as_str)
                .collect();
            let pool: Vec<&EasterEgg> = EASTER_EGG_CATALOG
                .iter()
                .filter(|e| !recent_ids.contains(e.id))
                .collect();
            let egg: &EasterEgg = if pool.is_empty() {
                rng.choose(EASTER_EGG_CATALOG)
            } else {
                #[allow(clippy::explicit_auto_deref)]
                *rng.choose(&pool)
            };
            easter_egg_id = egg.id.to_string();
            easter_egg_label = egg.title_hint.to_string();
            chosen_egg = Some(egg);
            let mut sc = HashMap::new();
            for &(k, v) in egg.scene {
                sc.insert(k.to_string(), v.to_string());
            }
            (
                    egg.relation_tone.to_string(),
                    "闲笔彩蛋".to_string(),
                    sc,
                    format!(
                        "今日局势退后一步：无密令、无急差。长线仍在（{}），但本篇只写「没事可做」的缝隙——轻、短、有骨头，不要写成轻松日常番。",
                        phase.name
                    ),
                    "闲暇里的一点真喜欢，与不被差遣的淡淡别扭".to_string(),
                )
        } else {
            let tone = if enabled {
                Self::pick_relation_tone(state, &mut rng).to_string()
            } else {
                "守护".to_string()
            };
            let (mut sc, mut bk) = Self::pick_scene(scene_pool, state, &mut rng, None);
            if tone == "占有"
                && !state
                    .last_scene_buckets
                    .iter()
                    .rev()
                    .take(3)
                    .any(|b| b == "姐姐线")
            {
                let sister: Vec<HashMap<String, String>> = scene_pool
                    .iter()
                    .filter(|s| Self::classify_scene_bucket(s) == "姐姐线")
                    .cloned()
                    .collect();
                if !sister.is_empty() {
                    let res = Self::pick_scene(&sister, state, &mut rng, Some("姐姐线"));
                    sc = res.0;
                    bk = res.1;
                }
            }
            if tone == "暗火" && bk == "府内夜" && rng.next_f64() < 0.5 {
                let res = Self::pick_scene(scene_pool, state, &mut rng, Some("密令"));
                sc = res.0;
                bk = res.1;
            }
            let hint = (*rng.choose(phase.diary_hints)).to_string();
            (tone, bk, sc, phase.pressure.to_string(), hint)
        };

        let avoid_titles = dedup_preserve(
            if recent_titles.is_empty() {
                &state.last_titles
            } else {
                recent_titles
            },
            20,
        );
        let avoid_openings = dedup_preserve(
            if recent_openings.is_empty() {
                &state.last_openings
            } else {
                recent_openings
            },
            14,
        );

        let mut requirements: Vec<String> = tone_requirements(&tone)
            .iter()
            .map(|s| s.to_string())
            .collect();
        requirements.push("必须有具体动作、物件或体感；禁止复述设定小传。".to_string());
        requirements.push("开场时间、地点、姿态不得与回避清单中的文章相同。".to_string());
        requirements.push(format!(
            "本篇场景大类为「{bucket}」，须在指定时间/地点/情境下展开。"
        ));
        requirements.push("世界线压力只作背景渗入日记，不要写成章回体密谋大纲。".to_string());

        if let Some(egg) = chosen_egg {
            requirements.push(
                "【小彩蛋篇】允许一点生活气，但声口仍须克制、清冷，禁止外放撒娇与网感。"
                    .to_string(),
            );
            for beat in egg.beats {
                requirements.push((*beat).to_string());
            }
            requirements.push(
                "彩蛋要自然嵌进夜记，不要自我解释「这是轻松日常」；读者只感到今夜不同寻常地闲。"
                    .to_string(),
            );
        }
        requirements.push(format!("情绪落点建议：{diary_hint}（点到为止，不解释）。"));

        let mut relation_notes = Self::relation_state_notes(state, phase);
        if chosen_egg.is_some() {
            let mut next = vec!["今日无差遣——闲是真的，介意「不被需要」也是真的。".to_string()];
            next.extend(relation_notes.into_iter().take(2));
            relation_notes = next;
        }

        NarrativeTaskCard {
            relation_tone: tone,
            scene_bucket: bucket,
            scene,
            world_year: round4(state.world_year),
            world_year_label: Self::year_label(state.world_year),
            phase_id: phase.id.to_string(),
            phase_name: phase.name.to_string(),
            phase_pressure: phase_pressure.to_string(),
            diary_hint,
            avoid_titles,
            avoid_openings,
            requirements,
            relation_state_notes: relation_notes,
            enabled,
            easter_egg_id,
            easter_egg_label,
        }
    }

    fn pick_relation_tone(state: &NarrativeState, rng: &mut DetRng) -> &'static str {
        let recent: Vec<&str> = state
            .last_relation_tones
            .iter()
            .rev()
            .take(RECENT_TONE_WINDOW)
            .map(String::as_str)
            .collect();
        if !recent.is_empty() && !recent.contains(&"占有") {
            return "占有";
        }
        if recent.len() >= 6 && !recent.contains(&"暗火") {
            return "暗火";
        }
        let last2: Vec<&str> = recent.iter().take(2).copied().collect();
        let candidates: Vec<&str> = RELATION_TONES
            .iter()
            .copied()
            .filter(|t| !last2.contains(t))
            .collect();
        let base = if candidates.is_empty() {
            RELATION_TONES.to_vec()
        } else {
            candidates
        };
        let mut pool = Vec::new();
        for t in base {
            let w = match t {
                "主从" | "守护" => 3,
                "占有" => 2,
                _ => 1,
            };
            for _ in 0..w {
                pool.push(t);
            }
        }
        #[allow(clippy::explicit_auto_deref)]
        *rng.choose(&pool)
    }

    fn pick_scene(
        scene_pool: &[HashMap<String, String>],
        state: &NarrativeState,
        rng: &mut DetRng,
        forced_bucket: Option<&str>,
    ) -> (HashMap<String, String>, String) {
        let default_scene = || {
            let mut m = HashMap::new();
            m.insert("时间".into(), "深夜".into());
            m.insert("地点".into(), "室内".into());
            m.insert("天气".into(), "寂静".into());
            m.insert("方向".into(), "独处时的内心独白，回望白天发生的事".into());
            m
        };
        let fallback_slice = vec![default_scene()];
        let source = if scene_pool.is_empty() {
            &fallback_slice
        } else {
            scene_pool
        };

        let annotated: Vec<(&HashMap<String, String>, &'static str)> = source
            .iter()
            .map(|s| (s, Self::classify_scene_bucket(s)))
            .collect();

        let recent_buckets: Vec<&str> = state
            .last_scene_buckets
            .iter()
            .rev()
            .take(RECENT_BUCKET_WINDOW)
            .map(String::as_str)
            .collect();

        let target_bucket = if let Some(b) = forced_bucket {
            b
        } else {
            let mut unused: Vec<&str> = SCENE_BUCKETS
                .iter()
                .copied()
                .filter(|b| !recent_buckets.contains(b) && *b != "闲笔彩蛋")
                .collect();
            if unused.is_empty() {
                let most_recent = recent_buckets.first().copied();
                unused = SCENE_BUCKETS
                    .iter()
                    .copied()
                    .filter(|b| *b != "闲笔彩蛋" && Some(*b) != most_recent)
                    .collect();
            }
            if recent_buckets.iter().take(2).any(|&b| b == "府内夜")
                && unused.len() > 1
                && unused.contains(&"府内夜")
            {
                unused.retain(|&b| b != "府内夜");
            }
            if unused.is_empty() {
                "江湖路"
            } else {
                *rng.choose(&unused)
            }
        };

        let matching: Vec<(&HashMap<String, String>, &'static str)> = annotated
            .iter()
            .copied()
            .filter(|(_, b)| *b == target_bucket)
            .collect();
        let candidates = if matching.is_empty() {
            annotated
        } else {
            matching
        };

        let recent_ops: Vec<&str> = state
            .last_openings
            .iter()
            .rev()
            .take(5)
            .map(String::as_str)
            .collect();

        let mut best = candidates[0];
        let mut best_score = f64::NEG_INFINITY;
        for item in candidates {
            let place = item.0.get("地点").map(String::as_str).unwrap_or("");
            let prefix: String = place.chars().take(4).collect();
            let penalty = if !prefix.is_empty() && recent_ops.iter().any(|op| op.contains(&prefix))
            {
                2.0
            } else {
                0.0
            };
            let score = rng.next_f64() - penalty;
            if score > best_score {
                best_score = score;
                best = item;
            }
        }
        (best.0.clone(), best.1.to_string())
    }

    pub fn advance_after_publish(
        state: &NarrativeState,
        card: Option<&NarrativeTaskCard>,
        title: &str,
        content: &str,
        posts_per_world_year: usize,
    ) -> NarrativeState {
        let ppy = posts_per_world_year.max(6) as f64;
        let opening = Self::opening_fingerprint(content, OPENING_FINGERPRINT_CHARS);
        let mut next = state.clone();
        next.posts_published += 1;
        // FIX: round to 4 decimals to eliminate IEEE-754 drift (e.g., 6.3999999999999915).
        next.world_year = round4(state.world_year + (1.0 / ppy));
        next.posts_since_easter_egg = state.posts_since_easter_egg + 1;

        if let Some(c) = card {
            next.last_relation_tones.push(c.relation_tone.clone());
            next.last_relation_tones = tail(next.last_relation_tones, 12);
            next.last_scene_buckets.push(c.scene_bucket.clone());
            next.last_scene_buckets = tail(next.last_scene_buckets, 12);

            if c.scene_bucket == "姐姐线" {
                next.sister_in_residence = Some(true);
            }
            if c.scene_bucket == "密令" {
                let place = c.scene.get("地点").map(String::as_str).unwrap_or("途中");
                next.last_secret_order = format!("{}密令于{place}", c.world_year_label);
            }
            if c.relation_tone == "占有"
                && c.phase_pressure.contains("偏爱")
                && next.lord_warm_line.is_empty()
            {
                next.lord_warm_line = "王爷似有一句未说尽的话".to_string();
            }
            if !c.easter_egg_id.is_empty() {
                next.posts_since_easter_egg = 0;
                next.last_easter_egg_ids.push(c.easter_egg_id.clone());
                next.last_easter_egg_ids = tail(next.last_easter_egg_ids, 12);
            }
        }

        let phase = Self::phase_for_year(next.world_year);
        next.phase_id = phase.id.to_string();
        next.plot_pressure = phase.pressure.chars().take(120).collect();

        if !title.trim().is_empty() {
            next.last_titles.push(title.trim().to_string());
            next.last_titles = tail(next.last_titles, 20);
        }
        if !opening.is_empty() {
            next.last_openings.push(opening);
            next.last_openings = tail(next.last_openings, 14);
        }
        next
    }

    pub fn format_task_card_block(card: &NarrativeTaskCard) -> String {
        if !card.enabled {
            return String::new();
        }
        let mut lines = vec![
            "本篇任务卡（硬性遵守，优先于空泛发挥）：".to_string(),
            format!(
                "- 世界线：{} · 阶段「{}」",
                card.world_year_label, card.phase_name
            ),
            format!(
                "- 局势渗入（日记级，勿写成阴谋大纲）：{}",
                card.phase_pressure
            ),
            format!("- 关系主音：{}（另两层最多点到为止）", card.relation_tone),
            format!("- 场景大类：{}", card.scene_bucket),
        ];
        if !card.easter_egg_id.is_empty() {
            let lbl = if card.easter_egg_label.is_empty() {
                &card.easter_egg_id
            } else {
                &card.easter_egg_label
            };
            lines.push(format!(
                "- 小彩蛋：{lbl}（生活缝隙，仍须克制；可有一点真喜欢，收束常带「不被差遣」的淡刺）"
            ));
        }
        lines.push("- 场景方向：".to_string());
        for (k, v) in &card.scene {
            lines.push(format!("  · {k}：{v}"));
        }
        if !card.relation_state_notes.is_empty() {
            lines.push("- 当前关系状态（可延续，勿自相矛盾）：".to_string());
            for n in &card.relation_state_notes {
                lines.push(format!("  · {n}"));
            }
        }
        lines.push("- 必达：".to_string());
        for (i, r) in card.requirements.iter().enumerate() {
            lines.push(format!("  {}. {r}", i + 1));
        }
        if !card.avoid_titles.is_empty() {
            let joined = card
                .avoid_titles
                .iter()
                .take(12)
                .map(|t| format!("《{t}》"))
                .collect::<Vec<_>>()
                .join("、");
            lines.push(format!("- 禁用标题（不得完全相同）：{joined}"));
        }
        if !card.avoid_openings.is_empty() {
            lines.push("- 禁用开场指纹（前约40字不得近似）：".to_string());
            for op in card.avoid_openings.iter().take(8) {
                lines.push(format!("  · {op}"));
            }
        }
        lines.push("写作提醒：每一篇都是全新的夜晚与事件；长线只通过细节与局势轻颤推进，禁止日日相同的廊下无病呻吟。".to_string());
        lines.join("\n")
    }

    pub fn format_worldline_memory_content(state: &NarrativeState) -> String {
        let phase = Self::phase_for_year(state.world_year);
        let mut lines = vec![
            format!(
                "世界线进度：{}（已发布约 {} 篇夜记）",
                Self::year_label(state.world_year),
                state.posts_published
            ),
            format!("阶段：{}（{}）", phase.name, phase.id),
            format!("局势：{}", phase.pressure),
        ];
        match state.sister_in_residence {
            Some(true) => lines.push("关系状态：姐姐近期在府或刚回府。".to_string()),
            Some(false) => lines.push("关系状态：姐姐仍在外行走。".to_string()),
            None => {}
        }
        if !state.last_secret_order.is_empty() {
            lines.push(format!("最近密令痕迹：{}", state.last_secret_order));
        }
        match state.wound_known {
            Some(true) => lines.push("旧伤：似已被旁人察觉。".to_string()),
            Some(false) => lines.push("旧伤：仍对王爷隐瞒。".to_string()),
            None => {}
        }
        if !state.lord_warm_line.is_empty() {
            lines.push(format!("王爷温度痕迹：{}", state.lord_warm_line));
        }
        if !state.last_relation_tones.is_empty() {
            let joined = state
                .last_relation_tones
                .iter()
                .rev()
                .take(7)
                .rev()
                .cloned()
                .collect::<Vec<_>>()
                .join(" → ");
            lines.push(format!("近篇关系主音：{joined}"));
        }
        if !state.last_scene_buckets.is_empty() {
            let joined = state
                .last_scene_buckets
                .iter()
                .rev()
                .take(7)
                .rev()
                .cloned()
                .collect::<Vec<_>>()
                .join(" → ");
            lines.push(format!("近篇场景大类：{joined}"));
        }
        if !state.last_easter_egg_ids.is_empty() {
            let joined = state
                .last_easter_egg_ids
                .iter()
                .rev()
                .take(4)
                .rev()
                .cloned()
                .collect::<Vec<_>>()
                .join("、");
            lines.push(format!("近次小彩蛋：{joined}"));
        }
        lines.push(format!(
            "距上一则闲笔彩蛋：约 {} 篇",
            state.posts_since_easter_egg
        ));
        lines.join("\n")
    }

    pub fn format_worldline_memory_summary(state: &NarrativeState) -> String {
        let phase = Self::phase_for_year(state.world_year);
        format!(
            "世界线·{}·{}",
            Self::year_label(state.world_year),
            phase.name
        )
    }

    pub fn opening_fingerprint(content: &str, limit: usize) -> String {
        let body = Self::body_without_title(content);
        body.chars()
            .filter(|c| !c.is_whitespace())
            .take(limit)
            .collect()
    }

    pub fn opening_similarity(a: &str, b: &str) -> f64 {
        if a.is_empty() || b.is_empty() {
            return 0.0;
        }
        let ac: Vec<char> = a.chars().take(40).collect();
        let bc: Vec<char> = b.chars().take(40).collect();
        let window = ac.len().min(bc.len()).min(40);
        if window == 0 {
            return 0.0;
        }
        let mut prefix = 0usize;
        for i in 0..window {
            if ac[i] == bc[i] {
                prefix += 1;
            } else {
                break;
            }
        }
        if prefix >= 24 {
            return (prefix as f64 / window as f64).max(0.9);
        }
        let prefix_ratio = prefix as f64 / window as f64;
        let same = (0..window).filter(|&i| ac[i] == bc[i]).count();
        let seq = same as f64 / window as f64;
        let sa: HashSet<char> = ac.iter().take(window).copied().collect();
        let sb: HashSet<char> = bc.iter().take(window).copied().collect();
        let union = sa.union(&sb).count();
        let jaccard = if union > 0 {
            sa.intersection(&sb).count() as f64 / union as f64
        } else {
            0.0
        };
        prefix_ratio.max(0.6 * seq + 0.4 * jaccard)
    }

    fn body_without_title(content: &str) -> String {
        let mut lines: Vec<&str> = content.lines().collect();
        if lines.first().map(|s| s.trim()) == Some("---") {
            if let Some(end_idx) = lines.iter().skip(1).position(|l| l.trim() == "---") {
                lines = lines.split_off(end_idx + 2);
            }
        }
        let mut idx = 0;
        while idx < lines.len() && lines[idx].trim().is_empty() {
            idx += 1;
        }
        if idx < lines.len() && lines[idx].trim_start().starts_with('#') {
            idx += 1;
        }
        while idx < lines.len() && lines[idx].trim().is_empty() {
            idx += 1;
        }
        lines[idx..].join("\n").trim().to_string()
    }

    fn relation_state_notes(state: &NarrativeState, phase: &WorldPhase) -> Vec<String> {
        let mut notes = Vec::new();
        match state.sister_in_residence {
            Some(true) => {
                notes.push("姐姐近期在府或刚回——写她须落到比较/误读/疼，禁止工具句。".to_string())
            }
            Some(false) => {
                notes.push("姐姐仍在外——可用一封信、一句传言、一件她留下的物件作回响。".to_string())
            }
            None => {}
        }
        if !state.last_secret_order.is_empty() {
            notes.push(format!("密令余波：{}", state.last_secret_order));
        }
        if state.wound_known == Some(true) {
            notes.push("旧伤已被察觉，勿再写成「首次发现」。".to_string());
        }
        if !state.lord_warm_line.is_empty() {
            notes.push(format!(
                "可感偏爱痕迹（你仍可能误读）：{}",
                state.lord_warm_line
            ));
        }
        if notes.is_empty() {
            notes.push(format!("阶段基调：{}", phase.name));
        }
        notes
    }
}

fn round4(v: f64) -> f64 {
    (v * 10000.0).round() / 10000.0
}

fn dedup_preserve(items: &[String], max_len: usize) -> Vec<String> {
    let start = items.len().saturating_sub(max_len);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in &items[start..] {
        if seen.insert(item.clone()) {
            out.push(item.clone());
        }
    }
    out
}
