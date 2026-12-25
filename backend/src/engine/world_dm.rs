use crate::db::DbPool;
use crate::engine::story_ledger::deserialize_null_default;
use crate::utils::utcnow_iso;
use anyhow::Result;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ClueCard {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub label: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub surface_hint: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub hidden_meaning: String,
    #[serde(default = "default_unplanted")]
    pub status: String, // unplanted | planted | misread | revealed
}

fn default_unplanted() -> String {
    "unplanted".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VolumeArc {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub volume_number: i64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub title: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub episodes_in_volume: i64,
    #[serde(default = "default_target_episodes")]
    pub target_episodes: i64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub hidden_truth: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub antagonist_scheme: String,
    #[serde(default = "default_opening")]
    pub phase: String, // opening | rising | twist | climax
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub clue_cards: Vec<ClueCard>,
}

fn default_target_episodes() -> i64 {
    18
}
fn default_opening() -> String {
    "opening".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NpcAgenda {
    pub name: String,
    pub apparent_stance: String,
    pub hidden_agenda: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersonaArcState {
    #[serde(default = "default_arc_stage")]
    pub arc_stage: String,
    #[serde(default = "default_fatigue")]
    pub emotional_fatigue: f64,
    #[serde(default = "default_suspicion")]
    pub suspicion_of_court: f64,
    #[serde(default = "default_attachment")]
    pub protective_attachment: f64,
    #[serde(default)]
    pub posts_since_dream: i64,
    #[serde(default)]
    pub active_crack_index: usize,
}

fn default_arc_stage() -> String {
    "王府冷刀（初觉棋盘暗影）".to_string()
}
fn default_fatigue() -> f64 {
    3.5
}
fn default_suspicion() -> f64 {
    2.5
}
fn default_attachment() -> f64 {
    6.5
}

impl Default for PersonaArcState {
    fn default() -> Self {
        Self {
            arc_stage: default_arc_stage(),
            emotional_fatigue: default_fatigue(),
            suspicion_of_court: default_suspicion(),
            protective_attachment: default_attachment(),
            posts_since_dream: 0,
            active_crack_index: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchivedVolume {
    pub volume_number: i64,
    pub title: String,
    pub aftermath: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DmSecretBible {
    #[serde(default)]
    pub world_doctrine: String,
    pub current_volume: VolumeArc,
    #[serde(default)]
    pub npc_agendas: Vec<NpcAgenda>,
    #[serde(default)]
    pub persona_arc: PersonaArcState,
    #[serde(default)]
    pub past_volumes: Vec<ArchivedVolume>,
    #[serde(default)]
    pub rest_days_remaining: i64,
    #[serde(default)]
    pub last_rest_reason: String,
}

impl DmSecretBible {
    pub fn state_key(persona_id: i64) -> String {
        format!("narrative.dm_bible.{persona_id}")
    }

    pub fn from_json(raw: Option<&str>) -> Option<Self> {
        let s = raw.map(str::trim).filter(|s| !s.is_empty())?;
        serde_json::from_str::<Self>(s).ok()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string())
    }

    /// Faithfully seeded around Quanzhen's existing canon (#123/#124/#125) using
    /// the《风起陇西 × 琅琊榜 × 聂隐娘》world-bible structure.
    pub fn seed_quanzhen_volume1() -> Self {
        Self {
            world_doctrine: "世界骨架融合《风起陇西》的谍战冷峻与《琅琊榜》的王府旧案暗棋，肌理取唐传奇《聂隐娘》与宋人笔记的器物烟火。江湖暗网分一京五道（京畿九坊、东海泊道、西域商道、关外朔漠、南疆瘴道）。全真是棋盘底下的暗刀，只见自己那一格的血与泥，绝不可在日记里上帝视角剧透幕后全盘真相。一切表述严禁现代词语。".to_string(),
            current_volume: VolumeArc {
                volume_number: 1,
                title: "第一卷·青石暗渡".to_string(),
                episodes_in_volume: 3, // #123/#124/#125 already opened this arc
                target_episodes: 18,
                hidden_truth: "王爷故意借“姐姐南行延期”与“空车蜡封被破”设下一枚饵局：三年前邕州旧档中遗失的半卷军粮暗账，其实被周管事私藏在青石渡对岸废窑旧线；王爷不让姐姐此时南行，是怕对方借南路伏杀姐姐；老赵暗中奉王爷密命盯周管事，却故意对全真装作半遮半掩，怕全真脾气太烈提前惊蛇。摆渡人老吴并非内鬼，而是当年姐姐救过一命的旧卒，一直在替王府暗中看着那条废渡口。".to_string(),
                antagonist_scheme: "外敌借北院修墙与南路货箱调换旧账，想逼王府先乱内线，并挑拨全真误判老赵与姐姐。".to_string(),
                phase: "opening".to_string(),
                clue_cards: vec![
                    ClueCard {
                        id: "c1_oar_mark".to_string(),
                        label: "邕渡柒旧桨".to_string(),
                        surface_hint: "青石渡旧桨暗记与三年前票根相合".to_string(),
                        hidden_meaning: "证明老吴正是当年奉命接应邕州撤人的旧船工".to_string(),
                        status: "planted".to_string(),
                    },
                    ClueCard {
                        id: "c2_broken_wax".to_string(),
                        label: "箱底断蜡与半页清单".to_string(),
                        surface_hint: "姐姐南行车箱底蜡封被切，少了一箱".to_string(),
                        hidden_meaning: "王爷借周管事经手之手放出的假饵，试探内线是谁先慌".to_string(),
                        status: "planted".to_string(),
                    },
                    ClueCard {
                        id: "c3_red_mud_boots".to_string(),
                        label: "靴沿赤泥".to_string(),
                        surface_hint: "周管事声称三日未出府，靴底却沾有青石渡特有赤泥".to_string(),
                        hidden_meaning: "周管事趁夜去过渡口确认旧窑藏匿的半卷军账".to_string(),
                        status: "unplanted".to_string(),
                    },
                    ClueCard {
                        id: "c4_salt_receipt".to_string(),
                        label: "东市药栈夹单".to_string(),
                        surface_hint: "老陈柜底多出一张无人认领的南疆寄药当票".to_string(),
                        hidden_meaning: "外敌联络暗语通过药材行市流转".to_string(),
                        status: "unplanted".to_string(),
                    },
                    ClueCard {
                        id: "c5_sister_old_scar".to_string(),
                        label: "姐姐左肩旧药方".to_string(),
                        surface_hint: "姐姐留在案角的旧伤药方笔迹与老吴包船票字迹相同".to_string(),
                        hidden_meaning: "说明老吴忠于姐姐，全真此前对老吴的猜疑偏了三寸".to_string(),
                        status: "unplanted".to_string(),
                    },
                    ClueCard {
                        id: "c6_brick_powder".to_string(),
                        label: "北院新砖灰浆".to_string(),
                        surface_hint: "北院墙根新换的砖缝里混着铁屑而非普通白灰".to_string(),
                        hidden_meaning: "外线借修墙在砖缝留磁/铁记号标定库房方向".to_string(),
                        status: "unplanted".to_string(),
                    },
                    ClueCard {
                        id: "c7_zhao_double_report".to_string(),
                        label: "老赵掌心半页墨".to_string(),
                        surface_hint: "老赵隐瞒了向王爷呈递的第二份抄本".to_string(),
                        hidden_meaning: "王爷叮嘱老赵暂勿惊动全真，免她孤身夜探废窑涉险".to_string(),
                        status: "unplanted".to_string(),
                    },
                    ClueCard {
                        id: "c8_ledger_seal".to_string(),
                        label: "半枚邕州火漆印".to_string(),
                        surface_hint: "全真随身残印恰好能与废窑藏匣的缺口严丝合缝".to_string(),
                        hidden_meaning: "引爆第一卷高潮：旧案军账与府中内线同时摊牌".to_string(),
                        status: "unplanted".to_string(),
                    },
                ],
            },
            npc_agendas: vec![
                NpcAgenda {
                    name: "老赵".to_string(),
                    apparent_stance: "半遮半掩、显得像在独断瞒报".to_string(),
                    hidden_agenda: "奉王爷密令暗查周管事，怕全真急冲冲打草惊蛇".to_string(),
                },
                NpcAgenda {
                    name: "姐姐".to_string(),
                    apparent_stance: "沉静理账，不解释为何缓行".to_string(),
                    hidden_agenda: "已察觉南路有伏，宁可背误解也愿留全真安稳在府内".to_string(),
                },
                NpcAgenda {
                    name: "周管事".to_string(),
                    apparent_stance: "谨小慎微的庶务老吏".to_string(),
                    hidden_agenda: "三年前私藏半卷军粮旧账以求自保，如今被迫首鼠两端".to_string(),
                },
                NpcAgenda {
                    name: "东市老陈".to_string(),
                    apparent_stance: "胆小怕事的药铺老板".to_string(),
                    hidden_agenda: "暗中替王府过滤市井流言，但近来被外线试探".to_string(),
                },
                NpcAgenda {
                    name: "老吴".to_string(),
                    apparent_stance: "沉默古怪、像收黑钱的废渡船夫".to_string(),
                    hidden_agenda: "当年受姐姐救命之恩的旧卒，实为我方死忠暗桩".to_string(),
                },
                NpcAgenda {
                    name: "小陆".to_string(),
                    apparent_stance: "利落听话的年轻暗卫".to_string(),
                    hidden_agenda: "敬畏全真，但无意间把北院风声漏给过同乡工匠".to_string(),
                },
            ],
            persona_arc: PersonaArcState::default(),
            past_volumes: vec![],
            rest_days_remaining: 0,
            last_rest_reason: String::new(),
        }
    }

    pub fn update_phase(&mut self) {
        let ratio = self.current_volume.episodes_in_volume as f64
            / self.current_volume.target_episodes.max(6) as f64;
        self.current_volume.phase = if ratio >= 0.90 {
            "climax"
        } else if ratio >= 0.60 {
            "twist"
        } else if ratio >= 0.25 {
            "rising"
        } else {
            "opening"
        }
        .to_string();
    }

    pub fn advance_after_publish(
        &mut self,
        form_id: &str,
        clue_card_id: Option<&str>,
        clue_status: Option<&str>,
        had_world_event: bool,
        characters: &[String],
        had_contradiction: bool,
    ) {
        self.current_volume.episodes_in_volume += 1;
        if let Some(cid) = clue_card_id.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(card) = self
                .current_volume
                .clue_cards
                .iter_mut()
                .find(|c| c.id == cid)
            {
                let next_status = clue_status
                    .map(str::trim)
                    .filter(|s| matches!(*s, "planted" | "misread" | "revealed"))
                    .unwrap_or("planted");
                card.status = next_status.to_string();
            }
        }
        self.update_phase();

        // Update emotional dynamics (including protective_attachment drift).
        let arc = &mut self.persona_arc;
        arc.active_crack_index = (arc.active_crack_index + 1) % 3;
        let has_close_ally = characters.iter().any(|c| {
            let s = c.trim();
            s.contains("姐姐") || s.contains("小陆") || s.contains("老吴")
        });
        match form_id {
            "urgent_fragment" => {
                arc.emotional_fatigue = (arc.emotional_fatigue + 1.1).min(10.0);
                if has_close_ally {
                    arc.protective_attachment = (arc.protective_attachment + 0.30).min(9.5);
                }
                arc.posts_since_dream += 1;
            }
            "quiet_night" => {
                arc.emotional_fatigue = (arc.emotional_fatigue - 1.5).max(1.0);
                if arc.protective_attachment > 6.0 {
                    arc.protective_attachment = (arc.protective_attachment - 0.10).max(6.0);
                } else if arc.protective_attachment < 6.0 {
                    arc.protective_attachment = (arc.protective_attachment + 0.10).min(6.0);
                }
                arc.posts_since_dream += 1;
            }
            "dream_shard" => {
                arc.emotional_fatigue = (arc.emotional_fatigue - 2.0).max(1.5);
                if has_close_ally {
                    arc.protective_attachment = (arc.protective_attachment + 0.30).min(9.5);
                }
                arc.posts_since_dream = 0;
            }
            "dossier_notes" => {
                arc.suspicion_of_court = (arc.suspicion_of_court + 0.35).min(10.0);
                arc.emotional_fatigue = (arc.emotional_fatigue + 0.3).min(10.0);
                if arc.suspicion_of_court >= 6.0 {
                    arc.protective_attachment = (arc.protective_attachment - 0.20).max(1.5);
                }
                arc.posts_since_dream += 1;
            }
            "volume_climax" => {
                arc.emotional_fatigue = (arc.emotional_fatigue + 1.4).min(10.0);
                arc.suspicion_of_court = (arc.suspicion_of_court + 0.4).min(10.0);
                if has_close_ally {
                    arc.protective_attachment = (arc.protective_attachment + 0.30).min(9.5);
                }
                arc.posts_since_dream += 1;
            }
            _ => {
                arc.emotional_fatigue =
                    (arc.emotional_fatigue + if had_world_event { 0.45 } else { 0.2 }).min(10.0);
                arc.posts_since_dream += 1;
            }
        }
        if had_contradiction {
            arc.protective_attachment = (arc.protective_attachment - 0.20).max(1.5);
            arc.suspicion_of_court = (arc.suspicion_of_court + 0.25).min(10.0);
        }
    }

    pub fn active_crack_instruction(&self) -> &'static str {
        match self.persona_arc.active_crack_index % 3 {
            0 => "【本篇活人裂缝·自尊暗恼】她并非无所不知的神，若推断略有偏差或被瞒过一寸，面上极冷极稳，心里却悄悄生自己的闷气。",
            1 => "【本篇活人裂缝·极窄护短】对江湖人冷如霜铁，唯独对极少数旧人（如姐姐、曾照拂过的小卒或旧物）藏着一点连自己都不愿承认的偏心。",
            _ => "【本篇活人裂缝·暗棋自醒】身在王府暗网多年，这一夜隐约多留了半步后手或半页私心，并不全然只是听命行事的冷刀。",
        }
    }

    pub fn format_dm_brief(&self) -> String {
        let vol = &self.current_volume;
        let clues: Vec<String> = vol
            .clue_cards
            .iter()
            .map(|c| {
                format!(
                    "- [{} | {}] {} — 表象：{} ｜ 真相：{}",
                    c.id, c.status, c.label, c.surface_hint, c.hidden_meaning
                )
            })
            .collect();
        let agendas: Vec<String> = self
            .npc_agendas
            .iter()
            .take(6)
            .map(|a| {
                format!(
                    "- {}（表：{} ｜ 里：{}）",
                    a.name, a.apparent_stance, a.hidden_agenda
                )
            })
            .collect();
        let past: String = if self.past_volumes.is_empty() {
            "（首卷进行中）".to_string()
        } else {
            self.past_volumes
                .iter()
                .rev()
                .take(3)
                .map(|p| format!("《{}》：{}", p.title, p.aftermath))
                .collect::<Vec<_>>()
                .join("；")
        };
        format!(
            "世界准则：{}\n\
             当前卷宗：{}（第 {}/{} 篇，阶段：{}）\n\
             《暗簿》真相（严禁直接写给全真看，只能拆成表象碎片与误读空间）：{}\n\
             敌手布局：{}\n\
             线索卡：\n{}\n\
             人物真实立场：\n{}\n\
             过往卷宗：{}\n\
             全真弧光：{}（耗损={:.1}/10，疑心={:.1}/10，护短={:.1}/10）",
            self.world_doctrine,
            vol.title,
            vol.episodes_in_volume,
            vol.target_episodes,
            vol.phase,
            vol.hidden_truth,
            vol.antagonist_scheme,
            clues.join("\n"),
            agendas.join("\n"),
            past,
            self.persona_arc.arc_stage,
            self.persona_arc.emotional_fatigue,
            self.persona_arc.suspicion_of_court,
            self.persona_arc.protective_attachment,
        )
    }

    pub fn rollover_volume(&mut self, aftermath: &str, new_volume: Option<VolumeArc>) {
        const FALLBACK_TITLES: &[&str] =
            &["风起暗驿", "霜落长河", "雪夜听符", "残灯旧局", "暗潮新渡"];
        let old = self.current_volume.clone();
        self.past_volumes.push(ArchivedVolume {
            volume_number: old.volume_number,
            title: old.title,
            aftermath: aftermath.chars().take(120).collect(),
        });
        if self.past_volumes.len() > 12 {
            let drop_n = self.past_volumes.len() - 12;
            self.past_volumes.drain(0..drop_n);
        }
        let next_num = old.volume_number + 1;
        let past_titles: HashSet<String> = self
            .past_volumes
            .iter()
            .map(|p| p.title.trim().to_string())
            .collect();
        let fallback_name = FALLBACK_TITLES
            .iter()
            .map(|sub| format!("第{next_num}卷·{sub}"))
            .find(|t| {
                !past_titles.contains(t)
                    && !self.past_volumes.iter().any(|p| {
                        p.title
                            .ends_with(&t[t.find('·').map(|i| i + '·'.len_utf8()).unwrap_or(0)..])
                    })
            })
            .unwrap_or_else(|| format!("第{next_num}卷·夜行新篇"));

        self.current_volume = match new_volume {
            Some(mut nv) => {
                nv.volume_number = next_num;
                nv.episodes_in_volume = 0;
                if nv.target_episodes < 10 {
                    nv.target_episodes = 18;
                }
                let trimmed = nv.title.trim().to_string();
                let dup_title = trimmed.is_empty()
                    || past_titles.contains(&trimmed)
                    || self.past_volumes.iter().any(|p| {
                        let old_sub = p.title.split('·').nth(1).unwrap_or(&p.title);
                        let new_sub = trimmed.split('·').nth(1).unwrap_or(&trimmed);
                        !old_sub.is_empty() && old_sub == new_sub
                    });
                nv.title = if dup_title { fallback_name.clone() } else { trimmed };
                nv.phase = "opening".to_string();
                for (idx, c) in nv.clue_cards.iter_mut().enumerate() {
                    if c.id.trim().is_empty() {
                        c.id = format!("v{next_num}_c{}", idx + 1);
                    }
                    c.status = "unplanted".to_string();
                }
                if nv.clue_cards.is_empty() {
                    nv.clue_cards = rotating_fallback_clues(next_num);
                }
                nv
            }
            None => VolumeArc {
                volume_number: next_num,
                title: fallback_name,
                episodes_in_volume: 0,
                target_episodes: 18,
                hidden_truth: format!(
                    "承接前卷余波（{}），一京五道中有旧桩悄然换了主事人，新的假信开始经由东海泊道与京畿九坊反向流入。",
                    aftermath.chars().take(60).collect::<String>()
                ),
                antagonist_scheme:
                    "对手弃车保帅，改从市井药栈与旧友线慢慢织网，诱使全真怀疑自己手边的暗线。"
                        .to_string(),
                phase: "opening".to_string(),
                clue_cards: rotating_fallback_clues(next_num),
            },
        };
        if next_num >= 3 {
            self.persona_arc.arc_stage = "半执棋子（暗中自留退路与私账）".to_string();
        } else if next_num == 2 {
            self.persona_arc.arc_stage = "裂隙微开（初知局中亦有局）".to_string();
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryFact {
    pub id: i64,
    pub persona_id: i64,
    pub source_post_id: i64,
    pub source_post_title: String,
    pub subject: String,
    pub claim: String,
    pub status: String,
    pub superseded_by_post: Option<i64>,
    pub superseded_note: Option<String>,
    pub marginalia_written: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PostMarginalia {
    pub id: i64,
    pub target_post_id: i64,
    pub from_post_id: i64,
    pub from_post_title: String,
    pub inscribed_date: String,
    pub note: String,
    pub created_at: String,
}

pub fn list_active_facts(pool: &DbPool, persona_id: i64, limit: usize) -> Vec<MemoryFact> {
    let Ok(conn) = pool.get() else {
        return vec![];
    };
    let Ok(mut stmt) = conn.prepare(
        "SELECT id, persona_id, source_post_id, source_post_title, subject, claim, status,
                superseded_by_post, superseded_note, marginalia_written, created_at
         FROM memory_facts
         WHERE persona_id = ?1 AND status = 'active'
         ORDER BY id DESC
         LIMIT ?2",
    ) else {
        return vec![];
    };
    stmt.query_map(params![persona_id, limit as i64], |r| {
        Ok(MemoryFact {
            id: r.get(0)?,
            persona_id: r.get(1)?,
            source_post_id: r.get(2)?,
            source_post_title: r.get(3)?,
            subject: r.get(4)?,
            claim: r.get(5)?,
            status: r.get(6)?,
            superseded_by_post: r.get(7)?,
            superseded_note: r.get(8)?,
            marginalia_written: r.get::<_, i64>(9)? != 0,
            created_at: r.get(10)?,
        })
    })
    .ok()
    .map(|it| it.filter_map(|r| r.ok()).collect())
    .unwrap_or_default()
}

pub fn count_active_facts(pool: &DbPool, persona_id: i64) -> i64 {
    pool.get()
        .ok()
        .and_then(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM memory_facts WHERE persona_id = ?1 AND status = 'active'",
                params![persona_id],
                |r| r.get(0),
            )
            .ok()
        })
        .unwrap_or(0)
}

pub fn record_belief_fact(
    pool: &DbPool,
    persona_id: i64,
    source_post_id: i64,
    source_post_title: &str,
    subject: &str,
    claim: &str,
) -> Result<i64> {
    let conn = pool.get()?;
    let now = utcnow_iso();
    conn.execute(
        "INSERT INTO memory_facts (
            persona_id, source_post_id, source_post_title, subject, claim,
            status, marginalia_written, created_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, 'active', 0, ?6)",
        params![
            persona_id,
            source_post_id,
            source_post_title.chars().take(64).collect::<String>(),
            subject.chars().take(48).collect::<String>(),
            claim.chars().take(160).collect::<String>(),
            now,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Strips duplicate leading `纸背补记：` / `补记：` prefixes emitted by LLMs.
pub fn sanitize_marginalia_note(raw: &str, max_chars: usize) -> String {
    let mut s = raw.trim();
    for prefix in ["纸背补记", "补记"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim_start_matches(['：', ':', '·', '—', '-', ' ', '\u{3000}']);
        }
    }
    s.trim().chars().take(max_chars).collect()
}

fn rotating_fallback_clues(next_num: i64) -> Vec<ClueCard> {
    let sets: [&[(&str, &str, &str)]; 3] = [
        &[
            (
                "换字对符",
                "一封惯常短笺的末笔比往日多了半分顿锋",
                "老驿已被对方接手，正在试探暗号是否失效",
            ),
            (
                "旧药铺空匣",
                "常去的柜台暗格被人用新漆盖过",
                "前卷残留的半份名册被人转移到了府外",
            ),
            (
                "迟到的家信",
                "邮印比信中日期晚了整整七日",
                "有人拆阅重封后才放行",
            ),
        ],
        &[
            (
                "缺角铜秤",
                "渡口货栈惯用的秤砣换了新绳",
                "过手银两与旧账早已对不上分量",
            ),
            (
                "反潮冰窖",
                "入冬前冰窖木栅留有新刨木屑",
                "有人在寒夜借运冰车藏匿旧信",
            ),
            (
                "无名当票",
                "市井典当行收进一枚磨平印面的旧佩",
                "旧线人物正在变卖身份远走",
            ),
        ],
        &[
            (
                "冷灶余炭",
                "废弃茶棚的灶膛里埋着未烧尽的竹签",
                "两拨联络人曾在同一夜先后落脚",
            ),
            (
                "双印驿票",
                "同一张路引背面多了一方淡朱副印",
                "府中暗线与关外商号早有旧契",
            ),
            (
                "改弦旧琴",
                "酒肆说书人换了常唱的旧曲末句",
                "这是通知各处散桩收网的暗曲",
            ),
        ],
    ];
    let chosen = sets[(next_num.max(0) as usize) % sets.len()];
    chosen
        .iter()
        .enumerate()
        .map(|(i, (label, surface, hidden))| ClueCard {
            id: format!("v{next_num}_c{}", i + 1),
            label: (*label).to_string(),
            surface_hint: (*surface).to_string(),
            hidden_meaning: (*hidden).to_string(),
            status: "unplanted".to_string(),
        })
        .collect()
}

/// Inserts a「纸背补记」annotation on an older post and supersedes its contradicted belief fact.
pub fn inscribe_marginalia(
    pool: &DbPool,
    fact_id: i64,
    from_post_id: i64,
    from_post_title: &str,
    inscribed_date: &str,
    new_truth: &str,
    note: &str,
) -> Result<Option<(i64, Vec<PostMarginalia>)>> {
    let conn = pool.get()?;
    let row: Option<(i64, String, i64)> = conn
        .query_row(
            "SELECT source_post_id, status, marginalia_written FROM memory_facts WHERE id = ?1",
            params![fact_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((target_post_id, status, written)) = row else {
        return Ok(None);
    };
    if target_post_id == from_post_id || status == "superseded" || written != 0 {
        return Ok(None);
    }
    let clean_note = sanitize_marginalia_note(note, 100);
    if clean_note.is_empty() {
        return Ok(None);
    }
    let now = utcnow_iso();
    conn.execute(
        "INSERT INTO post_marginalia (target_post_id, from_post_id, from_post_title, inscribed_date, note, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            target_post_id,
            from_post_id,
            from_post_title.chars().take(64).collect::<String>(),
            inscribed_date,
            clean_note,
            now,
        ],
    )?;
    conn.execute(
        "UPDATE memory_facts SET
            status = 'superseded',
            superseded_by_post = ?2,
            superseded_note = ?3,
            marginalia_written = 1,
            superseded_at = ?4
         WHERE id = ?1",
        params![
            fact_id,
            from_post_id,
            new_truth.trim().chars().take(140).collect::<String>(),
            now,
        ],
    )?;
    drop(conn);
    Ok(Some((
        target_post_id,
        list_marginalia_for_post(pool, target_post_id),
    )))
}

pub fn update_fact_status(
    pool: &DbPool,
    fact_id: i64,
    status: &str,
    note: Option<&str>,
) -> Result<bool> {
    let valid_status = match status.trim() {
        "active" | "confirmed" | "superseded" => status.trim(),
        _ => anyhow::bail!("invalid fact status; expected active, confirmed, or superseded"),
    };
    let conn = pool.get()?;
    let now = utcnow_iso();
    let n = if valid_status == "superseded" {
        conn.execute(
            "UPDATE memory_facts SET status = ?2, superseded_note = COALESCE(?3, superseded_note), superseded_at = ?4 WHERE id = ?1",
            params![
                fact_id,
                valid_status,
                note.map(|s| s.trim().chars().take(140).collect::<String>()),
                now,
            ],
        )?
    } else {
        conn.execute(
            "UPDATE memory_facts SET status = ?2, superseded_note = COALESCE(?3, superseded_note) WHERE id = ?1",
            params![
                fact_id,
                valid_status,
                note.map(|s| s.trim().chars().take(140).collect::<String>()),
            ],
        )?
    };
    Ok(n > 0)
}

pub fn inscribe_manual_marginalia(
    pool: &DbPool,
    target_post_id: i64,
    inscribed_date: &str,
    note: &str,
) -> Result<Vec<PostMarginalia>> {
    let clean_note = sanitize_marginalia_note(note, 160);
    if clean_note.is_empty() {
        anyhow::bail!("marginalia note cannot be empty");
    }
    let conn = pool.get()?;
    let now = utcnow_iso();
    conn.execute(
        "INSERT INTO post_marginalia (target_post_id, from_post_id, from_post_title, inscribed_date, note, created_at)
         VALUES (?1, 0, '站长手批', ?2, ?3, ?4)",
        params![
            target_post_id,
            inscribed_date.trim().chars().take(32).collect::<String>(),
            clean_note,
            now,
        ],
    )?;
    drop(conn);
    Ok(list_marginalia_for_post(pool, target_post_id))
}

pub fn list_marginalia_for_post(pool: &DbPool, post_id: i64) -> Vec<PostMarginalia> {
    let Ok(conn) = pool.get() else {
        return vec![];
    };
    let Ok(mut stmt) = conn.prepare(
        "SELECT id, target_post_id, from_post_id, from_post_title, inscribed_date, note, created_at
         FROM post_marginalia
         WHERE target_post_id = ?1
         ORDER BY id ASC",
    ) else {
        return vec![];
    };
    stmt.query_map(params![post_id], |r| {
        Ok(PostMarginalia {
            id: r.get(0)?,
            target_post_id: r.get(1)?,
            from_post_id: r.get(2)?,
            from_post_title: r.get(3)?,
            inscribed_date: r.get(4)?,
            note: r.get(5)?,
            created_at: r.get(6)?,
        })
    })
    .ok()
    .map(|it| it.filter_map(|r| r.ok()).collect())
    .unwrap_or_default()
}

pub fn list_recent_marginalia(pool: &DbPool, limit: usize) -> Vec<PostMarginalia> {
    let Ok(conn) = pool.get() else {
        return vec![];
    };
    let Ok(mut stmt) = conn.prepare(
        "SELECT id, target_post_id, from_post_id, from_post_title, inscribed_date, note, created_at
         FROM post_marginalia
         ORDER BY id DESC
         LIMIT ?1",
    ) else {
        return vec![];
    };
    stmt.query_map(params![limit as i64], |r| {
        Ok(PostMarginalia {
            id: r.get(0)?,
            target_post_id: r.get(1)?,
            from_post_id: r.get(2)?,
            from_post_title: r.get(3)?,
            inscribed_date: r.get(4)?,
            note: r.get(5)?,
            created_at: r.get(6)?,
        })
    })
    .ok()
    .map(|it| it.filter_map(|r| r.ok()).collect())
    .unwrap_or_default()
}

/// Dynamic N-gram anti-slop detector: finds 4–6 char CJK phrases recurring across >= 3 recent posts.
pub fn extract_dynamic_ngrams(recent_bodies: &[String]) -> Vec<String> {
    const STOP_CONTAINS: &[&str] = &[
        "王爷", "属下", "姐姐", "全真", "没有", "不是", "已经", "只是", "因为", "所以", "自己",
        "什么", "时候", "那里", "这里", "一个", "一样", "知道", "起来", "下来", "出来", "进来",
        "回去", "过去", "可以", "还是", "不会", "不能", "不要", "不知", "不过", "有些", "仿佛",
    ];
    let mut doc_freq: HashMap<String, usize> = HashMap::new();
    for body in recent_bodies {
        let mut seen_in_doc: HashSet<String> = HashSet::new();
        // Split strictly on non-CJK characters so phrases never cross punctuation.
        for chunk in body.split(|c: char| !('\u{4e00}'..='\u{9fff}').contains(&c)) {
            let chars: Vec<char> = chunk.chars().collect();
            for n in [4usize, 5, 6] {
                if chars.len() < n {
                    continue;
                }
                for win in chars.windows(n) {
                    let s: String = win.iter().collect();
                    if STOP_CONTAINS.iter().any(|w| s.contains(w)) {
                        continue;
                    }
                    seen_in_doc.insert(s);
                }
            }
        }
        for phrase in seen_in_doc {
            *doc_freq.entry(phrase).or_insert(0) += 1;
        }
    }

    let mut items: Vec<(String, usize)> = doc_freq
        .into_iter()
        .filter(|(_, count)| *count >= 3)
        .collect();
    // Prefer higher frequency, then longer phrase (more specific).
    items.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| b.0.chars().count().cmp(&a.0.chars().count()))
            .then_with(|| a.0.cmp(&b.0))
    });

    let mut selected: Vec<String> = Vec::new();
    for (cand, _) in items {
        // Deduplicate near-identical overlapping substrings already selected.
        if selected
            .iter()
            .any(|s| s.contains(&cand) || cand.contains(s))
        {
            continue;
        }
        selected.push(cand);
        if selected.len() >= 12 {
            break;
        }
    }
    selected
}
