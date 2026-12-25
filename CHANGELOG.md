# Changelog

本文件记录全真夜记各版本的主要变更。

## [3.1.1] - 2026-12-25

### Fixed & Optimized — Based on 50-Post Time-Progression Stress Test
- **批量归档/删除单一 Hugo 重建（~80× 提速）与可选记忆清理**：
  - `Publisher::unpublish_batch` 在单把锁内批量移除所有目标 `.md` 文件后仅触发 **1 次** Hugo 全量重建（修复此前归档 101 篇耗时 `233.17s` 的逐篇重建瓶颈）；
  - `POST /api/posts/batch` 单批上限从 `50` 提至 `200`，新增可选 `cleanup_memories: bool`（默认关闭），勾选时联动清理关联 `L2 article` 记忆及向量，并将关联 `active` 的 `memory_facts` 置为 `superseded`（绝不触碰 `L0` 核心记忆）；
  - `Posts.vue` 批量操作条同步新增默认不勾选的「同时清理关联文章记忆与旧断」选项。
- **`StoryLedger` 状态卫生修复**：
  - **随身物匣（`inventory`）**：新增 `normalize_item_stem`（将 `安神丸三丸` 归一为 `安神丸`）、`is_non_portable_fixture`（过滤铁锅/门板/桌案等固定器物）、自动裁剪已消耗/遗失/转交/归零物件，并严格执行 `10` 件随身硬上限（保留 4 件核心信物 + 最新物件）；
  - **身体印记（`body_marks`）**：新增第三方伤势守卫（拦截“姐姐左肩旧伤”等他人伤势混入全真印记），按部位原地合并更新（消除 4 条同名“近伤”重复），上限收敛至 `4` 条；
  - **NPC 名册去重**：剥离括号后缀与前缀/后缀别名匹配（`老陈` 归并 `东市老陈`，`姐姐（信中）` 归并 `姐姐`）。
- **容错 JSON 解析与阶段重试（降低 `FactExtractor` 14% 失败率）**：
  - 为 `EpisodePlan` / `CriticReview` / `ExtractedFact` / `VolumeArc` / `ClueCard` 增加 `deserialize_null_default` 与 `deserialize_flexible_i64`（容忍 `null`、字符串数字、代码围栏与尾逗号）；
  - 提升 `max_tokens`（Planner `1400→2000`、Critic `600→900`、FactExtractor `900→1500`、Rollover `1100→1600`），并为 Planner / FactExtractor / VolumeRollover 增加 1 次轻量 JSON 修复重试。
- **动态续卷防模板复刻与人格弧光漂移**：
  - `rollover_volume` 兜底卷名与线索卡轮转去重（彻底消除 V2/V3 同名《风起暗驿》与相同线索卡），LLM 续卷提示词显式禁止复用过往卷名并强制包含 `volume_number`，换卷后同步向 `StoryLedger` 写入新卷活跃伏笔；
  - `advance_after_publish` 新增 `protective_attachment`（护短执念）随剧情/盟友/认知推翻的双向微漂移（告别 50 篇冻结在 `6.5`）。
- **分阶段成本与延迟可观测性**：
  - `cost_records` 新增纯加法列 `stage`（保留既有 `CHECK` 约束），精确区分 `dm_director` / `writer` / `critic` / `fact_extract` / `dm_rollover` / `embedding` / `reflection`；
  - `GET /api/cost/summary` 新增 `by_stage` 聚合明细，`GET /api/cost/records` 返回 `stage` 字段。
- **细节与工程打磨**：
  - `sanitize_marginalia_note` 自动剥离 LLM 多余输出的 `纸背补记：` 前缀；
  - `volume_climax` 篇幅不再兜底吞掉 `decommissioned`（severity ≥ 5）撤桩悼词，留给下一篇以 `urgent_fragment` 独立落笔；
  - 动态高频 N-gram 反陈词回看窗口由 `15` 篇扩至 `30` 篇；
  - `llm.rs` 增补 `reasoning_effort: "none"` 并对不支持可选参数的网关统一做 `400/422` 自动剥离回退；
  - `.dockerignore` 补充排除 `backend/target`、`*.sqlite3`、`*.db` 等，大幅瘦身 Docker 构建上下文。

## [3.1.0] - 2026-12-25

### Changed — Comprehensive Admin Console Overhaul & Anti-Rot Architecture
- **模块化重构与反腐化守卫**：
  - 删除零引用死代码 `frontend/src/stores/config.ts`；新增语义化 CSS 工具与组件样式（消除核心视图内联样式）；
  - 新增 `<script setup lang="ts">` 模块化共享组件：`ActivityHeatmap.vue`、`QrCodeSvg.vue`（离线 SVG TOTP 二维码，零外链）、`TriggerWriteModal.vue`、`TaskReviewPanel.vue`、`SecurityCard.vue`、`WorldBibleCard.vue`、`WorldOutpostsCard.vue`、`WorldLedgerCard.vue` 与 `composables/usePolling.ts`；
  - 将 `World.vue` 拆分为轻量编排视图；
  - **彻底消除全部 `window.confirm()` / `window.alert()`**：统一迁移至异步 `confirmAction` 模态对话框；
  - **100% 双语 i18n 键名对齐**：清理 `zh-CN.ts` 11 个冗余错位死键、补齐 `en.ts` 的 `setup.*` 以及全部 179 个缺失键，并新增 **`AntiRotGuards.test.ts`** 持续守卫 `zh-CN`/`en` 零差异、零原生弹窗、零复活死 store；
  - 为 ESLint 配置 `@typescript-eslint/parser`，支持 Vue `<script setup lang="ts">` 零警告静态检查。
- **管理后台全页面体验升级**：
  - **首页（`Dashboard.vue`）**：新增近 30 日写作热力条（`activity_30d`）、一键休眠/唤醒按钮，点击「立即写一篇」弹出 `TriggerWriteModal`（支持选角色与留引子）；
  - **文章列表（`Posts.vue`）**：收敛顶部单一主按钮、移除重复的休眠/唤醒按钮，已发布文章支持「查看原文 ↗」直达前台，新增多选复选框与批量归档/删除操作条（`POST /api/posts/batch`）；
  - **文章编辑（`PostEdit.vue`）**：支持编辑 `tags` / `series`（所属卷宗）、只读展示「纸背补记」、正文实时字数统计、快捷 Markdown 工具栏（引用/加粗/分隔线）与 `Ctrl/Cmd+S` 保存；
  - **任务与详情（`Tasks.vue` / `TaskDetail.vue`）**：非终态任务自动页面可见性感知轮询（`usePolling`），详情页内嵌可视化 `TaskReviewPanel`（DM 暗簿指令、候选角度、质检与审稿四维评分、实际 Prompt 折叠查看）；
  - **系统设置（`Settings.vue`）**：挂载 `SecurityCard`（修改管理员密码 + 离线 SVG 二维码 2FA），新增分类快捷标签页与底部悬浮未保存变更条（含变更项计数与一键还原）；
  - **世界引擎控制台（`World.vue`）**：支持全量 138 处暗桩检索/按道口与状态筛选/可选展示原始节点映射、撤回未消费投石、随身物匣增删、伏笔线结案/重开、手工镌刻纸背补记、待印证旧断确认/归档与休整天数设定；
  - **全局外壳（`App.vue` / `AppSidebar.vue`）**：侧边栏新增实时运行状态点（正常/休眠）、前台博客外链与版本号角标；检测服务端版本更新时弹出轻量化刷新横幅。

### Added — Backend APIs, Audit Catalog & Ghost 3.0
- **`GET /api/health/ping`**：返回crate当前版本号（`version`），支撑前端版本更新提示。
- **`GET /api/dashboard`**：新增连续 30 日 `activity_30d`（`date`/`posts`/`chars`）与 `is_hibernating` 状态。
- **`GET /api/posts/{id}` & `POST /api/posts/batch`**：详情返回 `marginalia` 数组；批量接口支持归档/删除（单次上限 50 篇，自动下线已发布静态文件并记审计）。
- **世界引擎写操作接口（`api/world.rs`）**：新增 `GET /api/world/outposts`、`DELETE /api/world/events/{event_id}`、`POST /api/world/inventory`、`PUT /api/world/threads/{thread_id}`、`POST /api/world/marginalia`、`PUT /api/world/facts/{fact_id}`、`POST /api/world/rest`。
- **审计目录补齐（`utils.rs`）**：新增 10 条 v3.0/v3.1 事件中文映射标签（`world.*`、`narrative.story_rest`、`post.batch`）。
- **Ghost 3.0 迁移格式（`ghost.rs`）**：升级 `GHOST_VERSION = "3.0"`，完整导出并向后兼容导入 `world_outposts.json`、`world_events.json`、`memory_facts.json`、`post_marginalia.json`（含 `persona_id` / `post_id` 自动重映射）及 `world.dm_api_key`。
- **自动化测试增强**：新增 `v31_world_mutations_and_posts_batch_and_ping_version`、`v31_ghost_v3_exports_and_imports_world_tables` 与前端 `AntiRotGuards.test.ts`。

## [3.0.1] - 2026-12-25

### Fixed — Admin UI Visibility & Live Persona Sync
- **新增独立管理页面 `/admin/world`（「世界与暗桩」）**：侧边栏直达入口，集中展示卷宗与可折叠《暗簿》（DM 上帝视角真相、NPC 表里立场、线索卡状态）、一京五道暗桩户口簿与重点名册、随身物匣与身体印记、活跃伏笔线、纸背补记与待印证旧断，以及带道口筛选的「投石入水」控制台。
- **修复「设置页」默认隐藏世界引擎区块**：将 `world` 加入 `Settings.vue` 默认基础分组并移除默认折叠；补齐 `inferCategory` 中的 `world: 'world'` 映射；修复 `normalizeValue` 布尔默认值转换；新增「测试 DM 模型」按钮。
- **提升首页可见性**：将 Dashboard 世界引擎与投石入水卡片上移至首屏指标卡正下方，并提供一键跳转 `/admin/world` 按钮。
- **扩展 `GET /api/world/state`**：返回 `npc_agendas`、`active_facts` 与 `notable_outposts`（最多 24 处重点暗桩，优先展示撤桩/失联/临期节点）。
- **版本显示对齐**：同步 `frontend/package.json` 与 `package-lock.json` 版本号至 `3.0.1`（此前 `/admin/about` 仍显示 `2.1.0`），并补齐「世界引擎与暗桩」模块介绍。
- **生产库同步**：将线上 `personas.id = 1`（全真）的 `identity_setting`、`worldview_setting` 与 `sensory_lexicon`（`normal` / `uptime_long`）同步为 v3.0 设定（保留既有 `stability_params` / `scene_pool` / `language_style`）。

## [3.0.0] - 2026-12-25

### Added — Living World, Dual-POV DM Engine & Diary Soul
- **《风起陇西 × 琅琊榜 × 聂隐娘》世界圣经与双视角 DM 引擎（`world_dm.rs`）**：
  - 将创作系统彻底拆分为《暗簿》（DM 上帝视角：卷宗大纲、隐藏真相、NPC 表里立场、线索卡）与《明账》（Writer 第一人称视角：仅获亲历表象与误读空间，绝不剧透幕后真相），自然产生“不可靠叙述者 × 读者上帝视角”的剧本杀式张力；
  - 默认预置第一卷《青石暗渡》（8 张线索卡，承接历史 `#123/#124/#125` 剧情），卷末高潮结束后自动归档余波并滚动开启下一卷；
  - 支持 `world.dm_base_url` / `world.dm_api_key` / `world.dm_model_id` 独立异构 DM 模型覆盖（留空自动复用主 LLM 配置）。
- **`vps.gp` 「一京五道」暗桩户口簿与零现代词差分传感器（`outpost_sensor.rs`）**：
  - 兼容 Komari 公开节点列表 JSON（安全处理离线节点 `metrics: null`），将真实节点按地区映射至「京畿九坊 / 东海泊道 / 西域商道 / 关外朔漠 / 南疆瘴道」；
  - 持久化绑定古典店铺代号与守桩人笔迹微档案，仅检测真实状态差分（失联 / 恢复 / 骤忙 / 租契将满 / 新辟暗桩），连续 3 次失踪触发 **「撤桩烧账」** 无声悼词（severity 5）；
  - 强制经过 `check_modern_words` + ASCII 拦截守卫，确保 **严格零现代词** 泄漏进暗桩信号。
- **双时间轴记忆事实（`memory_facts`）与「纸背补记」（`post_marginalia`）**：
  - 持续记录全真在过往夜记中形成的判断/疑心；当新夜记明确推翻旧判断时，在不修改 `posts.content_markdown` 原文的前提下，通过纯 Markdown 引用块自动在旧文章底部追加淡墨「纸背补记」并触发 Hugo 原子重建；
  - 编辑或回滚已发布文章时自动保留已镌刻的纸背补记。
- **随身物匣、身体印记与动态 N-gram 反陈词**：
  - `StoryLedger` 新增结构化 `inventory`（佩剑、残纸、安神丸、靛蓝旧帕、半枚火漆印）与 `body_marks`，并在发文后追踪物件增减/耗损/遗失与新旧伤变化；
  - 自动从近 15 篇已发布正文中提取跨 ≥3 篇复现的 4–6 字高频短语注入冷却清单；
  - DM 导演引入 Verbalized Sampling（先发散构思 3 个不同切入方案再择优展开）。
- **七副日记面孔与呼吸感篇幅解锁**：
  - `急夜残札`（220–720 字）/ `常态夜记`（750–1650 字）/ `勘验簿页`（450–1200 字）/ `夹页誊抄`（500–1300 字，支持 `> ` 引用他人信札并豁免引用块人称检测）/ `无事清夜`（380–1050 字）/ `惊梦碎笔`（280–850 字，由身心耗损度触发）/ `卷末长夜`（1350–3400 字）；
  - 审稿 Critic 感知体裁目标篇幅，不再误罚短札体；
  - 赋予全真“三道活人裂缝”（自尊暗恼、极窄护短、暗棋自醒）并随卷宗缓慢漂移人格弧光。
- **零现代词硬性 QA 守卫（`qa.zero_modern_words`）**：可选开启，拦截现代科技/服务器/现代器具词汇并触发定向重写。
- **管理后台与「投石入水」接口（`api/world.rs`）**：新增 `/api/world/state`、`/api/world/probe/sync`、`/api/world/inject`，Dashboard 集成世界引擎总览与「投石入水」表单（120 字内王府密令 / 茶楼风闻 / 门缝残笺），Settings 新增 `世界引擎与暗桩` 与 `qa.zero_modern_words` 双语配置项。
- **可选「剧情休笔」（`world.allow_story_rest`）**：默认关闭；开启后允许 DM 跳过定时发文槽位 1–2 日以模拟奔波或养伤。
- **可一键回滚保障**：新增 `scripts/rollback_v2_1.sh`（支持 `--dry-run` / `--execute`）及完整 v2.1.0 镜像标签、SQLite 快照与 Hugo 内容备份方案；数据库表结构变更严格为纯新增（`CREATE TABLE IF NOT EXISTS`），不修改既有业务表列。

### Changed
- 更新 `presets/quanzhen/persona.json` 融合《风起陇西 × 琅琊榜 × 聂隐娘》世界肌理与三道活人裂缝，修正默认感官词典中的第二/第三人称残留。
- 更新 `layouts/partials/extend_head.html`，为纯 Markdown「纸背补记」补充轻墨批注样式（适配 PaperMod 浅色/深色模式）。
- 同步更新 `README.md`、`README.en.md`、`AGENTS.md`、`doc/database_schema.sql`、`doc/database_migration.md`、`doc/项目总纲.md`、`doc/工程实施文档.md` 至 Rust 核心与 v3.0.0 架构。

## [2.1.0] - 2026-12-25

### Added — Living Story Engine & Anti-Repetition Overhaul
- **动态故事账本（`StoryLedger`）**：新增 `backend/src/engine/story_ledger.rs`，持久追踪活跃伏笔线（`active_threads`）、NPC 名册（`npcs`）、身体/随身状态（`physical_state`）、近 12 篇结构化事件档案（`recent_episodes`）与冷却意象标签（`cooldown_motifs`）；内置全真 97 篇历史连载的忠实初始设定（邕州旧档、青石渡、姐姐南行延期、北院砖松；老赵、小陆、姐姐、东市老陈、周管事）。
- **二十四节气与月相时间锚点**：按当前真实日期本地推算节气、季节、近似月相与氛围提示，注入当期夜记。
- **7 种叙事文体与 5 种开场钩子强制轮转**：`外勤实录 / 物证旧档 / 市井暗察 / 克制对白 / 行路断章 / 旁人侧写 / 生活缝隙` 避开最近 4 篇文体；强制约 35–40% 篇幅中王爷不直接出场，打破“三人封闭房间”循环。
- **多阶段生成管线（Planner → Writer → Critic → Fact Extractor）**：
  - **Planner**：动态构思新事件、新地点、核心物件、开场钩子与 3–4 个剧情节拍，彻底告别 23 条静态场景循环；
  - **Writer**：上下文精简至 ~1,500–1,800 tokens，回避清单仅传极短标签不再塞入 14 段旧开场原文（消除粉红大象效应），启用 `frequency_penalty` / `presence_penalty` 与动态温度（遇到不支持 penalty 的网关自动回退）；
  - **Critic**：文学编辑视角 4 维打分（新鲜度/具象度/声口/推进感），低分自动触发最多 1 次定向润色；
  - **Fact Extractor**：发文后提取结构化剧情事实写入 L2 记忆，并真实推进 `StoryLedger` 伏笔与状态。
- **QA 反套话密度检测（`cliche_ok`）**：拦截高频武侠 AI 陈词滥调（`灯焰跳了一下`、`微不可察地`、`袖中攥紧`、`指甲抵进掌心`、`咯吱一声` 等）以及 `"时辰 + 日头/光从……漏下来"` 开场套路，触发定向重写。

### Fixed
- 修复 `sensory.rs` 注入 `scope:container` 调试标签到中文 Prompt 的问题；纯 `normal` 负载时不再每日复读同一句感官套话；默认感官词典改为第一人称/中性描写。
- 修复 `anti_perfection` 在低负载 VPS 上形同死代码的问题，增加每 7 篇一次的自然节奏触发。
- 修复 `narrative.rs` 世界线第 10 年（150 篇）后永久卡死的问题，支持循环演进新阶段。
- 修复 `context_builder.rs` 记忆检索 Query 长期写死固定人设长文导致召回雷同的问题，改为按当篇主线伏笔与事件动态检索。
- 管理后台任务快照 `context_snapshot.rendered_prompt` 保存完整 Writer 用户提示词，便于复盘定位。

## [2.0.0] - 2026-12-25

### Major — Rust Core Rewrite
- 后端 `backend/` 全面由 Python/FastAPI 重写为 **Rust (Axum 0.8 + Tokio + rusqlite + r2d2)**，二进制体积大幅缩减、常驻内存显著降低、单容器非 root (`quanzhen`) 运行。
- **100% 兼容**现有 Vue 3 管理后台、Hugo Builder Sidecar、Caddy 网关及存量 SQLite 数据库（含 Python `$2b$12$` bcrypt 哈希、Fernet 密文与全部 16 张业务表）。
- 向量存储改为紧凑 `f32` LE BLOB（兼容读取历史 JSON TEXT 向量），并修正维度不匹配时的余弦相似度计算。

### Security
- `ENCRYPTION_KEY` 环境变量存在时也强制清理历史 `system_config` 中的明文 `system.encryption_key`；密钥文件不可写时直接 fail-fast，不再回退明文落库。
- `users.token_version` JWT 服务端吊销：登出或修改密码后旧令牌立即失效。
- `2FA` 加固：移除 `/api/auth/2fa` 的 CSRF 豁免；已启用 2FA 时重设需验证密码与动态码，临时密钥隔离至 `totp_pending_secret_enc`。
- SSRF 防护与同源密钥保护：`test-llm` / `test-embedding` / `notify` / `probe-blog` 拦截私网与内网地址，防止 `api_key == "******"` 跨源外泄密钥。
- `SETUP_TOKEN` 可选保护首次初始化接口；Webhook 常量时间鉴权拒绝空令牌；Ghost 导入在解压前严格校验 zip bomb 与配置白名单。
- 限流器按可信代理 CIDR 解析真实客户端 IP，避免反向代理下共享限流桶。
- Docker Compose 默认转发 `ENCRYPTION_KEY`、`SETUP_TOKEN`、`TRUSTED_PROXY_CIDRS`、`LLM_REQUEST_*` 等环境变量，并启用 `json-file` 日志轮转（10m × 3）。

### Reliability & Bug Fixes
- 修复升级地雷：`caddy/entrypoint.sh` 仅在 `/runtime/Caddyfile` 不存在或为空时写入默认模板，不再覆盖已有域名与 TLS 配置。
- 修复 `backup.` 配置前缀缺失导致保存自动备份设置 422 的问题；补齐跨字段校验（`qa.min_length <= qa.max_length`、`duplicate_threshold <= duplicate_block_threshold`）。
- 调度器改为原生 Tokio 调度：补齐心跳、真正按间隔采样的感知任务、每日清理（审计/PV/感知/事件）与超 24 小时待签发提醒、自动 WAL 安全 SQLite 备份。
- 内存衰减尊重 `decay_strategy == "never"` 与 `is_core`（温和下限 0.25）；反思任务提升 `max_tokens` 至 1200、记录成本并丢弃空/截断输出；一致性评分改为本地缓存计算。
- QA 识别缺失或维度不匹配的 `post_vectors` 为 `incomplete_index` 并转人工复核。
- 任务编排原子 CAS 状态转移（`approve_task` / `abort_task`）、并发门控 `Semaphore(1)` 与取消令牌、连续失败 ≥3 触发告警。
- 发布器加锁、原子写入+唯一单调构建信号、构建失败回滚、支持删文/归档/改 slug 时自动 `unpublish`；禁止直接发布失败/熔断/中止或 QA 硬失败任务关联草稿。
- 遥测接口过滤常见爬虫与无头浏览器 UA（含服务端与前端双层过滤），IP 匿名化为 `/24` 或 `/64`。
- 前端修复：401 自动跳转登录页、2FA 中间态不再提前标记 `isLoggedIn`、移除 Settings 误弹的成功 toast、Dashboard 错误提示不再静默吞掉、PostEdit/PersonaEdit `nextTick` 后重置脏标记、修正 `sensory.io_high_threshold` 单位说明为 `MB/s`。
- 修复 `scripts/smoke_test.py` 2FA 端点为 `/api/auth/login/2fa`，并新增 `/api/health/ready` 探针校验。
- CI 工作流切换为 Rust `cargo fmt --check` / `cargo clippy --all-targets -- -D warnings` / `cargo test`。

## [1.4.3] - 2026-07-10

### Security / Reliability
- 加密主密钥优先 `ENCRYPTION_KEY` 或 DB 旁 `.encryption_key` 文件，迁移出 `system_config` 明文。
- 生产拒绝 `ALLOW_FAKE_LLM`；生产关闭 OpenAPI `/docs`。
- Cookie 会话 CSRF：Origin/Referer 校验中间件；Webhook 鉴权失败不落库；HMAC 支持 `X-Timestamp` 绑定。
- telemetry 限流收紧；Setup 预算恢复为 1/20 USD 默认。

### Fixed
- 目录监控与调度/API 共用 `runtime_factory`，修复 folder_monitor 漏传 `config_store` 导致叙事失效。
- QA 长度不足改为硬失败（重写/拒绝签发），避免短文经高风险签发绕过。
- 非法 `publish_target` 返回 400；Caddy 镜像 Caddyfile 变更时刷新 runtime 配置。
- Ghost「快速快速」错别字；次要页 i18n 补强。

### Docs / Ops
- 审阅报告与 P1/P2 台账；总纲/工程实施同步 1.4；版本号统一 1.4.2→1.4.3 本版。
- smoke 支持 2FA / `QZ_SKIP_2FA`；hugo-builder healthcheck；AGENTS 产品不变量。

## [1.4.2] - 2026-07-10

### Fixed
- 生成链路回归：fake LLM 正文补足至默认 `qa.min_length=900` 以上，标题按 seed 区分；未显式降门槛的生成/webhook 用例补 `qa.min_length` 夹具，消除 `circuit_open` 误熔断。
- `doc/database_schema.sql` 的 `users` 表补齐 2FA 列（`totp_*` / `recovery_codes_hash`），与 `init_database` 迁移一致。
- `doc/database_migration.md` 迁移辅助函数名更正为 `_ensure_column`。
- 前端 ESLint：清理 unused 与可自动修复的格式 warning；`npm run lint` 启用 `--max-warnings=0`。

## [1.4.1] - 2026-07-10

### Added
- 闲笔小彩蛋：约每 10–14 篇强制/随机一篇「没事可做」夜记（胭脂水粉、糖水、缝袖、买花等），收束常带「王爷不派任务」的淡刺，声口仍克制。

## [1.4.0] - 2026-07-10

### Added
- 长线叙事规划器 `narrative_planner`：影中五阶段（0–10 年）、关系主音轮转、五类场景轮转、本篇任务卡。
- 配置项 `narrative.enabled`、`narrative.posts_per_world_year`（默认 15 篇≈1 世界年，约 3–5 个月真实发文对应 6–10 年影中年华）。
- QA：标题同名拒绝、开场 40 字指纹近复制检测（`qa.opening_similarity_threshold`）。
- 篇级记忆增强（关系主音/场景大类/禁用意象）与 L1 世界线状态记忆自动 upsert。

### Changed
- 默认 `qa.min_length` 提到 900，抑制姿态速写短文。
- 全真人格文案补「夜记写法硬约束」与「长线世界」；启动时对缺省文案的默认人格软升级。
- 生成上下文近篇扩展到 8 条并带开场指纹回避清单。

### Tests
- 新增 `test_narrative_planner`、`test_qa_opening_title`；调整生成去重用例开场，避免与新规则冲突。

## [1.3.0] - 2026-07-10

### Added
- 管理员 TOTP 两步验证：支持启用/确认/关闭、登录二阶段校验和一次性恢复码。
- 统一错误码目录与响应 `message_key`，前端错误描述优先按 i18n key 翻译。
- 自动数据库备份：支持设置页开关、Cron、保留份数、自动 `auto-` 快照与状态接口。
- 备份页展示自动备份状态、下次运行时间，并区分自动/手动数据库快照。

### Changed
- Login、Settings、Ghost、PersonaEdit、PostEdit 补全新增文案 i18n。
- 设置字段翻译支持带点号的配置键，避免 schema 字段在英文模式下回退中文。

### Tests
- 增加 2FA 登录/恢复码、错误 `message_key`、自动备份 prune 覆盖。
- 验证：后端全量 pytest、ruff、前端 vitest 与 production build。

## [1.2.0] - 2026-07-10

### Added
- 全局 Toast 与统一确认对话框（危险操作二次确认）。
- 设置页简单/全部模式、字段搜索；设置字段中英文翻译。
- 首页待签发队列（可直接签发）；预算接近提示。
- 路由懒加载；任务轨迹/发布决策/cron 文案 i18n。

### Changed
- 补全管理后台剩余中英文案与空状态引导。
- 删除未使用的旧 Navbar 组件。

## [1.1.1] - 2026-07-10

### Added
- 管理后台中英文切换（默认中文），侧栏/登录/首页等核心文案与状态标签支持双语。
- 语言偏好保存在本地 `localStorage`，刷新后保持。

### Notes
- 设置页字段级帮助文案仍以中文 schema 为主，分组标题已支持英文；后续可继续补全字段级翻译。

## [1.1.0] - 2026-07-10

### Changed
- 管理后台全面切换为浅色默认、左侧栏导航的干净 SaaS 风格界面。
- 导航与文案人话化：角色设定、长期记忆、发文任务、备份与迁移等。
- 首页改为「状态 + 下一步动作 + 待办」，高级健康/域名信息默认折叠。
- 旧版后台 UI 已本地备份，可按需回滚。

### Notes
- 正式入口仍为 `http://<IP>:5210/admin/`；域名站点不开放后台（设计如此）。

## [1.0.10] - 2026-07-09

### Fixed
- Hugo 发布完成判定改为按 build signal 精确匹配，避免接受上一轮构建的陈旧 `status=ok`。
- 重启恢复：保留 `waiting_human_signoff` 任务；仍处于 `queued` 的任务会在启动后按原事件重新投递。
- 中文记忆关键词降级检索改用字/双字与混合分词，不再依赖空格分词。

### Changed
- 记忆检索改为候选池裁剪（核心 + 最近 + 权重补齐），避免全表扫描。
- 感知采样显式标注容器/宿主机视角；支持 `SENSORY_HOST_ROOT` + `sensory.source_mode=host`。
- 新增 `/api/health/metrics` 进程与业务指标端点。
- 前端关键层（api/stores/utils）TypeScript 化；Dashboard/Memories/PersonaEdit 抽出共享模块降低单文件体积。
- 文档版本与工程实施说明同步到 1.0.10。

## [1.0.9] - 2026-04-28

### Added
- 发布健康检查与测试站可达性验证：补充博客入口、控制台入口、核心 API 的 smoke test 流程。
- 质量策略新增 `qa.required_perspective=first_person`，后台设置页可配置叙事人称。
- 生成追踪记录 LLM `finish_reason` 与请求输出上限，便于排查模型截断。

### Fixed
- 修复 AI 正文被 `max_tokens=1000` 截断仍被发布的问题；截断会自动重写，重试耗尽则失败。
- 修复第二人称正文可被发布的问题；命中“你/您”等第二人称叙事会自动重写，重试耗尽则失败。
- Hugo sidecar 构建启用 `--cleanDestinationDir`，删除文章后旧静态页面不再残留。
- 修复无域名、Cloudflare 代理、博客入口探测和发布决策展示中的多处误导性状态。

### Changed
- 正文生成默认输出上限调整为 `llm.max_tokens=2400`。
- 版本号统一升至 1.0.9（pyproject.toml、package.json、package-lock.json、backend/__init__.py、backend/config.py）。

## [1.0.8] - 2026-04-24

### Added
- 关于页面（/admin/about）：项目介绍、快速上手、功能模块说明和常见问题
- API Key 显示按钮：密钥字段支持点击"显示"从后端解密展示真实值
- 可视化调度选择器：高级设置中的复查时间和维护时间改为频率下拉 + 时间选择器，无需手写 cron
- POST /api/config/reveal 接口：安全解密并返回指定密钥字段的明文值
- 审计日志 API 支持分页与筛选

### Fixed
- SQLite PRAGMA（foreign_keys、busy_timeout、WAL）改为 engine event listener，确保连接池每条连接都正确设置
- Ghost 导入添加字段白名单和 zip 炸弹防护（256 MB 压缩 / 2.5 GB 解压上限）
- 登出时 delete_cookie 补齐 httponly 和 samesite 参数
- 记忆衰减添加权重下限，防止权重衰减到 0
- 人格查询优先过滤 is_active，避免选中已停用人格
- 滑动窗口限流器添加定时清理，防止内存泄漏
- X-Forwarded-For/X-Real-IP 仅在对端为 Cloudflare IP 时信任
- Hugo 配置 TOML 字符串转义换行符，防止注入
- QA 禁用词检测改为大小写不敏感
- 感知引擎时间差判断修正为非负检查
- 重试生成不再累积原始 prompt
- PostEdit/PersonaEdit 表单脏标记延迟到数据加载后注册，修复 3 个前端测试
- StabilityGauge hint 改为 computed 保证响应性
- Setup 页密码提示从"至少 12 位"修正为"至少 8 位"
- 前端路由添加 404 兜底重定向
- Docker Compose caddy depends_on 改为 service_healthy 条件

### Changed
- 版本号统一升至 1.0.8（pyproject.toml、package.json、backend/__init__.py）
- .gitignore egg-info 条目改为通配符 `*.egg-info/`
- cron 字段类型从文本框改为 schedule 可视化选择器

## [1.0.7] - 2026-04-23

### Added
- 场景骰子（scene_pool）：从全局硬编码迁移到每个人格独立的 JSON 字段，支持自定义场景池
- 任务列表页（/admin/tasks）：新增任务管理界面，支持状态筛选和分页
- 前端表单离开保护：PostEdit、PersonaEdit、Settings 页面添加 `onBeforeRouteLeave` 未保存提醒
- Setup 页面表单验证：密码最低 8 位、域名格式校验
- 配置键白名单：`ConfigEntry` 添加前缀校验，防止写入未知配置
- GitHub Actions CI：后端 lint + 测试、前端构建 + 测试、Docker 构建验证
- Docker healthcheck：core 和 caddy 容器添加健康检查
- ESLint + Prettier：前端代码风格统一配置

### Fixed
- `folder_monitors.py`：`add_monitor` 从 raw dict 改为 Pydantic schema 验证
- `webhook.py`：`request.json()` 添加异常捕获和类型校验
- `ghost.py`：文件下载添加 `resolve().is_relative_to()` 防目录穿越
- `memory_engine.py`：embedding 失败时记录 warning 日志而非静默忽略
- `setup.py`：初始化流程包裹 try/except，失败时回滚数据库
- `auth.py`：cookie secure 标志改为从 `Settings.is_production` 读取
- `scheduler.py`：`_scheduler_timezone()` 未初始化时记录 warning

### Changed
- 版本号统一为 1.0.7（pyproject.toml、backend/config.py）
- ruff 行宽从 100 调整为 120，忽略 B008（FastAPI Depends 模式）
- 全量 lint 修复：527 条告警清零

## [1.0.6] - 2026-04-19

### Added
- 默认全真人格 v3：丰富的身份设定、世界观、语言风格、禁忌清单、感知词典
- 自动识别旧版全真人格并升级到 v3
- 审计日志页面（/admin/audit）
- Ghost 导入导出与数据库备份功能
- 发布决策引擎：QA + 人工签发 + 自动发布三级路径

## [1.0.0] - 2026-04-14

### Added
- 初始版本发布
- FastAPI 后端 + Vue 3 前端 + Hugo 静态站点生成
- 人格系统、记忆系统、感知引擎
- LLM 内容生成管线（Context → Prompt → Generate → QA → Publish）
- 定时写作调度
- Docker 三服务部署（core + caddy + hugo-builder）
