# Rust 服务端交付说明

## 最新交付状态（2026-12-21 晚 · 1.0.9）

- 最新发布：`1.0.9-beta-20261221`（versionCode `54`；源码 HEAD `a497fbc`；构建/发布提交 `854de16`）。含非成人硬闸（`9c33052`：关闭成人内容时输入前拦截、历史过滤、配置化非成人指令、输出兜底不落露骨内容；覆盖普通聊天/重新生成/群聊/舞台/主动消息/摘要/手动+自动日记/角色初稿；主动消息和自动日记冷却；Android 设置关全局后收起锁定）与 Android 中文兜底（`a497fbc`）。
- 构建与单测：Rust lib 302 + bin 301 = **603 passed / 0 failed**（server-rust 与 `643e232` 无差异，复用上轮结果）；Android `:app:testDebugUnitTest :app:assembleDebug` **BUILD SUCCESSFUL**，**174 tests / 28 XML / 0 failures / 0 errors / 0 skipped**（本轮实际执行，非 FROM-CACHE）。
- APK：**27,008,437 bytes**；md5 `3ec3b1d7a7848c23218a93c1e74b3554`；v2 debug 签名；仅 `arm64-v8a`；包名 `com.dragon.roleplay.rusttest`；交付 `/sdcard/Download/DSH-Go/roleplay-single-v1.0.9-beta-20261221.apk` 与 `release/` 同名文件。
- 手机安装：2026-12-21 20:37:01 安装成功（versionCode 54）；**尚未真机功能验证 / 实模型验证**。
- 版本号：`android/version-code.txt = 55`（下一次构建用）；TODO.md 未勾选 8 条，第 124 条为“非成人硬闸修复（待真机验证）”。
- 历史交付记录（1.0.5 v50 / 1.0.6 v51 / 1.0.7 v52 / 1.0.8 v53 等）见下方历史状态与各历史小节。


## 启动

```bash
cd /root/workspace/roleplay-app-rust/server-rust
cargo build --release
DB_PATH=/path/to/app.db \
HOST=127.0.0.1 PORT=18787 \
AUTH_USERNAME=admin AUTH_PASSWORD=change-me \
AUTH_TOKEN_SECRET=replace-with-long-random-secret \
PROVIDERS_CONFIG=config/providers.json \
MAIN_API_KEY=... EXTRACTOR_API_KEY=... \
./target/release/roleplay-server-rust
```

本地 HTTP 中转或内网地址需要 `UPSTREAM_ALLOW_PRIVATE=true`；默认要求公网 HTTPS。模式提示词配置默认读 `config/prompt_modes.json`，可用 `PROMPT_MODES_CONFIG` 覆盖路径；缺失或格式错误会返回中文错误 `prompt_modes_config_error`。

## 已实现

- 健康检查、登录、token 鉴权、修改密码、角色创建/查询/修改/删除、清空聊天、seed-draft
- 聊天历史/分页/搜索、真实流式聊天 SSE（turn_start/delta/done/error）、重复消息 409、META 清洗与 structured_json
- L0–L7 提示词分层：系统提示、内容模式、蓝/绿灯世界书、self/检索记忆、人格/成长/状态/称呼/争执/摘要、历史、开场指令
- 世界书 CRUD、预览、导入导出；记忆 CRUD/锁定/编辑/版本/回滚/整理；记忆「让她忘记 / 恢复」（`POST /api/memories/{id}/forget|restore`，仅维护 `forgotten_at`、保留记录与版本）；提醒（`GET/POST /api/characters/{id}/reminders`，`memories.kind='reminder'`、内容 1–1000 字、每轮在 L4 优先注入）；记忆证据只收角色（assistant）原话
- 第 7 阶段（1.0.8 合入）：真实用量记录（`turns.prompt_tokens/completion_tokens`，优先上游 usage、缺失走统一估算）、超长用户消息中文提示（默认上限 1200 token，`MAX_USER_MSG_TOKENS`）、共享核心 `server_core.rs`、数据库 `user_version=1` 与旧库兼容升级、模式提示词外置 `prompt_modes.json`、舞台风格调整提示
- 审查 A–E 修复：抽取/人格解析失败转 `Retry` 并耗尽释放 + 告警、`parse_json_object` 容错、failover 200 不可用响应切换（非法 JSON / 无 choices / 非 SSE 空流 / 首 token 前 error 帧）、`repair_meta_json` 逗号与裸字段修复、统一 `message_content` 支持数组 part、流式 `error` 任意非 null 识别、token 估算统一 CJK 口径
- 后台记忆抽取 worker：轮次入队、extractor 调用、证据 grounding、add/merge/supersede、失败退避
- 人格聚合 worker：证据校验、生成 persona_profiles/items 新版本；persona 列表/重建/回滚
- 成长：关系/故事时间/称呼/目标/事件/解锁/周报/锚点/重置/另存分支/训练事件列表与创建
- 摘要/日记/纪念日 CRUD；摘要/日记 AI 生成
- proactive 设置与已读；jobs 查询；providers 配置/档案/密钥/模型探测基础接口
- 相册、争执、邀约 CRUD
- 客户端断线时 StreamGuard 保存部分回复并把轮次标记 cancelled；启动及每 30 秒回收超时 streaming 轮次；首 token 前 429/5xx/连接失败重试
- provider 配置写入地址校验（默认公网 HTTPS，禁止危险 header、key env allowlist）

## 已验证

- 空库启动、登录、聊天 SSE、META 清洗
- L0–L7 分层内容进入上游请求（含绿灯世界书、记忆检索、L7 开场）
- 世界书预览/创建/导出；记忆列表/版本/编辑/回滚
- 抽取 worker 端到端：聊天 done 返回 extraction_job_id，worker 写入记忆并绑定 turn
- 人格聚合 job 端到端：生成 persona_profiles.version=1 和 persona_items

## 最新验证（2026-12-21 晚 · 1.0.9-beta-20261221 / v54）
- Rust 单测：lib 302 + bin 301 = **603 passed / 0 failed**（server-rust 与 `643e232` 无差异，复用上轮结果）。
- Android 单测：**174 tests / 28 XML / 0 failures / 0 errors / 0 skipped**（本轮实际执行，非 FROM-CACHE）；BUILD SUCCESSFUL。
- APK 27,008,437 bytes，md5 `3ec3b1d7a7848c23218a93c1e74b3554`，v2 debug 签名，仅 arm64-v8a；已交付并安装（2026-12-21 20:37:01，versionCode 54）；version-code 55。
- 真机功能验证与实模型验证**尚未进行**（非成人硬闸与 Android 中文兜底待真机验证）。

## 历史验证（2026-12-21 19:46 · 1.0.8-beta-20261221 / v53）
- Rust 单测（HEAD `751cb06`）：lib 276 + bin 275 = 551 passed / 0 failed（cbuild `roleplay-v53-rust-20261221`）。
- Android 单测：`BUILD SUCCESSFUL`，172 tests / 28 XML / 0 failures（本次 FROM-CACHE，Android 源码与 v52 相同）。
- APK 已交付并安装（19:46:38，versionCode 53）；真机功能验证与实模型验证**尚未进行**。
- 客户端断线：turn 变 cancelled，已输出部分“第一段”保存为 assistant 消息
- 摘要/日记 AI 生成、proactive、jobs、providers GET/PATCH、相册/争执/邀约、成长重置/分支

## 已知限制

- 抽取 worker 的校验/合并/冲突组仍为简化实现；persona_aggregate 的部分裁决语义未逐项对齐 Python
- 人格重建/回滚接口是本地过滤与复制版本实现，不是完整重新调用模型的聚合流程；完整审计流程仍以 Python 参考实现为准
- 世界书预览已返回真实 token 近似值与预算裁剪 dropped 列表，但仍使用与 Python 不完全相同的 token 估算
- 无正式 old-schema migration 框架；只支持新库初始化或最新完整 schema 库（用户确认跳过旧迁移）
- 验收依赖脚本/模拟上游；尚无独立自动化测试目录
- 未恢复 Android/JNI 单 APK 集成；当前为独立 Rust 服务端交付

## 审查修复（2026-12-19）

- 人格聚合：模拟上游区分 memory_extract 与 persona_aggregate 响应；冒烟脚本先构造 observed 记忆，再走抽取 merge → persona_aggregate job → 版本递增并核验新人格条目 evidence_ids，避免把初始种子人格误判为 worker 成功
- 角色修改：`PATCH /api/characters/:id` 支持仅改 `name`（不再强制要求 age），同时保留 age/nsfw 校验
- 提示词：`PROMPT_L6_ENABLED=false` 真正停止注入历史；`BUDGET_L7` 真正裁剪首次消息提示
- 记忆版本：手动创建记忆（版本 1）、锁定记忆（追加版本）与成长事件创建记忆都会写入 `memory_versions` 快照
- providers：`?probe=chat` 现在会真实请求 `/chat/completions` 并校验 choices/message，不再只调用 `/models` 加标记
- 记忆 review 重复检测加入相似度判定；世界书预览补充真实 `approx_tokens` 与 `dropped`
- 冒烟：29 passed / 0 failed；另以独立捕获上游的临时测试验证 L6 关闭不注入历史、L7 按 token 预算裁剪。

## 本轮追加补齐（验收前）
- 消息版本列表、编辑追加（append-only）、assistant 重新生成。
- providers 配置/档案/密钥/模型探测接口；proactive 设置/未读/已读；jobs 列表与详情。
- 相册、争执、邀约 CRUD；摘要/日记 AI 生成。
- 成长锚点、人格重置、另存分支、训练事件列表与创建；人格档案列表/详情/重建/回滚。
- 首 token 前重试、启动及周期 stale streaming 回收、客户端断线 StreamGuard 部分回复保存。
- 新增 `UPSTREAM_ALLOW_PRIVATE` 地址校验、provider key env allowlist、危险 header 拦截。

## 真实模型验证（DeepSeek）
- 已用 `https://api.deepseek.com/v1` / `deepseek-chat` 完成真实验证：
  - 流式聊天 SSE 正常，返回“雨伞啊……我看看。有一把，不过伞骨好像有点歪了，你介意吗？”
  - 结构化 META 正确拆出 scene/thought/actions/status
  - 记忆抽取 worker 真实调用成功：第二条消息抽取并写入 2 条 inferred 记忆（“最喜欢喝热可可”“最讨厌突然下雨”），证据 quote 与 turn 对齐
  - 摘要、日记 AI 生成接口真实返回中文内容
- 项目默认配置已指向 DeepSeek，无密钥配置保存在 `config/providers.json`；密钥只保存在服务器端 `data/provider_keys.json`（0600）或环境变量 `MAIN_API_KEY`/`EXTRACTOR_API_KEY`，接口和日志不回显。

## 差异补齐与自动化（2026-12-18）
- 提示词：token 估算与文本比较加入 NFKC；检索使用 `config/retrieval_stopwords.json`；L5 注入最近共同纪念日/剩余天数。
- 记忆抽取：泛词读取 `config/extract_stopwords.json`；merge 置信度按独立 turn 数加权，不再重复计入本 turn。
- 人格聚合：值归一化使用 `config/persona_synonyms.json`；按种子人格/关系/服从阶段执行新特质门槛、2 条证据门槛、self_grown 上限和每字段 12 条上限。
- 成长：实现关系/服从阶段刷新、训练事件关系门槛与锚点保护、事件最多推进一档、记忆遗忘衰减（每轮和故事时间推进时执行）。
- 脚本：`scripts/start.sh`、`scripts/stop.sh`、`scripts/backup.sh`、`scripts/run_smoke.sh`（自动启动 mock 与临时服务并运行 smoke_test.py）。
- 验收：`scripts/run_smoke.sh` 通过，24 passed / 0 failed；另用捕获上游请求验证了“共同纪念日：相识纪念日”已注入提示词。
- 旧数据库迁移：用户确认没有旧数据，跳过该迁移框架。


## 第二轮对抗审查修复（2026-12-19）

- 人格聚合最终写入改为 Immediate 事务内重读最新档案，锁定条目强制保留；移除抽取事务中的同步 aggregate_persona 路径，避免证据被清空和额外版本
- providers `?probe=chat` 要求 choices 非空且 message.content 有非空文本/内容片段；空回复判 bad_response
- 世界书预览复用运行时 NFKC 归一化与 ASCII 词边界匹配，补 `matched_message_indexes`，`dropped` 对齐 `{uid,position,approx_tokens}`，预算取服务端 `BUDGET_L2`
- 记忆 review 使用顺序敏感的 LCS 相似度（阈值 0.82，前缀上限 600 字符），矛盾检测按共享关键词所在分句的否定极性判断
- 角色 PATCH 拒绝空请求、未知字段和错误字段类型
- L7 预算不足时整条省略，不注入截断指令
- 冒烟脚本改为随机端口并强制检查子进程就绪；mock 区分摘要/日记/探测/抽取/人格聚合；新增并发锚点锁定、无同步人格写入、NFKC 预览、记忆 review 噪声与 PATCH 校验回归测试；最终 37 passed / 0 failed，另验证 L7 预算不足整条省略、预算充足完整注入、空聊天响应探测失败


## 第三轮对抗审查修复（2026-12-19）

- 人格写入统一事务化：锚点、重置、分支、训练事件、人格重建/回滚都在 `BEGIN IMMEDIATE` 事务内读取最新人格或源数据后再写，避免跨接口旧快照覆盖
- 人格聚合最终 Immediate 事务内重新查询 observed/locked 证据记忆，已废弃/失效证据的提案会被拒
- 记忆 review：否定极性处理多字例外/双重否定/转折与分句/多次关键词出现，单字关键词避开常见复合词（如“熊猫”），关键词排序；长文本相似度不再截断 600 字，采用前后缀剥离后再做精确位并行 LCS，不使用 bigram Dice 或近似回退
- 历史裁剪：单条历史超过剩余预算时整条省略，不再强制保留
- 聊天探测：内容片段只接受合规 `type=text` 且非空文本的对象，裸字符串/图片片段不算
- 角色 PATCH 对零字节或非法 JSON 也返回 422；README 顶部状态同步更新
- 冒烟脚本失败返回非零退出码；mock/服务就绪都做最终断言；并发锚点与无同步人格测试改用 jobs 状态屏障；补充零字节 PATCH、世界书 dropped 预算、聊天探测空响应负例


## 第四轮对抗审查修复（2026-12-19）

- 人格聚合最终事务内重读角色阶段/seed/NSFW 并重算 uses_seed/stage_index；与模型调用前快照不一致时整批提案按 stage_changed 拒绝
- 提示词预算按完整分层标题、换行和最终块字符串计费，并在消息组装后断言总输入不超过 input_budget
- 否定作用域支持“无论/不论/不管…都/也…”取后续谓语句极性
- 单字复合词边界移除“猫咪/狗狗”同指屏蔽，补充“猫腻/狗血/狗腿/狗仔/狗屁/走狗”等非动物复合词
- 长文本相似度回退改为精确位并行 LCS，修掉反序文本被误判重复
- 人格写入增加进程内互斥排队（避免大档案并发忙等待超时 503），并优化 persona_items 预编译批量插入
- 冒烟脚本使用 `curl -fsS` + 健康 JSON 校验，随机端口冲突自动重试
- README 顶部范围与 DELIVERY 相似度说明同步更新
- 最终验证：冒烟 40/40，第三轮审查脚本全部通过（含阶段快照拒绝、预算硬上限、否定作用域、猫咪/猫腻/不得不、长文本反序不重复）；5000 条人格 70 并发锚点全部 200（约 28 秒）


## 第五轮对抗审查修复（2026-12-19）

- 冒烟脚本增加随机 INSTANCE_ID 与绑定成功就绪码 READY_NONCE：mock `/models` 与后端 `/health` 回显实例 ID，脚本必须读到本次子进程日志里的 READY 行再校验健康与存活；端口被其他服务占用或复用同 ID 慢启动时不会误用外部实例
- `set_relation` 与锚点等所有 seed_json 读改写统一走 PERSONA_WRITE_LOCK + BEGIN IMMEDIATE 事务，修复并发保存关系时丢失锚点
- 否定判断补：不可能不/不可能没/没有理由不/没理由不 等双重否定；移除“不错”通用删除以避免“不错过”误判；“不管/无论/不论”标记本身不再当作否定词
- 单字复合词边界：补猫头鹰/猫眼石/狗熊/狗尾草；移除猫粮/猫砂/狗粮屏蔽
- 记忆审查为 LCS 计算增加总工作量预算（600,000,000，约 6 亿 word 操作单位）；预算不足的对跳过，不保证后续每对都执行，超大集合达到预算后停止后续相似度计算，仍继续做矛盾的轻量判断
- README 旧阶段“仍待补齐/尚未迁移”段落明确标注为历史记录，顶部状态统一说明


## 第六轮对抗审查修复（2026-12-19）

- 否定判断改按谓词短语作用域：支持“也/又”并列切分、“不讨厌/不反感”兼容语义、“不错”与“不错过”区分；补“不可不/不能没有/没理由没有/非…不可”等框式双重否定
- 记忆审查先做长度/前后缀/相等快筛，只有真正进入位并行 LCS 的对才扣预算；响应增加 similarity_truncated / pairs_checked / pairs_skipped / contradiction_truncated；否定极性按（记忆、关键词）缓存并加矛盾检查上限
- 人格条目列表返回 id；训练事件 target_item_id 可按真实 id 接受/拒绝/识别锁定
- 单字复合词补猫眼/猫耳朵/猫爪草/狗尾巴草/狗不理等，保留猫粮/猫砂/狗粮命中
- 冒烟启动增加 READY_NONCE 就绪码，必须由本次子进程绑定后打印；同实例 ID 慢启动也不会误连外部服务
- set_relation 严格校验对象结构、未知字段、类型和长度（stage 1..16、user_relation ≤80），错误返回 422，不再静默截断/清空
- 冒烟补充记忆审查正例：重复命中、矛盾命中、双重否定兼容、猫头鹰屏蔽、猫粮命中
- 修正交付文档中的预算数值与端口说明，README 阶段标题补充历史标注
- 最终验证：冒烟 41/41（含审查正例）；否定/复合词/关系校验/target_item_id/跨长度预算脚本通过；200 条×4000 字随机审查约 2.7~3.1 秒；200 条×4000 字全共享关键词矛盾检测约 2.7 秒；同实例 ID 慢启动与端口占用场景均自动换端口成功且外部库零写入


## 第七轮对抗审查修复（2026-12-19）

- 记忆审查先按 bigram/minhash 候选分数排序，高相似候选优先进入精确 LCS，4000 字、8% 字符替换的近重复位于最旧位置也能命中；响应补充 duplicates_truncated / pairs_type_ignored
- 创建角色时调用 ensure_seed_anchors，初始人格中命中 anchors 的条目直接 locked（confidence 0.95），未命中 observed；训练打回 anchor_locked
- 训练事件移除 target_item_id 绕过同字段锚点检查；target_item_id 必须为当前人格条目且 field/value 一致；null 表示省略，number/bool/array/object/空串/空白串返回 422；找不到返回 target_not_found，field/value 不一致返回 target_mismatch，旧版本失效 id 返回 target_stale，事件列表与数据库保存 target_item_id（旧库自动 ALTER 加列）
- 同一对检测为矛盾时排除出 duplicates，避免诱导错误合并
- 否定判断改为谓词情感极性：不讨厌/不反感/不反对兼容喜欢，同时与讨厌/反感/反对判冲突；补忍不住/情不自禁/无所谓/无条件/不得了/没有人不/不可以不/不可以没有等习语与双否；非…不可只匹配真实框式结构；也/又并列保留主语归属
- 单字复合词上下文：狗不理包子/猫冬屏蔽，猫耳朵按食品语境屏蔽、字面猫耳朵命中；狗不理字面按主语处理
- set_relation 改为 JsonRejection 映射 422；省略 user_relation 时保留旧值，显式空字符串才清空
- 记忆审查矛盾上限调整为 120,000 可触发阈值，并增加极性缓存
- 文档同步上述契约


## 第八轮对抗审查修复（2026-12-19）

- 修复特殊否定嵌套：移除“不讨厌/不反感…”早退与清理，改为先做双重否定规范化再做情感极性；“不是不讨厌/并非不反感/没有人不讨厌”等按负向处理，不再反转
- “也/又”并列按谓语标记判断前半是否为纯主语，复合主语和长主语也继承后半谓语极性
- seed 规范 item 统一由 seed_canonical_items 生成；anchors 数组元素保留整体，经边界拆分映射到规范条目并校验，boundaries 锚点不再被静默丢弃
- 记忆审查候选改用 32 位独立 seed MinHash 签名，按归一化估计相似度排序；不再使用未归一化 bottom-k 交集计数，避免共享模板 decoy 挤占预算
- 猫耳朵食品语境词补充 面/汤/炒/炸/蒸/煮/小吃/点心/饭/粉/皮
- 文档、API.md、根 DB_SCHEMA.sql 与 README 历史标注同步

- 第八轮验证：冒烟 41/41；嵌套否定、长/复合主语、boundaries 锚点、MinHash 抗挤占、猫耳朵食品语境、target_mismatch 顺序、旧库迁移与并发均通过；200×4000 审查约 2.9 秒；对抗 decoy 场景命中真实近重复


## 第九轮对抗审查修复（2026-12-19）

- 记忆审查增加顺序敏感位置签名（位置桶+字符 MinHash），候选分改为集合分数×位置分数归一化，并保留 10% 尾部预算按位置分重试被主预算跳过的候选；共享片段换序 decoy 不再挤占真实近重复
- growth/reset 复用 character_api 的 seed_canonical_items 与 ensure_seed_anchors，boundaries 拆条与锚点 locked 状态重置后保留
- “也/又”主语识别增加名词化结构（的人/的主人/的猫/的狗等），修复“养猫的人也不喜欢他”等长主语误判
- 猫耳朵食品语境改为“猫耳朵”前后邻近搭配，排除后面/前面/面朝上/粉粉的/皮破了/被汤烫等字面反例
- 双否补充 没有谁不/无人不/没有人会不/没有人能不/没有人敢不 等量词情态模式
- boundaries 分隔符统一含中英文逗号；显式锚点无效并全部被过滤时回退首条规范条目（已在文档说明）
- roleplay-app-rust 根目录 API.md / DB_SCHEMA.sql 与 roleplay-app 副本同步，training_events 含 target_item_id 与 target_* reason 契约

- 第九轮验证：冒烟 41/41；换序 decoy 198 条攻击 hit=True（约 3.3 秒）；reset 后 boundaries 仍 locked；长主语与猫耳朵全部语义反例通过；API.md、根 DB_SCHEMA.sql 已在两套项目根同步。


## 第十轮直接修复（2026-12-19，按用户要求收尾）

- 记忆审查改用“每条记忆本地候选排序 + 全局公平轮转配额”，不再只按全局分数消耗预算；顺序指纹升级为 512 个位置桶上的 4-gram 序列签名
- 猫耳朵食品判定支持多字关键词，补充“是一种小吃/是面食/很好吃/面很香”等句式与粉红/粉刺/皮很等字面保护
- 量词情态双否泛化：没有谁/没有人/无人/谁 + 会/能/敢/可能/愿意/肯/可 + 不/没
- growth/reset 将规范化后的 anchors 写回 seed_json，旧无效锚点与未拆分 boundaries 不再与人格状态不一致
- API.md 统一锚点上限 9、创建/分支状态码按 Rust 实际 200 记录，并写明无效锚点回退与边界分隔符；Android 人格页锚点上限改为 9
- 收尾规则：对抗审查除非用户特别说明最多 3 轮；本轮之后不再为极端对抗样本无限追加修复

- 已知边界：极端三重否定如“没有谁不会不讨厌猫”不纳入交付阻塞，记为语言启发式已知限制。


## 单 APK 内嵌后端（2026-12-19）

- 产物：`/sdcard/Download/DSH-Go/roleplay-single-v1.1.7-rusttest.apk`
- 包名：`com.dragon.roleplay.rusttest`，版本：`1.1.7-rusttest`（versionCode 21），应用名：`面具 · 对话`
- 安装包内含 `lib/arm64-v8a/libroleplay_server.so`（Rust 服务端 JNI 本地库）与默认配置资产；启动时自动在应用私有目录初始化数据库、配置和本机登录凭据，通过 127.0.0.1 临时端口提供原有 API。
- 首次使用需在设置页的模型服务处填入模型 API 密钥；密钥保存在应用私有目录，不随安装包分发。
- 已通过构建、冒烟 41/0 与 APK 静态检查（本地库、JNI 符号、配置资产、包信息）；当前没有可用 adb 设备连接，尚未完成真机安装启动确认。
