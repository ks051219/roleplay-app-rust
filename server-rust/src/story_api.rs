//! Memory version/edit/rollback and story resources (summaries, diaries, milestones).

use super::*;

use chrono::{DateTime, Datelike, Duration as ChronoDuration, FixedOffset, NaiveDate, SecondsFormat, TimeZone, Utc};
use rusqlite::types::Value as SqlValue;
use rusqlite::params_from_iter;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

fn now_utc() -> String { Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true) }
fn new_id(prefix: &str) -> String { format!("{prefix}_{}", random_hex(8)) }

const DEFAULT_DIARY_TITLE: &str = "角色日记";

/// 关闭态系统提示：基础说明 + 配置化非成人内容指令（F6：读 prompt_modes.json，无硬编码兜底）。
fn story_system_prompt(base: &str, nsfw_active: bool) -> Result<String, ApiError> {
    if nsfw_active { return Ok(base.to_string()); }
    Ok(format!("{base}\n[内容模式]\n{}\n", crate::prompt::non_adult_content_line()?))
}

/// 关闭态历史隔离：过滤聊天转录中命中明确露骨内容的行（不改库、不改显示、普通行保留）。
fn filter_transcript_for_nsfw(transcript: &str) -> String {
    transcript.lines().filter(|line| !crate::adult_gate::is_explicit_adult_content(line)).collect::<Vec<_>>().join("\n")
}

/// 转录标签：用户固定写“用户”，角色消息写角色名，避免把角色固定为某一性别称呼。
fn transcript_speaker_label(role: &str, character_name: &str) -> String {
    if role == "user" {
        "用户".to_string()
    } else if character_name.trim().is_empty() {
        "角色".to_string()
    } else {
        character_name.to_string()
    }
}

fn transcript_with_character_name(rows: Vec<(String, String)>, character_name: &str) -> String {
    rows.into_iter()
        .map(|(role, content)| format!("{}：{}", transcript_speaker_label(&role, character_name), content))
        .collect::<Vec<_>>()
        .join("\n")
}

fn summary_user_prompt(gender: &str, transcript: &str) -> String {
    format!(
        "{}\n请根据以下聊天记录写一段简短前情提要（120-250字），只写已发生的事，不编造、不替用户行动：\n{}",
        crate::prompt::character_gender_prompt_line(gender), transcript
    )
}

fn require_char(conn: &Connection, cid: &str) -> Result<(), ApiError> {
    conn.query_row("SELECT 1 FROM characters WHERE id = ?", params![cid], |_| Ok(()))
        .optional()?
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found"))
}

fn memory_json(row: &rusqlite::Row<'_>) -> Result<Value, rusqlite::Error> {
    let keywords: String = row.get("keywords")?;
    let aliases: String = row.get("aliases")?;
    let source_turns: String = row.get("source_turns")?;
    let turns: Vec<String> = serde_json::from_str(&source_turns).unwrap_or_default();
    let independent = turns.iter().collect::<HashSet<_>>().len();
    let archived_at: Option<String> = row.get("archived_at")?;
    let forgotten_at: Option<String> = row.get("forgotten_at").unwrap_or(None);
    let kind: String = row.get("kind").unwrap_or_else(|_| "memory".to_string());
    let strength: f64 = row.get("strength").unwrap_or(1.0);
    let strength_word = if forgotten_at.is_some() { "已遗忘" }
        else if archived_at.is_some() || strength <= 0.25 { "已淡忘" }
        else if strength >= 0.75 { "强" } else if strength >= 0.45 { "中" } else { "弱" };
    Ok(json!({
        "id": row.get::<_, String>("id")?, "character_id": row.get::<_, String>("character_id")?,
        "type": row.get::<_, String>("type")?, "kind": kind, "content": row.get::<_, String>("content")?,
        "keywords": serde_json::from_str::<Value>(&keywords).unwrap_or_else(|_| json!([])),
        "aliases": serde_json::from_str::<Value>(&aliases).unwrap_or_else(|_| json!([])),
        "evidence": row.get::<_, String>("evidence")?, "confidence": row.get::<_, f64>("confidence")?,
        "status": row.get::<_, String>("status")?, "importance": row.get::<_, f64>("importance")?,
        "source_turns": turns, "supersedes": row.get::<_, Option<String>>("supersedes")?,
        "conflict": row.get::<_, Option<String>>("conflict")?,
        "archived": archived_at.is_some(), "independent_evidence": independent,
        "created_at": row.get::<_, String>("created_at")?, "updated_at": row.get::<_, String>("updated_at")?,
        "last_used_at": row.get::<_, Option<String>>("last_used_at")?, "archived_at": archived_at,
        "forgotten": forgotten_at.is_some(), "forgotten_at": forgotten_at,
        "strength": strength, "strength_word": strength_word,
        "perspective": row.get::<_, String>("perspective")?,
    }))
}

fn snapshot(mem: &Value) -> Value {
    let mut obj = serde_json::Map::new();
    for key in ["content","keywords","aliases","evidence","confidence","status","importance",
                "source_turns","supersedes","conflict","archived_at","forgotten_at","kind","last_used_at"] {
        obj.insert(key.to_string(), mem.get(key).cloned().unwrap_or(Value::Null));
    }
    Value::Object(obj)
}

fn append_version(tx: &rusqlite::Transaction<'_>, mid: &str, cid: &str, mem: &Value) -> Result<(), ApiError> {
    let next: i64 = tx.query_row("SELECT COALESCE(MAX(version),0)+1 FROM memory_versions WHERE memory_id = ?", params![mid], |r| r.get(0))?;
    tx.execute("INSERT INTO memory_versions(id,memory_id,character_id,version,snapshot_json,created_at) VALUES(?,?,?,?,?,?)",
        params![new_id("mv"), mid, cid, next, serde_json::to_string(&snapshot(mem)).unwrap_or_else(|_| "{}".into()), now_utc()])?;
    Ok(())
}

fn str_array(value: Option<&Value>) -> Vec<String> {
    value.and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default()
}

fn normalize_terms(v: Vec<String>) -> Result<Vec<String>, ApiError> {
    let mut out = Vec::new();
    for s in v {
        if !out.iter().any(|x: &String| x.to_lowercase() == s.to_lowercase()) { out.push(s); }
    }
    if out.len() > 8 { return Err(ApiError::validation("keywords/aliases must have at most 8 items")); }
    Ok(out)
}

fn decide_status(turns: &[String], confidence: f64, locked: bool) -> &'static str {
    if locked { "locked" }
    else if turns.iter().collect::<HashSet<_>>().len() >= 2 && confidence >= 0.8 { "observed" }
    else { "inferred" }
}

pub async fn list_memory_versions(State(state): State<AppState>, headers: HeaderMap, AxumPath(mid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        if conn.query_row("SELECT 1 FROM memories WHERE id = ?", params![mid], |_| Ok(())).optional()?.is_none() {
            return Err(ApiError::new(StatusCode::NOT_FOUND, "memory_not_found", "Memory not found"));
        }
        let mut stmt = conn.prepare("SELECT * FROM memory_versions WHERE memory_id = ? ORDER BY version DESC")?;
        let rows = stmt.query_map(params![mid], |r| {
            let snap: String = r.get("snapshot_json")?;
            Ok(json!({"id": r.get::<_, String>("id")?, "memory_id": r.get::<_, String>("memory_id")?,
                "version": r.get::<_, i64>("version")?, "snapshot": serde_json::from_str::<Value>(&snap).unwrap_or_else(|_| json!({})),
                "created_at": r.get::<_, String>("created_at")?}))
        })?.collect::<Result<Vec<_>, _>>()?;
        Ok(json!({"items": rows}))
    }).await?;
    Ok(Json(value))
}

pub async fn edit_memory(State(state): State<AppState>, headers: HeaderMap, AxumPath(mid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |mut conn| {
        let tx = conn.transaction()?;
        let old = tx.query_row("SELECT * FROM memories WHERE id = ?", params![mid], memory_json).optional()?
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "memory_not_found", "Memory not found"))?;
        if old["status"] == "deprecated" { return Err(ApiError::new(StatusCode::CONFLICT, "memory_deprecated", "Cannot edit a deprecated memory")); }
        let override_locked = body.get("override_locked").and_then(Value::as_bool).unwrap_or(false);
        if old["status"] == "locked" && !override_locked { return Err(ApiError::new(StatusCode::CONFLICT, "memory_locked_requires_override", "Target memory is locked; pass override_locked=true to edit")); }
        let typ = body.get("type").and_then(Value::as_str).unwrap_or(old["type"].as_str().unwrap_or(""));
        if !["self","cognition","experience","resonance"].contains(&typ) { return Err(ApiError::validation("invalid memory type")); }
        let content = body.get("content").and_then(Value::as_str).map(str::trim).unwrap_or(old["content"].as_str().unwrap_or("")).to_string();
        if content.is_empty() || content.chars().count() > 4000 { return Err(ApiError::validation("content must be 1..4000 characters")); }
        let keywords = normalize_terms(if body.get("keywords").is_some() { str_array(body.get("keywords")) } else { str_array(old.get("keywords")) })?;
        let aliases = normalize_terms(if body.get("aliases").is_some() { str_array(body.get("aliases")) } else { str_array(old.get("aliases")) })?;
        let evidence = body.get("evidence").and_then(Value::as_str).map(str::trim).unwrap_or(old["evidence"].as_str().unwrap_or("")).chars().take(2000).collect::<String>();
        let confidence = body.get("confidence").and_then(Value::as_f64).unwrap_or(old["confidence"].as_f64().unwrap_or(0.5)).clamp(0.0,1.0);
        let importance = body.get("importance").and_then(Value::as_f64).unwrap_or(old["importance"].as_f64().unwrap_or(0.5)).clamp(0.0,1.0);
        let turns = if body.get("source_turns").is_some() { str_array(body.get("source_turns")) } else { str_array(old.get("source_turns")) };
        let perspective = body.get("perspective").and_then(Value::as_str).unwrap_or(old["perspective"].as_str().unwrap_or("fact"));
        if !["fact","belief","hearsay"].contains(&perspective) { return Err(ApiError::validation("invalid perspective")); }
        let locked = old["status"] == "locked" && override_locked;
        let status = decide_status(&turns, confidence, locked);
        let conflict = old.get("conflict").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| new_id("cfl"));
        // C9：通过通用记忆编辑修改提醒时保留 kind=reminder；已遗忘记忆的编辑结果继续保持遗忘，不借此取消遗忘。
        let kind = old.get("kind").and_then(Value::as_str).unwrap_or("memory").to_string();
        let forgotten_at = old.get("forgotten_at").and_then(Value::as_str).map(str::to_string);
        let nid = new_id("mem"); let now = now_utc(); let cid = old["character_id"].as_str().unwrap_or("").to_string();
        tx.execute("INSERT INTO memories(id,character_id,type,kind,content,keywords,aliases,evidence,confidence,status,importance,source_turns,supersedes,conflict,created_at,updated_at,perspective,forgotten_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            params![nid, cid, typ, kind, content, serde_json::to_string(&keywords).unwrap_or_else(|_| "[]".into()), serde_json::to_string(&aliases).unwrap_or_else(|_| "[]".into()), evidence, confidence, status, importance, serde_json::to_string(&turns).unwrap_or_else(|_| "[]".into()), mid, conflict, now, now, perspective, forgotten_at])?;
        let new_row = tx.query_row("SELECT * FROM memories WHERE id = ?", params![nid], memory_json)?;
        tx.execute("UPDATE memories SET status='deprecated', conflict=?, updated_at=? WHERE id=?", params![conflict, now, mid])?;
        let old_row = tx.query_row("SELECT * FROM memories WHERE id = ?", params![mid], memory_json)?;
        append_version(&tx, &mid, &cid, &old_row)?;
        append_version(&tx, &nid, &cid, &new_row)?;
        tx.commit()?;
        Ok(json!({"memory": new_row, "deprecated_memory_id": mid, "conflict": conflict}))
    }).await?;
    Ok(Json(value))
}

pub async fn rollback_memory(State(state): State<AppState>, headers: HeaderMap, AxumPath(mid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let version = body.get("version").and_then(Value::as_i64).filter(|v| *v >= 1).ok_or_else(|| ApiError::validation("version must be >= 1"))?;
    let value = db_task(&state, move |mut conn| {
        let tx = conn.transaction()?;
        let current = tx.query_row("SELECT * FROM memories WHERE id = ?", params![mid], memory_json).optional()?
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "memory_not_found", "Memory not found"))?;
        if current["status"] == "deprecated" { return Err(ApiError::new(StatusCode::CONFLICT, "memory_deprecated", "Cannot roll back a deprecated memory")); }
        let snap: String = tx.query_row("SELECT snapshot_json FROM memory_versions WHERE memory_id=? AND version=?", params![mid, version], |r| r.get(0))
            .optional()?.ok_or_else(|| ApiError::validation("Version not found"))?;
        let s: Value = serde_json::from_str(&snap).unwrap_or_else(|_| json!({}));
        if s.get("status").and_then(Value::as_str) == Some("deprecated") { return Err(ApiError::validation("Snapshot is deprecated")); }
        let turns = str_array(s.get("source_turns"));
        let distinct = turns.iter().collect::<HashSet<_>>().len();
        if s.get("status").and_then(Value::as_str) != Some("locked") && distinct < 2 {
            return Err(ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "rollback_insufficient_evidence", "Snapshot has fewer than 2 distinct source turns"));
        }
        let confidence = s.get("confidence").and_then(Value::as_f64).unwrap_or(0.5);
        let locked = s.get("status").and_then(Value::as_str) == Some("locked");
        let status = decide_status(&turns, confidence, locked);
        let conflict = current.get("conflict").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| new_id("cfl"));
        let nid = new_id("mem"); let now = now_utc(); let cid = current["character_id"].as_str().unwrap_or("").to_string();
        let typ = current["type"].as_str().unwrap_or("cognition");
        // C9：回滚从快照恢复 kind（旧快照没有 kind 时沿用当前值）；遗忘状态优先保留当前值，其次快照值，不允许借回滚悄悄解除遗忘。
        let kind = s.get("kind").and_then(Value::as_str)
            .or_else(|| current.get("kind").and_then(Value::as_str)).unwrap_or("memory").to_string();
        let forgotten_at = current.get("forgotten_at").and_then(Value::as_str)
            .or_else(|| s.get("forgotten_at").and_then(Value::as_str)).map(str::to_string);
        tx.execute("INSERT INTO memories(id,character_id,type,kind,content,keywords,aliases,evidence,confidence,status,importance,source_turns,supersedes,conflict,created_at,updated_at,perspective,forgotten_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            params![nid, cid, typ, kind, s.get("content").and_then(Value::as_str).unwrap_or(""), serde_json::to_string(&str_array(s.get("keywords"))).unwrap_or_else(|_| "[]".into()), serde_json::to_string(&str_array(s.get("aliases"))).unwrap_or_else(|_| "[]".into()), s.get("evidence").and_then(Value::as_str).unwrap_or(""), confidence, status, s.get("importance").and_then(Value::as_f64).unwrap_or(0.5), serde_json::to_string(&turns).unwrap_or_else(|_| "[]".into()), mid, conflict, now, now, current["perspective"].as_str().unwrap_or("fact"), forgotten_at])?;
        let new_row = tx.query_row("SELECT * FROM memories WHERE id = ?", params![nid], memory_json)?;
        tx.execute("UPDATE memories SET status='deprecated', conflict=?, updated_at=? WHERE id=?", params![conflict, now, mid])?;
        let old_row = tx.query_row("SELECT * FROM memories WHERE id = ?", params![mid], memory_json)?;
        append_version(&tx, &mid, &cid, &old_row)?;
        append_version(&tx, &nid, &cid, &new_row)?;
        tx.commit()?;
        Ok(json!({"memory": new_row, "deprecated_memory_id": mid, "conflict": conflict}))
    }).await?;
    Ok(Json(value))
}

fn summary_view(row: &rusqlite::Row<'_>) -> Result<Value, rusqlite::Error> {
    Ok(json!({"id": row.get::<_, String>("id")?, "character_id": row.get::<_, String>("character_id")?,
        "title": row.get::<_, String>("title")?, "content": row.get::<_, String>("content")?,
        "source": row.get::<_, String>("source")?, "created_at": row.get::<_, String>("created_at")?,
        "updated_at": row.get::<_, String>("updated_at")?}))
}
fn diary_view(row: &rusqlite::Row<'_>) -> Result<Value, rusqlite::Error> {
    Ok(json!({"id": row.get::<_, String>("id")?, "character_id": row.get::<_, String>("character_id")?,
        "title": row.get::<_, String>("title")?, "content": row.get::<_, String>("content")?,
        "mood": row.get::<_, String>("mood")?, "source": row.get::<_, String>("source")?,
        "auto_generated": row.get::<_, i64>("auto_generated").unwrap_or(0) != 0,
        "diary_day": row.get::<_, String>("diary_day").unwrap_or_default(),
        "created_at": row.get::<_, String>("created_at")?, "updated_at": row.get::<_, String>("updated_at")?}))
}
fn milestone_view(row: &rusqlite::Row<'_>) -> Result<Value, rusqlite::Error> {
    let id: String = row.get("id")?; let cid: String = row.get("character_id")?; let title: String = row.get("title")?;
    let date_text: String = row.get("date_text")?; let recurring: i64 = row.get("recurring")?; let note: String = row.get("note")?;
    let created: String = row.get("created_at")?;
    Ok(json!({"id": id, "character_id": cid, "title": title, "date": date_text, "recurring": recurring != 0,
        "note": note, "next_date": date_text, "days_until": 0, "created_at": created}))
}

pub async fn list_summaries(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let mut stmt = conn.prepare("SELECT * FROM chapter_summaries WHERE character_id = ? ORDER BY updated_at DESC, id DESC")?;
        let items = stmt.query_map(params![cid], summary_view)?.collect::<Result<Vec<_>, _>>()?;
        Ok(json!({"items": items}))
    }).await?;
    Ok(Json(value))
}
pub async fn create_summary(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let title = body.get("title").and_then(Value::as_str).unwrap_or("前情提要").trim().chars().take(80).collect::<String>();
        let title = if title.is_empty() { "前情提要".to_string() } else { title };
        let content = body.get("content").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if content.is_empty() || content.chars().count() > 4000 { return Err(ApiError::validation("summary content must be 1..4000 characters")); }
        let id = new_id("sum"); let now = now_utc();
        conn.execute("INSERT INTO chapter_summaries(id,character_id,title,content,source,created_at,updated_at) VALUES(?,?,?,?, 'manual', ?, ?)", params![id, cid, title, content, now, now])?;
        Ok(conn.query_row("SELECT * FROM chapter_summaries WHERE id = ?", params![id], summary_view)?)
    }).await?;
    Ok(Json(value))
}
pub async fn update_summary(State(state): State<AppState>, headers: HeaderMap, AxumPath((cid, sid)): AxumPath<(String, String)>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let old = conn.query_row("SELECT * FROM chapter_summaries WHERE id=? AND character_id=?", params![sid, cid], summary_view).optional()?
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "summary_not_found", "Summary not found"))?;
        let title = body.get("title").and_then(Value::as_str).map(|s| s.trim().chars().take(80).collect::<String>()).unwrap_or_else(|| old["title"].as_str().unwrap_or("前情提要").to_string());
        let content = body.get("content").and_then(Value::as_str).map(str::trim).unwrap_or(old["content"].as_str().unwrap_or("")).to_string();
        if content.is_empty() || content.chars().count() > 4000 { return Err(ApiError::validation("summary content must be 1..4000 characters")); }
        conn.execute("UPDATE chapter_summaries SET title=?, content=?, updated_at=? WHERE id=? AND character_id=?", params![if title.is_empty() { "前情提要".to_string() } else { title }, content, now_utc(), sid, cid])?;
        Ok(conn.query_row("SELECT * FROM chapter_summaries WHERE id = ?", params![sid], summary_view)?)
    }).await?;
    Ok(Json(value))
}
pub async fn delete_summary(State(state): State<AppState>, headers: HeaderMap, AxumPath((cid, sid)): AxumPath<(String, String)>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let n = conn.execute("DELETE FROM chapter_summaries WHERE id=? AND character_id=?", params![sid, cid])?;
        if n == 0 { return Err(ApiError::new(StatusCode::NOT_FOUND, "summary_not_found", "Summary not found")); }
        Ok(json!({"deleted": true}))
    }).await?;
    Ok(Json(value))
}

pub async fn list_diaries(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let mut stmt = conn.prepare("SELECT * FROM character_diaries WHERE character_id = ? ORDER BY updated_at DESC, id DESC")?;
        let items = stmt.query_map(params![cid], diary_view)?.collect::<Result<Vec<_>, _>>()?;
        Ok(json!({"items": items}))
    }).await?;
    Ok(Json(value))
}
pub async fn create_diary(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let title = body.get("title").and_then(Value::as_str).unwrap_or(DEFAULT_DIARY_TITLE).trim().chars().take(80).collect::<String>();
        let title = if title.is_empty() { DEFAULT_DIARY_TITLE.to_string() } else { title };
        let content = body.get("content").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if content.is_empty() || content.chars().count() > 4000 { return Err(ApiError::validation("diary content must be 1..4000 characters")); }
        let mood = body.get("mood").and_then(Value::as_str).unwrap_or("").trim().chars().take(40).collect::<String>();
        let id = new_id("dia"); let now = now_utc();
        conn.execute("INSERT INTO character_diaries(id,character_id,title,content,mood,source,created_at,updated_at) VALUES(?,?,?,?,?,'manual',?,?)", params![id, cid, title, content, mood, now, now])?;
        Ok(conn.query_row("SELECT * FROM character_diaries WHERE id = ?", params![id], diary_view)?)
    }).await?;
    Ok(Json(value))
}
pub async fn update_diary(State(state): State<AppState>, headers: HeaderMap, AxumPath((cid, did)): AxumPath<(String, String)>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let old = conn.query_row("SELECT * FROM character_diaries WHERE id=? AND character_id=?", params![did, cid], diary_view).optional()?
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "diary_not_found", "Diary entry not found"))?;
        let title = body.get("title").and_then(Value::as_str).map(|s| s.trim().chars().take(80).collect::<String>()).unwrap_or_else(|| old["title"].as_str().unwrap_or(DEFAULT_DIARY_TITLE).to_string());
        let content = body.get("content").and_then(Value::as_str).map(str::trim).unwrap_or(old["content"].as_str().unwrap_or("")).to_string();
        if content.is_empty() || content.chars().count() > 4000 { return Err(ApiError::validation("diary content must be 1..4000 characters")); }
        let mood = body.get("mood").and_then(Value::as_str).unwrap_or(old["mood"].as_str().unwrap_or("")).trim().chars().take(40).collect::<String>();
        conn.execute("UPDATE character_diaries SET title=?, content=?, mood=?, updated_at=? WHERE id=? AND character_id=?", params![if title.is_empty() { DEFAULT_DIARY_TITLE.to_string() } else { title }, content, mood, now_utc(), did, cid])?;
        Ok(conn.query_row("SELECT * FROM character_diaries WHERE id = ?", params![did], diary_view)?)
    }).await?;
    Ok(Json(value))
}
pub async fn delete_diary(State(state): State<AppState>, headers: HeaderMap, AxumPath((cid, did)): AxumPath<(String, String)>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let n = conn.execute("DELETE FROM character_diaries WHERE id=? AND character_id=?", params![did, cid])?;
        if n == 0 { return Err(ApiError::new(StatusCode::NOT_FOUND, "diary_not_found", "Diary entry not found")); }
        Ok(json!({"deleted": true}))
    }).await?;
    Ok(Json(value))
}

fn parse_date(s: &str) -> Result<NaiveDate, ApiError> {
    NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").map_err(|_| ApiError::validation("date must be YYYY-MM-DD"))
}
fn milestone_next(date_text: &str, recurring: bool, today: NaiveDate) -> (String, i64) {
    let d = match parse_date(date_text) { Ok(d) => d, Err(_) => return (date_text.to_string(), 0) };
    let candidate = if recurring {
        let mut y = today.year();
        let mut c = NaiveDate::from_ymd_opt(y, d.month(), d.day()).or_else(|| NaiveDate::from_ymd_opt(y, d.month(), d.day().min(28))).unwrap_or(d);
        if c < today { y += 1; c = NaiveDate::from_ymd_opt(y, d.month(), d.day()).or_else(|| NaiveDate::from_ymd_opt(y, d.month(), d.day().min(28))).unwrap_or(d); }
        c
    } else { d };
    (candidate.to_string(), (candidate - today).num_days())
}
fn milestone_full_view(row: &rusqlite::Row<'_>, today: NaiveDate) -> Result<Value, rusqlite::Error> {
    let date_text: String = row.get("date_text")?;
    let recurring = row.get::<_, i64>("recurring")? != 0;
    let (next_date, days_until) = milestone_next(&date_text, recurring, today);
    Ok(json!({"id": row.get::<_, String>("id")?, "character_id": row.get::<_, String>("character_id")?,
        "title": row.get::<_, String>("title")?, "date": date_text, "recurring": recurring,
        "note": row.get::<_, String>("note")?, "next_date": next_date, "days_until": days_until,
        "created_at": row.get::<_, String>("created_at")?}))
}

pub async fn list_milestones(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let today = Utc::now().date_naive();
        let mut stmt = conn.prepare("SELECT * FROM character_milestones WHERE character_id = ?")?;
        let mut items = stmt.query_map(params![cid], |r| milestone_full_view(r, today))?.collect::<Result<Vec<_>, _>>()?;
        items.sort_by(|a, b| (a["days_until"].as_i64().unwrap_or(0), a["id"].as_str().unwrap_or("")).cmp(&(b["days_until"].as_i64().unwrap_or(0), b["id"].as_str().unwrap_or(""))));
        Ok(json!({"items": items}))
    }).await?;
    Ok(Json(value))
}
pub async fn create_milestone(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let title = body.get("title").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if title.is_empty() || title.chars().count() > 80 { return Err(ApiError::validation("milestone title must be 1..80 characters")); }
    let date_text = body.get("date").and_then(Value::as_str).unwrap_or("").to_string();
    parse_date(&date_text)?;
    let recurring = body.get("recurring").and_then(Value::as_bool).unwrap_or(true);
    let note = body.get("note").and_then(Value::as_str).unwrap_or("").chars().take(500).collect::<String>();
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let id = new_id("mil"); let now = now_utc();
        conn.execute("INSERT INTO character_milestones(id,character_id,title,date_text,recurring,note,created_at) VALUES(?,?,?,?,?,?,?)", params![id, cid, title, date_text, if recurring {1} else {0}, note, now])?;
        Ok(conn.query_row("SELECT * FROM character_milestones WHERE id = ?", params![id], |r| milestone_full_view(r, Utc::now().date_naive()))?)
    }).await?;
    Ok(Json(value))
}
pub async fn update_milestone(State(state): State<AppState>, headers: HeaderMap, AxumPath((cid, mid)): AxumPath<(String, String)>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let old = conn.query_row("SELECT * FROM character_milestones WHERE id=? AND character_id=?", params![mid, cid], |r| milestone_full_view(r, Utc::now().date_naive())).optional()?
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "milestone_not_found", "Milestone not found"))?;
        let title = body.get("title").and_then(Value::as_str).map(str::trim).unwrap_or(old["title"].as_str().unwrap_or("")).to_string();
        if title.is_empty() || title.chars().count() > 80 { return Err(ApiError::validation("milestone title must be 1..80 characters")); }
        let date_text = body.get("date").and_then(Value::as_str).unwrap_or(old["date"].as_str().unwrap_or("")).to_string();
        parse_date(&date_text)?;
        let recurring = body.get("recurring").and_then(Value::as_bool).unwrap_or(old["recurring"].as_bool().unwrap_or(true));
        let note = body.get("note").and_then(Value::as_str).map(|s| s.chars().take(500).collect::<String>()).unwrap_or_else(|| old["note"].as_str().unwrap_or("").to_string());
        conn.execute("UPDATE character_milestones SET title=?, date_text=?, recurring=?, note=? WHERE id=? AND character_id=?", params![title, date_text, if recurring {1} else {0}, note, mid, cid])?;
        Ok(conn.query_row("SELECT * FROM character_milestones WHERE id = ?", params![mid], |r| milestone_full_view(r, Utc::now().date_naive()))?)
    }).await?;
    Ok(Json(value))
}
pub async fn delete_milestone(State(state): State<AppState>, headers: HeaderMap, AxumPath((cid, mid)): AxumPath<(String, String)>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let n = conn.execute("DELETE FROM character_milestones WHERE id=? AND character_id=?", params![mid, cid])?;
        if n == 0 { return Err(ApiError::new(StatusCode::NOT_FOUND, "milestone_not_found", "Milestone not found")); }
        Ok(json!({"deleted": true}))
    }).await?;
    Ok(Json(value))
}


pub(crate) async fn generate_with_main(messages: Vec<Value>) -> Result<String, ApiError> {
    let (body, _channel) = crate::chat::chat_completion_failover("main", None, |ch| {
        let mut payload = json!({"model": ch.default_model, "messages": &messages, "stream": false, "temperature": 0.8});
        if ch.max_tokens_field == "max_completion_tokens" {
            payload["max_completion_tokens"] = json!(800);
        } else {
            payload["max_tokens"] = json!(800);
        }
        payload
    }).await?;
    let content = body.get("choices").and_then(|c| c.get(0)).and_then(|c| c.get("message")).and_then(|m| m.get("content"));
    let mut text = content.and_then(Value::as_str).map(str::to_string).or_else(|| content.and_then(|c| c.as_array()).map(|a| a.iter().filter_map(|p| p.get("text").and_then(Value::as_str)).collect::<String>())).unwrap_or_default();
    text = text.trim().to_string();
    if text.starts_with("```") { text = text.split_once('\n').map(|(_,r)| r.trim().trim_end_matches("```").trim().to_string()).unwrap_or_default(); }
    if text.is_empty() { return Err(ApiError::new(StatusCode::BAD_GATEWAY, "bad_response", "Upstream returned empty content")); }
    Ok(text.chars().take(4000).collect())
}

pub async fn generate_summary(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let cid_db = cid.clone();
    let (gender, messages, nsfw_active) = db_task(&state, move |conn| {
        require_char(&conn, &cid_db)?;
        let nsfw_active = crate::adult_gate::character_nsfw_active(&conn, &cid_db)?;
        let (character_name, gender): (String, String) = conn.query_row(
            "SELECT name, COALESCE(gender,'女') FROM characters WHERE id=?", params![cid_db],
            |r| Ok((r.get(0)?, r.get(1)?)))?;
        let mut stmt = conn.prepare("SELECT role, content FROM messages WHERE character_id=? ORDER BY created_at DESC, rowid DESC LIMIT 40")?;
        let mut rows: Vec<(String, String)> = stmt.query_map(params![cid_db], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?)))?.collect::<Result<Vec<_>,_>>()?;
        // 成人关闸（关闭态）：旧聊天里命中明确露骨内容的行不喂给模型（不改库、不改显示）。
        if !nsfw_active { rows.retain(|(_, content)| !crate::adult_gate::is_explicit_adult_content(content)); }
        let messages: String = transcript_with_character_name(rows.into_iter().rev().collect(), &character_name).chars().take(6000).collect();
        Ok((gender, messages, nsfw_active))
    }).await?;
    let prompt = summary_user_prompt(&gender, &messages);
    let system = story_system_prompt("你是前情提要整理器。只输出一段中文前情提要正文，不要标题和解释。", nsfw_active)?;
    let text = generate_with_main(vec![json!({"role":"system","content":system}), json!({"role":"user","content":prompt})]).await?;
    // 关闭态输出兜底：命中明确露骨内容则丢弃，不写入 chapter_summaries。
    if !nsfw_active && crate::adult_gate::is_explicit_adult_content(&text) {
        return Err(crate::adult_gate::adult_content_blocked_error());
    }
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let id = new_id("sum"); let now = now_utc();
        conn.execute("INSERT INTO chapter_summaries(id,character_id,title,content,source,created_at,updated_at) VALUES(?,?, '前情提要', ?, 'ai', ?, ?)", params![id, cid, text, now, now])?;
        Ok(conn.query_row("SELECT * FROM chapter_summaries WHERE id=?", params![id], summary_view)?)
    }).await?;
    Ok(Json(value))
}

fn build_diary_user_prompt(conn: &Connection, cid: &str, transcript: &str, day: Option<&str>) -> Result<String, ApiError> {
    let nsfw_active = crate::adult_gate::character_nsfw_active(conn, cid)?;
    let (name, seed_json, rel, train, gender): (String, String, String, String, String) = conn.query_row(
        "SELECT name,seed_json,relation_stage,training_stage,COALESCE(gender,'女') FROM characters WHERE id=?", params![cid],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
    let gender_line = crate::prompt::character_gender_prompt_line(&gender);
    let seed: Value = serde_json::from_str(&seed_json).unwrap_or_else(|_| json!({}));
    let mut persona = Vec::new();
    if let Ok(pid) = conn.query_row("SELECT id FROM persona_profiles WHERE character_id=? ORDER BY version DESC LIMIT 1", params![cid], |r| r.get::<_, String>(0)) {
        if let Ok(mut st) = conn.prepare("SELECT field,value FROM persona_items WHERE profile_id=? AND status<>'deprecated' LIMIT 12") {
            if let Ok(rows) = st.query_map(params![pid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) {
                for (f, v) in rows.flatten() {
                    if !nsfw_active && crate::adult_gate::is_explicit_adult_content(&v) { continue; }
                    persona.push(format!("{f}: {v}"));
                }
            }
        }
    }
    let mut memos = Vec::new();
    if let Ok(mut st) = conn.prepare("SELECT content FROM memories WHERE character_id=? AND status<>'deprecated' AND archived_at IS NULL AND forgotten_at IS NULL AND kind='memory' ORDER BY importance DESC, updated_at DESC LIMIT 5") {
        if let Ok(rows) = st.query_map(params![cid], |r| r.get::<_, String>(0)) {
            for m in rows.flatten() {
                // 成人关闸（关闭态）：旧记忆里命中明确露骨内容的条目不喂给模型（不改库）。
                if !nsfw_active && crate::adult_gate::is_explicit_adult_content(&m) { continue; }
                memos.push(m.chars().take(120).collect::<String>());
            }
        }
    }
    let transcript_owned: String = if nsfw_active { transcript.to_string() } else { filter_transcript_for_nsfw(transcript) };
    let transcript = transcript_owned.as_str();
    let day_line = day.map(|d| format!("日记日期：{d}（真实日期；正文按角色当下的剧情写）。\n")).unwrap_or_default();
    Ok(format!(
        "{day_line}你是「{name}」。请用角色本人第一人称写一篇手账式日记，120–300 字。只写这段聊天中确实发生的事和自己的感受、念头，不编造未发生的事，不替用户行动，不写设定说明。可以嘴硬、可以留白，不要写成总结报告。\n{gender_line}\n角色身份：{}\n说话方式：{}\n初始态度：{}\n与用户关系：{}\n当前关系阶段：{rel}；当前默契阶段：{}\n人格档案：{}\n相关记忆：{}\n最近聊天：\n{}",
        seed["identity"].as_str().unwrap_or(""), seed["speech_style"].as_str().unwrap_or(""), seed["initial_attitude"].as_str().unwrap_or(""), seed["user_relation"].as_str().unwrap_or(""),
        crate::growth_api::display_training_stage(&train), persona.join("；"), memos.join("；"), transcript.chars().take(6000).collect::<String>()
    ))
}

pub async fn generate_diary(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let cid_db = cid.clone();
    let (prompt, nsfw_active) = db_task(&state, move |conn| {
        require_char(&conn, &cid_db)?;
        let nsfw_active = crate::adult_gate::character_nsfw_active(&conn, &cid_db)?;
        let character_name: String = conn.query_row("SELECT name FROM characters WHERE id=?", params![cid_db], |r| r.get(0))?;
        let mut stmt = conn.prepare("SELECT role, content FROM messages WHERE character_id=? ORDER BY created_at DESC, rowid DESC LIMIT 30")?;
        let mut rows: Vec<(String, String)> = stmt.query_map(params![cid_db], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?)))?.collect::<Result<Vec<_>,_>>()?;
        // 成人关闸（关闭态）：旧聊天里命中明确露骨内容的行不喂给模型（不改库、不改显示）。
        if !nsfw_active { rows.retain(|(_, content)| !crate::adult_gate::is_explicit_adult_content(content)); }
        let transcript = transcript_with_character_name(rows.into_iter().rev().collect(), &character_name);
        let prompt = build_diary_user_prompt(&conn, &cid_db, &transcript, None)?;
        Ok((prompt, nsfw_active))
    }).await?;
    let system = story_system_prompt("你是角色本人。只输出日记正文，不要标题、Markdown 或解释。", nsfw_active)?;
    let text = generate_with_main(vec![json!({"role":"system","content":system}), json!({"role":"user","content":prompt})]).await?;
    // 关闭态输出兜底：命中明确露骨内容则丢弃，不写入 character_diaries。
    if !nsfw_active && crate::adult_gate::is_explicit_adult_content(&text) {
        return Err(crate::adult_gate::adult_content_blocked_error());
    }
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let id = new_id("dia"); let now = now_utc();
        conn.execute("INSERT INTO character_diaries(id,character_id,title,content,mood,source,auto_generated,diary_day,created_at,updated_at) VALUES(?,?,?, ?, '', 'ai', 0, '', ?, ?)", params![id, cid, DEFAULT_DIARY_TITLE, text, now, now])?;
        Ok(conn.query_row("SELECT * FROM character_diaries WHERE id=?", params![id], diary_view)?)
    }).await?;
    Ok(Json(value))
}

pub async fn get_diary_settings(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let v = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let row = conn.query_row("SELECT auto_enabled,last_diary_day,COALESCE(readback_enabled,1) FROM character_diary_settings WHERE character_id=?", params![cid], |r| Ok((r.get::<_,i64>(0)?, r.get::<_,String>(1)?, r.get::<_,i64>(2)?))).optional()?;
        let (enabled, last, readback) = row.unwrap_or((1, String::new(), 1));
        Ok(json!({"character_id": cid, "auto_enabled": enabled != 0, "readback_enabled": readback != 0, "last_diary_day": last}))
    }).await?;
    Ok(Json(v))
}

pub async fn set_diary_settings(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let old = conn.query_row("SELECT auto_enabled,COALESCE(readback_enabled,1) FROM character_diary_settings WHERE character_id=?", params![cid], |r| Ok((r.get::<_,i64>(0)?, r.get::<_,i64>(1)?))).optional()?.unwrap_or((1,1));
        let enabled = body.get("auto_enabled").and_then(Value::as_bool).map(|b| b as i64).unwrap_or(old.0);
        let readback = body.get("readback_enabled").and_then(Value::as_bool).map(|b| b as i64).unwrap_or(old.1);
        let now = now_utc();
        conn.execute("INSERT INTO character_diary_settings(character_id,auto_enabled,readback_enabled,updated_at) VALUES(?,?,?,?) ON CONFLICT(character_id) DO UPDATE SET auto_enabled=excluded.auto_enabled, readback_enabled=excluded.readback_enabled, updated_at=excluded.updated_at", params![cid, enabled, readback, now])?;
        let last: String = conn.query_row("SELECT last_diary_day FROM character_diary_settings WHERE character_id=?", params![cid], |r| r.get(0)).optional()?.unwrap_or_default();
        Ok(json!({"character_id": cid, "auto_enabled": enabled != 0, "readback_enabled": readback != 0, "last_diary_day": last}))
    }).await?;
    Ok(Json(value))
}

fn diary_day_window(day: &str) -> Option<(String, String, String)> {
    let tz = FixedOffset::east_opt(8 * 3600)?;
    let d = NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
    let start = tz.from_local_datetime(&d.and_hms_opt(4, 0, 0)?).single()?.with_timezone(&Utc);
    let end = tz.from_local_datetime(&(d.succ_opt()?).and_hms_opt(4, 0, 0)?).single()?.with_timezone(&Utc);
    Some((start.to_rfc3339_opts(SecondsFormat::Millis, true), end.to_rfc3339_opts(SecondsFormat::Millis, true), day.to_string()))
}
fn day_of_utc(dt: DateTime<Utc>) -> String {
    let tz = FixedOffset::east_opt(8 * 3600).unwrap();
    let local = dt.with_timezone(&tz);
    (local - ChronoDuration::hours(4)).date_naive().format("%Y-%m-%d").to_string()
}

struct AutoDiaryTask { cid: String, day: String, prompt: String, nsfw_active: bool }

const AUTO_DIARY_BLOCK_COOLDOWN_SECS: u64 = 1800;
static AUTO_DIARY_BLOCKED_UNTIL: std::sync::OnceLock<std::sync::Mutex<HashMap<String, std::time::Instant>>> = std::sync::OnceLock::new();

fn auto_diary_cooldown_map() -> &'static std::sync::Mutex<HashMap<String, std::time::Instant>> {
    AUTO_DIARY_BLOCKED_UNTIL.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

/// 自动日记输出被关闭态兜底拦下后，按 (角色, 日期) 冷却，避免每 60 秒对同一段旧聊天重复调用上游（不存露骨原文）。
fn auto_diary_blocked_recently(cid: &str, day: &str) -> bool {
    let key = format!("{cid}|{day}");
    let now = std::time::Instant::now();
    let mut guard = auto_diary_cooldown_map().lock().unwrap_or_else(|e| e.into_inner());
    match guard.get(&key) {
        Some(until) if *until > now => true,
        Some(_) => { guard.remove(&key); false }
        None => false,
    }
}

fn mark_auto_diary_blocked(cid: &str, day: &str) {
    if let Ok(mut guard) = auto_diary_cooldown_map().lock() {
        guard.insert(format!("{cid}|{day}"), std::time::Instant::now() + std::time::Duration::from_secs(AUTO_DIARY_BLOCK_COOLDOWN_SECS));
    }
}

async fn auto_diary_tick(db_path: &PathBuf) {
    let tasks: Vec<AutoDiaryTask> = {
        let Ok(conn) = open_conn(db_path) else { return; };
        let now = Utc::now();
        let mut out = Vec::new();
        let mut stmt = match conn.prepare("SELECT c.id, c.name, COALESCE(s.auto_enabled,1) AS en, COALESCE(s.last_diary_day,'') AS last FROM characters c LEFT JOIN character_diary_settings s ON s.character_id=c.id WHERE COALESCE(s.auto_enabled,1)=1") { Ok(s) => s, Err(_) => return };
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?)));
        let Ok(rows) = rows else { return };
        for (cid, character_name, en, last_day) in rows.flatten() {
            if en == 0 { continue; }
            let last_created: Option<String> = conn.query_row("SELECT created_at FROM messages WHERE character_id=? ORDER BY created_at DESC, rowid DESC LIMIT 1", params![cid], |r| r.get(0)).optional().ok().flatten();
            let Some(last_created) = last_created else { continue };
            let Ok(dt) = DateTime::parse_from_rfc3339(&last_created) else { continue };
            let dt_utc = dt.with_timezone(&Utc);
            if (now - dt_utc).num_seconds() < 600 { continue; }
            let day = day_of_utc(dt_utc);
            if last_day == day { continue; }
            // 关闭态输出被拦后的冷却期内不再对同一段旧聊天重复调用上游。
            if auto_diary_blocked_recently(&cid, &day) { continue; }
            let exists: Option<i64> = conn.query_row("SELECT 1 FROM character_diaries WHERE character_id=? AND diary_day=? AND auto_generated=1", params![cid, day], |r| r.get(0)).optional().ok().flatten();
            if exists.is_some() { continue; }
            let Ok(nsfw_active) = crate::adult_gate::character_nsfw_active(&conn, &cid) else { continue };
            let Some((start, end, _)) = diary_day_window(&day) else { continue };
            let mut ms = match conn.prepare("SELECT role, content FROM messages WHERE character_id=? AND created_at>=? AND created_at<? ORDER BY created_at ASC, rowid ASC LIMIT 80") { Ok(s) => s, Err(_) => continue };
            let Ok(rowsm) = ms.query_map(params![cid, start, end], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) else { continue };
            let mut rows_vec: Vec<(String, String)> = rowsm.flatten().collect();
            // 成人关闸（关闭态）：命中明确露骨内容的旧聊天行不喂给模型（不改库、不改显示）。
            if !nsfw_active { rows_vec.retain(|(_, content)| !crate::adult_gate::is_explicit_adult_content(content)); }
            let transcript = rows_vec.into_iter().map(|(role, content)| format!("{}：{}", transcript_speaker_label(&role, &character_name), content)).collect::<Vec<_>>().join("\n");
            if transcript.trim().is_empty() { continue; }
            let Ok(prompt) = build_diary_user_prompt(&conn, &cid, &transcript, Some(&day)) else { continue };
            out.push(AutoDiaryTask { cid, day, prompt, nsfw_active });
        }
        out
    };
    for task in tasks {
        let Ok(system) = story_system_prompt("你是角色本人。只输出日记正文，不要标题、Markdown 或解释。", task.nsfw_active) else { continue; };
        let Ok(text) = generate_with_main(vec![json!({"role":"system","content":system}), json!({"role":"user","content":task.prompt})]).await else { continue; };
        // 关闭态输出兜底：命中明确露骨内容则不写日记，并记录冷却避免下一轮立即重试。
        if !task.nsfw_active && crate::adult_gate::is_explicit_adult_content(&text) {
            mark_auto_diary_blocked(&task.cid, &task.day);
            continue;
        }
        if let Ok(conn) = open_conn(db_path) {
            let id = new_id("dia"); let now = now_utc();
            let _ = conn.execute("INSERT INTO character_diaries(id,character_id,title,content,mood,source,auto_generated,diary_day,created_at,updated_at) VALUES(?,?,?,?, '', 'ai', 1, ?, ?, ?)", params![id, task.cid, format!("{} 的日记", task.day), text, task.day, now, now]);
            let _ = conn.execute("INSERT INTO character_diary_settings(character_id,auto_enabled,last_diary_day,updated_at) VALUES(?,1,?,?) ON CONFLICT(character_id) DO UPDATE SET last_diary_day=excluded.last_diary_day, updated_at=excluded.updated_at", params![task.cid, task.day, now]);
        }
    }
}

pub(crate) fn spawn_diary_worker(db_path: PathBuf) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            auto_diary_tick(&db_path).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use rusqlite::{params, Connection};
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    struct TempDb { dir: PathBuf, path: PathBuf }
    impl TempDb {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("roleplay_story_test_{}", crate::random_hex(8)));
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

    fn insert_char(conn: &Connection, id: &str, name: &str, gender: &str, seed: &str) {
        conn.execute(
            "INSERT INTO characters(id,name,gender,seed_json) VALUES(?,?,?,?)",
            params![id, name, gender, seed],
        ).unwrap();
    }

    #[test]
    fn transcript_labels_use_character_name_not_fixed_she() {
        let rows = vec![
            ("user".to_string(), "你好".to_string()),
            ("assistant".to_string(), "我在".to_string()),
        ];
        let transcript = transcript_with_character_name(rows, "阿男");
        assert_eq!(transcript, "用户：你好\n阿男：我在");
        assert!(!transcript.contains("她："));
        assert_eq!(transcript_speaker_label("assistant", ""), "角色");
        assert_eq!(transcript_speaker_label("user", "阿男"), "用户");
    }

    #[test]
    fn summary_prompt_injects_gender_and_neutral_labels() {
        let male = summary_user_prompt("男", "用户：你好\n阿男：我在");
        assert!(male.contains("角色性别（固定）：男"));
        assert!(male.contains("不得写反角色性别"));
        assert!(male.contains("不要根据角色性别推断用户性别"));
        assert!(male.contains("阿男：我在"));
        assert!(!male.contains("她："));
        let other = summary_user_prompt("其他", "用户：嗨");
        assert!(other.contains("角色性别（固定）：其他"));
        assert!(other.contains("不要强行套用男女专属"));
        let female = summary_user_prompt("女", "用户：嗨");
        assert!(female.contains("角色性别（固定）：女"));
        assert!(!female.contains("不要强行套用男女专属"));
    }

    #[test]
    fn diary_prompt_injects_gender_for_supported_values() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "cm", "阿男", "男", r#"{"identity":"学生","traits":["冷静"],"speech_style":"简短"}"#);
        insert_char(&conn, "cf", "阿女", "女", "{}");
        insert_char(&conn, "co", "阿他", "其他", "{}");
        let transcript = "用户：你好\n阿男：我在";
        let male = build_diary_user_prompt(&conn, "cm", transcript, Some("2026-01-01")).unwrap();
        assert!(male.contains("角色性别（固定）：男"));
        assert!(male.contains("不得写反角色性别"));
        assert!(male.contains("不要根据角色性别推断用户性别"));
        assert!(male.contains("阿男：我在"));
        assert!(!male.contains("她："));
        let other = build_diary_user_prompt(&conn, "co", "用户：嗨", None).unwrap();
        assert!(other.contains("角色性别（固定）：其他"));
        assert!(other.contains("不要强行套用男女专属"));
        let female = build_diary_user_prompt(&conn, "cf", "用户：嗨", None).unwrap();
        assert!(female.contains("角色性别（固定）：女"));
        assert!(!female.contains("不要强行套用男女专属"));
    }

    #[tokio::test]
    async fn create_diary_default_title_is_neutral() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        insert_char(&db.conn(), "c1", "阿测", "男", "{}");
        let Json(created) = create_diary(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({"content": "今天很平静。"}))).await.unwrap();
        assert_eq!(DEFAULT_DIARY_TITLE, "角色日记");
        assert_eq!(created["title"].as_str(), Some(DEFAULT_DIARY_TITLE));
        assert_ne!(created["title"].as_str(), Some("她的日记"));
    }

    type StorySeen = Arc<Mutex<Vec<Value>>>;

    struct StoryEnvRestore { saved: Vec<(String, Option<String>)> }
    impl StoryEnvRestore {
        fn set(pairs: Vec<(&str, String)>) -> Self {
            let mut saved = Vec::new();
            for (key, value) in pairs {
                saved.push((key.to_string(), std::env::var(key).ok()));
                std::env::set_var(key, value);
            }
            Self { saved }
        }
    }
    impl Drop for StoryEnvRestore {
        fn drop(&mut self) {
            for (key, value) in self.saved.drain(..) {
                match value { Some(v) => std::env::set_var(&key, v), None => std::env::remove_var(&key) }
            }
        }
    }
    fn install_story_mock_provider(db: &TempDb, base: &str) -> StoryEnvRestore {
        let providers_path = db.dir.join("providers.json");
        let keys_path = db.dir.join("keys.json");
        std::fs::write(&providers_path, json!({
            "main": {
                "type": "openai", "base_url": base, "api_key_env": "MAIN_API_KEY",
                "default_model": "mock-model", "timeout_s": 5.0, "stream": false, "max_tokens_field": "max_tokens"
            }
        }).to_string()).unwrap();
        std::fs::write(&keys_path, "{}").unwrap();
        StoryEnvRestore::set(vec![
            ("PROVIDERS_CONFIG", providers_path.to_string_lossy().to_string()),
            ("PROVIDER_KEYS_FILE", keys_path.to_string_lossy().to_string()),
            ("UPSTREAM_ALLOW_PRIVATE", "1".to_string()),
            ("MAIN_API_KEY", "sk-story-test-key".to_string()),
        ])
    }
    async fn serve_story_mock(router: axum::Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let _ = tokio::spawn(async move { let _ = axum::serve(listener, router).await; });
        format!("http://127.0.0.1:{}/v1", addr.port())
    }
    async fn mock_story_explicit(
        axum::extract::State(seen): axum::extract::State<StorySeen>,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::Json<Value> {
        seen.lock().unwrap().push(body);
        axum::Json(json!({"choices":[{"message":{"content":"她脱光衣服，和我做爱"}}]}))
    }
    async fn mock_story_normal(
        axum::extract::State(seen): axum::extract::State<StorySeen>,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::Json<Value> {
        seen.lock().unwrap().push(body);
        axum::Json(json!({"choices":[{"message":{"content":"今天很平静，去了公园。"}}]}))
    }
    fn insert_story_character(conn: &Connection, cid: &str, name: &str) {
        conn.execute(
            "INSERT INTO characters(id,name,gender,seed_json,age,nsfw_enabled) VALUES(?,?,'男','{}',25,0)",
            params![cid, name],
        ).unwrap();
        conn.execute(
            "INSERT INTO chats(id,character_id,title,kind,created_at,updated_at) VALUES('chat-s',?,'普通','normal','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')",
            params![cid],
        ).unwrap();
    }
    fn insert_story_message(conn: &Connection, id: &str, cid: &str, role: &str, content: &str, created_at: &str) {
        conn.execute(
            "INSERT INTO messages(id,chat_id,character_id,role,content,turn_id,created_at,proactive) VALUES(?,?,?,?,?,'turn-story',?,0)",
            params![id, "chat-s", cid, role, content, created_at],
        ).unwrap();
    }

    #[tokio::test]
    async fn generate_summary_filters_explicit_history_and_blocks_explicit_output_when_adult_disabled() {
        let _lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        {
            let conn = db.conn();
            insert_story_character(&conn, "c1", "阿测");
            insert_story_message(&conn, "m-exp", "c1", "assistant", "露骨旧历史：她脱光衣服，和我做爱", "2026-01-01T00:00:01.000Z");
            insert_story_message(&conn, "m-norm", "c1", "user", "普通旧历史：去公园散步", "2026-01-01T00:00:02.000Z");
        }
        let seen: StorySeen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_story_explicit)).with_state(seen.clone());
        let base = serve_story_mock(router).await;
        let _env = install_story_mock_provider(&db, &base);
        let state = db.state();
        let headers = auth_headers(&state);
        let err = match generate_summary(State(state.clone()), headers, AxumPath("c1".into())).await {
            Ok(_) => panic!("关闭态露骨摘要输出应被拦截"),
            Err(e) => e,
        };
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, "adult_content_blocked");
        assert!(err.message.contains("本次回复未采用"), "message={}", err.message);
        let requests = seen.lock().unwrap().clone();
        assert_eq!(requests.len(), 1, "摘要生成应调用一次上游");
        let messages = requests[0]["messages"].as_array().unwrap();
        let system = messages[0]["content"].as_str().unwrap();
        assert!(system.contains("禁止任何露骨性描写"), "关闭态摘要 system 应含非成人指令");
        let user_prompt = messages[1]["content"].as_str().unwrap();
        assert!(!user_prompt.contains("脱光衣服") && !user_prompt.contains("做爱"), "露骨旧历史不得喂给摘要模型");
        assert!(user_prompt.contains("普通旧历史：去公园散步"));
        let stored: i64 = db.conn().query_row("SELECT COUNT(*) FROM chapter_summaries WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(stored, 0, "被拦截的摘要不得写入 chapter_summaries");
    }

    #[tokio::test]
    async fn generate_diary_filters_explicit_history_and_blocks_explicit_output_when_adult_disabled() {
        let _lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        {
            let conn = db.conn();
            insert_story_character(&conn, "c1", "阿测");
            insert_story_message(&conn, "m-exp", "c1", "assistant", "露骨旧历史：她脱光衣服，和我做爱", "2026-01-01T00:00:01.000Z");
            insert_story_message(&conn, "m-norm", "c1", "user", "普通旧历史：去公园散步", "2026-01-01T00:00:02.000Z");
        }
        let seen: StorySeen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_story_explicit)).with_state(seen.clone());
        let base = serve_story_mock(router).await;
        let _env = install_story_mock_provider(&db, &base);
        let state = db.state();
        let headers = auth_headers(&state);
        let err = match generate_diary(State(state.clone()), headers, AxumPath("c1".into())).await {
            Ok(_) => panic!("关闭态露骨日记输出应被拦截"),
            Err(e) => e,
        };
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, "adult_content_blocked");
        let requests = seen.lock().unwrap().clone();
        assert_eq!(requests.len(), 1, "手动日记应调用一次上游");
        let messages = requests[0]["messages"].as_array().unwrap();
        let system = messages[0]["content"].as_str().unwrap();
        assert!(system.contains("禁止任何露骨性描写"), "关闭态日记 system 应含非成人指令");
        let user_prompt = messages[1]["content"].as_str().unwrap();
        assert!(!user_prompt.contains("脱光衣服") && !user_prompt.contains("做爱"), "露骨旧历史不得喂给日记模型");
        assert!(user_prompt.contains("普通旧历史：去公园散步"));
        let stored: i64 = db.conn().query_row("SELECT COUNT(*) FROM character_diaries WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(stored, 0, "被拦截的日记不得写入 character_diaries");
    }

    #[tokio::test]
    async fn auto_diary_filters_explicit_history_and_writes_normal_diary_when_adult_disabled() {
        let _lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let dt = Utc::now() - ChronoDuration::hours(7);
        let created = dt.to_rfc3339_opts(SecondsFormat::Millis, true);
        let expected_day = day_of_utc(dt.with_timezone(&Utc));
        {
            let conn = db.conn();
            insert_story_character(&conn, "diary-auto-filter", "阿测");
            insert_story_message(&conn, "m-exp", "diary-auto-filter", "assistant", "露骨当天聊天：她脱光衣服，和我做爱", &created);
            insert_story_message(&conn, "m-norm", "diary-auto-filter", "user", "普通当天聊天：今天去了公园", &created);
        }
        let seen: StorySeen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_story_normal)).with_state(seen.clone());
        let base = serve_story_mock(router).await;
        let _env = install_story_mock_provider(&db, &base);
        auto_diary_tick(&db.path).await;
        let requests = seen.lock().unwrap().clone();
        assert_eq!(requests.len(), 1, "自动日记应调用一次上游");
        let messages = requests[0]["messages"].as_array().unwrap();
        let system = messages[0]["content"].as_str().unwrap();
        assert!(system.contains("禁止任何露骨性描写"), "关闭态自动日记 system 应含非成人指令");
        let user_prompt = messages[1]["content"].as_str().unwrap();
        assert!(!user_prompt.contains("脱光衣服") && !user_prompt.contains("做爱"), "露骨旧聊天不得喂给自动日记模型");
        assert!(user_prompt.contains("普通当天聊天：今天去了公园"));
        let conn = db.conn();
        let (title, content, auto, day): (String, String, i64, String) = conn.query_row(
            "SELECT title, content, auto_generated, diary_day FROM character_diaries WHERE character_id='diary-auto-filter'", [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        ).unwrap();
        assert_eq!(content, "今天很平静，去了公园。");
        assert_eq!(auto, 1);
        assert_eq!(day, expected_day);
        assert!(!title.is_empty());
    }

    #[tokio::test]
    async fn auto_diary_blocks_explicit_output_no_write_and_cools_down_next_tick() {
        let _lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let dt = Utc::now() - ChronoDuration::hours(7);
        let created = dt.to_rfc3339_opts(SecondsFormat::Millis, true);
        {
            let conn = db.conn();
            insert_story_character(&conn, "diary-auto-block", "阿测");
            insert_story_message(&conn, "m-norm", "diary-auto-block", "user", "普通当天聊天：今天去了公园", &created);
        }
        let seen: StorySeen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_story_explicit)).with_state(seen.clone());
        let base = serve_story_mock(router).await;
        let _env = install_story_mock_provider(&db, &base);
        auto_diary_tick(&db.path).await;
        assert_eq!(seen.lock().unwrap().len(), 1, "首次应调用上游一次");
        let conn = db.conn();
        let stored: i64 = conn.query_row("SELECT COUNT(*) FROM character_diaries WHERE character_id='diary-auto-block'", [], |r| r.get(0)).unwrap();
        assert_eq!(stored, 0, "露骨自动日记不得写入 character_diaries");
        let last_day: String = conn.query_row(
            "SELECT COALESCE((SELECT last_diary_day FROM character_diary_settings WHERE character_id='diary-auto-block'), '')", [], |r| r.get(0),
        ).unwrap();
        assert!(last_day.is_empty(), "被拦截不得更新 last_diary_day");
        // 冷却期内第二次 tick 不应再调用上游（不会每 60 秒重复消耗）。
        auto_diary_tick(&db.path).await;
        assert_eq!(seen.lock().unwrap().len(), 1, "冷却期内不得对同一段旧聊天重复调用上游");
        let stored_after: i64 = conn.query_row("SELECT COUNT(*) FROM character_diaries WHERE character_id='diary-auto-block'", [], |r| r.get(0)).unwrap();
        assert_eq!(stored_after, 0);
    }

}
