# API.md

> **2026-12-21 晚更新提示**：本文早期阶段章节保留设计期历史口径（部分端点如 `/api/generate` 等从未在 Rust 版本注册，以 `server-rust/src/server_core.rs` 路由表为准）。**当前 Rust 实现的端点、错误码与最新口径见文末 §11**，最新构建 `1.0.9-beta-20261221`（versionCode 54，源码 `a497fbc`，构建/发布提交 `854de16`，已安装、待真机/实模型验证；1.0.8 为历史）。

> 版本 v3.8（总控硬约束最终版 v5.1）· 2026-12-17 · 状态：**已确认并实现阶段 1–6 + 中转站档案 + 成长系统后端 + 消息版本**（v3.7 新增 AI 拟种子草稿、自动调教识别、消息新版本/重新生成、视角权重；安卓界面与知识库风格页待做）
> 服务端唯一权威；安卓全功能客户端只调用本文件接口。端点标注所属 Phase；**未到阶段的端点不注册（404），不返回假数据**。
> 统一前缀 `/api/...`（阶段 1 已定），健康检查为 `GET /health`。

---

## 0. 通用约定

| 项 | 约定 |
|---|---|
| Base URL（开发） | `http://127.0.0.1:8787` |
| Base URL（生产） | 待定（阶段 9，默认云服务器容器）；安卓登录页可配 `baseUrl` |
| 认证 | 除 `GET /health`、`POST /api/auth/login` 外，全部要求 `Authorization: Bearer <token>`；缺失/无效/过期 → 401 `unauthorized` |
| 编码 | UTF-8 JSON；SSE 为 `text/event-stream; charset=utf-8` |
| 时间 | UTC ISO-8601 毫秒文本（`2026-12-17T06:31:21.123Z`） |
| 请求追踪 | 响应头 `X-Request-Id` |
| 分页 | `?limit=&cursor=` → `{"items":[...],"next_cursor":"<opaque>|null"}` |
| 幂等 | 发消息带 `client_msg_id`（UUID）；重复 → 409 `duplicate_message` + `details.existing_turn_id` |
| 错误信封 | `{"error":{"code":"...","message":"...(不含密钥)","details":{...可选}},"request_id":"..."}` |
| 未知路径/方法 | 404 `not_found` / 405 `method_not_allowed`（同信封） |
| 限流 | 登录失败按 IP：`LOGIN_MAX_ATTEMPTS=5 / LOGIN_WINDOW_S=60`；API 按 token：`API_RATE_LIMIT_PER_MIN=120`；超限 429 `rate_limited` + `Retry-After` |

### 0.1 对象模型

```jsonc
// Character（gender 合法值为 女|男|其他；旧库/旧角色默认女）
{"id":"chr_…","name":"临","gender":"女","created_at":"…","updated_at":"…"}

// Chat
{"id":"chat_…","character_id":"chr_…","title":"","created_at":"…","updated_at":"…"}

// Message
{"id":"msg_…","chat_id":"chat_…","character_id":"chr_…","role":"user|assistant|system",
 "content":"…","turn_id":"turn_…","client_msg_id":"uuid|null","created_at":"…"}

// WorldEntry
{"id":"we_…","character_id":"chr_…","uid":"wharf","keys":["灯塔","港口"],"content":"…",
 "constant":false,"position":20,"scan_depth":3,"created_at":"…","updated_at":"…"}

// Memory（含派生字段 archived / independent_evidence）
{"id":"mem_…","character_id":"chr_…","type":"self|cognition|experience|resonance",
 "content":"…","keywords":["咖啡店"],"aliases":["老地方"],"evidence":"…",
 "confidence":0.7,"status":"inferred|observed|locked|deprecated","importance":0.6,
 "source_turns":["turn_…"],"supersedes":null,"conflict":null,
 "archived":false,"independent_evidence":1,
 "created_at":"…","updated_at":"…","last_used_at":null,"archived_at":null}

// MemoryVersion
{"id":"mv_…","memory_id":"mem_…","version":2,"snapshot":{...},"created_at":"…"}

// PersonaProfile
{"id":"per_…","character_id":"chr_…","version":3,"summary":"…","items":[PersonaItem...],"created_at":"…"}

// PersonaItem（value_normalized 为归一化同一性键：trim/小写/折叠空白/同义词映射）
{"id":"pet_…","field":"traits","value":"…","value_normalized":"…","status":"observed","confidence":0.7,"evidence_ids":["mem_…"]}

// ProviderChannel（来自 config/providers.json；永不含密钥，api_key_configured 表示服务端 env 是否有值）
{"channel":"main","type":"openai","base_url":"https://…/v1","api_key_env":"MAIN_API_KEY",
 "default_model":"gpt-x","timeout_s":60,"supports_json_schema":false,"api_key_configured":true}

// Job
{"id":"job_…","character_id":"chr_…","chat_id":"chat_…|null","type":"memory_extract|persona_aggregate",
 "status":"queued|running|done|failed","attempts":0,"payload":{...},"last_error":null,
 "created_at":"…","finished_at":null}
```

ID 前缀：`chr_ / chat_ / turn_ / msg_ / we_ / mem_ / mv_ / per_ / pet_ / job_`（服务端生成）。

### 0.2 端点总表

| 方法 | 路径 | 阶段 | 说明 |
|---|---|---|---|
| GET | `/health` | P1 | 免认证健康检查 |
| POST | `/api/auth/login` | P1 | 登录，发 token |
| POST | `/api/generate` | P1 | 双通道 LLM 代理（流式/非流式透传） |
| GET | `/api/characters` | P2 | 角色列表 |
| POST | `/api/characters` | P2 | 创建角色 |
| GET | `/api/characters/{character_id}` | P2 | 角色详情 |
| PATCH | `/api/characters/{character_id}` | P2 | 改角色名 |
| DELETE | `/api/characters/{character_id}` | P2 | 删除角色（无不可逆数据时） |
| GET | `/api/chat/{charId}/messages` | P2 | 历史消息（只读分页，`before` 游标） |
| GET | `/api/chat/{charId}/history` | P2 | 最近 N 条消息（升序） |
| GET | `/api/characters/{cid}/world-entries` | P2 | 世界书列表 |
| POST | `/api/characters/{cid}/world-entries` | P2 | 新建世界书条目 |
| GET | `/api/characters/{cid}/world-entries/{entry_id}` | P2 | 条目详情 |
| PATCH | `/api/characters/{cid}/world-entries/{entry_id}` | P2 | 修改条目 |
| DELETE | `/api/characters/{cid}/world-entries/{entry_id}` | P2 | 删除条目（用户手写维护） |
| POST | `/api/characters/{cid}/world-entries/preview` | P2 | 绿灯匹配预览（无副作用） |
| GET | `/api/characters/{cid}/memories` | P2 | 记忆列表 / 检索（FTS/LIKE） |
| POST | `/api/characters/{cid}/memories` | P2 | 人工新增记忆（可带 supersedes / locked） |
| GET | `/api/memories/{memory_id}` | P2 | 单条记忆 |
| GET | `/api/memories/{memory_id}/versions` | P2 | 版本列表 |
| POST | `/api/memories/{memory_id}/lock` | P2 | 显式锁定 → `locked` |
| POST | `/api/memories/{memory_id}/rollback` | P2 | 显式回滚到指定版本（新增 + supersedes） |
| GET | `/api/characters/{cid}/persona` | P2 / 阶段 4 | 当前人格档案（无档案返回 v0 空骨架；阶段 4 起可读聚合结果） |
| POST | `/api/characters/{cid}/memories/preview` | P3 | L4 确定性检索预览（无副作用） |
| POST | `/api/admin/extract` | P3 | 手动入队一次抽取（立即返回 job，后台 worker 执行） |
| GET | `/api/jobs` | P3 | 抽取/人格任务列表（只读） |
| GET | `/api/jobs/{job_id}` | P3 | 任务详情（含 ops / review） |
| POST | `/api/admin/persona-aggregate` | 阶段 4 | 手动入队一次人格聚合（立即返回 job，后台 worker 执行） |
| GET | `/api/characters/{cid}/persona/profiles` | 阶段 4 | 历史档案列表（元信息） |
| GET | `/api/persona-profiles/{profile_id}` | 阶段 4 | 指定历史档案（含条目） |
| POST | `/api/characters/{cid}/persona/rebuild` | 阶段 4 | 证据重算 + 归一化重复项归并 |
| POST | `/api/characters/{cid}/persona/rollback` | 阶段 4 | 显式回滚到指定版本（复制快照为新版本） |
| POST | `/api/chat/{charId}/messages` | 阶段 5 | 发消息，SSE 流式返回（与 GET 历史同路径） |
| GET | `/api/turns/{turn_id}/trace` | 阶段 5 | 该轮 Prompt 各层 token / 条目 / dropped |
| GET | `/api/providers` | 阶段 6 | 两通道配置（不含密钥，只回 `api_key_configured` 布尔） |
| PATCH | `/api/providers/{channel}` | 阶段 6 | 修改通道配置（写 providers.json，原子替换） |
| POST | `/api/providers/{channel}/test` | 阶段 6 | 连通性测试（`?probe=chat` 最小 chat；不回显 key 与上游 body） |
| POST | `/api/providers/{channel}/models` | 中转站 | 拉模型列表（不崩，失败 ok=false） |
| POST | `/api/providers/{channel}/select` | 中转站 | 把 main/extractor 切到某档案 |
| POST/PATCH/DELETE | `/api/providers/profiles[/{name}]` | 中转站 | 中转站档案增改删（在用不可删） |
| POST | `/api/providers/profiles/{name}/test` | 中转站 | 档案探测 `?probe=models 或 chat` |
| POST | `/api/providers/profiles/{name}/models` | 中转站 | 档案模型列表 |
| GET | `/api/memories/{memory_id}/chain` | P5 | supersedes 链（本阶段未注册） |
| POST | `/api/jobs/{job_id}/retry` | P5 | 重排 failed 任务（本阶段未注册） |
| POST | `/api/admin/maintenance/run` | P7 | 降权归档 / 恢复（测试可注入 now） |

> 登出：token 无状态，客户端直接丢弃即可；阶段 1 不提供 `/api/auth/logout`（如需服务端撤销列表后续再加）。
>
> **角色域约定**：ID 型端点（`/api/memories/{memory_id}` 及 `/versions`、`/lock`、`/rollback`，`/api/jobs/{job_id}`，`/api/turns/{turn_id}/trace`）在单用户模型下按资源自身解析 `character_id`；调用方可附加 `character_id` 查询参数强制校验归属，不符时返回对应资源 404（`memory_not_found` / `job_not_found` / `trace_not_found`）。列表端点 `GET /api/jobs` 支持 `character_id` 过滤。
>
> **调试通道边界**：`POST /api/generate` 为 P1 通用代理，生产（`APP_ENV=production`）默认关闭 → 404 `not_found`；仅 `GENERATE_PROXY_ALLOW_IN_PROD=true` 时开放。正式聊天只走 `POST /api/chat/{charId}/messages` 编排闭环。

---

## 1. 阶段 1 端点（本阶段实现，逐字段契约）

### 1.1 `GET /health`（免认证）
200：`{"status":"ok","service":"roleplay-proxy","version":"0.1.0"}`。不含任何路径、provider 名、环境变量名、key。

### 1.2 `POST /api/auth/login`（免认证）
请求：`{"username":"admin","password":"..."}`
- 200：`{"token":"v1.<payload>.<sig>","token_type":"bearer","expires_at":"2026-12-18T07:00:00.000Z"}`
- 401 `invalid_credentials`（用户名或密码错误；失败固定延迟 300ms，恒定文案）
- 429 `rate_limited`（同 IP 窗口内失败次数超限；带 `Retry-After` 秒；不再校验密码）
- 422 `validation_error`
- 说明：无状态 HMAC-SHA256 token（payload `sub/iat/exp/jti`），不落库、不刷新。

### 1.3 `POST /api/generate`（需 Bearer token）
请求体（`extra="forbid"`）：
```json
{
  "provider": "main",
  "model": "fake-gpt",
  "messages": [{"role":"user","content":"你好"}],
  "stream": false,
  "params": {"temperature": 0.2}
}
```
| 字段 | 必填 | 说明 |
|---|---|---|
| `provider` | 是 | 枚举 `"main"` / `"extractor"`（对应 `config/providers.json` 两条通道） |
| `model` | 否 | 缺省用该通道 `default_model`；传入则原样放入上游请求体 |
| `messages` | 是 | 非空数组；元素为对象；**原样转发**，不改 role/content/顺序，不裁剪不补齐 |
| `stream` | 否 | 默认 `false`；`true` 时 SSE 字节透传 |
| `params` | 否 | 默认 `{}`；除保留键外合并进上游请求体；保留键 `model / messages / stream` → 422 `reserved_param` |

上游请求体：`{...params, "model": model, "messages": messages, "stream": stream}`；URL `{base_url}/chat/completions`；头 `Authorization: Bearer <env key>`、`Content-Type: application/json`。

响应：
- 非流式成功：上游 200，响应体与 Content-Type 透传（仅对已知密钥值脱敏替换，未命中逐字节不变）。
- 流式成功：`200 text/event-stream`（沿用上游 Content-Type），`StreamingResponse` 逐块透传上游原始字节；附加 `Cache-Control: no-cache`、`X-Accel-Buffering: no`；不解析、不改写、不重组、不自制心跳。
- 上游非 2xx：保留状态码与 Content-Type；JSON 对象 → 顶层加 `"proxy_error": true`；非 JSON 对象 → `{"proxy_error":true,"upstream_status":<int>,"upstream_body":"<文本>"}` + 头 `X-Proxy-Error: true`；已知密钥值替换为 `***`；流式请求遇非 2xx 不进入 SSE。
- 流开始后上游中断：已透传字节原样，追加 `event: proxy_error` + `data: {"proxy_error":true,"code":"upstream_stream_error"}` 后结束。
- 流开始前代理错误：JSON 信封（见 §8）。

### 1.4 抽取通道 `json_schema`（`/api/generate` 内分支）
触发：`provider=="extractor"` 且 `params.response_format.type=="json_schema"`；`stream:true` 同时命中 → 422 `stream_not_supported_for_json_schema`。
- `supports_json_schema:true`：原样转发 `response_format`；从 `choices[0].message.content` 解析 JSON 并按 `json_schema.schema` 用 `jsonschema` 校验；失败 → 502 `extractor_invalid_json`（`details.reason = json_decode | schema_mismatch`）；成功原样返回上游响应体。
- `supports_json_schema:false`（降级）：移除 `response_format`；在 `messages` 最前插入一条 system 消息「只输出 JSON，不要输出解释或 Markdown 代码块。输出必须符合以下 JSON Schema：<schema JSON>」；同样解析+校验，失败 502。**全代理唯一修改 messages 的路径**。

---

## 2. 阶段 2 端点（数据层 + 角色/会话 + 世界书）

### 2.1 角色
- `GET /api/characters?limit=50&cursor=` → `{"items":[Character...],"next_cursor":null}`，排序 `(updated_at DESC, id DESC)`。
- `POST /api/characters` 请求 `{"name":"临","gender":"女","age":24,"nsfw_enabled":true,"seed":{...}}`（`gender` 必填，合法值固定为 `女|男|其他`，缺失/非法/非字符串 → 422 `validation_error`；`age` 可选但 ≥18；带 `seed` 时必须给 `age`；`seed` 字段：identity/traits(1-5)/speech_style/boundaries/weakness/initial_attitude/anchors(0-9，默认锁第一条 trait；boundaries 按 ；;、,， 拆条，显式锚点全部无效时回退第一条规范条目)）→ 200 Character；422 `validation_error`（空名/超长/多余字段/坏种子/年龄<18/缺或非法 gender）。
- `GET /api/characters/{id}` → Character；404 `character_not_found`。
- `PATCH /api/characters/{id}` 请求 `{"name":"新名字","gender":"男","age":24,"nsfw_enabled":false}`（任意子集，至少一项；`gender` 只接受 `女|男|其他`，缺失不变，显式非法值 → 422 `validation_error`）→ 200 Character。
- `POST /api/characters/import` 请求 `{"card":{...},"gender":"女","worldbook":{...},"overrides":{...},"replace_world":false}`：`gender` 为请求体顶层必填字段，合法值固定为 `女|男|其他`，缺失/非法 → 422 `validation_error`；导入成功后返回对应角色与 `gender` 并显式写入 `characters.gender`。
- `DELETE /api/characters/{id}` → 无记忆/消息/轮次/人格/job/trace 等不可逆数据时，同事务删其世界书条目与空会话后删角色 → `{"deleted":true}`；否则 409 `character_has_data`；404 `character_not_found`。

### 2.2 会话与历史（只读；每角色一个默认会话）
- 默认会话 = `chats` 中该角色最早一行；无会话时读取返回空，不自动建行（阶段 5 首次发送时由 ChatOrchestrator 创建）。
- `GET /api/chat/{charId}/messages?limit=50&before=<message_id>` → 升序一页 `{"chat_id":"chat_…|null","items":[Message...],"next_cursor":"msg_…|null"}`；`before` 取该消息之前 `limit` 条（同会话按 `(created_at,id)` 比较）；`before` 不属于该会话 → 422；无会话 → `chat_id=null, items=[]`；404 `character_not_found`。
- `GET /api/chat/{charId}/history?limit=20` → 最近 `limit` 条（1..100，默认 20，**升序**）`{"character_id","chat_id","items":[Message...],"has_more":bool}`；无会话 → `chat_id=null, items=[], has_more=false`。
- `POST /api/chat/{charId}/messages` 阶段 2 不注册（仅 GET → 405），**阶段 5 已实现**（见 §4.1）。

### 2.3 世界书
- `GET /api/characters/{cid}/world-entries?constant=&limit=100&cursor=` → 排序 `(constant DESC, position ASC, uid ASC)`；`cursor` 为上一页最后一条 `uid`。
- `POST /api/characters/{cid}/world-entries` 请求（**白名单字段，多余字段 422**）：
```json
{"uid":"wharf","keys":["灯塔","港口"],"content":"旧码头终年潮湿，夜里只有灯塔亮着。",
 "constant":false,"position":20,"scan_depth":3}
```
  - 201 → WorldEntry；`keys` 归一化（trim、去空、去重）；≤16；绿灯（`constant=false`）必须 ≥1 个 key；`position` 默认 100；`scan_depth` 默认 4（1..50）。
  - 409 `world_blue_budget_exceeded`（`details.{total_tokens, budget, entry_uid}`）；`total_tokens` 按完整 `[L1 世界设定]` 层块（含标签头）计算，与 PromptBuilder 运行期同口径；409 `world_entry_uid_taken`；422 `validation_error`（含 `personality`/`description` 等多余字段）。
- `GET/PATCH/DELETE /api/characters/{cid}/world-entries/{entry_id}`：GET → WorldEntry；PATCH 可改任意子集，同样执行白名单/规范化/绿灯须 keys/蓝灯预算门；DELETE → `{"deleted":true}`；404 `world_entry_not_found`。
- `POST /api/characters/{cid}/world-entries/preview` 请求 `{"messages":["按时间升序的最近消息文本…"]}` →
```json
{"entries":[{"uid":"wharf","position":20,"keys":["灯塔","港口"],
             "matched_keys":["灯塔"],"matched_message_indexes":[1],"content":"…"}],
 "dropped":[],"approx_tokens":123}
```
  每条绿灯条目取最后 `scan_depth` 条传入消息；`matched_message_indexes` 距最新偏移（0=最新）；排序 `(position, uid)`；`BUDGET_L2` 放不下的进 `dropped`。

---

## 3. 记忆端点（数据层原语于阶段 2；L4 检索预览于阶段 3）

> 说明：§3.1–3.6 的追加式存储原语（新增/检索/详情/版本/锁定/回滚）已在阶段 2 落地并按端点总表标 P2。§3.8 `preview` 已在阶段 3 实现（确定性检索，无副作用）。§3.7 `chain` 未在阶段 3 实现（标 P5）。

### 3.1 `POST /api/characters/{cid}/memories`（人工新增）
请求：
```json
{"type":"experience","content":"角色曾在雾港旧码头边的咖啡店等过用户一整夜",
 "keywords":["咖啡店","旧码头"],"aliases":["老地方"],"evidence":"「我在老地方等你」",
 "confidence":0.7,"importance":0.6,"source_turns":["turn_…"],
 "supersedes":null,"locked":false,"override_locked":false}
```
- 201 → Memory（`archived=false`，`independent_evidence` = distinct source_turns 数）。
- 规则：`keywords / aliases` 归一化后 ≤8（**超限 422**，不静默截断；抽取通道才截断/拒绝）；`source_turns` 去重；`locked=true` 直接 `locked`；`supersedes` 给定 → 同事务内旧条目 `deprecated`（旧为 `locked` 且 `override_locked!=true` → 409 `memory_locked_requires_override`）；新条目写 `memory_versions` v1，被 deprecated 的旧条目追加一版快照。
- 409 `self_budget_exceeded`（按完整 `[L3 自我记忆]` 层块计入标签头，与运行期同口径）；422 `validation_error`（type 非法、`supersedes` 不存在/跨角色等）。

### 3.2 `GET /api/characters/{cid}/memories?type=&status=&q=&archived=&conflict=&limit=50&cursor=`
- 200：`{"items":[Memory...],"next_cursor":null}`；排序 `(created_at DESC, id DESC)`。
- `q`：≥3 字符走 FTS5 trigram（`character_id` 过滤），<3 字符回退 `LIKE`（转义 `% _`）。
- `archived`：`true` 只看归档、`false` 只看未归档、缺省全部。
- `status=deprecated` 仅显式指定时返回；`conflict=true` 只返回 `conflict IS NOT NULL`（冲突组人工处理入口，含 locked 目标产生的 `conflict:true` add）。

### 3.3 `GET /api/memories/{memory_id}` → Memory；404 `memory_not_found`。

### 3.4 `GET /api/memories/{memory_id}/versions` → `{"items":[{"id":"mv_…","version":1,"snapshot":{...},"created_at":"…"}...]}`，按 `version DESC`。

### 3.5 `POST /api/memories/{memory_id}/lock`
200 → `{"memory": Memory}`；`inferred/observed → locked`，`archived_at=null`，`importance=max(importance,0.5)`，追加版本。已 `locked` → 200 幂等；409 `memory_deprecated`。

### 3.6 `POST /api/memories/{memory_id}/rollback`
请求：`{"version":2}`
- 200 → `{"memory": 新 Memory, "deprecated_memory_id":"mem_…","conflict":"cfl_…"}`。
- 行为：读目标版本快照 → **新增**记忆（`supersedes=当前 id`、`archived_at=null`、复制快照内容/关键词/别名/证据/置信度/重要度/source_turns；`status` 按快照映射：`locked`→`locked`；distinct turns ≥2 且 confidence ≥0.8 → `observed`；否则 `inferred`）→ 当前条目 `deprecated`；共享 `conflict` 组；新旧各追加版本快照。不原地修改任何既有版本。
- 409 `memory_deprecated`（当前已 deprecated）；422 `validation_error`（版本不存在 → `details.reason="version_not_found"` / 快照为 deprecated → `details.reason="snapshot_deprecated"`）；422 `rollback_insufficient_evidence`（快照 distinct turns < 2 且快照非 `locked`，`details.reason="rollback_insufficient_evidence"`）。快照证据充足时按上述映射落状态。

### 3.7 `GET /api/memories/{memory_id}/chain`
阶段 3 未注册（404）；supersedes 链查询标 P5。

### 3.8 `POST /api/characters/{cid}/memories/preview`（无副作用）
请求：`{"text":"用户本轮消息","messages":["最近1条","最近2条"],"top_k":8,"include_self":true,"include_archived":true}`
- `text` 为本轮用户消息；`messages` 为最近 2 条历史（C5：两者共同参与查询文本构造）。
- 200：
```json
{"self":[{"id":"mem_…","content":"…"}],
 "hits":[{"id":"mem_…","type":"experience","content":"…","score":2.37,"archived":false,
          "breakdown":{"kw_hits":1,"alias_hits":0,"fts":false,"match_weight":1.0,
                       "importance":0.6,"recency":0.8,"confidence":0.9,"evidence_count":2}}],
 "approx_tokens":512}
```
- 打分公式（C4）：`M=(kw_hits>0?1.0:0)+(alias_hits>0?0.8:0)+(fts?0.35:0)`；
  `score = 2*M + 0.20*importance + 0.10*recency + 0.10*confidence + 0.05*min(evidence_count,5)/5`；
  `recency = max(0, 1-age_days/30)`（未来时间取 0）；归档条目 `score *= 0.5`。
- `M==0`（无任何匹配）不注入；排序 `score DESC, importance DESC, created_at DESC, id ASC`；topK 默认 8（5–8），受 `RETRIEVAL_BUDGET=1200` token 预算截断。
- 不更新 `last_used_at`，不写版本；语义后端不可用时自动回退 FTS/关键词。

---

## 4. 阶段 5 已实现端点（主对话 SSE + trace）；§4.3 Provider 在阶段 6 实现

> 阶段 5 起：`POST /api/chat/{charId}/messages` 与 `GET /api/turns/{turn_id}/trace` 已注册；`/api/chats/{chat_id}/messages` 路径**不注册**；§4.3 的 Provider 配置端点已在阶段 6 注册。

### 4.1 `POST /api/chat/{charId}/messages`（SSE）
请求体：`{"content":"…","client_msg_id":"<uuid>"}`。可选 `generation`（安卓端生成参数，不传的字段沿用服务端默认）：
`{"max_tokens":800,"temperature":0.8,"top_p":0.9,"frequency_penalty":0,"presence_penalty":0,"prompt_budget_tokens":6000,"prompt_history_max":20}`；
`max_tokens` 必须小于 `prompt_budget_tokens`，否则 422 `generation_budget_invalid`；`top_p`/两个惩罚只在给出时才发往上游。
`POST /api/chat/{charId}/messages/{messageId}/regenerate` 同样接受可选 `{"generation":{…}}`。
`GET/PATCH /api/settings` 运行时设置（存 `app_settings` 表，热生效）：`nsfw_global_enabled`、`nsfw_jailbreak_mode`
（`off|standard|strong`）、`budget_l0`（1–8000，L0 硬预算，默认 900）。
流开始前错误用 JSON：

| HTTP | code | 场景 |
|---|---|---|
| 404 | `character_not_found` | 角色不存在（`charId` 路径；首次发送自动创建默认会话） |
| 409 | `duplicate_message` | `details.existing_turn_id` |
| 422 | `message_too_long` / `validation_error` | 超 `MAX_USER_MSG_TOKENS` / 空内容 / 缺 `client_msg_id` |
| 502 | `upstream_not_configured` | main 通道 `api_key_env` 对应 env 缺失/为空 |

成功 → `200 text/event-stream`：
```
event: turn_start
data: {"turn_id":"turn_…","user_message_id":"msg_…","chat_id":"chat_…","seq":3}

event: delta
data: {"seq":1,"text":"雾"}

event: done
data: {"turn_id":"turn_…","message_id":"msg_…","finish_reason":"stop",
       "usage":{"prompt_tokens":1420,"completion_tokens":180},
       "extraction_job_id":null}

event: error
data: {"code":"llm_timeout","message":"main channel timeout","turn_id":"turn_…",
       "partial_message_id":"msg_…|null","retryable":true}

: hb
```
- `: hb` 每 15 秒（`SSE_HEARTBEAT_S`）；`done` / `error` 为终态；`extraction_job_id` 本轮触发 N 轮抽取才有值。
- 断开：停上游 → **不重发请求** → 追加已产出部分助手消息 → turn `cancelled`（若上游短流在本机 uvicorn 下仍跑完，则落完整消息 + turn `done`，同样不丢消息、不重复扣费）。
- 未产出任何 delta 前的上游连接错/429/5xx 可重试 1 次（`MAIN_STREAM_RETRY_BEFORE_FIRST_TOKEN`，0 可关闭）；一旦产出 delta 或客户端断线，绝不重试。
- 请求体发往 main 通道时带 `max_tokens` / `temperature`，**不带 `tools`**；`messages` 为 PromptBuilder 的组装结果（system 装 L0–L5，其后 L6 历史、L7、本轮 user）。

### 4.2 `GET /api/turns/{turn_id}/trace`（阶段 5 已实现）

读 `turn_traces.layers_json`；无该轮或尚无 trace → 404 `trace_not_found`。
```json
{"turn_id":"turn_…","total_input_tokens":3980,
 "layers":[{"layer":"L0","enabled":true,"tokenCount":310,"dropped":0,"items":[]},
           {"layer":"L1","enabled":true,"tokenCount":860,"dropped":0,"items":["we_…"]},
           {"layer":"L2","enabled":true,"tokenCount":0,"dropped":0,"items":[]},
           {"layer":"L3","enabled":true,"tokenCount":240,"dropped":0,"items":["mem_…"]},
           {"layer":"L4","enabled":true,"tokenCount":410,"dropped":0,"items":["mem_…"]},
           {"layer":"L5","enabled":true,"tokenCount":0,"dropped":0,"items":[]},
           {"layer":"L6","enabled":true,"tokenCount":1740,"dropped":3,"items":[]},
           {"layer":"L7","enabled":true,"tokenCount":0,"dropped":0,"items":[]}],
 "flags":{"l1_truncated":false,"self_truncated":false,"over_budget":false}}
```

### 4.3 Provider 配置与中转站档案（读写 `config/providers.json`；**阶段 6 + 中转站档案 已实现**）
- `GET /api/providers` → `{"items":[ProviderChannel, ProviderChannel], "profiles":[ProviderProfile...], "active":{"main":"档案名","extractor":...}}`；`items[].profile` 是当前绑定档案（未绑定为 null）；`api_key_configured` 表示对应 env 是否非空。
- `PATCH /api/providers/{channel}` 请求（白名单，不含任何 key 字段；传 `api_key` 等 → 422）：`{"type":"openai","base_url":"https://…/v1","api_key_env":"MAIN_API_KEY","default_model":"gpt-x","timeout_s":60,"supports_json_schema":false,"stream":true,"max_tokens_field":"max_tokens","reasoning_passthrough":false,"extra_headers":{}}` 的任意子集 → 200 `{"channel": ProviderChannel}`；若该通道已绑定档案，改的是该档案。`base_url` 只写域名时自动补 `/v1`，已写路径原样保留；`extra_headers` 拒绝 Authorization/Cookie/Host 等敏感头。
- `POST /api/providers/{channel}/select` 请求 `{"name":"档案名"}` → 200 `{"channel": ...}`，把通道切到该档案。
- `POST /api/providers/profiles`（新建，201）/ `PATCH /api/providers/profiles/{name}` / `DELETE /api/providers/profiles/{name}`（在用的档案 409）；字段同上（新建需 name/type/base_url/api_key_env/default_model）。档案名 1–40 位字母数字 `_-.` 或中文。
- `POST /api/providers/{channel}/test?probe=models|chat`（默认 models，旧行为不变）→ 200 `{"ok":true,"status_code":200,"latency_ms":312,"error_code":null}`；`probe=chat` 发一条 `max_tokens=1` 的最小 chat 请求验证模型可用。
- `POST /api/providers/{channel}/models` / `POST /api/providers/profiles/{name}/models` → 200 `{"ok":true,"models":["m1","m2"],"status_code":200,"latency_ms":...,"error_code":null}`（读 `GET {base_url}/models`，兼容 data/models/数组三种返回；失败不崩，ok=false）。
- 档案 `profile` 字段：`name, type, base_url, api_key_env, default_model, timeout_s, supports_json_schema, stream, max_tokens_field, reasoning_passthrough, extra_headers, api_key_configured`；密钥值永不进请求/响应/日志。`providers.json` 的 `main`/`extractor` 兼容键始终镜像当前生效档案。

### 4.4 成长系统（种子人格 / 两轴阶段 / 调教 / 记忆遗忘）

- `GET /api/characters/{cid}/growth` → `{"character_id","age","nsfw_enabled","seed","anchors","relation_stage","training_stage","can_self_grow","story_days"}`；界面只显示两个 **阶段名**，计分数字不返回。
  - 关系阶段：初识 → 熟悉 → 亲近 → 信任 → 依赖（每轮成功对话 +0.5，可涨可跌，做调教门槛）
  - 调教阶段：陌生 → 试探 → 松动 → 依从 → 习惯 → 自发（调教事件推动，每次最多一档，自发后定型）
  - 新特质（自发生成）只在“习惯/自发”阶段开放、≥2 条独立证据、每阶段有上限；带 `seed` 的角色启用此门槛，旧角色行为不变。
- `POST /api/characters/{cid}/growth/training-events` 请求 `{"source":"manual|auto","kind":"instruction","field":"traits","value":"顺从","evidence_memory_ids":["mem_…"],"confidence":0.8,"intensity":1,"target_item_id":null}` → 200 事件（`outcome accepted|rejected` + `reason`：`anchor_locked` / `relation_gate` / `new_trait_stage_locked` / `insufficient_evidence` / `evidence_adjudicated` / `target_not_found` / `target_mismatch` / `target_stale` 等）；`target_item_id` 为 null 或省略表示不指定目标；number/bool/array/object/空串/空白串返回 422；目标 id 只在当前人格版本有效，旧版本 id 返回 `target_stale`；事件响应和列表保存 `target_item_id`；被拒也留事件；接受时人格条目 `origin=trained`。
- `GET /api/characters/{cid}/growth/training-events?limit=50` → 事件列表。
- `POST /api/characters/{cid}/growth/anchors` 请求 `{"field":"traits","value":"嘴硬心软","locked":false}` → 200 `{"version","locked","anchors"}`；只有 `seed` 来源条目可当锚点；锁定条目不会被调教改（指定的 target 是锁定条 → `anchor_locked`）。
- `POST /api/characters/{cid}/growth/story-time` 请求 `{"days":3}` → 推进剧情时间并应用遗忘衰减；返回成长视图。
- `POST /api/characters/{cid}/growth/reset` → 回到种子人格（新版本快照），两轴归零；不删记忆。
- `POST /api/characters/{cid}/growth/branch` → 200 `{"character_id","name","persona_version","source_character_id"}`：复制种子/人格/阶段/源角色 `gender` 开分支，不带聊天与记忆。
- **人格条目**新增 `origin`：`seed / observed / trained / self_grown`；`GET /api/characters/{cid}/persona` 的条目与档案视图带 `origin`；带 `seed` 的角色每字段上限 12 条（锁定优先、证据/置信度高者留），重复自动合并。
- **回滚裁决**：`POST /api/characters/{cid}/persona/rollback` 同时把被回滚掉的变化所用的 memory 记入 `persona_verdicts`；之后同一证据再推同一 `(field,value_normalized)` 会被拒 `evidence_adjudicated`，除非出现新证据。
- **记忆**：新增 `strength / perspective(fact|belief|hearsay) / decay_story / decay_active`；检索返回 `strength` 与 `strength_word(强/中/弱/已淡忘)`；创建记忆可传 `perspective`。遗忘按剧情日为主、活跃日兜底（离线不涨）；温和衰减，命中回弹；`self` / `locked` / 强 `observed`（≥3 独立证据）不衰减不归档；归档只标记 `archived_at`，不删除。
- **提示词**：带种子人格的角色会在 L5 追加 `当前关系阶段`、`当前调教阶段`、NSFW 关闭时的“仅非成人内容”约束、以及“不替用户写动作/台词/心理”；`NSFW_GLOBAL_ENABLED`（默认 true）为全局总开关，每角色开关看 `characters.nsfw_enabled`。
- `POST /api/characters/seed-draft` 请求 `{"description":"一句描述","gender":"女"}` → 200 `{"seed":{...}}`（`gender` 可选，传入时只接受 `女|男|其他`，非法 → 422 `validation_error`，生成草稿遵循该性别；省略保持旧行为。调主通道拟草稿；不落库；返回前经 `normalize_seed` 校验，坏 JSON → 502 `upstream_bad_response`）。
- **自动调教识别**：每 N 轮的记忆抽取成功后，若角色带种子人格且 `AUTO_TRAINING_ENABLED=true`（默认 true），worker 调 extractor 通道判定这轮是否构成调教（只认角色的言行证据），输出 `{"events":[...]}`；每个事件以 `source=auto` 走同一个调教事件管线（被拒也记事件）。失败不影响记忆落库。
- **记忆视角权重**：成长模式下聚合候选证据时按记忆视角折算置信度——事实 ×1.0、角色以为 ×0.85、听说 ×0.6（多条取平均）。旧角色行为不变。
- **消息版本（只追加）**：
  - `POST /api/chat/{charId}/messages/{message_id}/versions` 请求 `{"content":"新内容"}` → 200 新消息（同 role，`supersedes=原 id`、`version_group`、`version_no+1`）；原消息不改不删。
  - `GET /api/chat/{charId}/messages/{message_id}/versions` → `{"group","items":[消息版本...]}`。
  - `POST /api/chat/{charId}/messages/{message_id}/regenerate` → 对 assistant 消息重新生成：取目标之前最近的 user 消息，用 PromptBuilder + 主通道非流式生成，结果追加为新 assistant 版本（不新建轮次）；非 assistant → 422。
  - 消息返回字段新增 `supersedes / version_group / version_no`。
- **应用内添加/更换上游 key（v3.8）**：
  - `POST /api/providers/{channel}/key`、`POST /api/providers/profiles/{name}/key`，请求 `{"api_key":"sk-…"}` → 200 `{"api_key_env","api_key_configured":true}`，**响应不回显 key**；`DELETE` 同路径清除应用内保存的 key（回退环境变量）。
  - key 存在服务器本机 `server/data/provider_keys.json`（权限 0600，`server/data/` 已被 gitignore；可用 `PROVIDER_KEYS_FILE` 改路径），优先级高于环境变量；所有上游调用（对话/抽取/人格/调教识别/拟种子/重新生成/生图/Provider 探测）统一走 `secrets_store.get_provider_key(env_name)`。
  - 安卓端「模型与中转站」页改为微信浅色底部弹层：可拉取模型点选、新建/编辑中转站时可填 key（密码框，只发给服务器），档案卡片可"换模型/填 key/设为 main/设为 extractor"。
- 环境开关：`NSFW_GLOBAL_ENABLED=true`（全局成人内容总开关）、`AUTO_TRAINING_ENABLED=true`（自动调教识别）。
- **尚未做（记录在案）**：安卓界面（微信浅色聊天 + 成长/人格页面）；记忆视角的自动打标（目前创建记忆时可传，抽取器暂未自动判定）；“另存人格分支”的界面入口。

---

## 5. 抽取 / 人格任务端点（阶段 3 抽取与只读观察；阶段 4 人格 job；retry 顺延后续）

**阶段 3 已实现**：
- `POST /api/admin/extract` 请求 `{"character_id":"chr_…","chat_id":"chat_…"|null,"turn_ids":["turn_…"]}`。
  - 200 → Job（入队后立即返回，`status=queued`）；后台 worker 异步执行，不阻塞。
  - 入队取该会话 `status=done` 且 `extraction_job_id IS NULL` 的轮次；同会话 60s 窗口内的多次入队合并进同一 job（`turn_ids` 增长）。
  - 422 `no_pending_turns`（无可抽取轮次）/ `validation_error`（chat 不属于角色等）；404 `character_not_found`。
- `GET /api/jobs?character_id=&status=&limit=50&cursor=` → `{"items":[Job...],"next_cursor":null}`，排序 `(created_at DESC, id DESC)`；`status ∈ queued|running|done|failed`。
- `GET /api/jobs/{job_id}` → Job 详情；404 `job_not_found`。
- `memory_extract` job 的 `payload`：`{"chat_id":"chat_…","turn_ids":["turn_…"],"seq_range":[3,7],"ops":[...],"review":[...],"accepted":2,"pending":1,"rejected":0,"input":{"message_count":10,"memory_candidates":12,"world_summary_tokens":310}}`。
  - `ops[]`：`{"index":1,"op":"merge","target_id":"mem_…","type":"experience","content":"…","keywords":["…"],"aliases":["…"],"evidence":{"quote":"…","turn_id":"turn_…"},"confidence":0.86,"importance":0.6,"conflict":false}`。
  - `review[]`（与 ops 对应）：`{"index":1,"status":"applied|pending|pending_conflict|rejected","reason":"…|null","memory_id":"mem_…|null","conflict":"cfl_…|null"}`；`pending` 含 `low_confidence`（confidence < 0.5，不写 memories）；`pending_conflict` 含 `target_locked`（已改写为 `conflict:true` 的 inferred 条目，经 `GET /api/characters/{cid}/memories?conflict=true` 人工处理）。
- **阶段 4 新增** `POST /api/admin/persona-aggregate` 请求 `{"character_id":"chr_…","chat_id":"chat_…"|null,"memory_ids":["mem_…"]}`：
  - 200 → Job（`type=persona_aggregate`，`status=queued`，立即返回、后台 worker 执行）；同会话 60s 窗口内多次入队合并 `payload.memory_ids` 并集（按 `type` 与 `memory_extract` 分开）。
  - `memory_ids` 缺省 → 扫描该角色全部 `observed`/`locked` 且非 deprecated 的记忆；给了则逐个校验归属与状态。
  - 422 `no_pending_memories`（无可聚合记忆）/ `validation_error`（chat 不属于角色、memory_id 非法或越界）；404 `character_not_found`。
- `persona_aggregate` job 的 `payload`：`{"chat_id":"chat_…","memory_ids":["mem_…"],"items":[...],"rejected_items":[...],"changed":true,"profile_version":4,"input":{"memory_candidates":6,"current_items":4}}`；`items[]` 为 `{field,value,value_normalized,status,confidence,evidence_ids}`；`rejected_items[]` 为 `{index,reason}`（`evidence_not_in_candidates` 等）。无 `observed`/`locked` 候选时 worker 跳过模型调用直接 `done`（`changed=false`）。
- `memory_extract` job 有 `accepted` 变化时，同事务入队 persona job 并把 `persona_job_id` 写进其 payload。
- `POST /api/jobs/{job_id}/retry`：仅 `failed` 可重排（`status=queued, attempts=0, available_at=now, last_error=null`）→ 200 Job；409 `invalid_status_transition`。

---

## 6. 阶段 4 已实现端点（人格档案，原 P6 契约提前落地）

- `GET /api/characters/{cid}/persona` → 当前 PersonaProfile；无档案时 `{"character_id":"chr_…","version":0,"items":[],"profile_id":null,"created_at":null}`。
- `GET /api/characters/{cid}/persona/profiles` → `{"items":[{"id","version","created_at","item_count"}...],"next_cursor":null}`，`version DESC`。
- `GET /api/persona-profiles/{profile_id}` → 指定历史 PersonaProfile（含 items）；404 `profile_not_found`。
- `POST /api/characters/{cid}/persona/rebuild` → `{"version":4,"changed":true,"items_total":17}`（证据重算 + 归一化重复项归并：evidence_ids 并集、confidence 取 max、status 取最高）。
- `POST /api/characters/{cid}/persona/rollback` 请求 `{"version":2}` → 200 `{"profile": 新 PersonaProfile}`（新版本 = 当前 + 1，内容复制自目标版本，直接生效；旧快照不动）；404 `profile_not_found`。

---

## 7. 阶段 7 端点（维护）

`POST /api/admin/maintenance/run` 请求可空或 `{"now":"2026-12-20T00:00:00.000Z"}`（测试注入时间）。
200：`{"archived":2,"restored":0}`。
归档条件（AND）：`COALESCE(last_used_at, created_at)` 超过 30 天；`importance < 0.35`；`archived_at IS NULL`；`type != 'self'`；`status != 'locked'`；不是（`status='observed'` 且 distinct `source_turns` ≥ 3）。动作：`archived_at=now`、`importance = max(0.05, importance × 0.6)`，追加 `memory_versions`；**不删除任何行**；归档条目仍可检索但排序靠后。

---

## 8. 错误码表

| HTTP | code | 阶段 | 说明 |
|---|---|---|---|
| 400 | `bad_request` / `https_required` | P1 | 非法 JSON / 非 HTTPS 被拒 |
| 401 | `unauthorized` / `invalid_credentials` | P1 | token 缺失/无效/过期 / 登录失败 |
| 404 | `not_found` / `character_not_found` / `chat_not_found` / `world_entry_not_found` / `memory_not_found` / `job_not_found` / `profile_not_found` / `trace_not_found` | 各阶段 | 资源不存在（`trace_not_found` 为阶段 5 trace 端点） |
| 405 | `method_not_allowed` | P1 | 方法不允许 |
| 409 | `character_has_data` / `memory_deprecated` / `memory_locked_requires_override` / `self_budget_exceeded` / `world_blue_budget_exceeded` / `world_entry_uid_taken` / `duplicate_message` / `invalid_status_transition` | P2–P6 | 状态冲突（角色删除守卫、锁定覆盖、预算、uid 冲突、DDL 状态机/归档守卫 ABORT 等；`/api/jobs/{id}/retry` 属后续阶段端点，当前 404） |
| 422 | `validation_error` / `reserved_param` / `stream_not_supported_for_json_schema` / `message_too_long` / `no_pending_turns` / `no_pending_memories` / `rollback_insufficient_evidence` | P1 起 | 参数校验失败（含白名单多余字段、非法游标、跨角色 supersedes、版本不存在/快照 deprecated、无可抽取轮次；`no_pending_memories` 为阶段 4 人格入队无固化记忆） |
| 429 | `rate_limited` | P1 | 登录或 API 限流（带 `Retry-After`） |
| 500 | `internal_error` / `prompt_budget_exceeded` | P1 / P4 | 服务端错误（已脱敏） |
| 501 | `adapter_not_implemented` | P1 | Anthropic 通道预留未实现 |
| 502 | `upstream_connect_error` / `upstream_timeout` / `extractor_invalid_json` / `upstream_not_configured` | P1 | 代理自生成上游错误（流开始前） |
| 503 | `db_unavailable` | P2 起 | 数据库不可用 |

代理自生成错误信封同时用于 SSE 内 `error.code`：`llm_timeout / upstream_429 / upstream_5xx / upstream_4xx / bad_response / aborted / internal_error`，各带 `retryable`。
上游非 2xx 的原始响应**不走**本信封：保持上游状态码与原始体，顶层加 `proxy_error: true`（非 JSON 体按 §1.3 包装）。

---

## 9. 安卓端调用范围（阶段 6 已实现）

全功能客户端调用：认证（login）、角色（列表/创建/切换）、会话与消息（含 SSE）、世界书 CRUD 与预览、记忆（列表/检索/详情/版本/锁定/回滚/人工新增/预览/冲突筛选）、人格（当前/历史/回滚/rebuild）、Provider 设置（GET/PATCH `/api/providers`、test）、jobs（只读排查）。安卓只保存 `baseUrl` 与登录 token（Android Keystore 加密）；不保存、不传输任何上游 LLM 密钥；本地缓存每会话最近 200 条消息（按 `message_id` 去重，仅追加，服务端为唯一事实来源）。

---

## 10. v3.9 新增接口与字段（2026-12-18）

### 10.1 设置
`GET /api/settings` 新增返回字段：
`nsfw_profanity_level`(off/light/medium/heavy)、`nsfw_sex_description`(subtle/standard/explicit/detailed)、
`nsfw_objectification_level`(off/light/medium/heavy)、`nsfw_profanity_words`、`nsfw_objectification_words`、
`auto_intimate_enabled`。`PATCH /api/settings` 接受同名字段。两个词库字段统一支持英文分号 `;`、中文分号 `；`
和换行分隔（可混用，兼容旧的换行/多行数据）：保存与返回均为单行 `词一；词二；词三`，每词 trim、去空项、
按首次出现顺序去重；总长上限 400 字符，超长时按完整词截断（不切词中间），原始输入超 400 字不报 422，
只有非字符串类型才校验失败；空输入或只有分隔符保存为空串。`GET /api/settings` 按同一规则整理后返回
（不回写数据库旧值）。提示词注入时把整理后的词表转成 `词一、词二、词三`，仍受 400 字上限约束。

### 10.2 修改密码
`POST /api/auth/change-password`，Bearer 认证，body：
`{"current_password":"…","new_password":"至少 8 位"}`。成功返回 `{"ok":true,"relogin_required":true}`；
服务端仅保存 PBKDF2 哈希，修改后旧 token 的密码指纹不匹配，立即 401，需要用新密码重新登录。

### 10.3 聊天请求与结构化回复
`POST /api/chat/{charId}/messages` body 新增：
`mode`: `chat|story|intimate|afterglow`（默认 chat），`options_enabled`: bool（默认 false），
`hook_mode`: `off|auto|every`（默认 auto）。旧请求不传时与旧行为兼容。
回复 SSE 仍为 `turn_start → delta… → done`；有结构化元数据时在 done 前多一个可忽略事件：
`event: structured`，data 的 `structured` 包含 `scene/status/thought/actions/messages/options/hook/intimate/mode`。
`done` 事件也带 `structured`（无则为 null）。隐藏元数据块 `<<<META{...}META>>>` 不写入正文、不向客户端流式展示。
`messages` 行新增 `structured`（对象或 null）、`proactive`（bool）、`proactive_read`（展示字段；真实以未读接口为准）。

### 10.4 主动消息
- `GET /api/characters/{cid}/proactive`：主动消息设置与未读数。
- `PATCH /api/characters/{cid}/proactive`：`enabled/frequency(low|normal|high)/quiet_start/quiet_end/paused`。
- `POST /api/chat/{cid}/proactive/read`：把该角色主动消息标为已读。
- `GET /api/proactive/unread`：全部角色未读计数。
- `GET /api/characters` 每个角色新增 `unread`（未读主动消息数）。
主动消息由服务端 `PROACTIVE_WORKER_ENABLED` 定时任务生成（默认每分钟检查，默认生产开启）；
每个角色最多 1–2 条/天，安静时段不发送，连续未回复自动降频/暂停；不增加关系分或服从分，用户回复后才正常计分。

### 10.5 成长与种子人格
- 新建角色草稿中 `user_relation`（关系）与 `initial_attitude`（态度）分开；填关系不再覆盖初始态度。
- 服从阶段「自发」仅后台校验关系分门槛，界面和日志不展示数值或规则。旧角色数据不迁移改写。

### 10.6 抽取通道
`extractor` 与 `persona` 抽取请求强制 `thinking:{"type":"disabled"}`、`response_format:{"type":"json_object"}`、
`temperature:0.2`、`max_tokens:2000`；提示词带 JSON 输出样例，不再发送 `json_schema`。

### 10.7 状态变量快照与变更的查询参数
- `GET /api/characters/{character_id}/state-snapshot` 与 `GET /api/characters/{character_id}/state-snapshot/changes` 支持相同的可选查询参数：
  - `session_id`（可选）：指定舞台会话，必须属于该角色且 `chats.kind='theater'`；传入时优先于 `chat_id`，并保持原有舞台行为。
  - `chat_id`（可选）：未传 `session_id` 时用于指定该角色的普通旧会话，必须属于该角色且 `chats.kind='normal'`；按该会话返回状态快照/变更，不回退 `active_chat_id`。`chat_id` 不存在、不属于该角色或不是普通聊天（例如把 theater id 当作 `chat_id` 传入）时返回 404 `chat_not_found`。
  - 查询值为空串视作未传：`session_id` 为空串而 `chat_id` 非空时按 `chat_id` 解析；两者均未传或均为空串时沿用 `active_chat_id` 原逻辑。
- 响应结构保持不变：快照为 `{"chat_id","items","seq"}`，变更为 `{"character_id","chat_id","items"}`；无可用会话时变更仍为 `{"character_id","items":[]}`。


## 11. 2026-12-21 更新：第 7 阶段与 A–E 后的端点与口径

> 以下端点均已在 `server-rust/src/server_core.rs` 的 `app()` 中注册（全表约 114 条 `.route(`），并经只读核对源码；响应字段按实现写出。未列出的旧阶段设计端点（如 `/api/generate`、`/api/admin/extract`、`/api/admin/maintenance/run`、`/api/turns/:turn_id/trace` 等）**当前 Rust 未注册**；以源码路由表为准。

### 11.1 记忆：让她忘记 / 恢复（C9）

- **`POST /api/memories/:memory_id/forget`**（需 Bearer token）
  - 把该记忆的 `forgotten_at` 设为当前 UTC 时间、`updated_at` 同步更新，并追加一条记忆版本快照（`append_memory_version`）。
  - 不删除记录、不改 `status`/`archived_at`；被遗忘的记忆不参与提示词检索、人格聚合与抽取候选。
  - 响应：`{"memory": Memory}`（见 §11.5 的 Memory 字段）；重复调用幂等（已遗忘时不重复改时间/不重复追加版本）。
  - 错误：`404 memory_not_found`（不存在）、`409 memory_deprecated`（已废弃记忆不能标记为遗忘）。
- **`POST /api/memories/:memory_id/restore`**（需 Bearer token）
  - 把 `forgotten_at` 置空、`updated_at` 更新，并追加一条恢复版本快照；恢复后重新参与检索/候选。
  - 响应：`{"memory": Memory}`。
  - 错误：`404 memory_not_found`、`409 memory_deprecated`（已废弃记忆不能恢复为正常记忆）。
- 说明：遗忘/恢复只作用于当前记忆行；版本历史（`/api/memories/:memory_id/versions`）保留全部记录。

### 11.2 提醒：提醒她一件事（C9）

- **`GET /api/characters/:character_id/reminders?limit=100&forgotten=true|false`**（需 Bearer token）
  - 返回该角色 `memories.kind='reminder'` 且 `status <> 'deprecated'` 的记录，按 `created_at DESC, id DESC` 排序；`limit` 默认 100（`parse_limit` 约定）。
  - `forgotten` 可选：`true` 仅返回已遗忘（`forgotten_at IS NOT NULL`）；`false` 仅返回未遗忘；不传返回全部（含已遗忘，供查看/恢复）。
  - 响应：`{"items": [Memory, ...]}`。
- **`POST /api/characters/:character_id/reminders`**（需 Bearer token）
  - 请求体：`{"content": "提醒她的一句话"}`（`content` 字符串；trim 后 1–1000 个字，按 Unicode 码点计数）。
  - 写入 `memories`：`kind='reminder'`、`type='cognition'`、`confidence=1.0`、`status='inferred'`、`importance=1.0`、`evidence=''`、`source_turns=[]`、`perspective='fact'`，并追加初始版本快照；id 形如 `rem_…`。
  - 响应：创建出的 **Memory 对象本身**（不是 `{"memory": ...}` 包装）：`{"id":"rem_…","kind":"reminder","type":"cognition","content":"…","forgotten":false, ...}`。
  - 错误：`422 reminder_content_invalid`（“提醒内容必须是 1 到 1000 字”）；角色不存在 `404 character_not_found`。
  - 提醒不进普通记忆检索/人格抽取候选；提示词每轮在 L4 层固定注入（不受 L4 开关关闭影响，但共用 L4 预算，最多 20 条、按创建升序、排在普通检索记忆前面），详见 `ARCHITECTURE.md` §17.3。
  - 停用/恢复提醒：直接对其 memory id 调用 `/forget` 与 `/restore`。

### 11.3 用量、预算与长消息口径

- **回复完成 `done` 事件**携带：`usage: {"prompt_tokens": <int>, "completion_tokens": <int>}`。
  - `prompt_tokens`：优先上游真实 `usage.prompt_tokens`，缺失时用统一估算 `estimate_tokens_pub`（CJK 1 token/字；连续非空白非 CJK 每 4 字符向上取整）。
  - `completion_tokens`：优先上游真实 `usage.completion_tokens`，缺失时同样估算。
  - 同步写入 `turns.prompt_tokens` / `turns.completion_tokens`（失败/取消轮次按实际可得值写入；流式首个 token 前的失败写估算 prompt_tokens、completion_tokens=0）。
- **单条用户消息上限**：`MAX_USER_MSG_TOKENS`（默认 1200）；超限返回 `422 message_too_long`，message：`用户消息过长：约 {user_tokens} tokens，超过单条上限 {max_user} tokens，请缩短后重试`。
- **字数校验**：发送消息文本 1..8000 字，越界 `422 validation`，message：`消息长度必须在 1 到 8000 字之间`。
- **生成参数校验**（`normalize_generation_budget`）：
  - `max_tokens` 不在 1..8192 → `422 generation_budget_invalid`，message：`回复长度必须在 1 到 8192 之间`；
  - `prompt_budget_tokens > 65536` → `422 generation_budget_invalid`，message：`上下文预算必须在 4000 到 65536 之间`；
  - `prompt_budget_tokens < 4000`（旧设置）**自动提升为 4000**，不报错；
  - 提示词放不下时服务端自动缩短本轮回复长度（最低 256），不因此报错；固定内容确实放不下才返回 `500 prompt_budget_exceeded`（`上下文预算不足，放不下本轮提示词（请调高上下文预算或缩短输入）`）。
- **Android 采样默认值（对照）**：温度 0.80、Top P 1.00、频率/存在惩罚 0、最大回复长度 800、上下文预算界面默认显示 **8000**（`GenerationBudget.DEFAULT_PROMPT_BUDGET_UI`，范围 4000..65536；未改动时跟随服务端默认 8000）、历史消息条数 20；最大回复长度上限随上下文预算收敛（`maxTokensCeiling`），始终小于预算。

### 11.4 舞台风格与模式配置

- **创建舞台会话** `POST /api/characters/:character_id/theater/sessions` 的响应新增：
  - `"style_adjusted": true|false`
  - `"style_adjusted_message": "当前未开启成人内容，舞台风格已由「{请求风格}」调整为「默契」。"`（仅当 `style_adjusted=true` 时非空）
  - 触发条件：当前有效内容设置为未开启 + 请求风格为「驯服」或「臣服」→ 实际风格改为「默契」。
- **模式提示词配置**：`server-rust/config/prompt_modes.json`（Android assets 同步），`PROMPT_MODES_CONFIG` 覆盖路径；缺失/非法/缺键/关键字段为空返回 `500 prompt_modes_config_error`（中文提示检查配置文件路径）。结构见 `ARCHITECTURE.md` §17.7。
- **数据库版本**：`PRAGMA user_version = 1`（`SCHEMA_VERSION=1`）；旧库启动时自动做兼容 ALTER 升级并保留数据；数据库版本高于程序支持版本时报错拒绝打开（`server_core.rs` 的 `init_db`）。

### 11.5 Memory JSON 新增字段与刷新接口口径

- Memory 对象新增：`"kind": "memory"|"reminder"`、`"forgotten": true|false`、`"forgotten_at": "<UTC ISO>"|null`；`strength_word` 在 `forgotten_at` 非空时为 `"已遗忘"`（列表筛选用）。
- 记忆列表 `GET /api/characters/:character_id/memories` 支持末尾筛选 `status/forgotten/kind` 等参数（`forgotten=true|false`、`kind=memory|reminder`，非法 kind 返回 `422 validation: invalid kind filter`）。
- 记忆编辑接口保留 `kind` 与 `forgotten_at` 不被普通字段更新覆盖（PATCH 局部更新，写版本）；回滚版本时恢复 `kind` 但不改变当前 `forgotten_at`。
- SSE 上游帧解析：`error` 字段只要不是 `null`（对象或字符串等）即识别为错误；`delta.content` 同时支持字符串与数组 part（统一 `message_content` 解析）。
- failover：非流式 200 且响应体非法 JSON 或无 choices、流式建立阶段 200 非法 JSON、流式 200 非 SSE 内容（`empty_stream`）、首 token 前 SSE error 帧，都会切换下一个候选；已产出内容后不重试。


### 11.6 非成人硬闸（1.0.9）错误与行为口径

- 成人内容关闭（全局、角色、年龄任一不满足）时，明显露骨的输入/请求返回 **HTTP 409**：
  - `code: "adult_content_disabled"`，`message: "当前仅支持非成人内容，成人内容已关闭，请调整消息后重试"`（普通聊天、重新生成、群聊、舞台、角色初稿等入口）。
- 关闭态下模型回复命中露骨内容时：非流式入口返回 **HTTP 409**，`code: "adult_content_blocked"`，`message: "当前仅支持非成人内容，本次回复未采用，请调整话题后重试"`；流式聊天在 SSE 中以 `error` 事件返回同一 code/message，且不保存该回复、不写状态/抽取；群聊/重新生成/动作失败路径同样返回该 code。
- Android 端（`ChatFailurePolicy`）在服务端未带 message 时对这两个 code 使用上述固定中文兜底（`a497fbc`）；SSE 与 409 JSON 路径共用；关闭全局成人内容后设置页收起并锁定成人区。
- 覆盖范围：普通聊天、重新生成、群聊、舞台、主动消息、摘要、手动/自动日记、角色初稿；主动消息和自动日记拦截后进程内冷却；群聊无回复角色也拦截。
- 其他口径不变（见 §11.1–§11.5）。`1.0.9-beta-20261221`（versionCode 54，源码 `a497fbc`）已构建并安装，真机/实模型验证未做。
