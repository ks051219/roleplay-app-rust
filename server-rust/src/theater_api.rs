use super::*;

use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::{SecondsFormat, Utc};
use serde_json::{json, Value};

fn now_utc() -> String { Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true) }

fn session_json(id: &str, character_id: &str, title: &str, style: &str, stage: &str, status: &str, ended_at: Option<&str>, created_at: &str) -> Value {
    json!({
        "id": id, "chat_id": id, "character_id": character_id, "title": title,
        "kind": "theater", "style": style, "stage": stage, "theater_status": status,
        "ended_at": ended_at, "created_at": created_at,
        // F5：因未开启成人内容而把 驯服/臣服 自动改成 默契 时，在响应里显式告知客户端弹提示。
        "style_adjusted": false, "style_adjusted_message": ""
    })
}

pub async fn create_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(character_id): AxumPath<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let style_in = body.get("style").and_then(Value::as_str).unwrap_or("默契").trim().to_string();
    if !["默契", "驯服", "臣服"].contains(&style_in.as_str()) {
        return Err(ApiError::validation("invalid theater style"));
    }
    let opening_cid = character_id.clone();
    let opening_id_in = body.get("opening_id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    // 自定义开场白：只用于本次小剧场，不写入 character_openings；空/超长按开场白库同一校验。
    let opening_content_in: Option<String> = match body.get("opening_content") {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) => Some(validate_opening_content(raw.trim())?),
        Some(_) => return Err(ApiError::validation("opening_content must be a string")),
    };
    if opening_id_in.is_some() && opening_content_in.is_some() {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "validation_error", "opening_id and opening_content cannot be used together"));
    }
    let preset_opening = opening_id_in.is_some() || opening_content_in.is_some();
    let (value, created) = db_task(&state, move |mut conn| {
        // 同一角色同一时间只允许一个进行中的舞台：已有 active 就直接返回，避免重复创建。
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let (age, nsfw_enabled): (Option<i64>, i64) = tx.query_row(
            "SELECT age, nsfw_enabled FROM characters WHERE id=?", params![character_id],
            |r| Ok((r.get(0)?, r.get(1)?))).optional()?
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found"))?;
        let cleanup_now = now_utc();
        tx.execute(
            "UPDATE chats SET theater_status='ended', ended_at=COALESCE(ended_at, ?), updated_at=? WHERE character_id=? AND kind='theater' AND theater_status='active' AND NOT EXISTS (SELECT 1 FROM messages m WHERE m.chat_id = chats.id)",
            params![cleanup_now, cleanup_now, character_id],
        )?;
        let existing: Option<(String, String, String, String, String, String, Option<String>, String)> = tx.query_row(
            "SELECT id, character_id, title, theater_style, theater_stage, theater_status, ended_at, created_at FROM chats WHERE character_id=? AND kind='theater' AND theater_status='active' ORDER BY created_at DESC, id DESC LIMIT 1",
            params![character_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)),
        ).optional()?;
        if let Some((id, cid, title, style, stage, status, ended_at, created_at)) = existing {
            tx.commit()?;
            return Ok((session_json(&id, &cid, &title, &style, &stage, &status, ended_at.as_deref(), &created_at), false));
        }
        // 指定了开场白：opening_id 必须属于该角色；opening_content 使用本次自定义文本（不写开场白库）。
        let opening_content: Option<String> = match (opening_id_in.as_deref(), opening_content_in.as_deref()) {
            (Some(oid), None) => {
                let content: Option<String> = tx.query_row(
                    "SELECT content FROM character_openings WHERE id=? AND character_id=?",
                    params![oid, character_id],
                    |r| r.get(0),
                ).optional()?;
                let content = content.ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "opening_not_found", "Opening not found"))?;
                Some(content)
            }
            (None, Some(custom)) => Some(custom.to_string()),
            _ => None,
        };
        // 统一口径：小剧场有效成人开关开启且破甲强度非 off 才保留驯服/臣服等风格；否则降级默契。
        let nsfw_active = crate::prompt::effective_nsfw(&tx, nsfw_enabled != 0, age) && crate::prompt::jailbreak_mode(&tx) != "off";
        let requested_style = style_in.clone();
        let style_adjusted = !nsfw_active && (requested_style == "驯服" || requested_style == "臣服");
        let style = if style_adjusted { "默契".to_string() } else { style_in };
        let id = format!("theater_{}", random_hex(8));
        let now = now_utc();
        let title = format!("小剧场 · {}", style);
        tx.execute(
            "INSERT INTO chats(id,character_id,title,kind,theater_style,theater_stage,theater_status,created_at,updated_at) VALUES(?,?,?,'theater',?,?,'active',?,?)",
            params![id, character_id, title, style, "试探", now, now],
        )?;
        if let Some(content) = opening_content {
            // 结构与 generate_and_store_theater_opening 保持一致：一个已完成的 turn + 一条 assistant 消息。
            let turn_id = format!("turn_{}", random_hex(8));
            let message_id = format!("msg_{}", random_hex(8));
            tx.execute(
                "INSERT INTO turns(id, character_id, chat_id, seq, user_message_id, assistant_message_id, status, training_mode, created_at, completed_at) VALUES(?,?,?,1,NULL,?,'done',1,?,?)",
                params![turn_id, character_id, id, message_id, now, now],
            )?;
            tx.execute(
                "INSERT INTO messages(id, chat_id, character_id, role, content, turn_id, client_msg_id, created_at, structured_json) VALUES(?,?,?,'assistant',?,?,NULL,?,NULL)",
                params![message_id, id, character_id, content, turn_id, now],
            )?;
            tx.execute("UPDATE chats SET updated_at=? WHERE id=?", params![now, id])?;
        }
        tx.commit()?;
        let mut value = session_json(&id, &character_id, &title, &style, "试探", "active", None, &now);
        value["style_adjusted"] = json!(style_adjusted);
        if style_adjusted {
            value["style_adjusted_message"] = json!(format!("当前未开启深度内容或表达强度为关闭，小剧场风格已由「{requested_style}」调整为「默契」。"));
        }
        Ok((value, true))
    }).await?;
    if !created {
        return Ok(Json(value));
    }
    if preset_opening {
        return Ok(Json(value));
    }
    let session_id = value.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    if let Err(err) = crate::chat::generate_and_store_theater_opening(&state, &opening_cid, &session_id).await {
        let sid = session_id.clone();
        let _ = db_task(&state, move |conn| -> Result<(), ApiError> {
            let _ = conn.execute("DELETE FROM messages WHERE chat_id = ?", params![sid]);
            let _ = conn.execute("DELETE FROM turns WHERE chat_id = ?", params![sid]);
            let _ = conn.execute("DELETE FROM chats WHERE id = ?", params![sid]);
            Ok(())
        }).await;
        return Err(err);
    }
    Ok(Json(value))
}

pub async fn list_sessions(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(character_id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        let exists: Option<i64> = conn.query_row("SELECT 1 FROM characters WHERE id=?", params![character_id], |r| r.get(0)).optional()?;
        if exists.is_none() { return Err(ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found")); }
        let mut stmt = conn.prepare("SELECT id,character_id,title,theater_style,theater_stage,theater_status,ended_at,created_at FROM chats WHERE character_id=? AND kind='theater' AND NOT (COALESCE(theater_status,'')='active' AND NOT EXISTS (SELECT 1 FROM messages m WHERE m.chat_id = chats.id)) ORDER BY created_at DESC, id DESC")?;
        let rows = stmt.query_map(params![character_id], |r| {
            let id: String = r.get(0)?; let cid: String = r.get(1)?; let title: String = r.get(2)?;
            let style: String = r.get(3)?; let stage: String = r.get(4)?; let status: String = r.get(5)?;
            let ended: Option<String> = r.get(6)?; let created: String = r.get(7)?;
            Ok(session_json(&id, &cid, &title, &style, &stage, &status, ended.as_deref(), &created))
        })?.collect::<Result<Vec<_>, _>>()?;
        Ok(json!({"character_id": character_id, "items": rows}))
    }).await?;
    Ok(Json(value))
}

const THEATER_RECAP_FALLBACK: &str = "一次小剧场经历";
const THEATER_RECAP_SYSTEM: &str = "你是小剧场结束时的摘要助手。根据对话记录，用一句约 8–15 个字的简短短语概括这件事的性质，例如“一场约会”“一件少儿不宜的事”“一次聚餐”“约会后发生了亲密的事”。只说明事件性质；禁止写具体细节、动作、身体部位、器官或露骨描写；不要引号、编号、句号或解释；只输出短语。";

fn theater_recap_timeout() -> std::time::Duration {
    let ms = std::env::var("THEATER_RECAP_TIMEOUT_MS").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(8000).clamp(100, 30000);
    std::time::Duration::from_millis(ms)
}

fn clean_theater_recap(raw: &str) -> Option<String> {
    let s = raw.trim().trim_end_matches(|c: char| matches!(c, '。' | '.' | '!' | '！')).trim();
    let len = s.chars().count();
    if len < 2 || len > 24 { return None; }
    if s.contains('\n') || s.contains('\r') { return None; }
    if s.chars().any(|c| matches!(c, '"' | '\'' | '“' | '”' | '‘' | '’' | '「' | '」' | '《' | '》' | '#' | '*' | '`' | ':' | '：')) { return None; }
    if s.chars().next().map(|c| c.is_ascii_digit() || matches!(c, '-' | '•' | '·')).unwrap_or(true) { return None; }
    if crate::adult_gate::is_explicit_adult_content(s) { return None; }
    Some(s.to_string())
}

async fn extract_theater_recap(transcript: &str) -> Option<String> {
    if transcript.trim().is_empty() { return None; }
    let messages = vec![
        json!({"role": "system", "content": THEATER_RECAP_SYSTEM}),
        json!({"role": "user", "content": format!("对话记录：\n{transcript}")}),
    ];
    let (body, _channel) = crate::chat::chat_completion_failover("extractor", Some(theater_recap_timeout()), |ch| {
        let mut payload = json!({
            "model": ch.default_model,
            "messages": messages.clone(),
            "stream": false,
            "temperature": 0.2,
            "thinking": {"type": "disabled"},
        });
        if ch.max_tokens_field == "max_completion_tokens" { payload["max_completion_tokens"] = json!(80); } else { payload["max_tokens"] = json!(80); }
        payload
    }).await.ok()?;
    let content = body.get("choices").and_then(|c| c.get(0)).and_then(|c| c.get("message")).and_then(|m| m.get("content"));
    let text = content.and_then(crate::chat::message_content)?;
    clean_theater_recap(&text)
}

pub async fn end_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(session_id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let sid_prep = session_id.clone();
    // 第一阶段：同一个 Immediate 事务内原子置 ended + 写入固定短语占位回顾（recap_kind='short'）。
    // 占位回顾确保抽取被取消/超时/并发早退时也有回顾可读；recap_kind='short' 的 (chat_id) 唯一索引防重复。
    let (early, cid, adult_active, transcript, ended_at) = db_task(&state, move |mut conn| {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let row: Option<(String, String, Option<String>)> = tx.query_row(
            "SELECT character_id, COALESCE(theater_status,''), ended_at FROM chats WHERE id=? AND kind='theater'",
            params![sid_prep], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).optional()?;
        let Some((cid, status, ended_at)) = row else { return Err(ApiError::new(StatusCode::NOT_FOUND, "theater_not_found", "Theater session not found")); };
        if status == "ended" {
            // 已有任意回顾（含旧长回顾 recap_kind='' 或新 short 占位）时直接返回，绝不额外插 short、不改旧数据；
            // 只有完全没有任何回顾的旧 ended 会话才补一条 short 固定短语占位。
            let has_any: i64 = tx.query_row("SELECT EXISTS(SELECT 1 FROM theater_recaps WHERE chat_id=?)", params![sid_prep], |r| r.get(0))?;
            if has_any == 0 {
                let now = ended_at.clone().unwrap_or_else(now_utc);
                tx.execute("INSERT INTO theater_recaps(id,character_id,chat_id,content,ended_at,created_at,recap_kind) VALUES(?,?,?,?,?,?,'short')",
                    params![format!("tr_{}", random_hex(8)), cid, sid_prep, THEATER_RECAP_FALLBACK, now, now])?;
            }
            tx.commit()?;
            let ended_at_out = ended_at.unwrap_or_default();
            return Ok((Some(json!({"id": sid_prep, "theater_status": "ended", "ended_at": ended_at_out.clone(), "has_recap": true, "recap_updated": false})), cid, false, String::new(), ended_at_out));
        }
        let now = now_utc();
        tx.execute("UPDATE chats SET theater_status='ended', ended_at=?, updated_at=? WHERE id=?", params![now, now, sid_prep])?;
        tx.execute("INSERT INTO theater_recaps(id,character_id,chat_id,content,ended_at,created_at,recap_kind) VALUES(?,?,?,?,?,?,'short')",
            params![format!("tr_{}", random_hex(8)), cid, sid_prep, THEATER_RECAP_FALLBACK, now, now])?;
        let adult_active = crate::prompt::adult_prompt_active(&tx, Some(&sid_prep), &cid);
        let mut transcript = String::new();
        if adult_active {
            let mut st = tx.prepare("SELECT role, content FROM messages WHERE chat_id=? ORDER BY created_at DESC, id DESC LIMIT 24")?;
            let mut rows: Vec<(String,String)> = st.query_map(params![sid_prep], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?)))?.collect::<Result<Vec<_>,_>>()?;
            rows.reverse();
            let mut parts = Vec::new();
            for (role, content) in rows {
                let clean = content.trim().replace('\n', " ");
                if clean.is_empty() { continue; }
                let piece = format!("{}：{}", if role == "user" { "对方" } else { "我" }, clean.chars().take(220).collect::<String>());
                parts.push(piece);
            }
            let joined = parts.join(" / ");
            transcript = joined.chars().rev().take(1800).collect::<String>().chars().rev().collect::<String>();
        }
        tx.commit()?;
        Ok((None, cid, adult_active, transcript, now))
    }).await?;
    if let Some(v) = early { return Ok(Json(v)); }
    // 第二阶段：仅成人提示激活（小剧场+有效成人+破甲非 off）且抽取成功时更新占位行；失败/超时保留占位回顾。
    let mut recap_updated = false;
    if adult_active && !transcript.trim().is_empty() {
        if let Some(recap) = extract_theater_recap(&transcript).await {
            let sid_update = session_id.clone();
            match db_task(&state, move |conn| -> Result<(), ApiError> {
                conn.execute("UPDATE theater_recaps SET content=? WHERE chat_id=? AND recap_kind='short'", params![recap, sid_update])?;
                Ok(())
            }).await {
                Ok(()) => recap_updated = true,
                Err(err) => {
                    eprintln!("theater recap placeholder update failed for chat {}: {} ({})", session_id, err.message, err.code);
                }
            }
        }
    }
    let sid_recap = session_id.clone();
    let has_recap: i64 = db_task(&state, move |conn| -> Result<i64, ApiError> {
        Ok(conn.query_row("SELECT EXISTS(SELECT 1 FROM theater_recaps WHERE chat_id=?)", params![sid_recap], |r| r.get(0))?)
    }).await?;
    Ok(Json(json!({"id": session_id, "theater_status": "ended", "ended_at": ended_at, "has_recap": has_recap > 0, "recap_updated": recap_updated})))
}

// ── 开场白库（每个角色一组：标题 + 正文） ──────────────────────────────

const OPENING_MAX_CHARS: usize = 200_000;
const OPENING_TITLE_MAX_CHARS: usize = 120;

fn opening_view(r: &rusqlite::Row<'_>) -> Result<Value, rusqlite::Error> {
    Ok(json!({
        "id": r.get::<_, String>("id")?,
        "title": r.get::<_, String>("title")?,
        "content": r.get::<_, String>("content")?,
        "sort_order": r.get::<_, i64>("sort_order")?,
        "source": r.get::<_, String>("source")?,
        "created_at": r.get::<_, String>("created_at")?,
        "updated_at": r.get::<_, String>("updated_at")?,
    }))
}

fn validate_opening_content(raw: &str) -> Result<String, ApiError> {
    if raw.trim().is_empty() { return Err(ApiError::validation("opening content must not be empty")); }
    if raw.chars().count() > OPENING_MAX_CHARS { return Err(ApiError::validation("opening content is too long")); }
    Ok(raw.to_string())
}

fn strip_opening_json_fence(content: &str) -> String {
    let trimmed = content.trim();
    if trimmed.starts_with("```") {
        trimmed.split_once('\n').map(|(_, r)| r.trim().trim_end_matches("```").trim()).unwrap_or("").to_string()
    } else { trimmed.to_string() }
}

/// AI 开场白输出必须是带标题和正文的 JSON；解析/长度校验失败时不写入开场白库。
fn parse_ai_opening_json(raw: &str) -> Result<(String, String), ApiError> {
    let cleaned = strip_opening_json_fence(raw);
    let value: Value = serde_json::from_str(&cleaned)
        .map_err(|_| ApiError::new(StatusCode::BAD_GATEWAY, "opening_failed", "开场白生成失败，请重试"))?;
    let title = value.get("title").and_then(Value::as_str).unwrap_or("").trim();
    let content = value.get("content").and_then(Value::as_str).unwrap_or("").trim();
    if title.is_empty() || content.is_empty() {
        return Err(ApiError::new(StatusCode::BAD_GATEWAY, "opening_failed", "开场白生成失败，请重试"));
    }
    let title = title.chars().take(OPENING_TITLE_MAX_CHARS).collect::<String>();
    let content = validate_opening_content(content)
        .map_err(|_| ApiError::new(StatusCode::BAD_GATEWAY, "opening_failed", "开场白生成失败，请重试"))?;
    Ok((title, content))
}

fn ai_opening_prompt(profile: &Value, nsfw_active: bool) -> (String, String) {
    let adult_rule = if nsfw_active {
        "当前角色已开启深度内容：可按角色设定与场景需要自然写作；仍保持人物口吻与场景完整。"
    } else {
        "当前角色未开启深度内容：只写普通日常/剧情内容，不得出现露骨性描写或性行为。"
    };
    let system = format!("你是小剧场开场白写作助手。请根据角色资料写一段适合进入小剧场时直接使用的开场白，只输出 JSON 对象：{{\"title\":\"不超过 20 字的标题\",\"content\":\"开场白正文\"}}。正文以角色口吻或靠近角色的叙述自然开始一个具体场景，有动作、环境和情绪；不要解释规则，不要提到小剧场、系统、玩家或 AI，不要输出代码块。{adult_rule}");
    let user = format!("角色资料：\n{}", profile.to_string());
    (system, user)
}

/// 为指定角色生成并保存一条 AI 开场白（source='ai'）；任何生成/校验失败都不写库。
pub async fn generate_opening(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(character_id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let profile_and_switch = {
        let cid = character_id.clone();
        crate::db_task(&state, move |conn| -> Result<(Value, bool), ApiError> {
            let row: Option<(String, String, Option<i64>, String)> = conn.query_row(
                "SELECT name, COALESCE(gender,'女'), age, seed_json FROM characters WHERE id=?",
                params![cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            ).optional()?;
            let Some((name, gender, age, seed_json)) = row else {
                return Err(ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found"));
            };
            let nsfw_active = crate::adult_gate::character_nsfw_active(&conn, &cid)?;
            let seed: Value = serde_json::from_str(&seed_json).unwrap_or(Value::Null);
            Ok((json!({"name": name, "gender": gender, "age": age, "seed": seed}), nsfw_active))
        }).await?
    };
    let (profile, nsfw_active) = profile_and_switch;
    if !nsfw_active && crate::adult_gate::is_explicit_adult_content(&profile.to_string()) {
        return Err(crate::adult_gate::adult_content_blocked_error());
    }
    let (system, user) = ai_opening_prompt(&profile, nsfw_active);
    let (body, _channel) = crate::chat::chat_completion_failover("main", None, move |ch| {
        let mut payload = json!({
            "model": ch.default_model,
            "messages": [{"role":"system","content":system.clone()},{"role":"user","content":user.clone()}],
            "response_format": {"type":"json_object"},
            "temperature": 0.8,
            "stream": false,
            "thinking": {"type":"disabled"},
        });
        if ch.max_tokens_field == "max_completion_tokens" { payload["max_completion_tokens"] = json!(1500); }
        else { payload["max_tokens"] = json!(1500); }
        payload
    }).await.map_err(|_| ApiError::new(StatusCode::BAD_GATEWAY, "opening_failed", "开场白生成失败，请重试"))?;
    let raw = body.get("choices").and_then(|c| c.get(0)).and_then(|c| c.get("message"))
        .and_then(|m| m.get("content")).and_then(crate::chat::message_content).unwrap_or_default();
    if !nsfw_active && crate::adult_gate::is_explicit_adult_content(&raw) {
        return Err(crate::adult_gate::adult_content_blocked_error());
    }
    let (title, content) = parse_ai_opening_json(&raw)?;
    if !nsfw_active && (crate::adult_gate::is_explicit_adult_content(&title)
        || crate::adult_gate::is_explicit_adult_content(&content))
    {
        return Err(crate::adult_gate::adult_content_blocked_error());
    }
    let saved = {
        let cid = character_id.clone();
        crate::db_task(&state, move |mut conn| -> Result<Value, ApiError> {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let exists: Option<i64> = tx.query_row("SELECT 1 FROM characters WHERE id=?", params![cid], |r| r.get(0)).optional()?;
            if exists.is_none() { return Err(ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found")); }
            let next_order: i64 = tx.query_row("SELECT COALESCE(MAX(sort_order), -1) + 1 FROM character_openings WHERE character_id=?", params![cid], |r| r.get(0))?;
            let id = format!("opn_{}", random_hex(8));
            let now = now_utc();
            tx.execute(
                "INSERT INTO character_openings(id,character_id,title,content,sort_order,source,created_at,updated_at) VALUES(?,?,?,?,?,'ai',?,?)",
                params![id, cid, title, content, next_order, now, now],
            )?;
            let item = tx.query_row("SELECT id,title,content,sort_order,source,created_at,updated_at FROM character_openings WHERE id=?", params![id], opening_view)?;
            tx.commit()?;
            Ok(item)
        }).await?
    };
    Ok(Json(saved))
}

pub async fn list_openings(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(character_id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_character_exists(&conn, &character_id)?;
        let mut stmt = conn.prepare("SELECT id,title,content,sort_order,source,created_at,updated_at FROM character_openings WHERE character_id=? ORDER BY sort_order ASC, created_at ASC, id ASC")?;
        let items = stmt.query_map(params![character_id], opening_view)?.collect::<Result<Vec<_>, _>>()?;
        Ok(json!({"items": items}))
    }).await?;
    Ok(Json(value))
}

pub async fn create_opening(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(character_id): AxumPath<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let content = validate_opening_content(body.get("content").and_then(Value::as_str).unwrap_or(""))?;
    let title = body.get("title").and_then(Value::as_str).unwrap_or("").trim().chars().take(OPENING_TITLE_MAX_CHARS).collect::<String>();
    let value = db_task(&state, move |mut conn| {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let exists: Option<i64> = tx.query_row("SELECT 1 FROM characters WHERE id=?", params![character_id], |r| r.get(0)).optional()?;
        if exists.is_none() { return Err(ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found")); }
        let next_order: i64 = tx.query_row("SELECT COALESCE(MAX(sort_order), -1) + 1 FROM character_openings WHERE character_id=?", params![character_id], |r| r.get(0))?;
        let id = format!("opn_{}", random_hex(8));
        let now = now_utc();
        tx.execute(
            "INSERT INTO character_openings(id,character_id,title,content,sort_order,source,created_at,updated_at) VALUES(?,?,?,?,?, 'manual', ?, ?)",
            params![id, character_id, title, content, next_order, now, now],
        )?;
        let item = tx.query_row("SELECT id,title,content,sort_order,source,created_at,updated_at FROM character_openings WHERE id=?", params![id], opening_view)?;
        tx.commit()?;
        Ok(item)
    }).await?;
    Ok(Json(value))
}

pub async fn update_opening(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath((character_id, opening_id)): AxumPath<(String, String)>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |mut conn| {
        let tx = conn.transaction()?;
        let exists: Option<i64> = tx.query_row("SELECT 1 FROM characters WHERE id=?", params![character_id], |r| r.get(0)).optional()?;
        if exists.is_none() { return Err(ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found")); }
        let old: Option<(String, String, i64)> = tx.query_row(
            "SELECT title, content, sort_order FROM character_openings WHERE id=? AND character_id=?",
            params![opening_id, character_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).optional()?;
        let Some((old_title, old_content, old_order)) = old else {
            return Err(ApiError::new(StatusCode::NOT_FOUND, "opening_not_found", "Opening not found"));
        };
        let title = match body.get("title") {
            Some(Value::String(s)) => s.trim().chars().take(OPENING_TITLE_MAX_CHARS).collect::<String>(),
            Some(Value::Null) | None => old_title,
            Some(_) => return Err(ApiError::validation("title must be a string")),
        };
        let content = match body.get("content") {
            Some(Value::String(s)) => validate_opening_content(s)?,
            Some(Value::Null) | None => old_content,
            Some(_) => return Err(ApiError::validation("content must be a string")),
        };
        let sort_order = match body.get("sort_order") {
            Some(Value::Null) | None => old_order,
            Some(v) => v.as_i64().ok_or_else(|| ApiError::validation("sort_order must be an integer"))?,
        };
        let now = now_utc();
        tx.execute(
            "UPDATE character_openings SET title=?, content=?, sort_order=?, updated_at=? WHERE id=? AND character_id=?",
            params![title, content, sort_order, now, opening_id, character_id],
        )?;
        let item = tx.query_row("SELECT id,title,content,sort_order,source,created_at,updated_at FROM character_openings WHERE id=?", params![opening_id], opening_view)?;
        tx.commit()?;
        Ok(item)
    }).await?;
    Ok(Json(value))
}

pub async fn delete_opening(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath((character_id, opening_id)): AxumPath<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_character_exists(&conn, &character_id)?;
        let n = conn.execute("DELETE FROM character_openings WHERE id=? AND character_id=?", params![opening_id, character_id])?;
        if n == 0 { return Err(ApiError::new(StatusCode::NOT_FOUND, "opening_not_found", "Opening not found")); }
        Ok(json!({"deleted": true}))
    }).await?;
    Ok(Json(value))
}

// ── 示例对话库（每个角色一组：场景标题 + 示范内容，独立预算注入提示词） ────────

const EXAMPLE_MAX_CHARS: usize = 200_000;
const EXAMPLE_TITLE_MAX_CHARS: usize = 120;

fn example_view(r: &rusqlite::Row<'_>) -> Result<Value, rusqlite::Error> {
    Ok(json!({
        "id": r.get::<_, String>("id")?,
        "title": r.get::<_, String>("title")?,
        "content": r.get::<_, String>("content")?,
        "sort_order": r.get::<_, i64>("sort_order")?,
        "enabled": r.get::<_, i64>("enabled")? != 0,
        "source": r.get::<_, String>("source")?,
        "created_at": r.get::<_, String>("created_at")?,
        "updated_at": r.get::<_, String>("updated_at")?,
    }))
}

fn validate_example_content(raw: &str) -> Result<String, ApiError> {
    if raw.trim().is_empty() { return Err(ApiError::validation("example content must not be empty")); }
    if raw.chars().count() > EXAMPLE_MAX_CHARS { return Err(ApiError::validation("example content is too long")); }
    Ok(raw.to_string())
}

/// enabled 接受 bool 或 0/1 两种写法；其它类型返回 None 由调用方报校验错误。
fn parse_enabled(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => match n.as_i64() {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        },
        _ => None,
    }
}

pub async fn list_examples(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(character_id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_character_exists(&conn, &character_id)?;
        let mut stmt = conn.prepare("SELECT id,title,content,sort_order,enabled,source,created_at,updated_at FROM character_examples WHERE character_id=? ORDER BY sort_order ASC, created_at ASC, id ASC")?;
        let items = stmt.query_map(params![character_id], example_view)?.collect::<Result<Vec<_>, _>>()?;
        Ok(json!({"items": items}))
    }).await?;
    Ok(Json(value))
}

pub async fn create_example(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(character_id): AxumPath<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let content = validate_example_content(body.get("content").and_then(Value::as_str).unwrap_or(""))?;
    let title = body.get("title").and_then(Value::as_str).unwrap_or("").trim().chars().take(EXAMPLE_TITLE_MAX_CHARS).collect::<String>();
    let enabled = match body.get("enabled") {
        None | Some(Value::Null) => true,
        Some(v) => parse_enabled(v).ok_or_else(|| ApiError::validation("enabled must be a boolean or 0/1"))?,
    };
    let value = db_task(&state, move |mut conn| {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let exists: Option<i64> = tx.query_row("SELECT 1 FROM characters WHERE id=?", params![character_id], |r| r.get(0)).optional()?;
        if exists.is_none() { return Err(ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found")); }
        let next_order: i64 = tx.query_row("SELECT COALESCE(MAX(sort_order), -1) + 1 FROM character_examples WHERE character_id=?", params![character_id], |r| r.get(0))?;
        let id = format!("exm_{}", random_hex(8));
        let now = now_utc();
        tx.execute(
            "INSERT INTO character_examples(id,character_id,title,content,sort_order,enabled,source,created_at,updated_at) VALUES(?,?,?,?,?,?, 'manual', ?, ?)",
            params![id, character_id, title, content, next_order, if enabled { 1 } else { 0 }, now, now],
        )?;
        let item = tx.query_row("SELECT id,title,content,sort_order,enabled,source,created_at,updated_at FROM character_examples WHERE id=?", params![id], example_view)?;
        tx.commit()?;
        Ok(item)
    }).await?;
    Ok(Json(value))
}

pub async fn update_example(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath((character_id, example_id)): AxumPath<(String, String)>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |mut conn| {
        let tx = conn.transaction()?;
        let exists: Option<i64> = tx.query_row("SELECT 1 FROM characters WHERE id=?", params![character_id], |r| r.get(0)).optional()?;
        if exists.is_none() { return Err(ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found")); }
        let old: Option<(String, String, i64, i64)> = tx.query_row(
            "SELECT title, content, sort_order, enabled FROM character_examples WHERE id=? AND character_id=?",
            params![example_id, character_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        ).optional()?;
        let Some((old_title, old_content, old_order, old_enabled)) = old else {
            return Err(ApiError::new(StatusCode::NOT_FOUND, "example_not_found", "Example not found"));
        };
        let title = match body.get("title") {
            Some(Value::String(s)) => s.trim().chars().take(EXAMPLE_TITLE_MAX_CHARS).collect::<String>(),
            Some(Value::Null) | None => old_title,
            Some(_) => return Err(ApiError::validation("title must be a string")),
        };
        let content = match body.get("content") {
            Some(Value::String(s)) => validate_example_content(s)?,
            Some(Value::Null) | None => old_content,
            Some(_) => return Err(ApiError::validation("content must be a string")),
        };
        let sort_order = match body.get("sort_order") {
            Some(Value::Null) | None => old_order,
            Some(v) => v.as_i64().ok_or_else(|| ApiError::validation("sort_order must be an integer"))?,
        };
        let enabled = match body.get("enabled") {
            Some(Value::Null) | None => old_enabled != 0,
            Some(v) => parse_enabled(v).ok_or_else(|| ApiError::validation("enabled must be a boolean or 0/1"))?,
        };
        let now = now_utc();
        tx.execute(
            "UPDATE character_examples SET title=?, content=?, sort_order=?, enabled=?, updated_at=? WHERE id=? AND character_id=?",
            params![title, content, sort_order, if enabled { 1 } else { 0 }, now, example_id, character_id],
        )?;
        let item = tx.query_row("SELECT id,title,content,sort_order,enabled,source,created_at,updated_at FROM character_examples WHERE id=?", params![example_id], example_view)?;
        tx.commit()?;
        Ok(item)
    }).await?;
    Ok(Json(value))
}

pub async fn delete_example(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath((character_id, example_id)): AxumPath<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_character_exists(&conn, &character_id)?;
        let n = conn.execute("DELETE FROM character_examples WHERE id=? AND character_id=?", params![example_id, character_id])?;
        if n == 0 { return Err(ApiError::new(StatusCode::NOT_FOUND, "example_not_found", "Example not found")); }
        Ok(json!({"deleted": true}))
    }).await?;
    Ok(Json(value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::State;
    use axum::http::HeaderValue;
    use rusqlite::params;
    use serde_json::json;
    use std::path::PathBuf;
    use std::sync::Arc;

    struct TempDb { dir: PathBuf, path: PathBuf }
    impl TempDb {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("roleplay_theater_test_{}", random_hex(8)));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("test.db");
            crate::init_db(&path).unwrap();
            Self { dir, path }
        }
        fn conn(&self) -> Connection { crate::open_conn(&self.path).unwrap() }
    }
    impl Drop for TempDb { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); } }

    fn state(db: &TempDb) -> crate::AppState {
        crate::AppState {
            db_path: db.path.clone(),
            cfg: Arc::new(crate::Config {
                auth_username: "admin".to_string(), auth_password: "testpass".to_string(),
                auth_token_secret: "test-secret".to_string(), token_ttl_hours: 24.0,
            }),
        }
    }
    fn headers(state: &crate::AppState) -> HeaderMap {
        let conn = crate::open_conn(&state.db_path).unwrap();
        let pv = crate::effective_password_pv(&conn, &state.cfg);
        let (token, _) = crate::sign_token(&state.cfg, &pv);
        let mut h = HeaderMap::new();
        h.insert("authorization", HeaderValue::from_str(&format!("Bearer {token}")).unwrap());
        h
    }
    fn seed(db: &TempDb, age: i64, nsfw_enabled: i64, global_nsfw: bool) {
        let conn = db.conn();
        conn.execute(
            "INSERT INTO characters(id,name,seed_json,age,nsfw_enabled,created_at,updated_at) VALUES('c1','测试角色','{}',?,?, '2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')",
            params![age, nsfw_enabled],
        ).unwrap();
        conn.execute(
            "INSERT INTO app_settings(key,value,updated_at) VALUES('nsfw_global_enabled',?,'2026-01-01T00:00:00.000Z')",
            params![if global_nsfw { "1" } else { "0" }],
        ).unwrap();
        conn.execute(
            "INSERT INTO character_openings(id,character_id,title,content,sort_order,source,created_at,updated_at) VALUES('op1','c1','开场','固定开场白',0,'manual','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')",
            [],
        ).unwrap();
    }

    #[tokio::test]
    async fn create_session_adjusts_style_and_returns_notice_when_adult_content_is_off() {
        let db = TempDb::new();
        seed(&db, 25, 0, false);
        let st = state(&db);
        let Json(v) = create_session(
            State(st.clone()), headers(&st), AxumPath("c1".to_string()),
            Json(json!({"style": "驯服", "opening_id": "op1"})),
        ).await.unwrap();
        assert_eq!(v["style"].as_str(), Some("默契"));
        assert_eq!(v["style_adjusted"].as_bool(), Some(true));
        let msg = v["style_adjusted_message"].as_str().unwrap_or("");
        assert!(msg.contains("驯服") && msg.contains("默契") && msg.contains("小剧场"), "中文提示应说明调整前后风格且使用小剧场称呼：{msg}");
        let stored: String = db.conn().query_row("SELECT theater_style FROM chats WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(stored, "默契");
        // 再次读取已有会话时不要求提示，但字段仍然存在。
        let Json(list) = list_sessions(State(st.clone()), headers(&st), AxumPath("c1".to_string())).await.unwrap();
        assert_eq!(list["items"][0]["style_adjusted"].as_bool(), Some(false));
    }

    #[tokio::test]
    async fn create_session_reuses_existing_active_session_without_new_opening_or_messages() {
        let db = TempDb::new();
        seed(&db, 25, 0, false);
        let st = state(&db);
        let Json(first) = create_session(
            State(st.clone()), headers(&st), AxumPath("c1".to_string()),
            Json(json!({"style": "默契", "opening_id": "op1"})),
        ).await.unwrap();
        let first_id = first["id"].as_str().unwrap().to_string();
        let Json(second) = create_session(
            State(st.clone()), headers(&st), AxumPath("c1".to_string()),
            Json(json!({"style": "臣服", "opening_id": null})),
        ).await.unwrap();
        assert_eq!(second["id"].as_str(), Some(first_id.as_str()), "再次进入小剧场必须优先恢复 active 会话");
        let chats: i64 = db.conn().query_row("SELECT COUNT(*) FROM chats WHERE character_id='c1' AND kind='theater'", [], |r| r.get(0)).unwrap();
        assert_eq!(chats, 1, "不得重复创建小剧场");
        let messages: i64 = db.conn().query_row("SELECT COUNT(*) FROM messages WHERE chat_id=? AND role='assistant'", params![first_id], |r| r.get(0)).unwrap();
        assert_eq!(messages, 1, "恢复 active 会话不得重复生成开场白");
    }

    #[tokio::test]
    async fn create_session_with_custom_opening_content_inserts_message_without_saving_opening_library() {
        let db = TempDb::new();
        seed(&db, 25, 0, false);
        let before_openings: i64 = db.conn().query_row("SELECT COUNT(*) FROM character_openings WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        let st = state(&db);
        let Json(v) = create_session(
            State(st.clone()), headers(&st), AxumPath("c1".to_string()),
            Json(json!({"style": "默契", "opening_content": "  自定义开场第一行\n第二行  "})),
        ).await.unwrap();
        let sid = v["id"].as_str().unwrap().to_string();
        assert_eq!(v["theater_status"].as_str(), Some("active"));
        let conn = db.conn();
        let (content, status, assistant_id, completed): (String, String, Option<String>, Option<String>) = conn.query_row(
            "SELECT m.content, t.status, t.assistant_message_id, t.completed_at FROM messages m JOIN turns t ON t.assistant_message_id=m.id WHERE m.chat_id=? AND m.role='assistant'",
            params![sid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        ).unwrap();
        assert_eq!(content, "自定义开场第一行\n第二行", "自定义开场应 trim 后入库");
        assert_eq!(status, "done");
        assert!(assistant_id.is_some());
        assert!(completed.is_some(), "应创建已完成 turn 与 assistant 消息");
        let after_openings: i64 = conn.query_row("SELECT COUNT(*) FROM character_openings WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(after_openings, before_openings, "自定义开场不得写入 character_openings 开场白库");
    }

    #[tokio::test]
    async fn create_session_rejects_empty_or_too_long_or_conflicting_custom_opening() {
        let db = TempDb::new();
        seed(&db, 25, 0, false);
        let st = state(&db);
        let too_long_content = "字".repeat(OPENING_MAX_CHARS + 1);
        for body in [
            json!({"style": "默契", "opening_content": "   "}),
            json!({"style": "默契", "opening_content": too_long_content}),
        ] {
            let err = create_session(State(st.clone()), headers(&st), AxumPath("c1".to_string()), Json(body)).await.unwrap_err();
            assert_eq!(err.code, "validation_error");
            assert!(err.status == StatusCode::UNPROCESSABLE_ENTITY || err.status == StatusCode::BAD_REQUEST);
        }
        let err = create_session(
            State(st.clone()), headers(&st), AxumPath("c1".to_string()),
            Json(json!({"style": "默契", "opening_id": "op1", "opening_content": "自定义"})),
        ).await.unwrap_err();
        assert_eq!(err.status, StatusCode::BAD_REQUEST);
        assert_eq!(err.code, "validation_error");
        assert_eq!(db.conn().query_row("SELECT COUNT(*) FROM chats WHERE character_id='c1'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }

    #[tokio::test]
    async fn create_session_with_custom_opening_reuses_active_without_new_message() {
        let db = TempDb::new();
        seed(&db, 25, 0, false);
        let st = state(&db);
        let Json(first) = create_session(
            State(st.clone()), headers(&st), AxumPath("c1".to_string()),
            Json(json!({"style": "默契", "opening_content": "第一场自定义开场"})),
        ).await.unwrap();
        let first_id = first["id"].as_str().unwrap().to_string();
        let Json(second) = create_session(
            State(st.clone()), headers(&st), AxumPath("c1".to_string()),
            Json(json!({"style": "默契", "opening_content": "不应插入的新开场"})),
        ).await.unwrap();
        assert_eq!(second["id"].as_str(), Some(first_id.as_str()), "已有 active 必须优先恢复");
        let messages: i64 = db.conn().query_row("SELECT COUNT(*) FROM messages WHERE chat_id=?", params![first_id], |r| r.get(0)).unwrap();
        assert_eq!(messages, 1);
        let stored: String = db.conn().query_row("SELECT content FROM messages WHERE chat_id=?", params![first_id], |r| r.get(0)).unwrap();
        assert_eq!(stored, "第一场自定义开场");
    }

    #[tokio::test]
    async fn create_session_keeps_requested_style_without_notice_when_adult_content_is_on() {
        let db = TempDb::new();
        seed(&db, 25, 1, true);
        let st = state(&db);
        let Json(v) = create_session(
            State(st.clone()), headers(&st), AxumPath("c1".to_string()),
            Json(json!({"style": "臣服", "opening_id": "op1"})),
        ).await.unwrap();
        assert_eq!(v["style"].as_str(), Some("臣服"));
        assert_eq!(v["title"].as_str(), Some("小剧场 · 臣服"), "建场标题统一使用“小剧场”");
        assert_eq!(v["style_adjusted"].as_bool(), Some(false));
        assert_eq!(v["style_adjusted_message"].as_str(), Some(""));
    }

    #[tokio::test]
    async fn create_session_accepts_explicit_preset_opening_when_adult_off_offline_word_gate_is_disabled() {
        let db = TempDb::new();
        seed(&db, 25, 0, false);
        db.conn().execute("UPDATE character_openings SET content='她脱光衣服，和我做爱' WHERE id='op1'", []).unwrap();
        let st = state(&db);
        create_session(
            State(st.clone()), headers(&st), AxumPath("c1".to_string()),
            Json(json!({"style": "默契", "opening_id": "op1"})),
        ).await.expect("离线词表开场白硬闸停用后应允许小剧场开场");
        let chats: i64 = db.conn().query_row("SELECT COUNT(*) FROM chats WHERE character_id='c1' AND kind='theater'", [], |r| r.get(0)).unwrap();
        assert_eq!(chats, 1, "应正常创建小剧场会话");
        let content: String = db.conn().query_row("SELECT content FROM messages WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert!(content.contains("脱光衣服"), "预设开场白不再被词表拦截/丢弃");
    }

    type RecapSeen = Arc<std::sync::Mutex<Vec<Value>>>;

    struct RecapEnv { saved: Vec<(&'static str, Option<String>)> }
    impl RecapEnv {
        fn new() -> Self { Self { saved: Vec::new() } }
        fn set(&mut self, key: &'static str, value: &str) {
            self.saved.push((key, std::env::var(key).ok()));
            std::env::set_var(key, value);
        }
    }
    impl Drop for RecapEnv {
        fn drop(&mut self) {
            for (key, old) in self.saved.drain(..).rev() {
                match old { Some(v) => std::env::set_var(key, v), None => std::env::remove_var(key) }
            }
        }
    }

    async fn serve_recap_mock(router: axum::Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let _ = tokio::spawn(async move { let _ = axum::serve(listener, router).await; });
        format!("http://127.0.0.1:{}/v1", addr.port())
    }

    fn setup_recap_provider(db: &TempDb, base: &str, env: &mut RecapEnv) {
        let providers_path = db.dir.join("providers.json");
        let keys_path = db.dir.join("keys.json");
        let channel = json!({
            "type": "openai", "base_url": base, "api_key_env": "EXTRACTOR_API_KEY",
            "default_model": "mock-model", "timeout_s": 5.0, "stream": false, "max_tokens_field": "max_tokens"
        });
        std::fs::write(&providers_path, json!({"main": channel.clone(), "extractor": channel}).to_string()).unwrap();
        std::fs::write(&keys_path, "{}").unwrap();
        env.set("PROVIDERS_CONFIG", &providers_path.to_string_lossy());
        env.set("PROVIDER_KEYS_FILE", &keys_path.to_string_lossy());
        env.set("UPSTREAM_ALLOW_PRIVATE", "1");
        env.set("EXTRACTOR_API_KEY", "sk-recap-test-key");
    }

    fn seed_recap_session(db: &TempDb, nsfw_enabled: i64, global_nsfw: bool, msgs: &[(&str, &str)]) {
        let conn = db.conn();
        conn.execute(
            "INSERT INTO characters(id,name,seed_json,age,nsfw_enabled,created_at,updated_at) VALUES('c1','测试角色','{}',25,?,'2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')",
            params![nsfw_enabled],
        ).unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO app_settings(key,value,updated_at) VALUES('nsfw_global_enabled',?,'2026-01-01T00:00:00.000Z')",
            params![if global_nsfw { "1" } else { "0" }],
        ).unwrap();
        conn.execute(
            "INSERT INTO chats(id,character_id,title,kind,theater_status,created_at,updated_at) VALUES('th1','c1','小剧场','theater','active','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')",
            [],
        ).unwrap();
        for (i, (role, content)) in msgs.iter().enumerate() {
            conn.execute(
                "INSERT INTO messages(id,chat_id,character_id,role,content,turn_id,created_at) VALUES(?,?,?,?,?,?,?)",
                params![format!("m{i}"), "th1", "c1", role, content, format!("t{i}"), format!("2026-01-01T00:00:{i:02}.000Z")],
            ).unwrap();
        }
    }

    async fn recap_mock_ok(State(seen): State<RecapSeen>, Json(body): Json<Value>) -> Json<Value> {
        seen.lock().unwrap().push(body);
        Json(json!({"choices":[{"message":{"content":"一场约会"}}]}))
    }
    async fn recap_mock_bad_format(State(seen): State<RecapSeen>, Json(body): Json<Value>) -> Json<Value> {
        seen.lock().unwrap().push(body);
        Json(json!({"choices":[{"message":{"content":"1. 一场约会"}}]}))
    }
    async fn recap_mock_fail(State(seen): State<RecapSeen>, Json(body): Json<Value>) -> axum::response::Response {
        seen.lock().unwrap().push(body);
        axum::response::Response::builder().status(StatusCode::INTERNAL_SERVER_ERROR)
            .header("content-type", "application/json")
            .body(axum::body::Body::from("{\"error\":{\"message\":\"extractor unavailable\"}}")).unwrap()
    }
    async fn recap_mock_delay(State(seen): State<RecapSeen>, Json(body): Json<Value>) -> Json<Value> {
        seen.lock().unwrap().push(body);
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        Json(json!({"choices":[{"message":{"content":"一场约会"}}]}))
    }
    #[derive(Clone)]
    struct SlowRecapState {
        seen: RecapSeen,
        release: Arc<tokio::sync::Notify>,
    }
    async fn recap_mock_slow(State(st): State<SlowRecapState>, Json(body): Json<Value>) -> Json<Value> {
        st.seen.lock().unwrap().push(body);
        // 收到请求后不依赖固定 sleep：等待测试释放信号再返回，测试可确定请求已进入第二阶段抽取。
        st.release.notified().await;
        Json(json!({"choices":[{"message":{"content":"一场约会"}}]}))
    }

    #[tokio::test]
    async fn end_session_stores_short_recap_and_never_raw_transcript() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let seen: RecapSeen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(recap_mock_ok)).with_state(seen.clone());
        let base = serve_recap_mock(router).await;
        let mut env = RecapEnv::new();
        setup_recap_provider(&db, &base, &mut env);
        seed_recap_session(&db, 1, true, &[("user", "周末一起去公园约会吧"), ("assistant", "好呀，我很开心")]);
        let st = state(&db);
        let Json(v) = end_session(State(st.clone()), headers(&st), AxumPath("th1".into())).await.unwrap();
        assert_eq!(v["theater_status"].as_str(), Some("ended"));
        assert_eq!(v["has_recap"].as_bool(), Some(true));
        let conn = db.conn();
        let (content, kind): (String, String) = conn.query_row("SELECT content, recap_kind FROM theater_recaps WHERE chat_id='th1'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(content, "一场约会", "新记录只存简短事件标签");
        assert_eq!(kind, "short");
        assert!(!content.contains("公园") && !content.contains("开心"), "不得把原文摘要存库");
        let payloads = seen.lock().unwrap().clone();
        assert_eq!(payloads.len(), 1);
        let sys = payloads[0]["messages"][0]["content"].as_str().unwrap();
        assert!(sys.contains("只输出短语") && sys.contains("禁止写具体细节"), "抽取 prompt 应约束简短短语并禁止细节: {sys}");
        let user = payloads[0]["messages"][1]["content"].as_str().unwrap();
        assert!(user.contains("周末一起去公园约会吧"));
    }

    #[tokio::test]
    async fn end_session_extractor_failure_uses_fixed_fallback_without_raw() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let seen: RecapSeen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(recap_mock_fail)).with_state(seen.clone());
        let base = serve_recap_mock(router).await;
        let mut env = RecapEnv::new();
        setup_recap_provider(&db, &base, &mut env);
        seed_recap_session(&db, 1, true, &[("user", "她脱光衣服，和我做爱，在餐厅包厢"), ("assistant", "好")]);
        let st = state(&db);
        let Json(v) = end_session(State(st.clone()), headers(&st), AxumPath("th1".into())).await.unwrap();
        assert_eq!(v["has_recap"].as_bool(), Some(true));
        let conn = db.conn();
        let (content, kind): (String, String) = conn.query_row("SELECT content, recap_kind FROM theater_recaps WHERE chat_id='th1'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(content, "一次小剧场经历");
        assert_eq!(kind, "short");
        assert!(!content.contains("脱光衣服") && !content.contains("包厢"), "失败不得回退原文摘要");
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn end_session_bad_format_and_timeout_use_fixed_fallback() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // 格式异常（编号开头）→ 固定兜底。
        {
            let db = TempDb::new();
            let seen: RecapSeen = Arc::new(std::sync::Mutex::new(Vec::new()));
            let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(recap_mock_bad_format)).with_state(seen.clone());
            let base = serve_recap_mock(router).await;
            let mut env = RecapEnv::new();
            setup_recap_provider(&db, &base, &mut env);
            seed_recap_session(&db, 1, true, &[("user", "我们约会了"), ("assistant", "嗯")]);
            let st = state(&db);
            end_session(State(st.clone()), headers(&st), AxumPath("th1".into())).await.unwrap();
            let content: String = db.conn().query_row("SELECT content FROM theater_recaps WHERE chat_id='th1'", [], |r| r.get(0)).unwrap();
            assert_eq!(content, "一次小剧场经历", "格式异常不得存编号/长句");
        }
        // 抽取超时 → 不阻塞结束，回退固定短语。
        {
            let db = TempDb::new();
            let seen: RecapSeen = Arc::new(std::sync::Mutex::new(Vec::new()));
            let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(recap_mock_delay)).with_state(seen.clone());
            let base = serve_recap_mock(router).await;
            let mut env = RecapEnv::new();
            setup_recap_provider(&db, &base, &mut env);
            env.set("THEATER_RECAP_TIMEOUT_MS", "120");
            seed_recap_session(&db, 1, true, &[("user", "我们约会了"), ("assistant", "嗯")]);
            let st = state(&db);
            let started = std::time::Instant::now();
            let Json(v) = end_session(State(st.clone()), headers(&st), AxumPath("th1".into())).await.unwrap();
            assert_eq!(v["theater_status"].as_str(), Some("ended"));
            assert!(started.elapsed() < std::time::Duration::from_millis(1500), "抽取超时不得长时间阻塞结束");
            let content: String = db.conn().query_row("SELECT content FROM theater_recaps WHERE chat_id='th1'", [], |r| r.get(0)).unwrap();
            assert_eq!(content, "一次小剧场经历");
            assert_eq!(seen.lock().unwrap().len(), 1, "不应重试抽取请求");
        }
    }

    #[tokio::test]
    async fn end_session_skips_extractor_when_adult_off_and_uses_fixed_recap() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let seen: RecapSeen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(recap_mock_ok)).with_state(seen.clone());
        let base = serve_recap_mock(router).await;
        let mut env = RecapEnv::new();
        setup_recap_provider(&db, &base, &mut env);
        seed_recap_session(&db, 0, false, &[("user", "她脱光衣服，和我做爱"), ("assistant", "我们去公园约会吧")]);
        let st = state(&db);
        let Json(v) = end_session(State(st.clone()), headers(&st), AxumPath("th1".into())).await.unwrap();
        assert_eq!(v["has_recap"].as_bool(), Some(true));
        assert!(seen.lock().unwrap().is_empty(), "成人关闭时不得调用 extractor（更保守：不把本场内容送出）");
        let (content, kind): (String, String) = db.conn().query_row("SELECT content, recap_kind FROM theater_recaps WHERE chat_id='th1'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(content, "一次小剧场经历");
        assert_eq!(kind, "short");
        assert!(!content.contains("脱光衣服") && !content.contains("公园"), "不得存任何原文/具体细节");
    }

    #[tokio::test]
    async fn end_session_concurrent_and_repeated_are_idempotent() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let seen: RecapSeen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(recap_mock_delay)).with_state(seen.clone());
        let base = serve_recap_mock(router).await;
        let mut env = RecapEnv::new();
        setup_recap_provider(&db, &base, &mut env);
        env.set("THEATER_RECAP_TIMEOUT_MS", "2000");
        seed_recap_session(&db, 1, true, &[("user", "我们约会了"), ("assistant", "嗯")]);
        let st = state(&db);
        let h1 = headers(&st);
        let h2 = headers(&st);
        let (r1, r2) = tokio::join!(
            end_session(State(st.clone()), h1, AxumPath("th1".into())),
            end_session(State(st.clone()), h2, AxumPath("th1".into())),
        );
        let Json(v1) = r1.expect("并发结束1应成功");
        let Json(v2) = r2.expect("并发结束2应成功");
        assert_eq!(v1["has_recap"].as_bool(), Some(true), "并发请求均应返回 has_recap=true（占位回顾已存在）");
        assert_eq!(v2["has_recap"].as_bool(), Some(true), "并发第二请求也应返回 has_recap=true");
        let conn = db.conn();
        let rows: i64 = conn.query_row("SELECT COUNT(*) FROM theater_recaps WHERE chat_id='th1' AND recap_kind='short'", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 1, "并发结束只能写入一条 short 回顾");
        assert_eq!(seen.lock().unwrap().len(), 1, "只有一个结束请求真正调用抽取器");
        let status: String = conn.query_row("SELECT COALESCE(theater_status,'') FROM chats WHERE id='th1'", [], |r| r.get(0)).unwrap();
        assert_eq!(status, "ended");
        drop(conn);
        let Json(v) = end_session(State(st.clone()), headers(&st), AxumPath("th1".into())).await.unwrap();
        assert_eq!(v["has_recap"].as_bool(), Some(true));
        let rows_again: i64 = db.conn().query_row("SELECT COUNT(*) FROM theater_recaps WHERE chat_id='th1'", [], |r| r.get(0)).unwrap();
        assert_eq!(rows_again, 1, "重复结束不得重复插入回顾");
        assert_eq!(seen.lock().unwrap().len(), 1, "重复结束不得再次调用抽取器");
    }

    #[tokio::test]
    async fn end_session_cancelled_during_extraction_keeps_placeholder_recap_and_returns_has_recap() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let seen: RecapSeen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let release = Arc::new(tokio::sync::Notify::new());
        let slow_state = SlowRecapState { seen: seen.clone(), release: release.clone() };
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(recap_mock_slow)).with_state(slow_state);
        let base = serve_recap_mock(router).await;
        let mut env = RecapEnv::new();
        setup_recap_provider(&db, &base, &mut env);
        env.set("THEATER_RECAP_TIMEOUT_MS", "3000");
        seed_recap_session(&db, 1, true, &[("user", "我们约会了"), ("assistant", "嗯")]);
        let st = state(&db);
        let handle = tokio::spawn({
            let st2 = st.clone();
            let h = headers(&st);
            async move { end_session(State(st2), h, AxumPath("th1".into())).await }
        });
        // 不假设固定毫秒数：等待 mock 真正收到 extractor 请求（seen 在 handler 入口立即记录）后再确认已进入抽取并取消。
        let wait_deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            if !seen.lock().unwrap().is_empty() { break; }
            if tokio::time::Instant::now() > wait_deadline {
                handle.abort();
                panic!("等待 extractor 请求超时");
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        // 此时第一阶段事务已提交（ended + short 占位），请求已进入第二阶段抽取（mock 尚未返回）。
        let (content, kind, status): (String, String, String) = db.conn().query_row(
            "SELECT r.content, r.recap_kind, c.theater_status FROM theater_recaps r JOIN chats c ON c.id=r.chat_id WHERE r.chat_id='th1' AND r.recap_kind='short'",
            [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).unwrap();
        assert_eq!(content, "一次小剧场经历", "取消前占位回顾已提交");
        assert_eq!(kind, "short");
        assert_eq!(status, "ended");
        handle.abort();
        let _ = handle.await;
        // 释放 mock 的 Notify 等待（notify_one 会为尚未进入 await 的 handler 保存许可），结束 mock 请求。
        release.notify_one();
        let (content_after, kind_after): (String, String) = db.conn().query_row(
            "SELECT content, recap_kind FROM theater_recaps WHERE chat_id='th1' AND recap_kind='short'",
            [], |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(content_after, "一次小剧场经历", "取消/失败时占位回顾保留");
        assert_eq!(kind_after, "short");
        let Json(v) = end_session(State(st.clone()), headers(&st), AxumPath("th1".into())).await.unwrap();
        assert_eq!(v["has_recap"].as_bool(), Some(true), "再次结束应返回 has_recap=true，不永久缺失回顾");
        let rows: i64 = db.conn().query_row("SELECT COUNT(*) FROM theater_recaps WHERE chat_id='th1' AND recap_kind='short'", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 1);
    }

    #[tokio::test]
    async fn end_session_skips_extractor_when_jailbreak_off_even_adult_on() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let seen: RecapSeen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(recap_mock_ok)).with_state(seen.clone());
        let base = serve_recap_mock(router).await;
        let mut env = RecapEnv::new();
        setup_recap_provider(&db, &base, &mut env);
        seed_recap_session(&db, 1, true, &[("user", "我们约会了"), ("assistant", "嗯")]);
        db.conn().execute("INSERT OR REPLACE INTO app_settings(key,value,updated_at) VALUES('nsfw_jailbreak_mode','off','2026-01-01T00:00:00.000Z')", []).unwrap();
        let st = state(&db);
        let Json(v) = end_session(State(st.clone()), headers(&st), AxumPath("th1".into())).await.unwrap();
        assert_eq!(v["has_recap"].as_bool(), Some(true));
        assert!(seen.lock().unwrap().is_empty(), "破甲 off 时即使成人开启也不调用 extractor");
        let content: String = db.conn().query_row("SELECT content FROM theater_recaps WHERE chat_id='th1'", [], |r| r.get(0)).unwrap();
        assert_eq!(content, "一次小剧场经历", "破甲 off 保留占位固定短语");
    }

    #[tokio::test]
    async fn end_session_repeat_with_legacy_long_recap_does_not_insert_short_or_modify_old() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        seed(&db, 25, 1, true);
        db.conn().execute("INSERT INTO chats(id,character_id,title,kind,theater_status,ended_at,created_at,updated_at) VALUES('th1','c1','小剧场','theater','ended','2026-01-02T00:00:00.000Z','2026-01-01T00:00:00.000Z','2026-01-02T00:00:00.000Z')", []).unwrap();
        db.conn().execute(
            "INSERT INTO theater_recaps(id,character_id,chat_id,content,ended_at,created_at,recap_kind) VALUES('legacy-long','c1','th1','旧长回顾内容保留','2026-01-02T00:00:00.000Z','2026-01-02T00:00:00.000Z','')",
            [],
        ).unwrap();
        let st = state(&db);
        for _ in 0..2 {
            let Json(v) = end_session(State(st.clone()), headers(&st), AxumPath("th1".into())).await.unwrap();
            assert_eq!(v["has_recap"].as_bool(), Some(true), "已有旧长回顾应直接返回 has_recap=true");
            assert_eq!(v["recap_updated"].as_bool(), Some(false));
        }
        let conn = db.conn();
        let total: i64 = conn.query_row("SELECT COUNT(*) FROM theater_recaps WHERE chat_id='th1'", [], |r| r.get(0)).unwrap();
        assert_eq!(total, 1, "旧长回顾存在时不得额外插入 short 占位，行数不变");
        let short_count: i64 = conn.query_row("SELECT COUNT(*) FROM theater_recaps WHERE chat_id='th1' AND recap_kind='short'", [], |r| r.get(0)).unwrap();
        assert_eq!(short_count, 0);
        let (content, kind): (String, String) = conn.query_row("SELECT content, recap_kind FROM theater_recaps WHERE id='legacy-long'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(content, "旧长回顾内容保留", "旧长回顾内容不改");
        assert_eq!(kind, "", "旧长回顾 recap_kind 保持 legacy");
    }

    #[tokio::test]
    async fn create_session_break_off_adjusts_style_and_title_uses_small_theater() {
        let db = TempDb::new();
        seed(&db, 25, 1, true);
        db.conn().execute("INSERT OR REPLACE INTO app_settings(key,value,updated_at) VALUES('nsfw_jailbreak_mode','off','2026-01-01T00:00:00.000Z')", []).unwrap();
        let st = state(&db);
        let Json(v) = create_session(
            State(st.clone()), headers(&st), AxumPath("c1".to_string()),
            Json(json!({"style": "驯服", "opening_id": "op1"})),
        ).await.unwrap();
        assert_eq!(v["style"].as_str(), Some("默契"), "破甲 off 时即使成人开启也降级默契");
        assert_eq!(v["style_adjusted"].as_bool(), Some(true));
        assert_eq!(v["title"].as_str(), Some("小剧场 · 默契"), "建场标题统一使用“小剧场”");
        let msg = v["style_adjusted_message"].as_str().unwrap_or("");
        assert!(msg.contains("驯服") && msg.contains("默契") && msg.contains("表达强度"), "提示说明破甲关闭与风格调整：{msg}");
        let stored_title: String = db.conn().query_row("SELECT title FROM chats WHERE character_id='c1' AND kind='theater'", [], |r| r.get(0)).unwrap();
        assert_eq!(stored_title, "小剧场 · 默契");
    }

    #[test]
    fn theater_recap_validation_tolerates_2_to_24_chars_and_rejects_numbering_or_details() {
        assert_eq!(clean_theater_recap("一场约会"), Some("一场约会".to_string()), "4字简短标签可用（提示目标8–15字，校验容忍2–24字）");
        assert!(clean_theater_recap("约会后发生了亲密的事").is_some());
        assert!(clean_theater_recap("1. 一场约会").is_none(), "编号格式拒绝");
        assert!(clean_theater_recap("“一场约会”").is_none(), "引号格式拒绝");
        assert!(clean_theater_recap(&"长".repeat(25)).is_none(), "超过24字视为细节/格式异常");
        assert!(clean_theater_recap("她脱光衣服和我做爱").is_none(), "露骨内容拒绝");
        assert!(clean_theater_recap("").is_none());
    }

    #[test]
    fn ai_opening_json_requires_title_and_content_and_respects_limits() {
        let (title, content) = parse_ai_opening_json("```json\n{\"title\":\"雨夜初遇\",\"content\":\"雨声落在伞面上。\"}\n```").unwrap();
        assert_eq!(title, "雨夜初遇");
        assert_eq!(content, "雨声落在伞面上。");
        assert_eq!(parse_ai_opening_json("{\"title\":\"只有标题\"}").unwrap_err().code, "opening_failed");
        assert_eq!(parse_ai_opening_json("not json").unwrap_err().code, "opening_failed");
        let too_long = format!("{{\"title\":\"长\",\"content\":\"{}\"}}", "字".repeat(OPENING_MAX_CHARS + 1));
        assert_eq!(parse_ai_opening_json(&too_long).unwrap_err().code, "opening_failed");
    }

    #[test]
    fn ai_opening_prompt_includes_profile_and_obeys_character_adult_switch() {
        let profile = json!({"name": "林夏", "gender": "女", "age": 24, "seed": {"identity": "古画修复师"}});
        let (system_off, user_off) = ai_opening_prompt(&profile, false);
        assert!(user_off.contains("林夏") && user_off.contains("古画修复师"));
        assert!(system_off.contains("未开启深度内容") && system_off.contains("不得出现露骨性描写"));
        let (system_on, _) = ai_opening_prompt(&profile, true);
        assert!(system_on.contains("已开启深度内容"));
        assert!(system_on.contains("title") && system_on.contains("content"));
    }

    type OpeningSeen = Arc<std::sync::Mutex<Vec<Value>>>;
    struct OpeningEnvRestore { saved: Vec<(String, Option<String>)> }
    impl OpeningEnvRestore {
        fn set(pairs: Vec<(&str, String)>) -> Self {
            let mut saved = Vec::new();
            for (key, value) in pairs {
                saved.push((key.to_string(), std::env::var(key).ok()));
                std::env::set_var(key, value);
            }
            Self { saved }
        }
    }
    impl Drop for OpeningEnvRestore {
        fn drop(&mut self) {
            for (key, value) in self.saved.drain(..) {
                match value { Some(v) => std::env::set_var(&key, v), None => std::env::remove_var(&key) }
            }
        }
    }
    fn install_opening_mock(db: &TempDb, base: &str) -> OpeningEnvRestore {
        let providers_path = db.dir.join("opening_providers.json");
        let keys_path = db.dir.join("opening_keys.json");
        std::fs::write(&providers_path, json!({
            "main": {
                "type": "openai", "base_url": base, "api_key_env": "MAIN_API_KEY",
                "default_model": "mock-model", "timeout_s": 5.0, "stream": false, "max_tokens_field": "max_tokens"
            }
        }).to_string()).unwrap();
        std::fs::write(&keys_path, "{}").unwrap();
        OpeningEnvRestore::set(vec![
            ("PROVIDERS_CONFIG", providers_path.to_string_lossy().to_string()),
            ("PROVIDER_KEYS_FILE", keys_path.to_string_lossy().to_string()),
            ("UPSTREAM_ALLOW_PRIVATE", "1".to_string()),
            ("MAIN_API_KEY", "sk-opening-test-key".to_string()),
        ])
    }
    async fn serve_opening_mock(router: axum::Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let _ = tokio::spawn(async move { let _ = axum::serve(listener, router).await; });
        format!("http://127.0.0.1:{}/v1", addr.port())
    }
    async fn mock_opening_ok(
        axum::extract::State(seen): axum::extract::State<OpeningSeen>,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::Json<Value> {
        seen.lock().unwrap().push(body);
        axum::Json(json!({"choices":[{"message":{"content":"{\"title\":\"雨夜初遇\",\"content\":\"周三夜里下着雨，她撑着伞从书店门口经过。\"}"}}]}))
    }
    async fn mock_opening_bad(
        axum::extract::State(_seen): axum::extract::State<OpeningSeen>,
        axum::Json(_body): axum::Json<Value>,
    ) -> axum::Json<Value> {
        axum::Json(json!({"choices":[{"message":{"content":"not a json opening"}}]}))
    }

    async fn mock_opening_escaped_explicit(
        axum::extract::State(seen): axum::extract::State<OpeningSeen>,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::Json<Value> {
        seen.lock().unwrap().push(body);
        axum::Json(json!({"choices":[{"message":{"content":"{\"title\":\"雨夜\",\"content\":\"\\u505a\\u7231\"}"}}]}))
    }

    #[tokio::test]
    async fn generate_opening_saves_ai_source_with_title_and_content() {
        let _lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        seed(&db, 25, 0, false);
        let st = state(&db);
        let seen: OpeningSeen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_opening_ok)).with_state(seen.clone());
        let base = serve_opening_mock(router).await;
        let _env = install_opening_mock(&db, &base);
        let Json(saved) = generate_opening(State(st.clone()), headers(&st), AxumPath("c1".into())).await.unwrap();
        assert_eq!(saved["title"].as_str(), Some("雨夜初遇"));
        assert!(saved["content"].as_str().unwrap_or("").contains("周三夜里"));
        assert_eq!(saved["source"].as_str(), Some("ai"));
        let count: i64 = db.conn().query_row("SELECT COUNT(*) FROM character_openings WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 2);
        let requests = seen.lock().unwrap().clone();
        let system = requests[0]["messages"][0]["content"].as_str().unwrap();
        assert!(system.contains("未开启深度内容"));
    }

    #[tokio::test]
    async fn generate_opening_parse_failure_does_not_write_opening() {
        let _lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        seed(&db, 25, 0, false);
        let st = state(&db);
        let seen: OpeningSeen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_opening_bad)).with_state(seen);
        let base = serve_opening_mock(router).await;
        let _env = install_opening_mock(&db, &base);
        let err = generate_opening(State(st.clone()), headers(&st), AxumPath("c1".into())).await.unwrap_err();
        assert_eq!(err.code, "opening_failed");
        let count: i64 = db.conn().query_row("SELECT COUNT(*) FROM character_openings WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 1, "AI 解析失败不得写入 character_openings");
    }

    #[tokio::test]
    async fn generate_opening_blocks_escaped_json_adult_output_and_does_not_write() {
        let _lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        seed(&db, 25, 0, false);
        let st = state(&db);
        let seen: OpeningSeen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_opening_escaped_explicit)).with_state(seen);
        let base = serve_opening_mock(router).await;
        let _env = install_opening_mock(&db, &base);
        let err = generate_opening(State(st.clone()), headers(&st), AxumPath("c1".into())).await.unwrap_err();
        assert_eq!(err.code, "adult_content_blocked");
        let count: i64 = db.conn().query_row("SELECT COUNT(*) FROM character_openings WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 1, "转义后的露骨输出不得写入开场白库");
    }

}
