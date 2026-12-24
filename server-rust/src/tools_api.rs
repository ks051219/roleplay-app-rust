//! Data export, backup/restore, global search, and story save points.

use super::*;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::{SecondsFormat, Utc};
use rusqlite::types::{Value as SqlValue, ValueRef};
use base64::Engine;
use std::collections::HashMap;

fn now_utc() -> String { Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true) }
fn new_id(prefix: &str) -> String { format!("{prefix}_{}", random_hex(8)) }

fn require_char(conn: &Connection, cid: &str) -> Result<(), ApiError> {
    conn.query_row("SELECT 1 FROM characters WHERE id=?", params![cid], |_| Ok(()))
        .optional()?
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found"))?;
    Ok(())
}

pub(crate) fn active_chat_id(conn: &Connection, cid: &str) -> Result<Option<String>, ApiError> {
    let selected: String = conn.query_row("SELECT COALESCE(active_chat_id,'') FROM characters WHERE id=?", params![cid], |r| r.get(0)).optional()?.unwrap_or_default();
    if !selected.is_empty() {
        let ok: Option<i64> = conn.query_row("SELECT 1 FROM chats WHERE id=? AND character_id=?", params![selected, cid], |r| r.get(0)).optional()?;
        if ok.is_some() { return Ok(Some(selected)); }
    }
    Ok(conn.query_row("SELECT id FROM chats WHERE character_id=? AND kind='normal' ORDER BY created_at ASC, id ASC LIMIT 1", params![cid], |r| r.get(0)).optional()?)
}

fn role_name(role: &str, cname: &str) -> String {
    match role { "user" => "用户".to_string(), "assistant" => cname.to_string(), _ => "系统".to_string() }
}

fn q_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

pub async fn export_character(
    State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Query(q): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let format = q.get("format").map(|s| s.to_ascii_lowercase()).unwrap_or_else(|| "markdown".to_string());
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let c: (String, Option<i64>, String, String, String, String, f64, String) = conn.query_row(
            "SELECT name, age, relation_stage, training_stage, COALESCE(heart_defense_stage,'戒备'), COALESCE(seed_json,'{}'), COALESCE(story_days,0), COALESCE(gender,'女') FROM characters WHERE id=?",
            params![cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))?;
        let cname = c.0.clone();
        let mut stmt = conn.prepare("SELECT role, content, created_at FROM messages WHERE character_id=? ORDER BY created_at ASC, id ASC")?;
        let msgs = stmt.query_map(params![cid], |r| Ok(json!({"role": r.get::<_,String>(0)?, "content": r.get::<_,String>(1)?, "created_at": r.get::<_,String>(2)?})))?.collect::<Result<Vec<_>,_>>()?;
        let mut ds = conn.prepare("SELECT title, content, mood, created_at, auto_generated FROM character_diaries WHERE character_id=? ORDER BY created_at DESC LIMIT 300")?;
        let diaries = ds.query_map(params![cid], |r| Ok(json!({"title": r.get::<_,String>(0)?, "content": r.get::<_,String>(1)?, "mood": r.get::<_,String>(2)?, "created_at": r.get::<_,String>(3)?, "auto_generated": r.get::<_,i64>(4)? != 0})))?.collect::<Result<Vec<_>,_>>()?;
        let mut ms = conn.prepare("SELECT content, type, status, confidence, created_at FROM memories WHERE character_id=? AND status<>'deprecated' ORDER BY created_at DESC LIMIT 300")?;
        let memories = ms.query_map(params![cid], |r| Ok(json!({"content": r.get::<_,String>(0)?, "type": r.get::<_,String>(1)?, "status": r.get::<_,String>(2)?, "confidence": r.get::<_,f64>(3)?, "created_at": r.get::<_,String>(4)?})))?.collect::<Result<Vec<_>,_>>()?;
        let mut ss = conn.prepare("SELECT title, content, created_at FROM chapter_summaries WHERE character_id=? ORDER BY created_at DESC LIMIT 200")?;
        let summaries = ss.query_map(params![cid], |r| Ok(json!({"title": r.get::<_,String>(0)?, "content": r.get::<_,String>(1)?, "created_at": r.get::<_,String>(2)?})))?.collect::<Result<Vec<_>,_>>()?;
        let mut ms2 = conn.prepare("SELECT title, date_text, recurring, note FROM character_milestones WHERE character_id=? ORDER BY date_text ASC")?;
        let milestones = ms2.query_map(params![cid], |r| Ok(json!({"title": r.get::<_,String>(0)?, "date": r.get::<_,String>(1)?, "recurring": r.get::<_,i64>(2)? != 0, "note": r.get::<_,String>(3)?})))?.collect::<Result<Vec<_>,_>>()?;
        // 导出统一状态：与页面/提示词同源，无 character_states 行时也会回退到作息/默认时段。
        let state_value = crate::life_api::current_state_json(&conn, &cid)?;
        let data = json!({"character": {"id": cid, "name": c.0, "gender": c.7, "age": c.1, "relation_stage": c.2, "training_stage": c.3, "heart_defense_stage": c.4, "story_days": c.6}, "messages": msgs, "diaries": diaries, "memories": memories, "summaries": summaries, "milestones": milestones, "state": state_value.clone()});
        if format == "json" {
            let content = serde_json::to_string_pretty(&data).unwrap_or_default();
            return Ok(json!({"filename": format!("{}-export.json", safe_file_name(&cname)), "format": "json", "content": content}));
        }
        let mut out = String::new();
        out.push_str(&format!("# {} 的角色档案\n\n- 年龄：{}\n- 性别：{}\n- 关系阶段：{}\n- 默契阶段：{}\n- 心防：{}\n- 剧情天数：{:.1}\n\n", c.0, c.1.map(|v| v.to_string()).unwrap_or_else(|| "未设置".into()), c.7, c.2, c.3, c.4, c.6));
        let state_status = state_value.get("current_status").and_then(Value::as_str).unwrap_or("");
        let state_life = state_value.get("life_status").and_then(Value::as_str).unwrap_or("");
        let state_emotion = state_value.get("emotion").and_then(Value::as_str).unwrap_or("");
        let state_life_line = state_value.get("life_line").and_then(Value::as_str).unwrap_or("");
        out.push_str(&format!("## 当前状态\n- 状态：{}\n- 情绪：{}\n- 生活：{}\n- 生活线：{}\n\n", state_status, state_emotion, state_life, state_life_line));
        out.push_str("## 聊天记录\n\n");
        for m in &msgs { out.push_str(&format!("**{}**（{}）\n{}\n\n", role_name(m["role"].as_str().unwrap_or(""), &cname), m["created_at"].as_str().unwrap_or(""), m["content"].as_str().unwrap_or(""))); }
        if !diaries.is_empty() { out.push_str("\n## 角色日记\n\n"); for d in &diaries { out.push_str(&format!("### {}\n{}\n\n（{}）\n\n", d["title"].as_str().unwrap_or("日记"), d["content"].as_str().unwrap_or(""), d["created_at"].as_str().unwrap_or(""))); } }
        if !memories.is_empty() { out.push_str("\n## 记忆\n\n"); for m in &memories { out.push_str(&format!("- [{}] {}\n", m["type"].as_str().unwrap_or(""), m["content"].as_str().unwrap_or(""))); } }
        if !milestones.is_empty() { out.push_str("\n## 共同纪念日\n\n"); for m in &milestones { out.push_str(&format!("- {}：{}{}\n", m["title"].as_str().unwrap_or(""), m["date"].as_str().unwrap_or(""), if m["recurring"].as_bool().unwrap_or(false) { "（每年）" } else { "" })); } }
        Ok(json!({"filename": format!("{}-export.md", safe_file_name(&cname)), "format": "markdown", "content": out}))
    }).await?;
    Ok(Json(value))
}

fn safe_file_name(name: &str) -> String {
    let s: String = name.chars().filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_').take(40).collect();
    if s.is_empty() { "character".to_string() } else { s }
}

pub async fn export_group(State(state): State<AppState>, headers: HeaderMap, AxumPath(gid): AxumPath<String>, Query(q): Query<HashMap<String, String>>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let format = q.get("format").map(|s| s.to_ascii_lowercase()).unwrap_or_else(|| "markdown".to_string());
    let value = db_task(&state, move |conn| {
        let g = conn.query_row("SELECT id,name,reply_mode,created_at FROM chat_groups WHERE id=?", params![gid], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?, r.get::<_,String>(2)?, r.get::<_,String>(3)?))).optional()?.ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "group_not_found", "Group not found"))?;
        let mut ms = conn.prepare("SELECT role, character_name, content, created_at FROM group_messages WHERE group_id=? ORDER BY created_at ASC, id ASC")?;
        let msgs = ms.query_map(params![gid], |r| Ok(json!({"role": r.get::<_,String>(0)?, "character_name": r.get::<_,Option<String>>(1)?, "content": r.get::<_,String>(2)?, "created_at": r.get::<_,String>(3)?})))?.collect::<Result<Vec<_>,_>>()?;
        if format == "json" {
            let content = serde_json::to_string_pretty(&json!({"group": {"id": g.0, "name": g.1, "reply_mode": g.2, "created_at": g.3}, "messages": msgs})).unwrap_or_default();
            return Ok(json!({"filename": format!("{}-group.json", safe_file_name(&g.1)), "format": "json", "content": content}));
        }
        let mut out = format!("# 群聊：{}\n\n", g.1);
        for m in &msgs {
            let who = if m["role"].as_str() == Some("user") { "用户".to_string() } else { m["character_name"].as_str().unwrap_or("角色").to_string() };
            out.push_str(&format!("**{}**（{}）\n{}\n\n", who, m["created_at"].as_str().unwrap_or(""), m["content"].as_str().unwrap_or("")));
        }
        Ok(json!({"filename": format!("{}-group.md", safe_file_name(&g.1)), "format": "markdown", "content": out}))
    }).await?;
    Ok(Json(value))
}

const BACKUP_TABLES: [&str; 45] = [
    "characters","chats","messages","turns","character_states","character_diaries","character_diary_settings",
    "chapter_summaries","character_milestones","character_invitations","character_conflicts","character_album",
    "character_openings","character_examples","character_life_schedule","character_life_overrides",
    "character_relations","character_relation_events","growth_events","growth_goals","character_addresses",
    "training_events","world_entries","memories","memory_terms","memory_versions","persona_profiles",
    "persona_items","persona_verdicts","proactive_settings","proactive_read_state","proactive_log",
    "open_loops","jobs","state_defs","state_changes","state_values","state_extract_attempts",
    "theater_recaps","turn_traces","chat_groups","chat_group_members","group_messages","story_saves","app_settings",
];

fn sql_to_json(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => json!(i),
        ValueRef::Real(f) => json!(f),
        ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).to_string()),
        ValueRef::Blob(b) => Value::String(base64::engine::general_purpose::STANDARD.encode(b)),
    }
}

fn json_to_sql(v: &Value) -> SqlValue {
    match v {
        Value::Null => SqlValue::Null,
        Value::Bool(b) => SqlValue::Integer(if *b { 1 } else { 0 }),
        Value::Number(n) => n.as_i64().map(SqlValue::Integer).or_else(|| n.as_f64().map(SqlValue::Real)).unwrap_or(SqlValue::Null),
        Value::String(s) => SqlValue::Text(s.clone()),
        _ => SqlValue::Text(v.to_string()),
    }
}

fn table_exists(conn: &Connection, table: &str) -> bool {
    conn.query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?", params![table], |_| Ok(())).optional().ok().flatten().is_some()
}

fn table_columns(conn: &Connection, table: &str) -> Result<Vec<String>, ApiError> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info(\"{}\")", table))?;
    let cols = stmt.query_map([], |r| r.get::<_, String>(1))?.collect::<Result<Vec<_>, _>>()?;
    Ok(cols)
}

pub async fn backup(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        let mut tables = serde_json::Map::new();
        for table in BACKUP_TABLES {
            if !table_exists(&conn, table) { continue; }
            let cols = table_columns(&conn, table)?;
            if cols.is_empty() { continue; }
            let mut rows_out = Vec::new();
            let mut stmt = conn.prepare(&format!("SELECT * FROM \"{}\"", table))?;
            let col_count = cols.len();
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let mut obj = serde_json::Map::new();
                let mut skip = false;
                for (i, col) in cols.iter().enumerate() {
                    let val = sql_to_json(row.get_ref(i)?);
                    if table == "app_settings" && col == "key" && val.as_str() == Some("auth_password_hash") { skip = true; break; }
                    obj.insert(col.clone(), val);
                }
                if skip { continue; }
                rows_out.push(Value::Object(obj));
                if rows_out.len() > 200000 { break; }
                let _ = col_count;
            }
            tables.insert(table.to_string(), Value::Array(rows_out));
        }
        Ok(json!({"format": "roleplay-backup", "version": 1, "exported_at": now_utc(), "tables": tables}))
    }).await?;
    Ok(Json(value))
}

pub async fn restore(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let tables = body.get("tables").or_else(|| body.get("data")).cloned().unwrap_or(body.clone());
    let Some(tmap) = tables.as_object() else { return Err(ApiError::validation("invalid backup JSON")); };
    let tmap = tmap.clone();
    let value = db_task(&state, move |mut conn| {
        conn.execute_batch("PRAGMA foreign_keys=OFF;")?;
        let tx = conn.transaction()?;
        let mut inserted = serde_json::Map::new();
        for table in BACKUP_TABLES {
            let Some(arr) = tmap.get(table).and_then(Value::as_array) else { continue; };
            if !table_exists(&tx, table) { continue; }
            let existing_cols = table_columns(&tx, table)?;
            let mut count: i64 = 0;
            for row in arr {
                let Some(obj) = row.as_object() else { continue; };
                let cols: Vec<&String> = obj.keys().filter(|k| existing_cols.contains(k)).collect();
                if cols.is_empty() { continue; }
                if table == "app_settings" && obj.get("key").and_then(Value::as_str) == Some("auth_password_hash") { continue; }
                let placeholders = std::iter::repeat("?").take(cols.len()).collect::<Vec<_>>().join(",");
                let col_sql = cols.iter().map(|c| format!("\"{}\"", c)).collect::<Vec<_>>().join(",");
                let sql = format!("INSERT OR IGNORE INTO \"{}\" ({}) VALUES ({})", table, col_sql, placeholders);
                let vals: Vec<SqlValue> = cols.iter().map(|c| json_to_sql(&obj[*c])).collect();
                let n = tx.execute(&sql, params_from_iter(vals))?;
                count += n as i64;
            }
            inserted.insert(table.to_string(), json!(count));
        }
        tx.commit()?;
        let _ = conn.execute_batch("PRAGMA foreign_keys=ON;");
        Ok(json!({"restored": true, "inserted": inserted, "note": "合并恢复：已存在的相同 ID 保留原记录，不覆盖已有数据"}))
    }).await?;
    Ok(Json(value))
}

pub async fn global_search(State(state): State<AppState>, headers: HeaderMap, Query(params): Query<HashMap<String, String>>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let query = params.get("q").cloned().unwrap_or_default().trim().to_string();
    if query.is_empty() || query.chars().count() > 100 { return Err(ApiError::validation("Invalid query")); }
    let limit = params.get("limit").and_then(|v| v.parse::<i64>().ok()).unwrap_or(20).clamp(1, 50);
    let offset = params.get("offset").and_then(|v| v.parse::<i64>().ok()).unwrap_or(0).max(0);
    let kind_filter = params.get("kind").cloned().unwrap_or_default();
    let cid_filter = params.get("character_id").cloned().unwrap_or_default();
    let from_filter = params.get("from").cloned().unwrap_or_default();
    let to_filter = params.get("to").cloned().unwrap_or_default();
    let value = db_task(&state, move |conn| {
        let allow = |k: &str| kind_filter.is_empty() || kind_filter == "all" || kind_filter.split(',').any(|x| x == k || (k == "message" && x == "chat") || (k == "group_message" && x == "group") || (k == "relation" && x == "relation_event"));
        let pat = format!("%{}%", q_escape(&query));
        let mut items: Vec<Value> = Vec::new();
        let take = |v: String| v.chars().take(320).collect::<String>();
        if allow("message") && table_exists(&conn, "messages") {
            let mut stmt = conn.prepare("SELECT m.id, m.character_id, c.name, m.content, m.created_at, m.chat_id, COALESCE(ch.kind,'normal'), COALESCE(ch.title,'') FROM messages m JOIN characters c ON c.id=m.character_id LEFT JOIN chats ch ON ch.id=m.chat_id WHERE m.content LIKE ? ESCAPE '\\' AND (? = '' OR m.character_id = ?) AND (? = '' OR substr(m.created_at,1,10) >= ?) AND (? = '' OR substr(m.created_at,1,10) <= ?) ORDER BY m.created_at DESC LIMIT ? OFFSET ?")?;
            let rows = stmt.query_map(params![pat, cid_filter, cid_filter, from_filter, from_filter, to_filter, to_filter, limit, offset], |r| Ok(json!({"kind":"message","id":r.get::<_,String>(0)?,"character_id":r.get::<_,String>(1)?,"character_name":r.get::<_,String>(2)?,"title":"聊天记录","snippet":r.get::<_,String>(3)?,"created_at":r.get::<_,String>(4)?,"chat_id":r.get::<_,String>(5)?,"chat_kind":r.get::<_,String>(6)?,"chat_title":r.get::<_,String>(7)?})))?.collect::<Result<Vec<_>,_>>()?;
            for mut row in rows { if let Some(t)=row["snippet"].as_str() { row["snippet"] = json!(take(t.to_string())); } items.push(row); }
        }
        if allow("diary") && table_exists(&conn, "character_diaries") {
            let mut stmt = conn.prepare("SELECT d.id, d.character_id, c.name, d.title, d.content, d.created_at FROM character_diaries d JOIN characters c ON c.id=d.character_id WHERE (d.content LIKE ? ESCAPE '\\' OR d.title LIKE ? ESCAPE '\\') AND (? = '' OR d.character_id = ?) AND (? = '' OR substr(d.created_at,1,10) >= ?) AND (? = '' OR substr(d.created_at,1,10) <= ?) ORDER BY d.created_at DESC LIMIT ? OFFSET ?")?;
            let rows = stmt.query_map(params![pat, pat, cid_filter, cid_filter, from_filter, from_filter, to_filter, to_filter, limit, offset], |r| Ok(json!({"kind":"diary","id":r.get::<_,String>(0)?,"character_id":r.get::<_,String>(1)?,"character_name":r.get::<_,String>(2)?,"title":r.get::<_,String>(3)?,"snippet":r.get::<_,String>(4)?,"created_at":r.get::<_,String>(5)?})))?.collect::<Result<Vec<_>,_>>()?;
            for mut row in rows { if let Some(t)=row["snippet"].as_str() { row["snippet"] = json!(take(t.to_string())); } items.push(row); }
        }
        if allow("memory") && table_exists(&conn, "memories") {
            let mut stmt = conn.prepare("SELECT m.id, m.character_id, c.name, m.content, m.created_at FROM memories m JOIN characters c ON c.id=m.character_id WHERE m.content LIKE ? ESCAPE '\\' AND m.status<>'deprecated' AND (? = '' OR m.character_id = ?) AND (? = '' OR substr(m.created_at,1,10) >= ?) AND (? = '' OR substr(m.created_at,1,10) <= ?) ORDER BY m.created_at DESC LIMIT ? OFFSET ?")?;
            let rows = stmt.query_map(params![pat, cid_filter, cid_filter, from_filter, from_filter, to_filter, to_filter, limit, offset], |r| Ok(json!({"kind":"memory","id":r.get::<_,String>(0)?,"character_id":r.get::<_,String>(1)?,"character_name":r.get::<_,String>(2)?,"title":"记忆","snippet":r.get::<_,String>(3)?,"created_at":r.get::<_,String>(4)?})))?.collect::<Result<Vec<_>,_>>()?;
            for mut row in rows { if let Some(t)=row["snippet"].as_str() { row["snippet"] = json!(take(t.to_string())); } items.push(row); }
        }
        if allow("summary") && table_exists(&conn, "chapter_summaries") {
            let mut stmt = conn.prepare("SELECT s.id, s.character_id, c.name, s.title, s.content, s.created_at FROM chapter_summaries s JOIN characters c ON c.id=s.character_id WHERE (s.content LIKE ? ESCAPE '\\' OR s.title LIKE ? ESCAPE '\\') AND (? = '' OR s.character_id = ?) AND (? = '' OR substr(s.created_at,1,10) >= ?) AND (? = '' OR substr(s.created_at,1,10) <= ?) ORDER BY s.created_at DESC LIMIT ? OFFSET ?")?;
            let rows = stmt.query_map(params![pat, pat, cid_filter, cid_filter, from_filter, from_filter, to_filter, to_filter, limit, offset], |r| Ok(json!({"kind":"summary","id":r.get::<_,String>(0)?,"character_id":r.get::<_,String>(1)?,"character_name":r.get::<_,String>(2)?,"title":r.get::<_,String>(3)?,"snippet":r.get::<_,String>(4)?,"created_at":r.get::<_,String>(5)?})))?.collect::<Result<Vec<_>,_>>()?;
            for mut row in rows { if let Some(t)=row["snippet"].as_str() { row["snippet"] = json!(take(t.to_string())); } items.push(row); }
        }
        if allow("group_message") && table_exists(&conn, "group_messages") {
            let mut stmt = conn.prepare("SELECT m.id, m.group_id, g.name, m.character_name, m.content, m.created_at FROM group_messages m JOIN chat_groups g ON g.id=m.group_id WHERE m.content LIKE ? ESCAPE '\\' AND (? = '' OR g.id IN (SELECT group_id FROM chat_group_members WHERE character_id=?)) AND (? = '' OR substr(m.created_at,1,10) >= ?) AND (? = '' OR substr(m.created_at,1,10) <= ?) ORDER BY m.created_at DESC LIMIT ? OFFSET ?")?;
            let rows = stmt.query_map(params![pat, cid_filter, cid_filter, from_filter, from_filter, to_filter, to_filter, limit, offset], |r| Ok(json!({"kind":"group_message","id":r.get::<_,String>(0)?,"group_id":r.get::<_,String>(1)?,"title":format!("{} · {}", r.get::<_,String>(2)?, r.get::<_,Option<String>>(3)?.unwrap_or_default()),"snippet":r.get::<_,String>(4)?,"created_at":r.get::<_,String>(5)?})))?.collect::<Result<Vec<_>,_>>()?;
            for mut row in rows { if let Some(t)=row["snippet"].as_str() { row["snippet"] = json!(take(t.to_string())); } items.push(row); }
        }
        if allow("relation") && table_exists(&conn, "character_relation_events") {
            let mut stmt = conn.prepare("SELECT e.id, e.character_id, c.name, e.target_name, e.relation_type, e.summary, e.created_at FROM character_relation_events e JOIN characters c ON c.id=e.character_id WHERE (e.summary LIKE ? ESCAPE '\\' OR e.target_name LIKE ? ESCAPE '\\' OR e.relation_type LIKE ? ESCAPE '\\') AND (? = '' OR e.character_id = ?) AND (? = '' OR substr(e.created_at,1,10) >= ?) AND (? = '' OR substr(e.created_at,1,10) <= ?) ORDER BY e.created_at DESC LIMIT ? OFFSET ?")?;
            let rows = stmt.query_map(params![pat, pat, pat, cid_filter, cid_filter, from_filter, from_filter, to_filter, to_filter, limit, offset], |r| Ok(json!({"kind":"relation","id":r.get::<_,String>(0)?,"character_id":r.get::<_,String>(1)?,"character_name":r.get::<_,String>(2)?,"target_name":r.get::<_,String>(3)?,"title":"关系变化","relation_type":r.get::<_,String>(4)?,"snippet":r.get::<_,String>(5)?,"created_at":r.get::<_,String>(6)?})))?.collect::<Result<Vec<_>,_>>()?;
            items.extend(rows);
        }
        items.sort_by(|a, b| b.get("created_at").and_then(Value::as_str).cmp(&a.get("created_at").and_then(Value::as_str)));
        Ok(json!({"query": query, "kind": kind_filter, "items": items}))
    }).await?;
    Ok(Json(value))
}

pub async fn list_story_saves(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let mut stmt = conn.prepare("SELECT id,name,note,snapshot_json,created_at FROM story_saves WHERE character_id=? ORDER BY created_at DESC LIMIT 100")?;
        let rows = stmt.query_map(params![cid], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?, r.get::<_,String>(2)?, r.get::<_,String>(3)?, r.get::<_,String>(4)?)))?.collect::<Result<Vec<_>,_>>()?;
        let items: Vec<Value> = rows.into_iter().map(|(id,name,note,snap,created)| {
            let count = serde_json::from_str::<Value>(&snap).ok().and_then(|v| v.get("messages").and_then(Value::as_array).map(|a| a.len())).unwrap_or(0);
            json!({"id":id,"name":name,"note":note,"message_count":count,"created_at":created})
        }).collect();
        Ok(json!({"character_id": cid, "items": items}))
    }).await?;
    Ok(Json(value))
}

pub async fn create_story_save(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let name = body.get("name").and_then(Value::as_str).unwrap_or("剧情存档").trim().chars().take(60).collect::<String>();
    let note = body.get("note").and_then(Value::as_str).unwrap_or("").trim().chars().take(160).collect::<String>();
    let name = if name.is_empty() { "剧情存档".to_string() } else { name };
    let value = db_task(&state, move |mut conn| {
        require_char(&conn, &cid)?;
        let Some(chat_id) = active_chat_id(&conn, &cid)? else { return Err(ApiError::validation("当前没有可保存的聊天")); };
        let mut stmt = conn.prepare("SELECT role, content, created_at, structured_json FROM messages WHERE chat_id=? ORDER BY created_at ASC, id ASC LIMIT 5000")?;
        let msgs = stmt.query_map(params![chat_id], |r| Ok(json!({"role": r.get::<_,String>(0)?, "content": r.get::<_,String>(1)?, "created_at": r.get::<_,String>(2)?, "structured_json": r.get::<_,Option<String>>(3)?})))?.collect::<Result<Vec<_>,_>>()?;
        drop(stmt);
        let stages: (String, String, String, f64) = conn.query_row("SELECT relation_stage, training_stage, COALESCE(heart_defense_stage,'戒备'), COALESCE(story_days,0) FROM characters WHERE id=?", params![cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        let snapshot = json!({"messages": msgs, "stages": {"relation_stage": stages.0, "training_stage": stages.1, "heart_defense_stage": stages.2, "story_days": stages.3}});
        let id = new_id("sav"); let now = now_utc();
        let tx = conn.transaction()?;
        tx.execute("INSERT INTO story_saves(id,character_id,name,note,snapshot_json,created_at,updated_at) VALUES(?,?,?,?,?,?,?)", params![id, cid, name, note, snapshot.to_string(), now, now])?;
        tx.commit()?;
        Ok(json!({"save": {"id": id, "name": name, "note": note, "message_count": snapshot["messages"].as_array().map(|a| a.len()).unwrap_or(0), "created_at": now}}))
    }).await?;
    Ok(Json(value))
}

pub async fn delete_story_save(State(state): State<AppState>, headers: HeaderMap, AxumPath((cid, sid)): AxumPath<(String, String)>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        let n = conn.execute("DELETE FROM story_saves WHERE id=? AND character_id=?", params![sid, cid])?;
        Ok(json!({"deleted": n > 0}))
    }).await?;
    Ok(Json(value))
}

pub async fn restore_story_save(State(state): State<AppState>, headers: HeaderMap, AxumPath((cid, sid)): AxumPath<(String, String)>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |mut conn| {
        require_char(&conn, &cid)?;
        let (name, snap): (String, String) = conn.query_row("SELECT name,snapshot_json FROM story_saves WHERE id=? AND character_id=?", params![sid, cid], |r| Ok((r.get(0)?, r.get(1)?))).optional()?.ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "save_not_found", "Story save not found"))?;
        let data: Value = serde_json::from_str(&snap).map_err(|_| ApiError::internal())?;
        let msgs = data.get("messages").and_then(Value::as_array).cloned().unwrap_or_default();
        let chat_id = new_id("chat"); let now = now_utc();
        let tx = conn.transaction()?;
        tx.execute("INSERT INTO chats(id, character_id, title, created_at, updated_at) VALUES(?,?,?,?,?)", params![chat_id, cid, format!("存档：{name}"), now, now])?;
        let mut restored = 0;
        for m in msgs {
            let role = m.get("role").and_then(Value::as_str).unwrap_or("assistant");
            let content = m.get("content").and_then(Value::as_str).unwrap_or("");
            if content.trim().is_empty() { continue; }
            let mid = new_id("msg"); let tid = new_id("turn"); let created = m.get("created_at").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| now.clone());
            let structured = m.get("structured_json").cloned().unwrap_or(Value::Null);
            tx.execute("INSERT INTO messages(id,chat_id,character_id,role,content,turn_id,created_at,structured_json,version_no,proactive,proactive_read) VALUES(?,?,?,?,?,?,?,?,1,0,1)", params![mid, chat_id, cid, role, content, tid, created, if structured.is_null() { None } else { Some(structured.to_string()) }])?;
            restored += 1;
        }
        if let Some(st) = data.get("stages") {
            tx.execute("UPDATE characters SET relation_stage=?, training_stage=?, heart_defense_stage=?, story_days=?, active_chat_id=? WHERE id=?", params![
                st.get("relation_stage").and_then(Value::as_str).unwrap_or("初识"),
                st.get("training_stage").and_then(Value::as_str).unwrap_or("未服"),
                st.get("heart_defense_stage").and_then(Value::as_str).unwrap_or("戒备"),
                st.get("story_days").and_then(Value::as_f64).unwrap_or(0.0), chat_id, cid])?;
        } else {
            tx.execute("UPDATE characters SET active_chat_id=? WHERE id=?", params![chat_id, cid])?;
        }
        tx.commit()?;
        Ok(json!({"restored": true, "chat_id": chat_id, "messages": restored}))
    }).await?;
    Ok(Json(value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use rusqlite::{params, Connection};
    use std::path::PathBuf;
    use std::sync::Arc;

    struct TempDb { dir: PathBuf, path: PathBuf }
    impl TempDb {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("roleplay_tools_test_{}", crate::random_hex(8)));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("test.db");
            crate::init_db(&path).unwrap();
            Self { dir, path }
        }
        fn conn(&self) -> Connection { crate::open_conn(&self.path).unwrap() }
        fn state(&self) -> crate::AppState {
            crate::AppState {
                db_path: self.path.clone(),
                cfg: Arc::new(crate::Config {
                    auth_username: "admin".to_string(),
                    auth_password: "testpass".to_string(),
                    auth_token_secret: "test-secret".to_string(),
                    token_ttl_hours: 24.0,
                }),
            }
        }
    }
    impl Drop for TempDb {
        fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); }
    }

    fn auth_headers(state: &crate::AppState) -> HeaderMap {
        let conn = crate::open_conn(&state.db_path).unwrap();
        let pv = crate::effective_password_pv(&conn, &state.cfg);
        let (token, _) = crate::sign_token(&state.cfg, &pv);
        let mut headers = HeaderMap::new();
        headers.insert("authorization", HeaderValue::from_str(&format!("Bearer {token}")).unwrap());
        headers
    }

    fn query(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    const NEW_BACKUP_TABLES: [&str; 12] = [
        "character_relations", "character_relation_events", "character_openings", "character_examples",
        "character_life_schedule", "character_life_overrides", "state_defs", "state_changes",
        "state_values", "theater_recaps", "turn_traces", "state_extract_attempts",
    ];

    fn seed_backup_fixture(conn: &Connection) {
        conn.execute_batch(
            r#"INSERT INTO characters(id,name) VALUES('c1','阿备'),('c2','阿二');
             INSERT INTO chats(id,character_id,title,kind,created_at,updated_at) VALUES('chat1','c1','会话','normal','2026-12-23T09:00:00.000Z','2026-12-23T09:00:00.000Z');
             INSERT INTO turns(id,character_id,chat_id,seq,status,created_at,completed_at) VALUES('turn1','c1','chat1',1,'done','2026-12-23T09:00:00.000Z','2026-12-23T09:01:00.000Z');
             INSERT INTO character_relations(id,character_id,target_character_id,target_name,relation_type,familiarity,trust,closeness,tension,summary,updated_at) VALUES('rel1','c1','c2','阿二','朋友',0.5,0.6,0.7,0.1,'关系备注','2026-12-23T09:00:00.000Z');
             INSERT INTO character_relation_events(id,character_id,target_character_id,target_name,kind,relation_type,familiarity,trust,closeness,tension,summary,source_message_id,created_at) VALUES('ev1','c1','c2','阿二','update','朋友',0.5,0.6,0.7,0.1,'事件备注','msg-src','2026-12-23T09:00:01.000Z');
             INSERT INTO character_openings(id,character_id,title,content,source) VALUES('open1','c1','开场','开场白内容','manual');
             INSERT INTO character_examples(id,character_id,title,content) VALUES('ex1','c1','示例','示例内容');
             INSERT INTO character_life_schedule(id,character_id,weekday,start_time,end_time,activity,availability,allow_proactive,created_at,updated_at) VALUES('ls1','c1',1,'09:00','10:00','散步','free',1,'2026-12-23T09:00:00.000Z','2026-12-23T09:00:00.000Z');
             INSERT INTO character_life_overrides(character_id,date,activity,availability,allow_proactive,note,updated_at) VALUES('c1','2026-12-23','休息','free',1,'备注','2026-12-23T09:00:00.000Z');
             INSERT INTO state_defs(id,character_id,name,label,initial_json,created_at,updated_at) VALUES('def1','c1','mood','心情','"平静"','2026-12-23T09:00:00.000Z','2026-12-23T09:00:00.000Z');
             INSERT INTO state_changes(id,character_id,chat_id,turn_id,assistant_message_id,op,name,payload_json,created_at) VALUES('sc1','c1','chat1','turn1','msg1','set','mood','{"value":"开心"}','2026-12-23T09:00:02.000Z');
             INSERT INTO state_values(chat_id,name,value_json,updated_turn_id,updated_at) VALUES('chat1','mood','"开心"','turn1','2026-12-23T09:00:02.000Z');
             INSERT INTO state_extract_attempts(id,character_id,chat_id,turn_id,assistant_message_id,status,ops_count,error_message,created_at,finished_at) VALUES('sea1','c1','chat1','turn1','msg1','updated',1,'','2026-12-23T09:00:01.000Z','2026-12-23T09:00:02.000Z');
             INSERT INTO theater_recaps(id,character_id,chat_id,content,ended_at,created_at,recap_kind) VALUES('rec1','c1','chat1','回顾内容','2026-12-23T09:00:00.000Z','2026-12-23T09:00:00.000Z','short');
             INSERT INTO turn_traces(turn_id,character_id,chat_id,layers_json,created_at) VALUES('turn1','c1','chat1','[]','2026-12-23T09:00:00.000Z');"#
        ).unwrap();
    }

    #[test]
    fn backup_table_list_exists_and_covers_new_business_tables() {
        let db = TempDb::new();
        let conn = db.conn();
        assert_eq!(BACKUP_TABLES.len(), 45);
        assert!(!BACKUP_TABLES.contains(&"schema_migrations"));
        for table in BACKUP_TABLES {
            assert!(table_exists(&conn, table), "backup table missing: {table}");
        }
        let pos = |name: &str| BACKUP_TABLES.iter().position(|t| *t == name).unwrap();
        for table in NEW_BACKUP_TABLES {
            assert!(BACKUP_TABLES.contains(&table), "new table missing from backup list: {table}");
            assert!(pos(table) > pos("characters"), "child table must follow parent: {table}");
        }
        assert!(pos("turn_traces") > pos("turns"));
        assert!(pos("character_relation_events") > pos("character_relations"));
        assert!(pos("state_changes") > pos("state_defs"));
    }

    #[tokio::test]
    async fn backup_restore_round_trips_new_tables_and_skips_password_hash() {
        let source = TempDb::new();
        {
            let conn = source.conn();
            seed_backup_fixture(&conn);
            conn.execute(
                "INSERT INTO app_settings(key,value,updated_at) VALUES('auth_password_hash','hash-secret','2026-12-23T09:00:00.000Z')",
                [],
            ).unwrap();
            conn.execute(
                "INSERT INTO app_settings(key,value,updated_at) VALUES('normal_setting','keep-me','2026-12-23T09:00:00.000Z')",
                [],
            ).unwrap();
        }
        let source_state = source.state();
        let source_headers = auth_headers(&source_state);
        let Json(backup_json) = backup(State(source_state), source_headers).await.unwrap();
        assert_eq!(backup_json["format"], "roleplay-backup");
        assert_eq!(backup_json["version"], 1);
        let tables = backup_json["tables"].as_object().unwrap();
        assert!(!tables.contains_key("schema_migrations"));
        for table in NEW_BACKUP_TABLES {
            let rows = tables.get(table).and_then(Value::as_array)
                .unwrap_or_else(|| panic!("backup missing table: {table}"));
            assert_eq!(rows.len(), 1, "backup rows for {table}");
        }
        let settings = tables["app_settings"].as_array().unwrap();
        assert!(settings.iter().any(|r| r["key"] == "normal_setting"));
        assert!(!settings.iter().any(|r| r["key"] == "auth_password_hash"));

        let target = TempDb::new();
        let target_state = target.state();
        let target_headers = auth_headers(&target_state);
        let Json(restored) = restore(State(target_state), target_headers, Json(backup_json)).await.unwrap();
        assert_eq!(restored["restored"], true);
        let conn = target.conn();
        for table in NEW_BACKUP_TABLES {
            let count: i64 = conn.query_row(&format!("SELECT COUNT(*) FROM \"{}\"", table), [], |r| r.get(0)).unwrap();
            assert_eq!(count, 1, "restored rows for {table}");
        }
        let relation_target: String = conn.query_row(
            "SELECT target_character_id FROM character_relations WHERE id='rel1'", [], |r| r.get(0),
        ).unwrap();
        assert_eq!(relation_target, "c2");
        let def_initial: String = conn.query_row(
            "SELECT initial_json FROM state_defs WHERE id='def1'", [], |r| r.get(0),
        ).unwrap();
        assert_eq!(def_initial, "\"平静\"");
        let attempt_status: String = conn.query_row(
            "SELECT status FROM state_extract_attempts WHERE id='sea1'", [], |r| r.get(0),
        ).unwrap();
        assert_eq!(attempt_status, "updated");
        let normal_setting: i64 = conn.query_row(
            "SELECT COUNT(*) FROM app_settings WHERE key='normal_setting'", [], |r| r.get(0),
        ).unwrap();
        assert_eq!(normal_setting, 1);
        let password_hash: i64 = conn.query_row(
            "SELECT COUNT(*) FROM app_settings WHERE key='auth_password_hash'", [], |r| r.get(0),
        ).unwrap();
        assert_eq!(password_hash, 0);
    }

    #[tokio::test]
    async fn export_character_includes_gender_in_json_and_markdown() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            conn.execute(
                "INSERT INTO characters(id,name,gender,age) VALUES(?,?,?,?)",
                params!["c1", "阿男", "男", 24],
            ).unwrap();
            conn.execute(
                "INSERT INTO character_diaries(id,character_id,title,content) VALUES(?,?,?,?)",
                params!["d1", "c1", "普通日记", "今天很平静"],
            ).unwrap();
        }
        let Json(json_export) = export_character(State(state.clone()), headers.clone(), AxumPath("c1".into()), Query(query(&[("format", "json")]))).await.unwrap();
        let content: Value = serde_json::from_str(json_export["content"].as_str().unwrap()).unwrap();
        assert_eq!(content["character"]["gender"].as_str(), Some("男"));
        let Json(md_export) = export_character(State(state.clone()), headers.clone(), AxumPath("c1".into()), Query(query(&[("format", "markdown")]))).await.unwrap();
        let md = md_export["content"].as_str().unwrap();
        assert!(md.contains("- 性别：男"));
        assert!(md.contains("## 角色日记"));
        assert!(!md.contains("## 她的日记"));
    }

    #[tokio::test]
    async fn export_character_uses_unified_state_even_without_character_states_row() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            conn.execute("INSERT INTO characters(id,name,gender) VALUES(?,?,?)", params!["c1", "阿测", "男"]).unwrap();
            // 只建作息、不建 character_states 行：导出也必须给出统一后的作息状态。
            for wd in 1..=7 {
                for (suffix, start, end) in [("day", "00:00", "23:59"), ("night", "23:59", "00:00")] {
                    conn.execute(
                        "INSERT INTO character_life_schedule(id,character_id,weekday,start_time,end_time,activity,availability,allow_proactive,created_at,updated_at) \
                         VALUES(?,?,?,?,?,?,?,?,?,?)",
                        params![format!("sleep-{wd}-{suffix}"), "c1", wd, start, end, "睡觉", "sleeping", 0i64, "2026-01-01T00:00:00.000Z", "2026-01-01T00:00:00.000Z"],
                    ).unwrap();
                }
            }
        }

        let Json(json_export) = export_character(State(state.clone()), headers.clone(), AxumPath("c1".into()), Query(query(&[("format", "json")]))).await.unwrap();
        let content: Value = serde_json::from_str(json_export["content"].as_str().unwrap()).unwrap();
        let st = &content["state"];
        assert!(st.is_object(), "JSON 导出的 state 应为统一状态命名对象: {st}");
        assert_eq!(st["current_status"], "睡觉");
        assert_eq!(st["life_status"], "睡觉");
        assert_eq!(st["manual_status"], "");
        assert_eq!(st["status_source"], "auto:schedule");
        assert_eq!(st["activity"], "睡觉");

        let Json(md_export) = export_character(State(state.clone()), headers.clone(), AxumPath("c1".into()), Query(query(&[("format", "markdown")]))).await.unwrap();
        let md = md_export["content"].as_str().unwrap();
        assert!(md.contains("## 当前状态"));
        assert!(md.contains("- 状态：睡觉"));
        assert!(md.contains("- 生活：睡觉"));

        // 手动新鲜状态优先；旧的 life_status/status_source 原始字段即使存在冲突值也不得进入导出。
        {
            let conn = db.conn();
            conn.execute(
                "INSERT INTO character_states(character_id,current_status,life_line,emotion,status_updated_at,life_status,status_source) VALUES(?,?,?,?,?,?,?)",
                params!["c1", "上班", "准备搬家", "开心", now_utc(), "旧生活值", "旧来源"],
            ).unwrap();
        }
        let Json(json_export2) = export_character(State(state.clone()), headers.clone(), AxumPath("c1".into()), Query(query(&[("format", "json")]))).await.unwrap();
        let content2: Value = serde_json::from_str(json_export2["content"].as_str().unwrap()).unwrap();
        let st2 = &content2["state"];
        assert_eq!(st2["current_status"], "上班");
        assert_eq!(st2["life_status"], "上班");
        assert_eq!(st2["manual_status"], "上班");
        assert_eq!(st2["status_source"], "manual");
        assert_eq!(st2["emotion"], "开心");
        assert_eq!(st2["life_line"], "准备搬家");
        assert!(!st2.to_string().contains("旧生活值"), "旧 life_status 不得进入导出: {st2}");
        assert!(!st2.to_string().contains("旧来源"), "旧 status_source 不得进入导出: {st2}");

        let Json(md_export2) = export_character(State(state.clone()), headers.clone(), AxumPath("c1".into()), Query(query(&[("format", "markdown")]))).await.unwrap();
        let md2 = md_export2["content"].as_str().unwrap();
        assert!(md2.contains("- 状态：上班"));
        assert!(md2.contains("- 生活：上班"));
        assert!(md2.contains("- 情绪：开心"));
        assert!(md2.contains("- 生活线：准备搬家"));
        assert!(!md2.contains("旧生活值"));
        assert!(!md2.contains("旧来源"));
    }
}
