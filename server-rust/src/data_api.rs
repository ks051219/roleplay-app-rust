//! Memory and world-entry endpoints used by the Android memory/worldbook pages.

use super::*;
use crate::prompt::estimate_tokens_pub;

use std::collections::HashMap;
use std::env;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::{SecondsFormat, Utc};
use rusqlite::types::Value as SqlValue;
use rusqlite::params_from_iter;
use rand::Rng;
use serde_json::{json, Value};

fn now_utc() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}
fn new_id(prefix: &str) -> String { format!("{prefix}_{}", random_hex(8)) }
fn require_char(conn: &Connection, cid: &str) -> Result<(), ApiError> {
    conn.query_row("SELECT 1 FROM characters WHERE id = ?", params![cid], |_| Ok(()))
        .optional()?
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found"))
}

fn world_row(row: &rusqlite::Row<'_>) -> Result<Value, rusqlite::Error> {
    let keys_json: String = row.get("keys_json")?;
    let keys: Vec<String> = serde_json::from_str(&keys_json).unwrap_or_default();
    let keysecondary_json: String = row.get::<_, String>("keysecondary_json").unwrap_or_else(|_| "[]".to_string());
    let keysecondary: Vec<String> = serde_json::from_str(&keysecondary_json).unwrap_or_default();
    Ok(json!({
        "id": row.get::<_, String>("id")?,
        "character_id": row.get::<_, String>("character_id")?,
        "uid": row.get::<_, String>("uid")?,
        "keys": keys,
        "content": row.get::<_, String>("content")?,
        "constant": row.get::<_, i64>("constant")? != 0,
        "disabled": row.get::<_, i64>("disabled")? != 0,
        "position": row.get::<_, i64>("position")?,
        "scan_depth": row.get::<_, i64>("scan_depth")?,
        "comment": row.get::<_, String>("comment")?,
        "keysecondary": keysecondary,
        "selective": row.get::<_, i64>("selective").unwrap_or(0) != 0,
        "selective_logic": row.get::<_, i64>("selective_logic").unwrap_or(0),
        "probability": row.get::<_, i64>("probability").unwrap_or(100),
        "depth": row.get::<_, i64>("insert_depth").unwrap_or(4),
        "insert_position": row.get::<_, i64>("insert_position").unwrap_or(0),
        "insert_role": row.get::<_, String>("insert_role").unwrap_or_else(|_| "system".to_string()),
        "group": row.get::<_, String>("group_name").unwrap_or_default(),
        "group_weight": row.get::<_, i64>("group_weight").unwrap_or(100),
        "created_at": row.get::<_, String>("created_at")?,
        "updated_at": row.get::<_, String>("updated_at")?,
    }))
}

fn memory_row(row: &rusqlite::Row<'_>) -> Result<Value, rusqlite::Error> {
    let keywords: String = row.get("keywords")?;
    let aliases: String = row.get("aliases")?;
    let source_turns_raw: String = row.get("source_turns")?;
    let source_turns: Vec<String> = serde_json::from_str(&source_turns_raw).unwrap_or_default();
    let independent = source_turns.iter().collect::<std::collections::HashSet<_>>().len();
    let strength: f64 = row.get("strength").unwrap_or(1.0);
    let archived_at: Option<String> = row.get("archived_at")?;
    let forgotten_at: Option<String> = row.get("forgotten_at").unwrap_or(None);
    let kind: String = row.get("kind").unwrap_or_else(|_| "memory".to_string());
    let strength_word = if forgotten_at.is_some() { "已遗忘" }
        else if archived_at.is_some() || strength <= 0.25 { "已淡忘" }
        else if strength >= 0.75 { "强" } else if strength >= 0.45 { "中" } else { "弱" };
    Ok(json!({
        "id": row.get::<_, String>("id")?,
        "character_id": row.get::<_, String>("character_id")?,
        "type": row.get::<_, String>("type")?,
        "kind": kind,
        "content": row.get::<_, String>("content")?,
        "keywords": serde_json::from_str::<Value>(&keywords).unwrap_or_else(|_| json!([])),
        "aliases": serde_json::from_str::<Value>(&aliases).unwrap_or_else(|_| json!([])),
        "evidence": row.get::<_, String>("evidence")?,
        "confidence": row.get::<_, f64>("confidence")?,
        "status": row.get::<_, String>("status")?,
        "importance": row.get::<_, f64>("importance")?,
        "source_turns": source_turns,
        "supersedes": row.get::<_, Option<String>>("supersedes")?,
        "conflict": row.get::<_, Option<String>>("conflict")?,
        "archived": archived_at.is_some(),
        "independent_evidence": independent,
        "created_at": row.get::<_, String>("created_at")?,
        "updated_at": row.get::<_, String>("updated_at")?,
        "last_used_at": row.get::<_, Option<String>>("last_used_at")?,
        "archived_at": archived_at,
        "forgotten": forgotten_at.is_some(),
        "forgotten_at": forgotten_at,
        "strength": strength,
        "strength_word": strength_word,
        "perspective": row.get::<_, String>("perspective")?,
    }))
}

pub(crate) fn append_memory_version(tx: &rusqlite::Transaction<'_>, mid: &str) -> Result<(), ApiError> {
    let mem = tx.query_row("SELECT * FROM memories WHERE id = ?", params![mid], memory_row)?;
    let cid = mem.get("character_id").and_then(Value::as_str).unwrap_or("").to_string();
    let next: i64 = tx.query_row("SELECT COALESCE(MAX(version),0)+1 FROM memory_versions WHERE memory_id=?", params![mid], |r| r.get(0))?;
    let mut obj = serde_json::Map::new();
    for key in ["content","keywords","aliases","evidence","confidence","status","importance",
                "source_turns","supersedes","conflict","archived_at","forgotten_at","kind","last_used_at"] {
        obj.insert(key.to_string(), mem.get(key).cloned().unwrap_or(Value::Null));
    }
    tx.execute("INSERT INTO memory_versions(id,memory_id,character_id,version,snapshot_json,created_at) VALUES(?,?,?,?,?,?)",
        params![new_id("mv"), mid, cid, next, Value::Object(obj).to_string(), now_utc()])?;
    Ok(())
}

fn parse_bool_q(v: Option<&String>) -> Option<bool> {
    v.map(|s| matches!(s.as_str(), "1" | "true" | "True" | "yes"))
}
/// 本地开关值兼容 bool / 0/1 / "true"/"1"；其它值返回 None。
pub(crate) fn parse_flag(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => match n.as_i64() {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        },
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Some(true),
            "false" | "0" | "no" => Some(false),
            _ => None,
        },
        _ => None,
    }
}
fn parse_limit(q: &HashMap<String, String>, default: i64) -> i64 {
    q.get("limit").and_then(|v| v.parse().ok()).filter(|v| (1..=200).contains(v)).unwrap_or(default)
}

pub async fn list_world_entries(
    State(state): State<AppState>, headers: HeaderMap,
    AxumPath(cid): AxumPath<String>, Query(q): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let limit = parse_limit(&q, 100);
    let constant = parse_bool_q(q.get("constant"));
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let mut sql = String::from("SELECT * FROM world_entries WHERE character_id = ?");
        let mut params_v: Vec<SqlValue> = vec![SqlValue::Text(cid)];
        if let Some(c) = constant { sql.push_str(" AND constant = ?"); params_v.push(SqlValue::Integer(if c { 1 } else { 0 })); }
        sql.push_str(" ORDER BY constant DESC, position ASC, uid ASC LIMIT ?");
        params_v.push(SqlValue::Integer(limit + 1));
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(params_v.iter()), world_row)?.collect::<Result<Vec<_>, _>>()?;
        let has_more = rows.len() as i64 > limit;
        let items: Vec<Value> = rows.into_iter().take(limit as usize).collect();
        Ok(json!({"items": items, "next_cursor": if has_more { Value::Null } else { Value::Null }}))
    }).await?;
    Ok(Json(value))
}

pub async fn get_world_entry(State(state): State<AppState>, headers: HeaderMap, AxumPath((cid, eid)): AxumPath<(String, String)>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let entry = conn.query_row("SELECT * FROM world_entries WHERE character_id = ? AND id = ?", params![cid, eid], world_row)
            .optional()?.ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "world_entry_not_found", "World entry not found"))?;
        Ok(entry)
    }).await?;
    Ok(Json(value))
}

fn clean_world_input(data: &Value, existing: Option<&Value>) -> Result<Value, ApiError> {
    let s = |key: &str| data.get(key).and_then(Value::as_str);
    let n = |key: &str| data.get(key).and_then(Value::as_i64);
    let b = |key: &str| data.get(key).and_then(Value::as_bool);
    let uid = s("uid").or_else(|| existing.and_then(|e| e.get("uid")).and_then(Value::as_str)).unwrap_or("").trim().to_string();
    if uid.is_empty() || uid.chars().count() > 64 { return Err(ApiError::validation("uid must be 1..64 characters")); }
    let content = s("content").or_else(|| existing.and_then(|e| e.get("content")).and_then(Value::as_str)).unwrap_or("").trim().to_string();
    if content.is_empty() || content.chars().count() > 8000 { return Err(ApiError::validation("content must be 1..8000 characters")); }
    let keys_source = data.get("keys").and_then(Value::as_array).cloned()
        .or_else(|| existing.and_then(|e| e.get("keys")).and_then(Value::as_array).cloned()).unwrap_or_default();
    let mut keys = Vec::new();
    for k in keys_source { if let Some(k) = k.as_str() { let k = k.trim(); if !k.is_empty() && !keys.iter().any(|x: &String| x.eq_ignore_ascii_case(k)) { keys.push(k.to_string()); } } }
    if keys.len() > 16 { return Err(ApiError::validation("keys must have at most 16 items")); }
    let constant = b("constant").or_else(|| existing.and_then(|e| e.get("constant")).and_then(Value::as_bool)).unwrap_or(false);
    let disabled = match data.get("disabled").or_else(|| data.get("disable")) {
        None | Some(Value::Null) => existing.and_then(|e| e.get("disabled")).and_then(Value::as_bool).unwrap_or(false),
        Some(v) => parse_flag(v).ok_or_else(|| ApiError::validation("disabled must be a boolean or 0/1"))?,
    };
    let position = n("position").or_else(|| existing.and_then(|e| e.get("position")).and_then(Value::as_i64)).unwrap_or(100);
    if !(-100000..=100000).contains(&position) { return Err(ApiError::validation("position out of range")); }
    let scan_depth = n("scan_depth").or_else(|| existing.and_then(|e| e.get("scan_depth")).and_then(Value::as_i64)).unwrap_or(4);
    if !(1..=50).contains(&scan_depth) { return Err(ApiError::validation("scan_depth out of range")); }
    let comment = s("comment").or_else(|| existing.and_then(|e| e.get("comment")).and_then(Value::as_str)).unwrap_or("").chars().take(500).collect::<String>();
    let secondary_source = data.get("keysecondary").and_then(Value::as_array).cloned()
        .or_else(|| existing.and_then(|e| e.get("keysecondary")).and_then(Value::as_array).cloned()).unwrap_or_default();
    let mut keysecondary = Vec::new();
    for k in secondary_source { if let Some(k) = k.as_str() { let k = k.trim(); if !k.is_empty() && !keysecondary.iter().any(|x: &String| x.eq_ignore_ascii_case(k)) { keysecondary.push(k.to_string()); } } }
    if keysecondary.len() > 16 { return Err(ApiError::validation("keysecondary must have at most 16 items")); }
    let selective = b("selective").or_else(|| existing.and_then(|e| e.get("selective")).and_then(Value::as_bool)).unwrap_or(false);
    let selective_logic = n("selective_logic").or_else(|| existing.and_then(|e| e.get("selective_logic")).and_then(Value::as_i64)).unwrap_or(0);
    if !(0..=3).contains(&selective_logic) { return Err(ApiError::validation("selective_logic out of range")); }
    let probability = n("probability").or_else(|| existing.and_then(|e| e.get("probability")).and_then(Value::as_i64)).unwrap_or(100);
    if !(0..=100).contains(&probability) { return Err(ApiError::validation("probability out of range")); }
    let depth = n("depth").or_else(|| existing.and_then(|e| e.get("depth")).and_then(Value::as_i64)).unwrap_or(4);
    if !(0..=100).contains(&depth) { return Err(ApiError::validation("depth out of range")); }
    let insert_position = n("insert_position").or_else(|| existing.and_then(|e| e.get("insert_position")).and_then(Value::as_i64)).unwrap_or(0);
    if !(0..=7).contains(&insert_position) { return Err(ApiError::validation("insert_position out of range")); }
    let role_value = data.get("insert_role").filter(|v| !v.is_null())
        .or_else(|| data.get("role").filter(|v| !v.is_null()))
        .or_else(|| existing.and_then(|e| e.get("insert_role")).filter(|v| !v.is_null()));
    let insert_role = normalize_world_insert_role(role_value);
    let group: String = s("group").or_else(|| existing.and_then(|e| e.get("group")).and_then(Value::as_str)).unwrap_or("").trim().chars().take(100).collect();
    let group_weight = n("group_weight").or_else(|| existing.and_then(|e| e.get("group_weight")).and_then(Value::as_i64)).unwrap_or(100);
    if !(1..=10000).contains(&group_weight) { return Err(ApiError::validation("group_weight out of range")); }
    Ok(json!({"uid": uid, "keys": keys, "content": content, "constant": constant, "disabled": disabled, "position": position, "scan_depth": scan_depth, "comment": comment,
        "keysecondary": keysecondary, "selective": selective, "selective_logic": selective_logic, "probability": probability, "depth": depth, "insert_position": insert_position, "insert_role": insert_role, "group": group, "group_weight": group_weight}))
}

pub(crate) fn blue_budget(conn: &Connection, cid: &str) -> Result<i64, ApiError> {
    let mut stmt = conn.prepare("SELECT content FROM world_entries WHERE character_id = ? AND constant = 1 AND disabled = 0 ORDER BY position ASC, uid ASC")?;
    let texts: Vec<String> = stmt.query_map(params![cid], |r| r.get(0))?.filter_map(Result::ok).collect();
    let cap = env_i64_pub("BUDGET_L1", 1200);
    // Python uses the layer header in the prompt; for writes it checks raw blue_tokens (sum of content).
    let total: i64 = texts.iter().map(|t| estimate_tokens_pub(t)).sum();
    if total > cap { return Err(ApiError::new(StatusCode::CONFLICT, "world_blue_budget_exceeded", "Blue-light world entries exceed token budget")); }
    Ok(total)
}

pub async fn create_world_entry(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let v = clean_world_input(&body, None)?;
    let value = db_task(&state, move |mut conn| {
        require_char(&conn, &cid)?;
        let tx = conn.transaction()?;
        if tx.query_row("SELECT 1 FROM world_entries WHERE character_id = ? AND uid = ?", params![cid, v["uid"].as_str().unwrap_or("")], |_| Ok(())).optional()?.is_some() {
            return Err(ApiError::new(StatusCode::CONFLICT, "world_entry_uid_taken", "uid already exists for this character"));
        }
        let id = new_id("we"); let now = now_utc();
        tx.execute("INSERT INTO world_entries(id,character_id,uid,keys_json,content,constant,disabled,position,scan_depth,comment,created_at,updated_at,keysecondary_json,selective,selective_logic,probability,insert_depth,insert_position,insert_role,group_name,group_weight) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            params![id, cid, v["uid"].as_str().unwrap_or(""), serde_json::to_string(&v["keys"]).unwrap_or_else(|_| "[]".into()), v["content"].as_str().unwrap_or(""),
                if v["constant"].as_bool().unwrap_or(false) {1} else {0}, if v["disabled"].as_bool().unwrap_or(false) {1} else {0},
                v["position"].as_i64().unwrap_or(100), v["scan_depth"].as_i64().unwrap_or(4), v["comment"].as_str().unwrap_or(""), now, now,
                serde_json::to_string(&v["keysecondary"]).unwrap_or_else(|_| "[]".into()), if v["selective"].as_bool().unwrap_or(false) {1} else {0},
                v["selective_logic"].as_i64().unwrap_or(0), v["probability"].as_i64().unwrap_or(100), v["depth"].as_i64().unwrap_or(4),
                v["insert_position"].as_i64().unwrap_or(0), v["insert_role"].as_str().unwrap_or("system"), v["group"].as_str().unwrap_or(""), v["group_weight"].as_i64().unwrap_or(100)])?;
        if v["constant"].as_bool().unwrap_or(false) { let _ = blue_budget(&tx, &cid)?; }
        tx.commit()?;
        let entry = conn.query_row("SELECT * FROM world_entries WHERE id = ?", params![id], world_row)?;
        Ok(entry)
    }).await?;
    Ok(Json(value))
}

pub async fn patch_world_entry(State(state): State<AppState>, headers: HeaderMap, AxumPath((cid, eid)): AxumPath<(String, String)>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |mut conn| {
        require_char(&conn, &cid)?;
        let tx = conn.transaction()?;
        let existing = tx.query_row("SELECT * FROM world_entries WHERE character_id = ? AND id = ?", params![cid, eid], world_row)
            .optional()?.ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "world_entry_not_found", "World entry not found"))?;
        let v = clean_world_input(&body, Some(&existing))?;
        let uid = v["uid"].as_str().unwrap_or("");
        if tx.query_row("SELECT 1 FROM world_entries WHERE character_id = ? AND uid = ? AND id <> ?", params![cid, uid, eid], |_| Ok(())).optional()?.is_some() {
            return Err(ApiError::new(StatusCode::CONFLICT, "world_entry_uid_taken", "uid already exists for this character"));
        }
        tx.execute("UPDATE world_entries SET uid=?, keys_json=?, content=?, constant=?, disabled=?, position=?, scan_depth=?, comment=?, updated_at=?, keysecondary_json=?, selective=?, selective_logic=?, probability=?, insert_depth=?, insert_position=?, insert_role=?, group_name=?, group_weight=? WHERE id=? AND character_id=?",
            params![uid, serde_json::to_string(&v["keys"]).unwrap_or_else(|_| "[]".into()), v["content"].as_str().unwrap_or(""),
                if v["constant"].as_bool().unwrap_or(false) {1} else {0}, if v["disabled"].as_bool().unwrap_or(false) {1} else {0},
                v["position"].as_i64().unwrap_or(100), v["scan_depth"].as_i64().unwrap_or(4), v["comment"].as_str().unwrap_or(""), now_utc(),
                serde_json::to_string(&v["keysecondary"]).unwrap_or_else(|_| "[]".into()), if v["selective"].as_bool().unwrap_or(false) {1} else {0},
                v["selective_logic"].as_i64().unwrap_or(0), v["probability"].as_i64().unwrap_or(100), v["depth"].as_i64().unwrap_or(4),
                v["insert_position"].as_i64().unwrap_or(0), v["insert_role"].as_str().unwrap_or("system"), v["group"].as_str().unwrap_or(""), v["group_weight"].as_i64().unwrap_or(100), eid, cid])?;
        if v["constant"].as_bool().unwrap_or(false) { let _ = blue_budget(&tx, &cid)?; }
        tx.commit()?;
        let entry = conn.query_row("SELECT * FROM world_entries WHERE id = ?", params![eid], world_row)?;
        Ok(entry)
    }).await?;
    Ok(Json(value))
}

pub async fn delete_world_entry(State(state): State<AppState>, headers: HeaderMap, AxumPath((cid, eid)): AxumPath<(String, String)>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let n = conn.execute("DELETE FROM world_entries WHERE id = ? AND character_id = ?", params![eid, cid])?;
        if n == 0 { return Err(ApiError::new(StatusCode::NOT_FOUND, "world_entry_not_found", "World entry not found")); }
        Ok(json!({"deleted": true}))
    }).await?;
    Ok(Json(value))
}

fn key_hit(key_norm: &str, message_norm: &str) -> bool {
    if key_norm.is_empty() { return false; }
    let ascii = key_norm.chars().all(|c| c.is_ascii() && c.is_ascii_alphanumeric());
    if !ascii { return message_norm.contains(key_norm); }
    let mut start = 0usize;
    while let Some(pos) = message_norm[start..].find(key_norm) {
        let idx = start + pos;
        let left_ok = idx == 0 || !message_norm[..idx].chars().next_back().map(|c| c.is_ascii_alphanumeric()).unwrap_or(false);
        let end = idx + key_norm.len();
        let right_ok = end >= message_norm.len() || !message_norm[end..].chars().next().map(|c| c.is_ascii_alphanumeric()).unwrap_or(false);
        if left_ok && right_ok { return true; }
        start = idx + 1;
        if start > message_norm.len() { break; }
    }
    false
}

pub async fn preview_world_entries(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let messages: Vec<String> = body.get("messages").and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    let normalized: Vec<String> = messages.iter().map(|m| crate::prompt::norm_compare(m)).collect();
    let total_messages = normalized.len();
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let mut stmt = conn.prepare("SELECT * FROM world_entries WHERE character_id = ? AND constant = 0 AND disabled = 0 ORDER BY position ASC, uid ASC")?;
        let rows = stmt.query_map(params![cid], world_row)?.collect::<Result<Vec<_>,_>>()?;
        let mut matched_entries: Vec<Value> = Vec::new();
        for row in rows {
            let uid = row.get("uid").cloned().unwrap_or(Value::Null);
            let position = row.get("position").cloned().unwrap_or(json!(100));
            let content = row.get("content").and_then(Value::as_str).unwrap_or("").to_string();
            let keys: Vec<String> = row.get("keys").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
            let keysecondary: Vec<String> = row.get("keysecondary").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
            let selective = row.get("selective").and_then(Value::as_bool).unwrap_or(false);
            let selective_logic = row.get("selective_logic").and_then(Value::as_i64).unwrap_or(0);
            let probability = row.get("probability").and_then(Value::as_i64).unwrap_or(100);
            let scan_depth = row.get("scan_depth").and_then(Value::as_i64).unwrap_or(4).max(0) as usize;
            let start = total_messages.saturating_sub(scan_depth);
            let window = &normalized[start..];
            if !crate::prompt::entry_matches(&keys, &keysecondary, selective, selective_logic, window) { continue; }
            if probability < 100 {
                let roll = rand::thread_rng().gen_range(0..100);
                if roll >= probability { continue; }
            }
            let mut matched_keys = Vec::new();
            let mut matched_offsets = std::collections::BTreeSet::new();
            for key in &keys {
                let key_norm = crate::prompt::norm_compare(key);
                let mut hit = false;
                for global_idx in start..total_messages {
                    if crate::prompt::key_matches(&key_norm, &normalized[global_idx]) { hit = true; matched_offsets.insert(total_messages - 1 - global_idx); }
                }
                if hit { matched_keys.push(key.clone()); }
            }
            let approx_tokens = estimate_tokens_pub(&content);
            matched_entries.push(json!({
                "uid": uid, "position": position, "keys": row.get("keys"), "matched_keys": matched_keys,
                "matched_message_indexes": matched_offsets.into_iter().collect::<Vec<_>>(),
                "content": content, "_approx_tokens": approx_tokens,
                "keysecondary": row.get("keysecondary"), "selective": selective, "selective_logic": selective_logic,
                "probability": probability, "depth": row.get("depth"), "insert_position": row.get("insert_position"),
                "group": row.get("group"), "group_weight": row.get("group_weight"),
            }));
        }
        // 分组：同组只留一条，按 group_weight 加权随机。
        let mut pick_drop = std::collections::HashSet::new();
        let mut groups: std::collections::HashMap<String, Vec<usize>> = std::collections::HashMap::new();
        for (i, e) in matched_entries.iter().enumerate() {
            let g = e.get("group").and_then(Value::as_str).unwrap_or("").to_string();
            if !g.is_empty() { groups.entry(g).or_default().push(i); }
        }
        for (_, idxs) in groups {
            if idxs.len() <= 1 { continue; }
            let total: i64 = idxs.iter().map(|&i| matched_entries[i].get("group_weight").and_then(Value::as_i64).unwrap_or(100).max(1)).sum();
            let mut pick = if total > 0 { rand::thread_rng().gen_range(0..total) } else { 0 };
            let mut winner = *idxs.last().unwrap();
            for &i in &idxs {
                let w = matched_entries[i].get("group_weight").and_then(Value::as_i64).unwrap_or(100).max(1);
                if pick < w { winner = i; break; }
                pick -= w;
            }
            for &i in &idxs { if i != winner { pick_drop.insert(i); } }
        }
        let cap = env::var("BUDGET_L2").ok().and_then(|v| v.parse::<i64>().ok()).unwrap_or(1000).max(0);
        let mut kept = Vec::new(); let mut dropped = Vec::new(); let mut running = 0i64;
        for (i, mut entry) in matched_entries.into_iter().enumerate() {
            if pick_drop.contains(&i) { continue; }
            let cost = entry.get("_approx_tokens").and_then(Value::as_i64).unwrap_or(0);
            if running + cost > cap {
                dropped.push(json!({"uid": entry.get("uid"), "position": entry.get("position"), "approx_tokens": cost}));
                continue;
            }
            running += cost;
            if let Some(obj) = entry.as_object_mut() { obj.remove("_approx_tokens"); }
            kept.push(entry);
        }
        Ok(json!({"entries": kept, "dropped": dropped, "approx_tokens": running}))
    }).await?;
    Ok(Json(value))
}

pub async fn export_world_entries(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let mut stmt = conn.prepare("SELECT * FROM world_entries WHERE character_id = ? ORDER BY position ASC, uid ASC")?;
        let rows = stmt.query_map(params![cid], world_row)?.collect::<Result<Vec<_>, _>>()?;
        let mut entries = serde_json::Map::new();
        for (index, row) in rows.into_iter().enumerate() {
            entries.insert(index.to_string(), json!({
                "uid": index, "key": row.get("keys"), "comment": row.get("comment"), "content": row.get("content"),
                "constant": row.get("constant"), "order": row.get("position"), "scanDepth": row.get("scan_depth"),
                "disable": row.get("disabled").and_then(Value::as_bool).unwrap_or(false), "displayIndex": index,
                "keysecondary": row.get("keysecondary").cloned().unwrap_or(json!([])),
                "selective": row.get("selective").cloned().unwrap_or(json!(false)),
                "selectiveLogic": row.get("selective_logic").cloned().unwrap_or(json!(0)),
                "probability": row.get("probability").cloned().unwrap_or(json!(100)),
                "useProbability": true,
                "depth": row.get("depth").cloned().unwrap_or(json!(4)),
                "position": row.get("insert_position").cloned().unwrap_or(json!(0)),
                "role": row.get("insert_role").cloned().unwrap_or(json!("system")),
                "group": row.get("group").cloned().unwrap_or(json!("")),
                "groupWeight": row.get("group_weight").cloned().unwrap_or(json!(100)),
            }));
        }
        Ok(json!({"entries": Value::Object(entries)}))
    }).await?;
    Ok(Json(value))
}

/// 酒馆世界书单条解析结果；import_world_entries 与角色卡导入共用同一套字段规则。
pub(crate) struct ParsedWorldEntry {
    pub uid: String,
    pub keys: Vec<String>,
    pub content: String,
    pub constant: bool,
    pub disabled: bool,
    pub position: i64,
    pub scan_depth: i64,
    pub comment: String,
    pub keysecondary: Vec<String>,
    pub selective: bool,
    pub selective_logic: i64,
    pub probability: i64,
    pub depth: i64,
    pub insert_position: i64,
    pub insert_role: String,
    pub group: String,
    pub group_weight: i64,
}

/// 统一深度插入角色：接受 system/user/assistant、字符串 "0"/"1"/"2" 与数字 0/1/2；未知值按 system。
pub(crate) fn normalize_world_insert_role(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "user" | "1" => "user",
            "assistant" | "2" => "assistant",
            _ => "system",
        }.to_string(),
        Some(Value::Number(n)) => match n.as_i64() {
            Some(1) => "user".to_string(),
            Some(2) => "assistant".to_string(),
            _ => "system".to_string(),
        },
        _ => "system".to_string(),
    }
}

/// 解析酒馆世界书条目：key/keys、content、constant、order/position、scanDepth/scan_depth、
/// comment、uid（字符串或数字），以及 disable/disabled → disabled（bool 或 0/1）。
/// 高级字段：keysecondary、selective、selectiveLogic、probability/useProbability、depth、position（插入位置）、group、groupWeight。
pub(crate) fn parse_world_entry(raw: &Value, idx: usize) -> Option<ParsedWorldEntry> {
    let obj = raw.as_object()?;
    let keys: Vec<String> = obj.get("key").and_then(Value::as_array).cloned()
        .or_else(|| obj.get("keys").and_then(Value::as_array).cloned()).unwrap_or_default()
        .iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
        .map(str::to_string).take(16).collect();
    let keysecondary: Vec<String> = obj.get("keysecondary").and_then(Value::as_array).cloned().unwrap_or_default()
        .iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
        .map(str::to_string).take(16).collect();
    let content = obj.get("content").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if content.is_empty() { return None; }
    let constant = obj.get("constant").and_then(parse_flag).unwrap_or(false);
    // 与 schema 的 world_entries_validate_bi 触发器一致：绿灯条目必须有至少一个关键词。
    if !constant && keys.is_empty() { return None; }
    let mut uid = match obj.get("uid") {
        Some(Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => format!("entry{}", idx + 1),
    };
    if uid.chars().count() > 64 { uid = uid.chars().take(64).collect(); }
    let disabled = obj.get("disable").or_else(|| obj.get("disabled")).and_then(parse_flag).unwrap_or(false);
    let position = obj.get("order").and_then(Value::as_i64).or_else(|| obj.get("position").and_then(Value::as_i64)).unwrap_or(100).clamp(-100000, 100000);
    let scan_depth = obj.get("scanDepth").and_then(Value::as_i64).or_else(|| obj.get("scan_depth").and_then(Value::as_i64)).unwrap_or(4).clamp(1, 50);
    let comment = obj.get("comment").and_then(Value::as_str).unwrap_or("").chars().take(500).collect::<String>();
    let selective = obj.get("selective").and_then(parse_flag).unwrap_or(false);
    let selective_logic = obj.get("selectiveLogic").and_then(Value::as_i64).unwrap_or(0).clamp(0, 3);
    let use_probability = obj.get("useProbability").and_then(parse_flag).unwrap_or(true);
    let probability = if use_probability { obj.get("probability").and_then(Value::as_i64).unwrap_or(100).clamp(0, 100) } else { 100 };
    let depth = obj.get("depth").and_then(Value::as_i64).unwrap_or(4).clamp(0, 100);
    let raw_pos = obj.get("position").and_then(Value::as_i64).unwrap_or(0);
    let insert_position = if (0..=7).contains(&raw_pos) { raw_pos } else { 0 };
    let insert_role = normalize_world_insert_role(obj.get("role"));
    let group = obj.get("group").and_then(Value::as_str).unwrap_or("").trim().chars().take(100).collect();
    let group_weight = obj.get("groupWeight").and_then(Value::as_i64).or_else(|| obj.get("group_weight").and_then(Value::as_i64)).unwrap_or(100).clamp(1, 10000);
    Some(ParsedWorldEntry { uid, keys, content, constant, disabled, position, scan_depth, comment, keysecondary, selective, selective_logic, probability, depth, insert_position, insert_role, group, group_weight })
}

/// 同一角色内 uid 冲突时按现有规则追加 -2/-3…；结果不超过 64 字。
pub(crate) fn unique_world_uid(tx: &rusqlite::Transaction<'_>, cid: &str, base: &str) -> Result<String, ApiError> {
    let mut uid: String = base.chars().take(64).collect();
    let mut n = 2;
    while tx.query_row("SELECT 1 FROM world_entries WHERE character_id = ? AND uid = ?", params![cid, uid], |_| Ok(())).optional()?.is_some() {
        let suffix = format!("-{n}");
        let keep = 64usize.saturating_sub(suffix.chars().count());
        let head: String = base.chars().take(keep).collect();
        uid = format!("{head}{suffix}");
        n += 1;
    }
    Ok(uid)
}

pub async fn import_world_entries(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Query(q): Query<HashMap<String, String>>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let replace = parse_bool_q(q.get("replace")).unwrap_or(false);
    let raw_entries: Vec<Value> = if let Some(entries) = body.get("entries") {
        if let Some(obj) = entries.as_object() { obj.values().cloned().collect() }
        else if let Some(arr) = entries.as_array() { arr.clone() } else { Vec::new() }
    } else if let Some(arr) = body.as_array() { arr.clone() } else { Vec::new() };
    if raw_entries.is_empty() { return Err(ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "worldbook_empty", "No importable worldbook entries")); }
    let value = db_task(&state, move |mut conn| {
        require_char(&conn, &cid)?;
        let tx = conn.transaction()?;
        if replace { tx.execute("DELETE FROM world_entries WHERE character_id = ?", params![cid])?; }
        let mut imported = 0;
        let mut imported_disabled = 0;
        for (idx, raw) in raw_entries.iter().enumerate() {
            let Some(e) = parse_world_entry(raw, idx) else { continue; };
            let uid = unique_world_uid(&tx, &cid, &e.uid)?;
            let id = new_id("we"); let now = now_utc();
            tx.execute("INSERT INTO world_entries(id,character_id,uid,keys_json,content,constant,disabled,position,scan_depth,comment,created_at,updated_at,keysecondary_json,selective,selective_logic,probability,insert_depth,insert_position,insert_role,group_name,group_weight) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                params![id, cid, uid, serde_json::to_string(&e.keys).unwrap_or_else(|_| "[]".into()), e.content, if e.constant {1} else {0}, if e.disabled {1} else {0}, e.position, e.scan_depth, e.comment, now, now,
                    serde_json::to_string(&e.keysecondary).unwrap_or_else(|_| "[]".into()), if e.selective {1} else {0}, e.selective_logic, e.probability, e.depth, e.insert_position, e.insert_role, e.group, e.group_weight])?;
            imported += 1;
            if e.disabled { imported_disabled += 1; }
        }
        let _ = blue_budget(&tx, &cid)?;
        tx.commit()?;
        Ok(json!({"imported": imported, "disabled": imported_disabled}))
    }).await?;
    Ok(Json(value))
}

pub async fn list_memories(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Query(q): Query<HashMap<String, String>>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let limit = parse_limit(&q, 50);
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let mut sql = String::from("SELECT * FROM memories WHERE character_id = ?");
        let mut p: Vec<SqlValue> = vec![SqlValue::Text(cid)];
        if let Some(t) = q.get("type").filter(|s| !s.is_empty()) {
            if !["self","cognition","experience","resonance"].contains(&t.as_str()) { return Err(ApiError::validation("invalid type filter")); }
            sql.push_str(" AND type = ?"); p.push(SqlValue::Text(t.clone()));
        }
        if let Some(s) = q.get("status").filter(|s| !s.is_empty()) {
            if !["inferred","observed","locked","deprecated"].contains(&s.as_str()) { return Err(ApiError::validation("invalid status filter")); }
            sql.push_str(" AND status = ?"); p.push(SqlValue::Text(s.clone()));
        } else { sql.push_str(" AND status <> 'deprecated'"); }
        if let Some(k) = q.get("kind").filter(|s| !s.is_empty()) {
            if !["memory","reminder"].contains(&k.as_str()) { return Err(ApiError::validation("invalid kind filter")); }
            sql.push_str(" AND kind = ?"); p.push(SqlValue::Text(k.clone()));
        }
        if let Some(a) = parse_bool_q(q.get("archived")) { sql.push_str(if a { " AND archived_at IS NOT NULL" } else { " AND archived_at IS NULL" }); }
        if let Some(f) = parse_bool_q(q.get("forgotten")) { sql.push_str(if f { " AND forgotten_at IS NOT NULL" } else { " AND forgotten_at IS NULL" }); }
        if let Some(c) = parse_bool_q(q.get("conflict")) { sql.push_str(if c { " AND conflict IS NOT NULL" } else { " AND conflict IS NULL" }); }
        if let Some(query) = q.get("q").filter(|s| !s.is_empty()) {
            let like = format!("%{}%", query.replace('\\',"\\\\").replace('%',"\\%").replace('_',"\\_"));
            sql.push_str(" AND (content LIKE ? ESCAPE '\\' OR keywords LIKE ? ESCAPE '\\' OR aliases LIKE ? ESCAPE '\\')");
            p.extend([SqlValue::Text(like.clone()), SqlValue::Text(like.clone()), SqlValue::Text(like)]);
        }
        sql.push_str(" ORDER BY created_at DESC, id DESC LIMIT ?"); p.push(SqlValue::Integer(limit));
        let mut stmt = conn.prepare(&sql)?;
        let items = stmt.query_map(params_from_iter(p.iter()), memory_row)?.collect::<Result<Vec<_>, _>>()?;
        Ok(json!({"items": items, "next_cursor": Value::Null}))
    }).await?;
    Ok(Json(value))
}

pub async fn get_memory(State(state): State<AppState>, headers: HeaderMap, AxumPath(mid): AxumPath<String>, Query(q): Query<HashMap<String, String>>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        let m = conn.query_row("SELECT * FROM memories WHERE id = ?", params![mid], memory_row).optional()?
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "memory_not_found", "Memory not found"))?;
        if let Some(cid) = q.get("character_id") { if m.get("character_id").and_then(Value::as_str) != Some(cid.as_str()) { return Err(ApiError::new(StatusCode::NOT_FOUND, "memory_not_found", "Memory not found")); } }
        Ok(m)
    }).await?;
    Ok(Json(value))
}

pub async fn lock_memory(State(state): State<AppState>, headers: HeaderMap, AxumPath(mid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |mut conn| {
        let tx = conn.transaction()?;
        let row = tx.query_row("SELECT * FROM memories WHERE id = ?", params![mid], memory_row).optional()?
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "memory_not_found", "Memory not found"))?;
        let status = row.get("status").and_then(Value::as_str).unwrap_or("");
        if status == "deprecated" { return Err(ApiError::new(StatusCode::CONFLICT, "memory_deprecated", "Cannot lock a deprecated memory")); }
        if status != "locked" {
            let imp = row.get("importance").and_then(Value::as_f64).unwrap_or(0.5).max(0.5);
            tx.execute("UPDATE memories SET status='locked', importance=?, archived_at=NULL, updated_at=? WHERE id=?", params![imp, now_utc(), mid])?;
            append_memory_version(&tx, &mid)?;
        }
        tx.commit()?;
        let updated = conn.query_row("SELECT * FROM memories WHERE id = ?", params![mid], memory_row)?;
        Ok(json!({"memory": updated}))
    }).await?;
    Ok(Json(value))
}

/// C9「让她忘记」：只标记 forgotten_at = 现在，不物理删除、不改版本历史、不动 archived_at / 状态。
/// 被标记的记忆不参与提示词挑选与人格/抽取候选，但仍可通过列表/详情看到并随时恢复。
pub async fn forget_memory(State(state): State<AppState>, headers: HeaderMap, AxumPath(mid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |mut conn| {
        let tx = conn.transaction()?;
        let row = tx.query_row("SELECT * FROM memories WHERE id = ?", params![mid], memory_row).optional()?
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "memory_not_found", "Memory not found"))?;
        if row.get("status").and_then(Value::as_str) == Some("deprecated") {
            return Err(ApiError::new(StatusCode::CONFLICT, "memory_deprecated", "已废弃的记忆不能标记为遗忘"));
        }
        if row.get("forgotten_at").and_then(Value::as_str).is_none() {
            let now = now_utc();
            tx.execute("UPDATE memories SET forgotten_at = ?, updated_at = ? WHERE id = ?", params![now, now, mid])?;
            append_memory_version(&tx, &mid)?;
        }
        tx.commit()?;
        let updated = conn.query_row("SELECT * FROM memories WHERE id = ?", params![mid], memory_row)?;
        Ok(json!({"memory": updated}))
    }).await?;
    Ok(Json(value))
}

/// C9「让她忘记」的恢复：清空 forgotten_at，记录与历史版本一直保留；版本快照追加一条恢复记录。
pub async fn restore_memory(State(state): State<AppState>, headers: HeaderMap, AxumPath(mid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |mut conn| {
        let tx = conn.transaction()?;
        let row = tx.query_row("SELECT * FROM memories WHERE id = ?", params![mid], memory_row).optional()?
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "memory_not_found", "Memory not found"))?;
        if row.get("status").and_then(Value::as_str) == Some("deprecated") {
            return Err(ApiError::new(StatusCode::CONFLICT, "memory_deprecated", "已废弃的记忆不能恢复为正常记忆"));
        }
        if row.get("forgotten_at").and_then(Value::as_str).is_some() {
            let now = now_utc();
            tx.execute("UPDATE memories SET forgotten_at = NULL, updated_at = ? WHERE id = ?", params![now, mid])?;
            append_memory_version(&tx, &mid)?;
        }
        tx.commit()?;
        let updated = conn.query_row("SELECT * FROM memories WHERE id = ?", params![mid], memory_row)?;
        Ok(json!({"memory": updated}))
    }).await?;
    Ok(Json(value))
}

/// C9「提醒她一件事」：读取角色的提醒（存在 memories.kind='reminder'）。默认返回全部（含已遗忘，供恢复/查看），
/// 可用 ?forgotten=true|false 过滤。
pub async fn list_reminders(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Query(q): Query<HashMap<String, String>>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let limit = parse_limit(&q, 100);
    let forgotten_filter = parse_bool_q(q.get("forgotten"));
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let mut sql = String::from("SELECT * FROM memories WHERE character_id = ? AND kind = 'reminder' AND status <> 'deprecated'");
        if let Some(f) = forgotten_filter { sql.push_str(if f { " AND forgotten_at IS NOT NULL" } else { " AND forgotten_at IS NULL" }); }
        sql.push_str(" ORDER BY created_at DESC, id DESC LIMIT ?");
        let mut stmt = conn.prepare(&sql)?;
        let items = stmt.query_map(params![cid, limit], memory_row)?.collect::<Result<Vec<_>, _>>()?;
        Ok(json!({"items": items}))
    }).await?;
    Ok(Json(value))
}

/// C9「提醒她一件事」：写一条提醒（memories.kind='reminder'，type='cognition'，不进普通记忆/人格抽取候选），
/// 后续对话提示词在 L4 相关记忆层优先注入，与普通记忆共用该层预算；可用遗忘/恢复接口停用或重新启用。
pub async fn create_reminder(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let content = body.get("content").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if content.is_empty() || content.chars().count() > 1000 {
        return Err(ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "reminder_content_invalid", "提醒内容必须是 1 到 1000 字"));
    }
    let value = db_task(&state, move |mut conn| {
        require_char(&conn, &cid)?;
        let id = new_id("rem"); let now = now_utc();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO memories(id,character_id,type,kind,content,keywords,aliases,evidence,confidence,status,importance,source_turns,perspective,created_at,updated_at) \
             VALUES(?,?,'cognition','reminder',?,'[]','[]','',1.0,'inferred',1.0,'[]','fact',?,?)",
            params![id, cid, content, now, now],
        )?;
        append_memory_version(&tx, &id)?;
        tx.commit()?;
        let row = conn.query_row("SELECT * FROM memories WHERE id = ?", params![id], memory_row)?;
        Ok(row)
    }).await?;
    Ok(Json(value))
}

fn lcs_len_bitset(a: &[char], b: &[char]) -> usize {
    if a.is_empty() || b.is_empty() { return 0; }
    let m = b.len();
    let words = (m + 63) / 64;
    let mut masks: HashMap<char, Vec<u64>> = HashMap::new();
    for (i, &c) in b.iter().enumerate() {
        masks.entry(c).or_insert_with(|| vec![0u64; words])[i / 64] |= 1u64 << (i % 64);
    }
    let mut s = vec![0u64; words];
    for &ca in a {
        let mask = masks.get(&ca);
        let mut shift_carry = 1u64; // (S << 1) | 1
        let mut borrow = false;
        for j in 0..words {
            let sj = s[j];
            let mj = mask.map(|v| v[j]).unwrap_or(0);
            let x = sj | mj;
            let y = (sj << 1) | shift_carry;
            let (t1, b1) = x.overflowing_sub(y);
            let (t2, b2) = t1.overflowing_sub(borrow as u64);
            s[j] = x & !t2;
            shift_carry = sj >> 63;
            borrow = b1 || b2;
        }
    }
    s.iter().map(|x| x.count_ones() as usize).sum()
}

fn content_similarity_budgeted(a: &str, b: &str, remaining: &mut u64, truncated: &mut bool) -> Option<f64> {
    if a == b { return Some(if a.is_empty() { 0.0 } else { 1.0 }); }
    let aa: Vec<char> = a.chars().collect();
    let bb: Vec<char> = b.chars().collect();
    if aa.is_empty() || bb.is_empty() { return Some(0.0); }
    let la = aa.len(); let lb = bb.len();
    let max_ratio = 2.0 * la.min(lb) as f64 / (la + lb) as f64;
    if max_ratio < 0.82 { return Some(0.0); }
    let mut pref = 0usize;
    while pref < la && pref < lb && aa[pref] == bb[pref] { pref += 1; }
    let mut suf = 0usize;
    while suf < la - pref && suf < lb - pref && aa[la - 1 - suf] == bb[lb - 1 - suf] { suf += 1; }
    let base = pref + suf;
    let base_ratio = 2.0 * base as f64 / (la + lb) as f64;
    if base_ratio >= 0.82 { return Some(base_ratio); }
    let ma = &aa[pref..la - suf];
    let mb = &bb[pref..lb - suf];
    if ma.is_empty() || mb.is_empty() { return Some(base_ratio); }
    let word_cost = (ma.len() as u64).saturating_mul(((mb.len() as u64 + 63) / 64).max(1));
    if word_cost > *remaining { *truncated = true; return None; }
    *remaining -= word_cost;
    let lcs = lcs_len_bitset(ma, mb);
    Some((2.0 * (base + lcs) as f64) / (la + lb) as f64)
}

fn strip_standalone_bucuo(clause: &str) -> String {
    let chars: Vec<char> = clause.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '不' && i + 1 < chars.len() && chars[i + 1] == '错' {
            if i + 2 < chars.len() && chars[i + 2] == '过' {
                out.push(chars[i]);
                i += 1;
                continue;
            }
            i += 2;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn sanitize_clause(clause: &str) -> String {
    let mut s = strip_standalone_bucuo(clause);
    if s.contains("狗不理") && !s.contains("狗不理包子") { s = s.replace("狗不理", "狗"); }
    for subj in ["没有谁", "没有人", "无人", "谁"] {
        for modal in ["会", "能", "敢", "可能", "愿意", "肯", "可"] {
            for neg in ["不", "没"] {
                let p = format!("{}{}{}", subj, modal, neg);
                while s.contains(&p) { s = s.replace(&p, ""); }
            }
        }
    }
    for subj in ["谁敢", "谁能", "谁会"] {
        for neg in ["不", "没"] { let p = format!("{}{}", subj, neg); while s.contains(&p) { s = s.replace(&p, ""); } }
    }
    for phrase in ["不是不", "不是没", "不是未", "不是无", "并非不", "并非没", "没有不", "没有没", "没有人不", "没有人没", "没不", "不得不", "不能不", "不会不", "不敢不", "不可能不", "不可能没", "不可能未", "没有谁不", "没有谁没", "无人不", "无人没", "没有人会不", "没有人会没", "没有人能不", "没有人能没", "没有人敢不", "没有人敢没", "没有理由不", "没有理由没", "没有任何理由不", "没理由不", "不可不", "不可没", "不能没有", "不能没", "不可没有", "不可以不", "不可以没", "不可以没有", "没理由没有", "没理由没", "没有理由没有", "没有理由没"] {
        while s.contains(phrase) { s = s.replace(phrase, ""); }
    }
    for neutral in ["非常", "特别", "不但", "很不错", "挺不错", "真不错", "相当不错", "不仅", "不论", "无论", "不管", "忍不住", "不由得", "情不自禁地", "情不自禁", "毫不犹豫地", "毫不犹豫", "无条件", "无所谓", "不得了", "没问题", "没错", "未来", "无比", "无数", "非凡", "非但", "别人", "分别", "区别", "级别", "性别", "类别", "别有", "别无"] {
        s = s.replace(neutral, "");
    }
    // Only the real "非…不可" frame is a double negative (not e.g. "非说猫不可爱").
    if s.ends_with("不可") {
        let cut = s.len() - "不可".len();
        let before = &s[..cut];
        if let Some(pos) = before.rfind('非') {
            let mut t = String::new();
            t.push_str(&before[..pos]);
            t.push_str(&before[pos + '非'.len_utf8()..]);
            s = t;
        }
    }
    s
}

fn split_clauses(content: &str) -> Vec<String> {
    let mut s = content.to_string();
    for conj in ["但是", "不过", "然而", "可是", "但", "却"] { s = s.replace(conj, "\u{1f}"); }
    s.split(|c: char| "，,。；;！!？?\n\u{1f}".contains(c))
        .map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}

fn split_parallel(clause: &str) -> Vec<String> {
    clause.split(|c: char| c == '也' || c == '又')
        .map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}

fn cat_ears_is_food(c: &str) -> bool {
    let chars: Vec<char> = c.chars().collect();
    let phrase: Vec<char> = "猫耳朵".chars().collect();
    let mut i = 0usize;
    while i + phrase.len() <= chars.len() {
        if chars[i..i + phrase.len()] == phrase[..] {
            if i > 0 && ['吃', '炒', '炸', '蒸', '煮', '卤', '拌', '辣', '做', '买'].contains(&chars[i - 1]) {
                return true;
            }
            let rest: String = chars[i + phrase.len()..].iter().take(10).collect();
            let literal = ["后面", "前面", "上面", "下面", "里面", "外面", "面朝", "面前", "面向", "面对", "面有", "面被", "面都", "面却", "面显", "面变", "面粉", "粉粉", "粉色", "粉红", "粉刺", "皮破", "皮外伤", "皮肤", "皮屑", "皮肉", "皮上", "皮很", "面很脏", "面很红", "面很白", "面很小", "面很大", "面很皱", "面很痒", "汤烫", "被剪", "被烫", "被割", "被汤"];
            if literal.iter().any(|p| rest.starts_with(p)) { i += 1; continue; }
            let food_phrases = ["是一种", "是面食", "很好吃", "很好", "真好吃", "真香", "面很香", "面很辣", "面不错"];
            if food_phrases.iter().any(|p| rest.starts_with(p)) { return true; }
            let food_words = ["食品", "小吃", "点心", "零食", "菜", "面", "汤", "炒", "炸", "蒸", "煮", "饭", "粉", "皮"];
            if food_words.iter().any(|w| rest.starts_with(w)) { return true; }
        }
        i += 1;
    }
    false
}

fn keyword_in_clause(clause: &str, key: &str) -> bool {
    let mut c = clause.to_lowercase(); let k = key.trim().to_lowercase();
    if k.is_empty() { return false; }
    if k.chars().all(|ch| ch.is_ascii()) { return crate::prompt::key_matches(&crate::prompt::norm_compare(&k), &crate::prompt::norm_compare(&c)); }
    let chars: Vec<char> = k.chars().collect();
    if chars.len() == 1 {
        if chars[0] == '猫' && c.contains("猫耳朵") && cat_ears_is_food(&c) {
            c = c.replace("猫耳朵", "");
        }
        let blocks = ["熊猫", "猫腻", "猫步", "猫头鹰", "猫眼石", "猫眼", "猫冬", "猫爪草", "狗熊", "狗尾草", "狗尾巴草", "狗不理包子", "热狗", "狗血", "狗腿", "狗仔", "狗屁", "走狗"];
        let cc: Vec<char> = c.chars().collect();
        let mut i = 0usize;
        while i + chars.len() <= cc.len() {
            if cc[i] == chars[0] {
                let blocked = blocks.iter().any(|b| {
                    let bc: Vec<char> = b.chars().collect();
                    bc.iter().position(|x| *x == chars[0]).map(|pos| {
                        let start = i.saturating_sub(pos);
                        start + bc.len() <= cc.len() && cc[start..start + bc.len()] == bc[..]
                    }).unwrap_or(false)
                });
                if !blocked { return true; }
            }
            i += 1;
        }
        false
    } else {
        if c.contains("猫耳朵") && cat_ears_is_food(&c) { c = c.replace("猫耳朵", ""); }
        c.contains(&k)
    }
}

fn clause_valence(clause: &str) -> i8 {
    let raw = clause;
    let cleaned = sanitize_clause(clause);
    let neg = ["不", "没", "未", "无", "别", "非", "莫"].iter().any(|n| cleaned.contains(n));
    if ["讨厌", "反感", "厌恶", "嫌弃", "恨", "反对"].iter().any(|v| raw.contains(v)) {
        return if neg { 1 } else { -1 };
    }
    if neg { -1 } else { 1 }
}

fn clause_polarity(content: &str, key: &str) -> Option<i8> {
    let clauses = split_clauses(content);
    let mut found: Option<i8> = None;
    for (i, clause) in clauses.iter().enumerate() {
        let parts = split_parallel(clause);
        for (pi, sub) in parts.iter().enumerate() {
            if !keyword_in_clause(sub, key) { continue; }
            let predicate_markers = ["喜欢", "喜爱", "爱", "讨厌", "反感", "厌恶", "嫌弃", "恨", "反对", "认为", "觉得", "怕", "害怕", "养", "买", "吃", "杀", "打"];
            let nominalized = ["的人", "的主人", "的猫", "的狗", "的动物", "的女孩", "的男孩", "的那只"].iter().any(|p| sub.contains(p));
            let subject_only = pi == 0 && parts.len() > 1 && (nominalized || !predicate_markers.iter().any(|v| sub.contains(v)));
            let mut val = if subject_only {
                clause_valence(&parts[1])
            } else {
                clause_valence(sub)
            };
            // "无论/不论/不管 A，B 都/也 ..." : the predicate in the following clause governs A.
            if ["无论", "不论", "不管"].iter().any(|m| clause.contains(m)) {
                if let Some(next) = clauses[i + 1..].iter().find(|c| c.contains('都') || c.contains('也')) {
                    val = clause_valence(next);
                }
            }
            found = Some(val);
        }
    }
    found
}

fn hash64(mut x: u64) -> u64 {
    x ^= x >> 30; x = x.wrapping_mul(0xbf58476d1ce4e5b9);
    x ^= x >> 27; x = x.wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

const MINHASH_K: usize = 32;

fn minhash_seeds(k: usize) -> Vec<u64> {
    (0..k).map(|i| hash64(0x9e3779b97f4a7c15u64.wrapping_add(i as u64))).collect()
}

fn minhash_signature(s: &str, seeds: &[u64]) -> Vec<u64> {
    let chars: Vec<char> = s.chars().collect();
    let mut base: Vec<u64> = Vec::new();
    if chars.len() < 2 {
        for &c in &chars { base.push(hash64(c as u64)); }
    } else {
        for w in chars.windows(2) {
            let key = ((w[0] as u64) << 32) | (w[1] as u64);
            base.push(hash64(key));
        }
    }
    base.sort_unstable(); base.dedup();
    let mut sig = vec![u64::MAX; seeds.len()];
    for x in base {
        for (t, seed) in seeds.iter().enumerate() {
            let h = hash64(x ^ *seed);
            if h < sig[t] { sig[t] = h; }
        }
    }
    sig
}

fn minhash_similarity(a: &[u64], b: &[u64]) -> u32 {
    let n = a.len().min(b.len());
    if n == 0 { return 0; }
    let equal = a.iter().zip(b.iter()).filter(|(x, y)| x == y).count();
    ((equal as u64 * 1000) / n as u64) as u32
}

/// Fine-grained order-sensitive sketch over positional 4-grams.
/// Segment swaps inside coarse buckets change positions and collapse this score,
/// while same-position near duplicates keep most unchanged 4-grams.
fn position_signature(s: &str, seeds: &[u64]) -> Vec<u64> {
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len();
    let mut base: Vec<u64> = Vec::new();
    if n >= 4 {
        let buckets = 512usize;
        for i in 0..=n - 4 {
            let mut h: u64 = 0;
            for k in 0..4 { h = h.wrapping_mul(131).wrapping_add(chars[i + k] as u64); }
            let b = (i * buckets / n) as u64;
            base.push(hash64((b << 56) ^ h));
        }
    } else if n > 0 {
        for (i, &c) in chars.iter().enumerate() {
            base.push(hash64((i as u64) << 32 | (c as u64)));
        }
    }
    base.sort_unstable(); base.dedup();
    let mut sig = vec![u64::MAX; seeds.len()];
    for x in base {
        for (t, seed) in seeds.iter().enumerate() {
            let h = hash64(x ^ *seed);
            if h < sig[t] { sig[t] = h; }
        }
    }
    sig
}

pub async fn memory_review(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let mut stmt = conn.prepare("SELECT * FROM memories WHERE character_id = ? AND status <> 'deprecated' AND forgotten_at IS NULL AND kind = 'memory' ORDER BY updated_at DESC, id DESC LIMIT 200")?;
        let rows = stmt.query_map(params![cid], memory_row)?.collect::<Result<Vec<_>, _>>()?;
        let seeds = minhash_seeds(MINHASH_K);
        let sketches: Vec<Vec<u64>> = rows.iter().map(|r| {
            let content = r.get("content").and_then(Value::as_str).unwrap_or("");
            minhash_signature(content, &seeds)
        }).collect();
        let position_sketches: Vec<Vec<u64>> = rows.iter().map(|r| {
            let content = r.get("content").and_then(Value::as_str).unwrap_or("");
            position_signature(content, &seeds)
        }).collect();
        let mut duplicates: Vec<Value> = Vec::new();
        let mut contradictions: Vec<Value> = Vec::new();
        let mut duplicates_truncated = false;
        let mut similarity_truncated = false;
        let mut contradictions_truncated = false;
        let mut pairs_checked: u64 = 0;
        let mut pairs_skipped: u64 = 0;
        let mut pairs_type_ignored: u64 = 0;
        let mut lcs_remaining: u64 = 600_000_000;
        let mut polarity_cache: HashMap<(usize, String), Option<i8>> = HashMap::new();
        let mut contradiction_work: u64 = 0;
        let contradiction_cap: u64 = 120_000;
        let mut conflict_pairs: std::collections::HashSet<(usize, usize)> = std::collections::HashSet::new();
        let mut candidates: Vec<(usize, usize, u32, u32)> = Vec::new();
        for i in 0..rows.len() {
            for j in i+1..rows.len() {
                let a = &rows[i]; let b = &rows[j];
                let ca = a.get("content").and_then(Value::as_str).unwrap_or("");
                let cb = b.get("content").and_then(Value::as_str).unwrap_or("");
                let ka: std::collections::HashSet<String> = a.get("keywords").and_then(Value::as_array).map(|x| x.iter().filter_map(Value::as_str).map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
                let kb: std::collections::HashSet<String> = b.get("keywords").and_then(Value::as_array).map(|x| x.iter().filter_map(Value::as_str).map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
                let mut shared: Vec<String> = ka.intersection(&kb).cloned().collect(); shared.sort();
                let mut is_conflict = false;
                if !shared.is_empty() && !contradictions_truncated {
                    for k in &shared {
                        if contradiction_work >= contradiction_cap { contradictions_truncated = true; break; }
                        contradiction_work += 1;
                        let pa = *polarity_cache.entry((i, k.clone())).or_insert_with(|| clause_polarity(ca, k));
                        let pb = *polarity_cache.entry((j, k.clone())).or_insert_with(|| clause_polarity(cb, k));
                        if matches!((pa, pb), (Some(x), Some(y)) if x != y) { is_conflict = true; break; }
                    }
                    if is_conflict {
                        conflict_pairs.insert((i, j));
                        if contradictions.len() < 20 {
                            contradictions.push(json!({"a": {"id": a["id"], "type": a["type"], "content": ca, "status": a["status"], "archived": a["archived"]},
                                "b": {"id": b["id"], "type": b["type"], "content": cb, "status": b["status"], "archived": b["archived"]}, "shared_keywords": shared}));
                        } else { contradictions_truncated = true; }
                    }
                }
                if a.get("type") == b.get("type") {
                    if !is_conflict {
                        let score_set = minhash_similarity(&sketches[i], &sketches[j]);
                        let score_pos = minhash_similarity(&position_sketches[i], &position_sketches[j]);
                        let combined = ((score_set as u64 * score_pos as u64) / 1000) as u32;
                        candidates.push((i, j, combined, score_pos));
                    }
                } else { pairs_type_ignored += 1; }
            }
        }
        let mut local_lists: Vec<Vec<(usize, usize, u32, u32)>> = vec![Vec::new(); rows.len()];
        for cand in candidates {
            local_lists[cand.0].push(cand);
            local_lists[cand.1].push(cand);
        }
        for list in local_lists.iter_mut() {
            list.sort_by(|x, y| y.2.cmp(&x.2).then_with(|| y.3.cmp(&x.3)));
        }
        let mut next_idx = vec![0usize; rows.len()];
        let mut seen_pairs: std::collections::HashSet<(usize, usize)> = std::collections::HashSet::new();
        let mut budget_exhausted = false;
        while !budget_exhausted && duplicates.len() < 20 {
            let mut progressed = false;
            for m in 0..rows.len() {
                if duplicates.len() >= 20 {
                    if (0..rows.len()).any(|k| next_idx[k] < local_lists[k].len()) { duplicates_truncated = true; }
                    break;
                }
                loop {
                    if next_idx[m] >= local_lists[m].len() { break; }
                    let (i, j, _combined, _pos_score) = local_lists[m][next_idx[m]];
                    next_idx[m] += 1;
                    let key = if i < j { (i, j) } else { (j, i) };
                    if !seen_pairs.insert(key) { continue; }
                    progressed = true;
                    let a = &rows[i]; let b = &rows[j];
                    let ca = a.get("content").and_then(Value::as_str).unwrap_or("");
                    let cb = b.get("content").and_then(Value::as_str).unwrap_or("");
                    match content_similarity_budgeted(ca, cb, &mut lcs_remaining, &mut similarity_truncated) {
                        Some(sim) => {
                            pairs_checked += 1;
                            if sim >= 0.82 {
                                duplicates.push(json!({"a": {"id": a["id"], "type": a["type"], "content": ca, "status": a["status"], "archived": a["archived"]},
                                    "b": {"id": b["id"], "type": b["type"], "content": cb, "status": b["status"], "archived": b["archived"]}, "similarity": (sim * 100.0).round() / 100.0}));
                            }
                        }
                        None => { pairs_skipped += 1; budget_exhausted = true; }
                    }
                    break;
                }
                if budget_exhausted { break; }
            }
            if !progressed { break; }
        }
        if duplicates.len() >= 20 && (0..rows.len()).any(|k| next_idx[k] < local_lists[k].len()) {
            duplicates_truncated = true;
        }
        let mut groups: HashMap<String, Vec<Value>> = HashMap::new();
        if let Ok(mut gs) = conn.prepare("SELECT * FROM memories WHERE character_id = ? AND conflict IS NOT NULL AND forgotten_at IS NULL AND kind = 'memory' ORDER BY created_at DESC") {
            if let Ok(grows) = gs.query_map(params![cid], memory_row) {
                for row in grows.flatten() {
                    if let Some(c) = row.get("conflict").and_then(Value::as_str) { groups.entry(c.to_string()).or_default().push(json!({"id": row["id"], "type": row["type"], "content": row["content"], "status": row["status"], "archived": row["archived"]})); }
                }
            }
        }
        let superseded_groups = groups.into_iter().take(20).map(|(k, v)| json!({"conflict": k, "items": v})).collect::<Vec<_>>();
        Ok(json!({"duplicates": duplicates, "contradictions": contradictions, "superseded_groups": superseded_groups, "checked": rows.len(),
            "similarity_truncated": similarity_truncated, "duplicates_truncated": duplicates_truncated,
            "pairs_checked": pairs_checked, "pairs_skipped": pairs_skipped, "pairs_type_ignored": pairs_type_ignored,
            "contradiction_truncated": contradictions_truncated}))
    }).await?;
    Ok(Json(value))
}

pub async fn create_memory(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |mut conn| {
        require_char(&conn, &cid)?;
        let typ = body.get("type").and_then(Value::as_str).unwrap_or("");
        if !["self","cognition","experience","resonance"].contains(&typ) { return Err(ApiError::validation("invalid memory type")); }
        let content = body.get("content").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if content.is_empty() || content.chars().count() > 4000 { return Err(ApiError::validation("content must be 1..4000 characters")); }
        let arr = |key: &str| body.get(key).and_then(Value::as_array).cloned().unwrap_or_default().into_iter().filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)).collect::<Vec<_>>();
        let keywords = arr("keywords"); let aliases = arr("aliases");
        if keywords.len() > 8 || aliases.len() > 8 { return Err(ApiError::validation("keywords/aliases exceed 8 items")); }
        let locked = body.get("locked").and_then(Value::as_bool).unwrap_or(false);
        let status = if locked { "locked" } else { "inferred" };
        let id = new_id("mem"); let now = now_utc();
        let tx = conn.transaction()?;
        tx.execute("INSERT INTO memories(id,character_id,type,content,keywords,aliases,evidence,confidence,status,importance,source_turns,perspective,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            params![id, cid, typ, content, serde_json::to_string(&keywords).unwrap_or_else(|_| "[]".into()), serde_json::to_string(&aliases).unwrap_or_else(|_| "[]".into()),
                body.get("evidence").and_then(Value::as_str).unwrap_or(""), body.get("confidence").and_then(Value::as_f64).unwrap_or(0.5).clamp(0.0,1.0),
                status, body.get("importance").and_then(Value::as_f64).unwrap_or(0.5).clamp(0.0,1.0),
                serde_json::to_string(&arr("source_turns")).unwrap_or_else(|_| "[]".into()), body.get("perspective").and_then(Value::as_str).unwrap_or("fact"), now, now])?;
        append_memory_version(&tx, &id)?;
        tx.commit()?;
        let row = conn.query_row("SELECT * FROM memories WHERE id = ?", params![id], memory_row)?;
        Ok(row)
    }).await?;
    Ok(Json(value))
}

/// Called after a successful turn: relation + active day, stage refresh, memory decay.
pub(crate) fn growth_on_turn_done(tx: &rusqlite::Transaction<'_>, cid: &str) -> Result<(), ApiError> {
    crate::growth_api::on_turn_done(tx, cid)
}

fn env_i64_pub(name: &str, default: i64) -> i64 { std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default) }


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_world_input_null_insert_role_falls_back_to_role() {
        let data = json!({"uid": "u-role-null", "content": "测试内容", "insert_role": null, "role": "2"});
        let v = clean_world_input(&data, None).unwrap();
        assert_eq!(v["insert_role"], json!("assistant"), "insert_role 显式 null 时应回退到 role");
        for (raw, want) in [(json!("0"), "system"), (json!("1"), "user"), (json!("2"), "assistant"), (json!(1), "user"), (json!(2), "assistant")] {
            let data = json!({"uid": "u-role-num", "content": "测试内容", "role": raw});
            let v = clean_world_input(&data, None).unwrap();
            assert_eq!(v["insert_role"], json!(want));
        }
    }
}
