# Roleplay Rust server

在独立副本 `roleplay-app-rust` 中实现，未改动主线 `roleplay-app`。

> 当前状态（2026-12-21 晚更新）：最新发布为 `1.0.9-beta-20261221`（versionCode `54`，源码 HEAD `a497fbc`，构建/发布提交 `854de16`），含非成人硬闸（`9c33052`）与 Android 中文兜底（`a497fbc`），并延续 1.0.8 的审查报告 A–E 五批修复与第 7 阶段；Rust 单测 603 passed / 0 failed（lib 302 + bin 301；server-rust 与 `643e232` 无差异，复用上轮结果），Android 174 tests / 28 XML / 0 failures（本轮实际执行，非 FROM-CACHE），BUILD SUCCESSFUL；APK 已交付并安装（2026-12-21 20:37:01，versionCode 54），**待真机验证与实模型验证**（详见 `../docs/交付清单-整改与修复实现审查-20261221.md`）。已实现完整业务模块、后台抽取/人格聚合/自动日记/主动消息 worker、成长/数据工具/剧情存档以及 Android 客户端适配。下方各“阶段”段落保留为历史记录；阶段三至阶段七中出现的“尚未迁移/仍待补齐”均为当时状态，后续阶段均已实现，以“当前已实现范围”和本节为准。

## 当前已实现范围
- 认证、角色、聊天 SSE、群聊、设置、世界书、记忆审查、成长/目标/事件/称呼、人格档案/锚点/训练/重建/回滚
- providers 档案与模型探测、OpenAI 兼容适配、模型列表、聊天探测、流式/非流式回退
- 数据工具：导出/备份恢复/全局搜索/剧情存档分支、自动状态、主动消息、自动日记
- 后台 worker：记忆抽取、人格聚合、自动日记、自动状态/主动消息
- **2026-12-21 追加（1.0.9 / v54，非成人硬闸）**：
  - `adult_gate.rs`：唯一判定口径沿用 `prompt::effective_nsfw`（全局关闭、角色关闭、年龄为空或未满 18，任一即关闭）；离线检测只覆盖“明确露骨成人内容/性请求”（亲吻、拥抱、喜欢等日常表达不在命中范围）；错误码 `adult_content_disabled` / `adult_content_blocked`（409），固定中文文案（输入：“当前仅支持非成人内容，成人内容已关闭，请调整消息后重试”；输出：“当前仅支持非成人内容，本次回复未采用，请调整话题后重试”）；
  - 关闭成人内容时：输入前拦截明显露骨请求；提示词过滤旧露骨历史并使用配置化的非成人指令（`prompt_modes.json` 的 `non_adult_line`）；模型输出命中露骨则丢弃不落库、标回合失败；覆盖普通聊天、重新生成、群聊、舞台、主动消息、摘要、手动/自动日记、角色初稿；主动消息和自动日记拦截后进程内冷却；群聊无回复角色也拦截；
  - Android：关全局后收起并锁定成人区；`ChatFailurePolicy` 对 `adult_content_blocked` / `adult_content_disabled` 缺 message 时固定中文兜底（`a497fbc`）；
  - 未构建/未验证记录：1.0.9 已构建并安装（2026-12-21 20:37:01），**尚未真机功能验证与实模型验证**。
- **2026-12-21 追加（1.0.8 / v53 历史，含 A–E 修复与第 7 阶段）**：
  - 记忆「让她忘记 / 恢复」：`POST /api/memories/{id}/forget|restore`，只维护 `memories.forgotten_at`，不删记录与版本历史（已废弃记忆返回 409 `memory_deprecated`）；
  - 提醒：`GET/POST /api/characters/{id}/reminders`，存入 `memories.kind='reminder'`（`type='cognition'`，内容 1–1000 字），每轮在 L4 相关记忆层优先注入、与普通记忆共用该层预算，可用遗忘/恢复停用或恢复；不进普通记忆/人格抽取候选；
  - 记忆证据只收角色（assistant）原话（C7）；后台状态/关系/成长更新不阻塞回复完成（`chat.rs` 后台 spawn），状态快照先标「更新中」；
  - 真实用量记录：`turns.prompt_tokens / completion_tokens` 优先采用上游 usage，缺失时用统一 token 估算（CJK 1 token/字，其它连续非空白每 4 字符向上取整）；done 事件带 usage；
  - 超长用户消息中文提示：单条上限默认 1200 token（`MAX_USER_MSG_TOKENS`），超限 422 `message_too_long`「用户消息过长：约 N tokens，超过单条上限 1200 tokens，请缩短后重试」；
  - 模式提示词外置 `config/prompt_modes.json`（`PROMPT_MODES_CONFIG` 可覆盖路径），缺失/格式错误返回中文 `prompt_modes_config_error`；
  - 数据库结构版本 `PRAGMA user_version = 1` 与旧库兼容升级（`SCHEMA_VERSION=1`、`init_db` 兼容 ALTER 保留数据）；
  - 共享核心 `server_core.rs`（`lib.rs` / `main.rs` 共用路由与初始化，当前 114 条 `.route(` 注册）；
  - 舞台风格在当前内容设置下不可用时自动改为「默契」，并在响应中返回 `style_adjusted` / `style_adjusted_message`；
  - A–E 健壮性：抽取/人格解析失败归 `Retry`（耗尽后释放回合并写 `memory_extract_alert`）、`parse_json_object` 支持说明文字/围栏外截取、failover 对 200 不可用响应（非法 JSON / 无 choices / 非 SSE 空流 / 首 token 前 error 帧）切换候选、`repair_meta_json` 支持逗号与裸字段修复、统一 `message_content` 支持字符串/数组 part/object.text、流式 `error` 任意非 null 识别、token 估算统一走 `prompt::estimate_tokens_pub`

## 阶段一已实现接口（历史）
- `GET /health`
- `POST /api/auth/login`
- `GET /api/characters`
- `GET /api/characters/{id}`
- `GET /api/chat/{id}/history`
- `GET /api/chat/{id}/messages`
- `GET /api/chat/{id}/messages/search`

已对齐最新 Python 服务端的响应字段、Bearer token 格式、分页游标、错误信封、META 历史清洗以及未读/主动消息字段。数据库使用 SQLite + `rusqlite` bundled；未新建库时按 `schema.sql` 初始化，已有最新库直接复用。

## 运行
```bash
AUTH_USERNAME=admin \
AUTH_PASSWORD=testpass \
AUTH_TOKEN_SECRET=test-secret-012345678901234567890123 \
DB_PATH=/tmp/roleplay.db \
PORT=18787 \
PROMPT_MODES_CONFIG=config/prompt_modes.json \
cargo run --release
```

## 验证结果
- 错误密码返回 401 `invalid_credentials`
- 未带 token 访问角色接口返回 401 `unauthorized`
- Rust 签发的 token 可被最新 Python `app.auth.verify_token` 验证通过
- 改密码写入 PBKDF2 哈希后，旧密码返回 401，新密码登录成功
- 角色列表/详情字段、消息分页 `before`、搜索和无效游标 422 均已验证
- 已验证能直接打开 Python 初始化的最新数据库

## 最新验证（2026-12-21 晚 · 1.0.9-beta-20261221 / v54）

| 项 | 结果 | 说明 |
|---|---|---|
| Rust 单测（1.0.9 构建；server-rust 源码与 `643e232` 无差异） | ✅ | lib 302 + bin 301 = **603 passed / 0 failed**（复用上轮结果） |
| Android 单测（1.0.9 构建） | ✅ | `:app:testDebugUnitTest :app:assembleDebug` BUILD SUCCESSFUL；**174 tests / 28 XML / 0 failures / 0 errors / 0 skipped**（本轮实际执行，非 FROM-CACHE） |
| APK | ✅ | `roleplay-single-v1.0.9-beta-20261221.apk`，27,008,437 bytes，md5 `3ec3b1d7a7848c23218a93c1e74b3554`，v2 debug 签名，仅 arm64-v8a，versionCode 54 |
| 交付 / 安装 | ✅ | 交付 `/sdcard/Download/DSH-Go/` 与 `release/`；2026-12-21 20:37:01 安装到手机（versionCode 54）；version-code 推进为 55 |
| 真机功能验证 / 实模型验证 | ⏳ 待做 | 尚未开始；不能写成已验收 |

## 历史验证（2026-12-21 19:46 · 1.0.8-beta-20261221 / v53）

| 项 | 结果 | 说明 |
|---|---|---|
| Rust 单测（HEAD `751cb06`） | ✅ | cbuild `roleplay-v53-rust-20261221`：`cargo test --locked --offline -- --test-threads=1`，lib 276 + bin 275 = **551 passed / 0 failed** |
| Rust arm64 release | ✅ | `cargo build --release --target aarch64-linux-android --locked --offline`（NDK 26.1.10909125）；产物进入 APK 的 `jniLibs/arm64-v8a/libroleplay_server.so` |
| Android 单测 | ✅ | `:app:testDebugUnitTest :app:assembleDebug` BUILD SUCCESSFUL；172 tests / 28 XML / 0 failures（本次 FROM-CACHE，Android 源码与 v52 相同） |
| APK | ✅ | `roleplay-single-v1.0.8-beta-20261221.apk`，26,977,481 bytes，md5 `6f0263d65189166bc92bb4181bf75165`，v2 debug 签名，仅 arm64-v8a，versionCode 53 |
| 交付 / 安装 | ✅ | 交付 `/sdcard/Download/DSH-Go/` 与 `release/`；2026-12-21 19:46:38 安装到手机（versionCode 53） |
| 真机功能验证 / 实模型验证 | ⏳ 待做 | 尚未开始；不能写成已验收 |

构建日志（构建机路径）：`/opt/android-build/roleplay-v53-rust-20261221/` 与 `/opt/android-build/logs/roleplay-v53-20261221-20261221-194236.log`。测试命令与交叉编译命令均可复现（需当次用户同意后才可在 cbuild 执行）。

## 阶段一尚未实现（历史记录，后续阶段已补齐）
- 写接口与真实聊天 SSE
- 其余业务模块（设置、成长、记忆、世界书、人设等）
- Android JNI 打包与真实前端联调（目前用 HTTP 契约测试验证）

## 真机原前端联调结果（2026-12-18）
- 用最新前端代码制作独立测试包 `com.dragon.roleplay.rusttest`（不改主线、不覆盖原应用），默认连接本机 `http://127.0.0.1:18788`，经手机 SSH 隧道连到云端 Rust 测试服务。
- 实际界面验证通过：
  - 登录页使用 Rust 服务返回的 token 进入成功
  - 角色列表显示“测试角色”“第二角色”，测试角色显示“1 条新消息”
  - 进入测试角色聊天，历史消息正确加载
  - 含 `<<<META` 的消息正文已清洗，页面显示“第一段正文”及“她的心里话”折叠卡
  - 搜索“rust”能返回并显示对应消息
- 测试 APK：`/sdcard/Download/DSH-Go/roleplay-fe-rusttest-debug.apk`（独立包，可卸载）

## 阶段二：真实聊天发送与 SSE（2026-12-18）
- 新增 `POST /api/chat/{id}/messages`：保存 user 消息与 turn，调用 active main provider，`text/event-stream` 返回 `turn_start` / `delta` / `done` / `error`。
- 支持 OpenAI-compatible 上游流式与非流式回退、`max_tokens_field`、extra headers、Bearer key、`PROVIDER_KEYS_FILE`/环境变量密钥。
- 支持 `client_msg_id` 幂等重复检查（409 `duplicate_message`）、最终 META 清洗与 `structured_json` 落库、turn 状态更新。
- 已用模拟 OpenAI 上游验证：SSE 增量、正文清洗、结构化字段、历史读取、重复消息 409。
- 已用手机上的真实前端测试包验证：在聊天输入框发送“前端发送测试”，收到上游回复并显示“她的心里话”卡片。

## 阶段二限制（历史记录，后续阶段已补齐）
- Prompt 仍只包含角色 seed、常驻世界书、最近历史与呈现要求；记忆检索、人格档案、成长/抽取、全部提示词分层尚未迁入 Rust。
- 暂无启动时 stale turn 回收、客户端断线后的完整 finalize 补偿、自动重试和流式 META 补全；后续补齐。
- 上游配置读取目前支持 `main` 与 active profile；完整的 providers CRUD/加密配置后续迁移。

## 阶段三：兼容读取接口（2026-12-18）
- 新增 `GET/PATCH /api/settings`
- 新增 `GET /api/characters/{id}/growth`
- 新增 `GET/PUT /api/characters/{id}/state`
- 新增 `/api/user-personas` 列表/创建/更新/删除，以及 `/api/characters/{id}/user-persona` 读取/切换
- 新增 `GET /api/characters/{id}/persona`（当前人格档案摘要）
- 真机前端验证：角色列表显示“关系·亲近 ｜ 服从·试探”；成长页显示 25 岁、成人内容开、关系亲近、与用户关系“朋友”、服从阶段“试探”、锚点“不说谎”。

## 阶段四：完整提示词分层（2026-12-18）
- 新增 `src/prompt.rs`，聊天前组装 L0–L7：
  - L0 固定系统提示、注入安全声明、成人/非成人内容模式、用户身份与“关于我”、词库
  - L1 常驻世界书、L2 绿灯世界书匹配（按 keys/scan_depth 与预算）
  - L3 self 记忆、L4 记忆关键词/别名/FTS 检索打分与预算
  - L5 人格档案（状态/置信度过滤）、成长关系/服从阶段、成长目标、当前状态/生活线、称呼、争执、前情提要
  - L6 最近历史（按预算从旧到新裁剪）
  - L7 无历史时的开场指令
- 支持提示词层开关环境变量 `PROMPT_L0_ENABLED`…`PROMPT_L7_ENABLED` 和主要预算环境变量。
- 非成人角色/关闭全局成人模式时，亲密/余韵模式降级为剧情；请求 `intimate`/`afterglow` 直接返回 409 `sfw_mode`。
- 验证：向模拟上游发出的请求已包含全部 L0–L5 测试内容、历史消息与 L7（无历史角色）；记忆命中、绿灯世界书命中和未命中过滤均正确。

## 阶段四当时待补齐（历史记录，已由后续阶段补齐）
- 记忆抽取/人格聚合/成长结算与 `turns.extraction_job_id` 队列尚未实现。
- 人格档案/世界书/记忆/摘要/里程碑等剩余 CRUD 与前后台任务未迁移。
- 提示词 token 估算未做 NFKC，停用词表只用了内置最小集；里程碑提示未注入。
- 无断线 finalize 补偿、首 token 前重试、META 补全重试。

## 阶段五（历史）：记忆与世界书接口 + 每轮成长（2026-12-18）
- 世界书：列表、单条读取、创建、修改、删除、绿灯预览、导出、导入（ST entries 对象/数组，支持 replace）。
- 记忆：列表（type/status/q/archived/conflict 筛选）、单条读取、创建、锁定、整理预览（重复/矛盾/替代组）。
- 聊天成功完成一轮后：关系分 +0.5、活跃日记录、关系阶段按阈值刷新（`growth_on_turn_done`）。
- 验证：世界书列表/预览命中“雨伞”且排除“火车”，创建灯塔条目成功；记忆列表返回完整字段，review 正常；导出符合 ST entries 结构。
- 说明：记忆编辑/版本/回滚、摘要/日记/里程碑等接口仍待迁移；记忆抽取 worker 与人格聚合尚未实现，因此目前记忆主要来自现有库/手动创建。

## 阶段六（历史）：记忆版本/编辑/回滚 + 摘要/日记/纪念日（2026-12-18）
- 记忆：版本列表、编辑（只追加新条目并替代旧条目）、回滚（按版本快照恢复并追加新条目）。
- 摘要（前情提要）：列表、创建、修改、删除。
- 日记：列表、创建、修改、删除。
- 纪念日：列表（计算 next_date / days_until）、创建、修改、删除。
- 验证：锁定记忆→编辑生成新条目与旧/新版本→回滚成功；摘要、日记、纪念日均创建并读回成功。
- 尚未迁移：摘要/日记的 AI 生成接口，记忆抽取 worker、人格聚合、断线补偿。

## 阶段七（历史）：成长配置接口 + 关于我（2026-12-18）
- 称呼按阶段读取/设置；关系阶段与 user_relation 设置；推进故事时间。
- 成长目标 CRUD；成长事件列表/创建（可选同步生成一条经历记忆）。
- 关系解锁清单；成长周报（目标统计、最近事件、新增记忆/摘要数、亮点）。
- `GET/PUT /api/settings/about-me` 用户资料。
- 验证：关于我更新、称呼、目标、事件（生成记忆）、解锁清单、周报、关系设置、故事时间均返回成功。
- 未迁移：成长重置/另存分支、锚点设置、训练事件、摘要/日记 AI 生成、记忆抽取 worker、人格聚合、断线补偿。

## 阶段八（历史）：后台记忆抽取 worker（2026-12-18）
- 每 N 个成功轮次入队 `memory_extract`（`EXTRACT_EVERY_N_TURNS`，默认 5），同会话 queued 任务按窗口合并；轮次写入 `extraction_job_id`，聊天 done 事件返回该 id。
- 启动后台 tokio worker（`EXTRACT_WORKER_ENABLED`，默认开；轮询 `EXTRACT_WORKER_POLL_S`），领取 queued job，调用 `extractor` 通道的非流式 OpenAI 兼容接口，解析 `{ops:[...]}`。
- 简化实现校验：op/type、keywords 2–6、confidence/importance、evidence.quote 必须在对应 turn 原文中、turn_id 必须属于本批、目标记忆存在且未废弃；confidence < 0.5 进入 pending。
- 支持 add / merge / supersede 写库（含自动版本快照）；失败按尝试次数退避重试（默认 3 次）。`persona_aggregate` 已由后台 worker 在最终事务内重读最新人格、合并提案并保护 locked 条目，不再在抽取事务内同步写人格。
- 端到端验证：发送“今天下雨了，借我雨伞好吗”后 done 返回 `extraction_job_id`，worker 成功从模拟 extractor 抽取并写入 1 条记忆，job=done，turn 绑定 job id。


> 交付说明（构建、启动、API 覆盖、验证与边界）见 `DELIVERY.md`。

## 阶段九/十：核心接口补齐、断线补偿与交付准备（历史，2026-12-18）
- 新增人格档案 profiles/rebuild/rollback；jobs 查询；providers 配置/档案/密钥/模型探测接口；proactive 设置与已读；相册/争执/邀约 CRUD；消息版本/编辑追加/重新生成；摘要与日记 AI 生成；成长锚点/重置/另存分支/训练事件。
- 聊天加入首 token 前 429/5xx/连接失败重试；启动和周期回收超时 streaming 轮次；StreamGuard 在客户端断线时保存已输出部分并标记 turn=cancelled。
- 新增 `DELIVERY.md` 交付说明、启动命令、环境变量、已验证项和已知限制。

## 阶段十一：差异补齐与自动化（历史，2026-12-18）
- NFKC/停用词/里程碑注入；抽取泛词与 merge 置信度；人格同义词、成长门槛和字段上限。
- 成长阶段刷新、训练门槛、记忆遗忘衰减。
- 正式脚本：`scripts/start.sh`、`stop.sh`、`backup.sh`、`run_smoke.sh`；冒烟测试 24/24 通过。
