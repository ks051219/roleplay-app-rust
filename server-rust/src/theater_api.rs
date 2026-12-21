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
    let preset_opening = opening_id_in.is_some();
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
        // 指定了开场白：必须属于该角色，取正文直接作为本场第一条角色消息。
        let opening_content: Option<String> = match opening_id_in.as_deref() {
            Some(oid) => {
                let content: Option<String> = tx.query_row(
                    "SELECT content FROM character_openings WHERE id=? AND character_id=?",
                    params![oid, character_id],
                    |r| r.get(0),
                ).optional()?;
                let content = content.ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "opening_not_found", "Opening not found"))?;
                Some(content)
            }
            None => None,
        };
        let nsfw_active = crate::prompt::effective_nsfw(&tx, nsfw_enabled != 0, age);
        // 成人关闸（关闭态）：预设开场白是可见角色消息；命中明确露骨内容时拒绝开场，不创建本场舞台。
        if let Some(content) = &opening_content {
            if !nsfw_active && crate::adult_gate::is_explicit_adult_content(content) {
                return Err(crate::adult_gate::adult_content_blocked_error());
            }
        }
        let requested_style = style_in.clone();
        let style_adjusted = !nsfw_active && (requested_style == "驯服" || requested_style == "臣服");
        let style = if style_adjusted { "默契".to_string() } else { style_in };
        let id = format!("theater_{}", random_hex(8));
        let now = now_utc();
        let title = format!("亲密剧场 · {}", style);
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
            value["style_adjusted_message"] = json!(format!("当前未开启成人内容，舞台风格已由「{requested_style}」调整为「默契」。"));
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

pub async fn end_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(session_id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |mut conn| {
        let row: Option<(String,String)> = conn.query_row("SELECT character_id, COALESCE(theater_status,'') FROM chats WHERE id=? AND kind='theater'", params![session_id], |r| Ok((r.get(0)?,r.get(1)?))).optional()?;
        let Some((cid, status)) = row else { return Err(ApiError::new(StatusCode::NOT_FOUND, "theater_not_found", "Theater session not found")); };
        let now = now_utc();
        let recap_content = {
            let mut st = conn.prepare("SELECT role, content FROM messages WHERE chat_id=? ORDER BY created_at DESC, id DESC LIMIT 24")?;
            let mut rows: Vec<(String,String)> = st.query_map(params![session_id], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?)))?.collect::<Result<Vec<_>,_>>()?;
            rows.reverse();
            let mut parts = Vec::new();
            for (role, content) in rows {
                let clean = content.trim().replace("\n", " ");
                if clean.is_empty() { continue; }
                let piece = format!("{}：{}", if role == "user" { "对方" } else { "我" }, clean.chars().take(220).collect::<String>());
                parts.push(piece);
            }
            let joined = parts.join(" / ");
            joined.chars().rev().take(1800).collect::<String>().chars().rev().collect::<String>()
        };
        let tx = conn.transaction()?;
        if status != "ended" {
            tx.execute("UPDATE chats SET theater_status='ended', ended_at=?, updated_at=? WHERE id=?", params![now, now, session_id])?;
        }
        if !recap_content.trim().is_empty() {
            tx.execute("INSERT INTO theater_recaps(id,character_id,chat_id,content,ended_at,created_at) VALUES(?,?,?,?,?,?)",
                params![format!("tr_{}", random_hex(8)), cid, session_id, recap_content, now, now])?;
        }
        tx.commit()?;
        Ok(json!({"id": session_id, "theater_status": "ended", "ended_at": now, "has_recap": !recap_content.trim().is_empty()}))
    }).await?;
    Ok(Json(value))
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
        assert!(msg.contains("驯服") && msg.contains("默契"), "中文提示应说明调整前后风格：{msg}");
        let stored: String = db.conn().query_row("SELECT theater_style FROM chats WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(stored, "默契");
        // 再次读取已有会话时不要求提示，但字段仍然存在。
        let Json(list) = list_sessions(State(st.clone()), headers(&st), AxumPath("c1".to_string())).await.unwrap();
        assert_eq!(list["items"][0]["style_adjusted"].as_bool(), Some(false));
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
        assert_eq!(v["style_adjusted"].as_bool(), Some(false));
        assert_eq!(v["style_adjusted_message"].as_str(), Some(""));
    }

    #[tokio::test]
    async fn create_session_rejects_explicit_preset_opening_when_adult_disabled() {
        let db = TempDb::new();
        seed(&db, 25, 0, false);
        db.conn().execute("UPDATE character_openings SET content='她脱光衣服，和我做爱' WHERE id='op1'", []).unwrap();
        let st = state(&db);
        let err = match create_session(
            State(st.clone()), headers(&st), AxumPath("c1".to_string()),
            Json(json!({"style": "默契", "opening_id": "op1"})),
        ).await {
            Ok(_) => panic!("关闭态露骨预设开场白应被拦截"),
            Err(e) => e,
        };
        assert_eq!(err.status, axum::http::StatusCode::CONFLICT);
        assert_eq!(err.code, "adult_content_blocked");
        assert!(err.message.contains("当前仅支持非成人内容，本次回复未采用"), "message={}", err.message);
        let chats: i64 = db.conn().query_row("SELECT COUNT(*) FROM chats WHERE character_id='c1' AND kind='theater'", [], |r| r.get(0)).unwrap();
        assert_eq!(chats, 0, "被拦截的预设开场白不得创建舞台会话或写入消息");
        let msgs: i64 = db.conn().query_row("SELECT COUNT(*) FROM messages WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(msgs, 0);
    }

}
