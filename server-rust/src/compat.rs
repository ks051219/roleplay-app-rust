//! Read/compat endpoints needed by the Android client after chat history.
//! Keeps the response shapes of the current Python server for settings,
//! growth state, character state, user personas, and persona summary.

use super::*;

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::{SecondsFormat, Utc};
use rusqlite::types::Value as SqlValue;
use rusqlite::params_from_iter;
use serde_json::{json, Value};
use unicode_normalization::UnicodeNormalization;

fn now_utc() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn new_id(prefix: &str) -> String {
    format!("{prefix}_{}", random_hex(8))
}

fn app_setting(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM app_settings WHERE key = ?", params![key], |row| row.get(0))
        .optional()
        .ok()
        .flatten()
}

/// 词库总长上限（按 Unicode 字符数计）。
pub(crate) const LEXICON_MAX_CHARS: usize = 400;

/// 词库的统一整理规则：输入可用换行（`\n` / `\r\n`）、英文分号 `;`、中文分号 `；`，可混用；
/// 每个词 trim 后去空项，并按输入顺序精确去重（保留第一次出现）。
/// 输出固定为单行 `词一；词二；词三`（空输入或只有分隔符时返回空串）。
/// 总长度不超过 [`LEXICON_MAX_CHARS`] 个字符，按完整词截断：依序累加词与分号，
/// 若下一个词会使总长度超过上限，则停止且不加入该词（不从词中间切开）。
pub(crate) fn normalize_lexicon(raw: &str) -> String {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut out = String::new();
    let mut out_chars = 0usize;
    for token in raw.split(|c: char| c == '\n' || c == '\r' || c == ';' || c == '；') {
        let word = token.trim();
        if word.is_empty() || !seen.insert(word) {
            continue;
        }
        let word_chars = word.chars().count();
        let sep_chars = if out.is_empty() { 0 } else { 1 };
        if out_chars + sep_chars + word_chars > LEXICON_MAX_CHARS {
            break;
        }
        if sep_chars == 1 {
            out.push('；');
        }
        out.push_str(word);
        out_chars += sep_chars + word_chars;
    }
    out
}

fn unread_count(conn: &Connection, character_id: &str) -> i64 {
    let last_read: String = conn
        .query_row(
            "SELECT last_read_at FROM proactive_read_state WHERE character_id = ?",
            params![character_id],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten()
        .unwrap_or_default();
    conn.query_row(
        "SELECT COUNT(*) FROM messages WHERE character_id = ? AND proactive = 1 AND created_at > ?",
        params![character_id, last_read],
        |row| row.get(0),
    )
    .unwrap_or(0)
}

fn parse_bool(value: Option<&str>, default: bool) -> bool {
    value.map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(default)
}

fn env_bool(name: &str, default: bool) -> bool {
    env::var(name).ok().map(|v| parse_bool(Some(&v), default)).unwrap_or(default)
}

fn settings_json(conn: &Connection) -> Value {
    let adult_label = {
        let v = app_setting(conn, "adult_training_label").unwrap_or_else(|| "默契".to_string());
        if ["默契","驯服","臣服"].contains(&v.as_str()) { v } else { "默契".to_string() }
    };
    let mode = app_setting(conn, "nsfw_jailbreak_mode").unwrap_or_else(|| "standard".to_string());
    let mode = if matches!(mode.as_str(), "off" | "standard" | "strong") { mode } else { "standard".to_string() };
    let level = |key: &str, default: &str, allowed: &[&str]| -> String {
        let v = app_setting(conn, key).unwrap_or_else(|| default.to_string());
        if allowed.contains(&v.as_str()) { v } else { default.to_string() }
    };
    let budget = app_setting(conn, "budget_l0")
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|v| (1..=8000).contains(v))
        .unwrap_or_else(|| env::var("BUDGET_L0").ok().and_then(|v| v.parse().ok()).unwrap_or(2000));
    json!({
        "nsfw_global_enabled": parse_bool(app_setting(conn, "nsfw_global_enabled").as_deref(),
            env_bool("NSFW_GLOBAL_ENABLED", false)),
        "nsfw_jailbreak_mode": mode,
        "budget_l0": budget,
        // 脏话档位/词库字段保留给旧客户端读取与兼容，不再参与提示词注入。
        "nsfw_profanity_level": level("nsfw_profanity_level", "off", &["off","light","medium","heavy"]),
        "nsfw_sex_description": crate::prompt::normalize_sex_description(app_setting(conn, "nsfw_sex_description").as_deref()).to_string(),
        "nsfw_objectification_level": crate::prompt::normalize_objectification_level(app_setting(conn, "nsfw_objectification_level").as_deref()).to_string(),
        "nsfw_profanity_words": normalize_lexicon(&app_setting(conn, "nsfw_profanity_words").unwrap_or_default()),
        "nsfw_objectification_words": normalize_lexicon(&app_setting(conn, "nsfw_objectification_words").unwrap_or_default()),
        "auto_intimate_enabled": parse_bool(app_setting(conn, "auto_intimate_enabled").as_deref(), true),
        "adult_training_label": adult_label,
        // 记忆抽取连续失败的提示（最近一次失败 + 累计次数）；没有失败记录时为 null。
        "memory_extract_alert": crate::extraction::extract_failure_alert(conn),
    })
}

pub async fn get_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, |conn| Ok(settings_json(&conn))).await?;
    Ok(Json(value))
}

pub async fn patch_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let obj = body.as_object().cloned().ok_or_else(|| ApiError::validation("Invalid settings fields"))?;
    let allowed = [
        "nsfw_global_enabled", "nsfw_jailbreak_mode", "budget_l0", "nsfw_profanity_level",
        "nsfw_sex_description", "nsfw_objectification_level", "nsfw_profanity_words",
        "nsfw_objectification_words", "auto_intimate_enabled", "adult_training_label",
    ];
    if obj.keys().any(|k| !allowed.contains(&k.as_str())) {
        return Err(ApiError::validation("Invalid settings fields"));
    }
    let value = db_task(&state, move |mut conn| {
        let tx = conn.transaction()?;
        for (key, value) in &obj {
            let stored = match key.as_str() {
                "nsfw_global_enabled" | "auto_intimate_enabled" => {
                    if !value.is_boolean() { return Err(ApiError::validation("Invalid boolean setting")); }
                    if value.as_bool().unwrap_or(false) { "1" } else { "0" }.to_string()
                }
                "nsfw_jailbreak_mode" => {
                    let s = value.as_str().ok_or_else(|| ApiError::validation("无效的表达强度"))?;
                    if !["off","standard","strong"].contains(&s) { return Err(ApiError::validation("无效的表达强度")); }
                    s.to_string()
                }
                "budget_l0" => {
                    let n = value.as_i64().ok_or_else(|| ApiError::validation("Invalid budget_l0"))?;
                    if !(1..=8000).contains(&n) { return Err(ApiError::validation("Invalid budget_l0")); }
                    n.to_string()
                }
                "nsfw_profanity_level" => {
                    // 已取消但保留旧字段兼容旧客户端：接受旧三档写入，不再影响提示词。
                    let s = value.as_str().ok_or_else(|| ApiError::validation("Invalid setting"))?;
                    if !["off","light","medium","heavy"].contains(&s) { return Err(ApiError::validation("Invalid setting")); }
                    s.to_string()
                }
                "nsfw_objectification_level" => {
                    let s = value.as_str().ok_or_else(|| ApiError::validation("Invalid setting"))?;
                    if !["off","light","card"].contains(&s) { return Err(ApiError::validation("Invalid setting")); }
                    s.to_string()
                }
                "adult_training_label" => {
                    let s = value.as_str().ok_or_else(|| ApiError::validation("无效的第二轴称呼"))?;
                    if !["默契","驯服","臣服"].contains(&s) { return Err(ApiError::validation("无效的第二轴称呼")); }
                    s.to_string()
                }
                "nsfw_sex_description" => {
                    let s = value.as_str().ok_or_else(|| ApiError::validation("Invalid setting"))?;
                    if !["subtle","standard","card"].contains(&s) { return Err(ApiError::validation("Invalid setting")); }
                    s.to_string()
                }
                "nsfw_profanity_words" | "nsfw_objectification_words" => {
                    let s = value.as_str().ok_or_else(|| ApiError::validation("Lexicon must be text"))?;
                    normalize_lexicon(s)
                }
                _ => continue,
            };
            tx.execute(
                "INSERT INTO app_settings(key, value, updated_at) VALUES (?, ?, strftime('%Y-%m-%dT%H:%M:%fZ','now')) \
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                params![key, stored],
            )?;
        }
        tx.commit()?;
        Ok(settings_json(&conn))
    })
    .await?;
    Ok(Json(value))
}

fn character_seed(raw: &str) -> Value {
    let mut seed = serde_json::from_str::<Value>(raw).unwrap_or_else(|_| json!({}));
    if !seed.is_object() { seed = json!({}); }
    let defaults = [
        ("identity", ""), ("speech_style", ""), ("boundaries", ""), ("weakness", ""),
        ("initial_attitude", ""), ("user_relation", ""),
    ];
    for (key, default) in defaults {
        if !seed.get(key).map(Value::is_string).unwrap_or(false) {
            seed[key] = Value::String(default.to_string());
        }
    }
    if !seed.get("traits").map(Value::is_array).unwrap_or(false) { seed["traits"] = json!([]); }
    if !seed.get("anchors").map(Value::is_array).unwrap_or(false) { seed["anchors"] = json!([]); }
    seed
}

fn effective_nsfw(conn: &Connection, character_enabled: bool, age: Option<i64>) -> bool {
    crate::prompt::effective_nsfw(conn, character_enabled, age)
}

pub async fn get_growth(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(character_id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| crate::growth_api::growth_view(&conn, &character_id)).await?;
    Ok(Json(value))
}

pub async fn get_character_state(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(character_id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        crate::life_api::current_state_json(&conn, &character_id)
    }).await?;
    Ok(Json(value))
}

pub async fn set_character_state(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(character_id): AxumPath<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |mut conn| {
        require_character_exists(&conn, &character_id)?;
        let old = conn.query_row(
            "SELECT current_status,life_line,COALESCE(emotion,''),COALESCE(location,''),COALESCE(activity,''),COALESCE(energy,60),COALESCE(availability,'free'),activity_updated_at,status_updated_at FROM character_states WHERE character_id=?",
            params![character_id], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,i64>(5)?,r.get::<_,String>(6)?,r.get::<_,Option<String>>(7)?,r.get::<_,Option<String>>(8)?))
        ).optional()?.unwrap_or((String::new(),String::new(),String::new(),String::new(),String::new(),60,"free".into(),None,None));
        let get_str = |key: &str, fallback: &str, max: usize| body.get(key).and_then(Value::as_str).map(|v| v.trim().chars().take(max).collect::<String>()).unwrap_or_else(|| fallback.to_string());
        let now = now_utc();
        // current_status 是手动覆盖：显式非空→刷新 status_updated_at；显式空白→清除覆盖与时间戳；字段缺席→原样保留。
        let (status, status_updated) = if let Some(raw) = body.get("current_status") {
            let trimmed: String = raw.as_str().unwrap_or("").trim().chars().take(200).collect();
            if trimmed.is_empty() { (String::new(), None) } else { (trimmed, Some(now.clone())) }
        } else {
            (old.0.clone(), old.8.clone())
        };
        let life = get_str("life_line", &old.1, 1000);
        let emotion = body.get("emotion").and_then(Value::as_str).or_else(|| body.get("mood").and_then(Value::as_str)).map(|v| v.trim().chars().take(40).collect::<String>()).unwrap_or_else(|| old.2.clone());
        let location = get_str("location", &old.3, 120);
        let activity = get_str("activity", &old.4, 120);
        let activity_changed = body.get("activity").is_some();
        let energy = body.get("energy").and_then(Value::as_i64).unwrap_or(old.5).clamp(0, 100);
        let availability = body.get("availability").and_then(Value::as_str).filter(|v| ["free","busy","sleeping"].contains(v)).map(str::to_string).unwrap_or_else(|| old.6.clone());
        let act_updated = if activity_changed { Some(now.clone()) } else { old.7.clone() };
        let tx = conn.transaction()?;
        // 旧 life_status/status_source 仅为历史兼容列：统一状态由 life_api::current_state_json 计算，这里不再写入或覆盖。
        tx.execute(
            "INSERT INTO character_states(character_id,current_status,life_line,emotion,location,activity,energy,availability,updated_at,activity_updated_at,status_updated_at) \
             VALUES(?,?,?,?,?,?,?,?,?,?,?) \
             ON CONFLICT(character_id) DO UPDATE SET current_status=excluded.current_status, life_line=excluded.life_line, emotion=excluded.emotion, location=excluded.location, activity=excluded.activity, energy=excluded.energy, availability=excluded.availability, updated_at=excluded.updated_at, activity_updated_at=excluded.activity_updated_at, status_updated_at=excluded.status_updated_at",
            params![character_id, status, life, emotion, location, activity, energy, availability, now, act_updated, status_updated],
        )?;
        tx.commit()?;
        crate::life_api::current_state_json(&conn, &character_id)
    }).await?;
    Ok(Json(value))
}

fn read_user_personas(conn: &Connection) -> Vec<Value> {
    let raw = app_setting(conn, "user_personas").unwrap_or_else(|| "[]".to_string());
    let arr = serde_json::from_str::<Value>(&raw).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
    arr.into_iter().filter_map(|item| {
        let id = item.get("id")?.as_str()?.to_string();
        let name = item.get("name")?.as_str()?.to_string();
        if name.trim().is_empty() { return None; }
        Some(json!({"id": id, "name": name, "description": item.get("description").and_then(Value::as_str).unwrap_or("")}))
    }).collect()
}

fn write_user_personas(conn: &mut Connection, items: &[Value]) -> Result<(), ApiError> {
    let payload = serde_json::to_string(items).unwrap_or_else(|_| "[]".to_string());
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO app_settings(key, value, updated_at) VALUES ('user_personas', ?, strftime('%Y-%m-%dT%H:%M:%fZ','now')) \
         ON CONFLICT(key) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at",
        params![payload],
    )?;
    tx.commit()?;
    Ok(())
}

fn persona_clean(name: &str, description: &str) -> Result<(String, String), ApiError> {
    let name = name.trim();
    if name.is_empty() { return Err(ApiError::validation("Persona name is required")); }
    if name.chars().count() > 40 { return Err(ApiError::validation("Persona name is too long")); }
    let desc = description.trim();
    if desc.chars().count() > 1000 { return Err(ApiError::validation("Persona description is too long")); }
    Ok((name.to_string(), desc.to_string()))
}

pub async fn list_user_personas(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, |conn| Ok(json!({"items": read_user_personas(&conn)}))).await?;
    Ok(Json(value))
}

pub async fn create_user_persona(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let (name, desc) = persona_clean(
        body.get("name").and_then(Value::as_str).unwrap_or(""),
        body.get("description").and_then(Value::as_str).unwrap_or(""),
    )?;
    let value = db_task(&state, move |mut conn| {
        let mut items = read_user_personas(&conn);
        let persona = json!({"id": new_id("up"), "name": name, "description": desc});
        items.push(persona.clone());
        write_user_personas(&mut conn, &items)?;
        Ok(json!({"persona": persona}))
    }).await?;
    Ok(Json(value))
}

pub async fn update_user_persona(State(state): State<AppState>, headers: HeaderMap, AxumPath(persona_id): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |mut conn| {
        let mut items = read_user_personas(&conn);
        let Some(pos) = items.iter().position(|p| p.get("id").and_then(Value::as_str) == Some(persona_id.as_str())) else {
            return Err(ApiError::new(StatusCode::NOT_FOUND, "persona_not_found", "User persona not found"));
        };
        let old = items[pos].clone();
        let name = body.get("name").and_then(Value::as_str).unwrap_or(old.get("name").and_then(Value::as_str).unwrap_or(""));
        let desc = body.get("description").and_then(Value::as_str).unwrap_or(old.get("description").and_then(Value::as_str).unwrap_or(""));
        let (name, desc) = persona_clean(name, desc)?;
        let persona = json!({"id": persona_id, "name": name, "description": desc});
        items[pos] = persona.clone();
        write_user_personas(&mut conn, &items)?;
        Ok(json!({"persona": persona}))
    }).await?;
    Ok(Json(value))
}

pub async fn delete_user_persona(State(state): State<AppState>, headers: HeaderMap, AxumPath(persona_id): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |mut conn| {
        let mut items = read_user_personas(&conn);
        let Some(pos) = items.iter().position(|p| p.get("id").and_then(Value::as_str) == Some(persona_id.as_str())) else {
            return Err(ApiError::new(StatusCode::NOT_FOUND, "persona_not_found", "User persona not found"));
        };
        items.remove(pos);
        write_user_personas(&mut conn, &items)?;
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM app_settings WHERE key LIKE ? AND value = ?", params!["user_persona:%", persona_id])?;
        tx.commit()?;
        Ok(json!({"deleted": true}))
    }).await?;
    Ok(Json(value))
}

fn active_persona(conn: &Connection, character_id: &str) -> Option<Value> {
    let pid = app_setting(conn, &format!("user_persona:{character_id}"))?;
    read_user_personas(conn).into_iter().find(|p| p.get("id").and_then(Value::as_str) == Some(pid.as_str()))
}

pub async fn get_character_user_persona(State(state): State<AppState>, headers: HeaderMap, AxumPath(character_id): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_character_exists(&conn, &character_id)?;
        let persona = active_persona(&conn, &character_id);
        let pid = persona.as_ref().and_then(|p| p.get("id")).and_then(Value::as_str).map(str::to_string);
        Ok(json!({"persona_id": pid, "persona": persona}))
    }).await?;
    Ok(Json(value))
}

pub async fn set_character_user_persona(State(state): State<AppState>, headers: HeaderMap, AxumPath(character_id): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let pid = body.get("persona_id").and_then(Value::as_str).map(str::to_string);
    let value = db_task(&state, move |mut conn| {
        require_character_exists(&conn, &character_id)?;
        let key = format!("user_persona:{character_id}");
        let persona = if let Some(pid) = &pid {
            let found = read_user_personas(&conn).into_iter().find(|p| p.get("id").and_then(Value::as_str) == Some(pid.as_str()));
            let Some(found) = found else {
                return Err(ApiError::new(StatusCode::NOT_FOUND, "persona_not_found", "User persona not found"));
            };
            let tx = conn.transaction()?;
            tx.execute("INSERT INTO app_settings(key, value, updated_at) VALUES (?, ?, strftime('%Y-%m-%dT%H:%M:%fZ','now')) \
                ON CONFLICT(key) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at", params![key, pid])?;
            tx.commit()?;
            Some(found)
        } else {
            let tx = conn.transaction()?;
            tx.execute("DELETE FROM app_settings WHERE key = ?", params![key])?;
            tx.commit()?;
            None
        };
        Ok(json!({"persona_id": pid, "persona": persona}))
    }).await?;
    Ok(Json(value))
}

pub async fn get_character_persona(State(state): State<AppState>, headers: HeaderMap, AxumPath(character_id): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| get_character_persona_view(&conn, &character_id)).await?;
    Ok(Json(value))
}

fn profile_changes_raw(raw: &str) -> Vec<Value> {
    serde_json::from_str::<Value>(raw).ok()
        .and_then(|v| v.get("changes").and_then(Value::as_array).cloned())
        .unwrap_or_default()
}

fn evidence_entries_for(conn: &Connection, cid: &str, ids: &[String]) -> Vec<Value> {
    ids.iter().map(|mid| {
        let row: Option<(String, String, String)> = conn.query_row(
            "SELECT content, status, source_turns FROM memories WHERE id=? AND character_id=?",
            params![mid, cid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).optional().ok().flatten();
        match row {
            Some((content, status, turns)) => json!({
                "memory_id": mid, "content": content, "status": status,
                "source_turns": parse_json_str_array(&turns),
            }),
            None => json!({
                "memory_id": mid, "content": "", "status": "missing", "source_turns": [],
            }),
        }
    }).collect()
}

fn changes_with_evidence(conn: &Connection, cid: &str, raw_changes: &[Value]) -> Vec<Value> {
    raw_changes.iter().map(|change| {
        let ids = unique_strings(str_array(change.get("evidence_memory_ids")));
        let evidence = evidence_entries_for(conn, cid, &ids);
        json!({
            "kind": change.get("kind").and_then(Value::as_str).unwrap_or(""),
            "field": change.get("field").and_then(Value::as_str).unwrap_or(""),
            "old_value": change.get("old_value").cloned().unwrap_or(Value::Null),
            "new_value": change.get("new_value").cloned().unwrap_or(Value::Null),
            "reason": change.get("reason").and_then(Value::as_str).unwrap_or(""),
            "evidence_memory_ids": ids,
            "source_turn_ids": str_array(change.get("source_turn_ids")),
            "evidence": evidence,
        })
    }).collect()
}

fn get_character_persona_view(conn: &Connection, character_id: &str) -> Result<Value, ApiError> {
    require_character_exists(conn, character_id)?;
    let profile = conn.query_row(
        "SELECT id, version, created_at, profile_json FROM persona_profiles WHERE character_id = ? ORDER BY version DESC LIMIT 1",
        params![character_id],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, String>(2)?, row.get::<_, String>(3)?)),
    ).optional()?;
    let Some((profile_id, version, created_at, profile_json)) = profile else {
        return Ok(json!({"character_id": character_id, "profile_id": null, "version": 0, "items": [], "created_at": null, "changes": [], "change_count": 0}));
    };
    let field_rank = |f: &str| match f {
        "traits" => 0, "values" => 1, "fears" => 2, "habits" => 3, "speech_style" => 4,
        "boundaries" => 5, "relationships" => 6, "goals" => 7, "knowledge_limits" => 8, _ => 99,
    };
    let mut stmt = conn.prepare("SELECT * FROM persona_items WHERE profile_id = ?")?;
    let mut rows = stmt.query_map(params![profile_id], |row| {
        let evidence: String = row.get("evidence_ids")?;
        Ok((row.get::<_, String>("id")?, row.get::<_, String>("field")?, row.get::<_, String>("value")?,
            row.get::<_, String>("value_normalized")?, row.get::<_, String>("status")?,
            row.get::<_, f64>("confidence")?, evidence, row.get::<_, String>("origin")?))
    })?.collect::<Result<Vec<_>, _>>()?;
    rows.sort_by(|a, b| (field_rank(&a.1), &a.0).cmp(&(field_rank(&b.1), &b.0)));
    let items = rows.into_iter().map(|(id, field, value, norm, status, confidence, evidence, origin)| {
        json!({"id": id, "field": field, "value": value, "value_normalized": norm,
               "status": status, "confidence": confidence,
               "evidence_ids": serde_json::from_str::<Value>(&evidence).unwrap_or_else(|_| json!([])),
               "origin": origin})
    }).collect::<Vec<_>>();
    let raw_changes = profile_changes_raw(&profile_json);
    let change_count = raw_changes.len();
    let changes = changes_with_evidence(conn, character_id, &raw_changes);
    Ok(json!({"character_id": character_id, "profile_id": profile_id, "version": version, "items": items, "created_at": created_at, "changes": changes, "change_count": change_count}))
}

fn about_me_json(conn: &Connection) -> Value {
    let fields = ["name", "age", "job", "city", "likes", "dislikes", "notes"];
    let mut out = serde_json::Map::new();
    for key in fields { out.insert(key.to_string(), json!("")); }
    let mut updated_at: Option<String> = None;
    if let Some(raw) = app_setting(conn, "about_me") {
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
            for key in fields {
                if let Some(v) = map.get(key) { out.insert(key.to_string(), json!(v.as_str().unwrap_or("").trim())); }
            }
        }
    }
    updated_at = conn.query_row("SELECT updated_at FROM app_settings WHERE key='about_me'", [], |r| r.get::<_, String>(0)).optional().ok().flatten();
    json!({"fields": Value::Object(out), "updated_at": updated_at})
}

pub async fn get_about_me(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, |conn| Ok(about_me_json(&conn))).await?;
    Ok(Json(value))
}

pub async fn put_about_me(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let obj = body.as_object().cloned().ok_or_else(|| ApiError::validation("invalid about_me fields"))?;
    let limits = [("name",40usize),("age",20),("job",80),("city",80),("likes",300),("dislikes",300),("notes",1000)];
    let value = db_task(&state, move |mut conn| {
        let mut current = about_me_json(&conn).get("fields").cloned().unwrap_or_else(|| json!({}));
        for (key, limit) in limits {
            if let Some(v) = obj.get(key) {
                if !v.is_null() {
                    let text = v.as_str().unwrap_or("").trim().to_string();
                    if text.chars().count() > limit { return Err(ApiError::validation("about_me field is too long")); }
                    current[key] = json!(text);
                }
            }
        }
        let tx = conn.transaction()?;
        tx.execute("INSERT INTO app_settings(key,value,updated_at) VALUES('about_me', ?, strftime('%Y-%m-%dT%H:%M:%fZ','now')) ON CONFLICT(key) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at", params![serde_json::to_string(&current).unwrap_or_else(|_| "{}".into())])?;
        tx.commit()?;
        Ok(about_me_json(&conn))
    }).await?;
    Ok(Json(value))
}

pub(crate) static PERSONA_WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// 人格条目归一化基础步骤：NFKC（全半角统一）+ 空白折叠 + 小写。
pub(crate) fn persona_norm_base(value: &str) -> String {
    value.nfkc().collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ").trim().to_lowercase()
}

/// 从指定 JSON 文件加载同义词映射；键和值都按基础归一化后保存。
pub(crate) fn load_persona_synonyms_from(path: &std::path::Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if let Ok(raw) = std::fs::read_to_string(path) {
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
            for (k, v) in map {
                if let Some(v) = v.as_str() {
                    let k = persona_norm_base(&k);
                    let v = persona_norm_base(v);
                    if !k.is_empty() && !v.is_empty() { out.insert(k, v); }
                }
            }
        }
    }
    out
}

/// 同义词映射进程级缓存。PERSONA_SYNONYMS 在首次使用前设置时优先读取；
/// 未设置时回退到 crate 的 config 绝对路径，保证测试与内嵌入口口径一致。
fn persona_synonyms() -> &'static HashMap<String, String> {
    static SYN: OnceLock<HashMap<String, String>> = OnceLock::new();
    SYN.get_or_init(|| {
        let path = match env::var("PERSONA_SYNONYMS").ok().filter(|p| !p.trim().is_empty()) {
            Some(path) => std::path::PathBuf::from(path),
            None => {
                let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("config/persona_synonyms.json");
                if manifest.exists() { manifest } else { std::path::PathBuf::from("config/persona_synonyms.json") }
            }
        };
        load_persona_synonyms_from(&path)
    })
}

/// 可注入同义词表的纯归一化，便于测试不依赖进程缓存环境。
pub(crate) fn persona_normalize_with_synonyms(value: &str, synonyms: &HashMap<String, String>) -> String {
    let base = persona_norm_base(value);
    synonyms.get(&base).cloned().unwrap_or(base)
}

/// 人格条目最终归一化：NFKC + 空白折叠 + 小写 + 同义词映射。
/// extraction / growth_api / character_api 共用此口径。
pub(crate) fn persona_normalize(value: &str) -> String {
    persona_normalize_with_synonyms(value, persona_synonyms())
}

/// 读取/比较侧的有效 norm：按 item.value 用当前统一规则重算，不信任旧库可能由
/// 旧算法写入的 value_normalized（仅空白折叠 + 小写，无 NFKC/同义词）。
/// 对 locked 行只读：该 helper 仅用于比较/去重，不改写其 stored 列。
pub(crate) fn effective_persona_norm(item: &Value) -> String {
    if let Some(value) = item.get("value").and_then(Value::as_str) {
        let norm = persona_normalize(value);
        if !norm.is_empty() { return norm; }
    }
    let stored = item.get("value_normalized").and_then(Value::as_str).unwrap_or("");
    persona_normalize(stored)
}

fn persona_item_status_rank(status: &str) -> i32 {
    match status { "deprecated" => 0, "inferred" => 1, "observed" => 2, "locked" => 3, _ => 0 }
}

fn persona_item_evidence_ids(item: &Value) -> Vec<String> {
    item.get("evidence_ids").and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

/// 比较两个非 locked 条目谁更适合保留：状态等级、证据数、置信度依次比较。
fn persona_item_preference(a: &Value, b: &Value) -> std::cmp::Ordering {
    let ra = persona_item_status_rank(a["status"].as_str().unwrap_or(""));
    let rb = persona_item_status_rank(b["status"].as_str().unwrap_or(""));
    let ca = persona_item_evidence_ids(a);
    let cb = persona_item_evidence_ids(b);
    let fa = a.get("confidence").and_then(Value::as_f64).unwrap_or(0.5);
    let fb = b.get("confidence").and_then(Value::as_f64).unwrap_or(0.5);
    ra.cmp(&rb)
        .then_with(|| ca.len().cmp(&cb.len()))
        .then_with(|| fa.partial_cmp(&fb).unwrap_or(std::cmp::Ordering::Equal))
}

/// 把重复的非 locked 条目的证据/置信度/状态并入保留项；value 与 origin 保持保留项原样。
fn merge_non_locked_duplicate(target: &mut Value, other: &Value) {
    let mut ids = persona_item_evidence_ids(target);
    for id in persona_item_evidence_ids(other) {
        if !ids.contains(&id) { ids.push(id); }
    }
    target["evidence_ids"] = json!(ids);
    let conf = target.get("confidence").and_then(Value::as_f64).unwrap_or(0.5);
    let other_conf = other.get("confidence").and_then(Value::as_f64).unwrap_or(0.5);
    target["confidence"] = json!(conf.max(other_conf));
    if persona_item_status_rank(other["status"].as_str().unwrap_or("")) > persona_item_status_rank(target["status"].as_str().unwrap_or("")) {
        target["status"] = other["status"].clone();
    }
}

/// 写入新 profile 前准备条目：
/// - 非 locked 旧行的 value_normalized 规范化为有效 norm；locked 行原样保留（只读，不改 stored 列）。
/// - 先按 (field, 有效 norm) 去重并保留 locked/强证据项，避免等价写法重复或 UNIQUE 冲突。
/// - 再按 (field, 最终 value_normalized) 兜底去重，保证旧 locked 的旧 stored norm 不会撞唯一约束。
pub(crate) fn prepare_persona_items_for_write(items: &[Value]) -> Vec<Value> {
    let mut deduped: Vec<Value> = Vec::new();
    for raw in items {
        let mut item = raw.clone();
        if item.get("status").and_then(Value::as_str) != Some("locked") {
            let eff = effective_persona_norm(&item);
            if !eff.is_empty() { item["value_normalized"] = json!(eff); }
        }
        let field = item["field"].as_str().unwrap_or("").to_string();
        let eff = effective_persona_norm(&item);
        if eff.is_empty() { deduped.push(item); continue; }
        let pos = deduped.iter().position(|e| e["field"].as_str() == Some(field.as_str()) && effective_persona_norm(e) == eff);
        let Some(pos) = pos else { deduped.push(item); continue; };
        let existing_locked = deduped[pos]["status"].as_str() == Some("locked");
        let item_locked = item["status"].as_str() == Some("locked");
        if existing_locked {
            // 保留 locked 原样；多个 locked 同组时选证据/置信度更强者，被丢弃项不回写。
            if item_locked && persona_item_preference(&item, &deduped[pos]) == std::cmp::Ordering::Greater { deduped[pos] = item; }
            continue;
        }
        if item_locked {
            // locked 优先：以 locked 原样替换同组非 locked 项，不把非 locked 证据并入 locked。
            deduped[pos] = item;
            continue;
        }
        if persona_item_preference(&item, &deduped[pos]) == std::cmp::Ordering::Greater {
            let mut keep = item;
            merge_non_locked_duplicate(&mut keep, &deduped[pos]);
            deduped[pos] = keep;
        } else {
            merge_non_locked_duplicate(&mut deduped[pos], &item);
        }
    }

    // 兜底：按最终写入的 (field, value_normalized) 去重，防止旧 locked stored norm 与其它项撞唯一约束。
    let mut safe: Vec<Value> = Vec::new();
    for item in deduped {
        let field = item["field"].as_str().unwrap_or("").to_string();
        let stored = item["value_normalized"].as_str().unwrap_or("").to_string();
        let pos = safe.iter().position(|e| e["field"].as_str() == Some(field.as_str()) && e["value_normalized"].as_str() == Some(stored.as_str()));
        let Some(pos) = pos else { safe.push(item); continue; };
        let existing_locked = safe[pos]["status"].as_str() == Some("locked");
        let item_locked = item["status"].as_str() == Some("locked");
        if existing_locked { continue; }
        if item_locked { safe[pos] = item; continue; }
        if persona_item_preference(&item, &safe[pos]) == std::cmp::Ordering::Greater {
            let mut keep = item;
            merge_non_locked_duplicate(&mut keep, &safe[pos]);
            safe[pos] = keep;
        } else {
            merge_non_locked_duplicate(&mut safe[pos], &item);
        }
    }
    safe
}

/// 按统一 norm 对种子条目分组去重；同一 (field, norm) 只保留一项。
/// 组内命中 anchors 的项优先保留：原值精确命中优先于仅 norm 命中，同等级保留先出现项。
pub(crate) fn dedupe_seed_items_with_anchors(items: &[(String, String)], anchors: &[String]) -> Vec<(String, String, String, bool)> {
    let anchor_norms: HashSet<String> = anchors.iter().map(|a| persona_normalize(a)).collect();
    let anchor_rank = |value: &str| -> u8 {
        if anchors.iter().any(|a| a.as_str() == value) { 2 }
        else if anchor_norms.contains(&persona_normalize(value)) { 1 }
        else { 0 }
    };
    let mut out: Vec<(String, String, String, bool, u8)> = Vec::new();
    let mut positions: HashMap<(String, String), usize> = HashMap::new();
    for (field, value) in items {
        let norm = persona_normalize(value);
        let rank = anchor_rank(value);
        let key = (field.clone(), norm.clone());
        if let Some(&pos) = positions.get(&key) {
            if rank > out[pos].4 {
                out[pos] = (field.clone(), value.clone(), norm, rank > 0, rank);
            }
            continue;
        }
        positions.insert(key, out.len());
        out.push((field.clone(), value.clone(), norm, rank > 0, rank));
    }
    out.into_iter().map(|(field, value, norm, locked, _)| (field, value, norm, locked)).collect()
}

#[derive(Clone, Copy)]
pub(crate) enum PersonaWriteKind {
    Default,
    Rebuild,
    Rollback { target_version: i64 },
    Reset,
    /// 旧人格条目因证据过期而由自动复核写入的版本：
    /// confidence 下调记 reason=stale_evidence，低于归档阈值降为 deprecated 记 reason=stale_expired。
    StaleDecay,
    /// 自动人格聚合应用（extraction::apply_persona_proposals_tx）写入的版本。
    /// 冲突/取代与变更 reason 沿用 Default 语义；字段冷却只认这类新版本。
    Aggregate,
}

impl PersonaWriteKind {
    fn as_str(self) -> &'static str {
        match self {
            PersonaWriteKind::Default => "default",
            PersonaWriteKind::Rebuild => "rebuild",
            PersonaWriteKind::Rollback { .. } => "rollback",
            PersonaWriteKind::Reset => "reset",
            PersonaWriteKind::StaleDecay => "stale_decay",
            PersonaWriteKind::Aggregate => "aggregate",
        }
    }
}

fn unique_strings(values: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for value in values {
        let value = value.trim();
        if !value.is_empty() && !out.iter().any(|x| x == value) { out.push(value.to_string()); }
    }
    out
}

fn parse_json_str_array(raw: &str) -> Vec<String> {
    serde_json::from_str::<Value>(raw).ok().map(|v| str_array(Some(&v))).unwrap_or_default()
}

fn item_key(item: &Value) -> String {
    let field = item.get("field").and_then(Value::as_str).unwrap_or("");
    // 比较/去重一律按有效 norm（从 value 重算），兼容旧库只做空白折叠+小写的 stored norm。
    let norm = effective_persona_norm(item);
    format!("{field}\u{1f}{norm}")
}

fn source_turns_for(conn: &Connection, cid: &str, ids: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for mid in ids {
        let raw: Option<String> = conn.query_row(
            "SELECT source_turns FROM memories WHERE id=? AND character_id=?",
            params![mid, cid], |r| r.get(0),
        ).optional().ok().flatten();
        if let Some(raw) = raw {
            for turn in parse_json_str_array(&raw) {
                let turn = turn.trim();
                if !turn.is_empty() && seen.insert(turn.to_string()) { out.push(turn.to_string()); }
            }
        }
    }
    out
}

fn item_change(conn: &Connection, cid: &str, kind: &str, field: &str, old_value: Value, new_value: Value, reason: &str, evidence_source: &Value) -> Value {
    let ids = unique_strings(str_array(evidence_source.get("evidence_ids")));
    let turns = source_turns_for(conn, cid, &ids);
    json!({
        "kind": kind, "field": field, "old_value": old_value, "new_value": new_value,
        "reason": reason, "evidence_memory_ids": ids, "source_turn_ids": turns,
    })
}

fn summary_change(kind: &str, old_value: String, new_value: String, reason: &str) -> Value {
    json!({
        "kind": kind, "field": "*", "old_value": old_value, "new_value": new_value,
        "reason": reason, "evidence_memory_ids": [], "source_turn_ids": [],
    })
}

fn status_change_reason(old: &str, new: &str) -> &'static str {
    match (old, new) {
        (_, "deprecated") => "evidence_insufficient_or_superseded",
        ("inferred", "observed") => "evidence_threshold_met",
        ("observed", "inferred") => "evidence_below_threshold",
        ("deprecated", _) => "status_reactivated",
        (_, "locked") => "anchor_locked",
        ("locked", _) => "locked_anchor_changed",
        _ => "status_changed",
    }
}

fn build_persona_changes(
    conn: &Connection, cid: &str, new_version: i64, prev_version: i64,
    prev_items: &[Value], new_items: &[Value], kind: PersonaWriteKind,
) -> Result<Vec<Value>, ApiError> {
    let mut changes: Vec<Value> = Vec::new();
    match kind {
        PersonaWriteKind::Default => {}
        PersonaWriteKind::Rebuild => {
            changes.push(summary_change("rebuilt", format!("v{prev_version}"), format!("v{new_version}"), "persona_rebuild"));
        }
        PersonaWriteKind::Rollback { target_version } => {
            changes.push(summary_change("rolled_back", format!("v{prev_version}"), format!("v{target_version}"),
                &format!("rollback_to_version_{target_version}")));
        }
        PersonaWriteKind::Aggregate => {}
        PersonaWriteKind::Reset | PersonaWriteKind::StaleDecay => {}
    }
    let mut prev_map: HashMap<String, &Value> = HashMap::new();
    for item in prev_items { prev_map.insert(item_key(item), item); }
    let mut new_map: HashMap<String, &Value> = HashMap::new();
    for item in new_items { new_map.insert(item_key(item), item); }

    // 只有 Default 写入的冲突路径才把同字段旧值消失 + 新值出现配对为 superseded。
    // Rollback/Rebuild 是显式的版本切换/重算，不是冲突解决，移除与新增分别标注其来源。
    let (removed_reason, added_reason) = match kind {
        PersonaWriteKind::Default | PersonaWriteKind::Aggregate => ("item_removed", "new_persona_item"),
        PersonaWriteKind::Rebuild => ("rebuild_item_removed", "rebuild_item_added"),
        PersonaWriteKind::Rollback { .. } => ("rollback_item_removed", "rollback_item_added"),
        PersonaWriteKind::Reset => ("reset_item_removed", "reset_item_added"),
        PersonaWriteKind::StaleDecay => ("stale_item_removed", "stale_item_added"),
    };

    // 记录本次变更中从有效变为 deprecated/消失的旧值，按字段供新增值判定 superseded。
    let mut deprecated_by_field: HashMap<String, Vec<String>> = HashMap::new();
    if matches!(kind, PersonaWriteKind::Default | PersonaWriteKind::Aggregate) {
        let mut seen_prev: HashSet<String> = HashSet::new();
        for old in prev_items {
            let key = item_key(old);
            if !seen_prev.insert(key.clone()) { continue; }
            let old_status = old.get("status").and_then(Value::as_str).unwrap_or("");
            if old_status == "deprecated" { continue; }
            let became_deprecated = match new_map.get(&key) {
                None => true,
                Some(new) => new.get("status").and_then(Value::as_str).unwrap_or("") == "deprecated",
            };
            if became_deprecated {
                let field = old.get("field").and_then(Value::as_str).unwrap_or("").to_string();
                deprecated_by_field.entry(field).or_default()
                    .push(old.get("value").and_then(Value::as_str).unwrap_or("").to_string());
            }
        }
    }

    let mut seen_prev: HashSet<String> = HashSet::new();
    for old in prev_items {
        let key = item_key(old);
        if !seen_prev.insert(key.clone()) { continue; }
        let field = old.get("field").and_then(Value::as_str).unwrap_or("");
        let old_status = old.get("status").and_then(Value::as_str).unwrap_or("");
        let old_value = old.get("value").cloned().unwrap_or(Value::Null);
        match new_map.get(&key) {
            None => {
                if old_status != "deprecated" {
                    changes.push(item_change(conn, cid, "deprecated", field, old_value, Value::Null, removed_reason, old));
                }
            }
            Some(new) => {
                let new_status = new.get("status").and_then(Value::as_str).unwrap_or("");
                let new_value = new.get("value").cloned().unwrap_or(Value::Null);
                if old_status != new_status {
                    if new_status == "deprecated" {
                        let reason = match kind {
                            PersonaWriteKind::Default | PersonaWriteKind::Aggregate => status_change_reason(old_status, new_status),
                            PersonaWriteKind::Rebuild | PersonaWriteKind::Rollback { .. } | PersonaWriteKind::Reset => removed_reason,
                            PersonaWriteKind::StaleDecay => "stale_expired",
                        };
                        changes.push(item_change(conn, cid, "deprecated", field, old_value, Value::Null, reason, old));
                    } else {
                        changes.push(item_change(conn, cid, "status_changed", field,
                            json!(old_status), json!(new_status), status_change_reason(old_status, new_status), new));
                    }
                } else if old_status != "deprecated" {
                    let old_ev = unique_strings(str_array(old.get("evidence_ids")));
                    let new_ev = unique_strings(str_array(new.get("evidence_ids")));
                    let old_conf = old.get("confidence").and_then(Value::as_f64).unwrap_or(0.0);
                    let new_conf = new.get("confidence").and_then(Value::as_f64).unwrap_or(0.0);
                    let old_origin = old.get("origin").and_then(Value::as_str).unwrap_or("");
                    let new_origin = new.get("origin").and_then(Value::as_str).unwrap_or("");
                    if old_value != new_value || old_ev != new_ev || (old_conf - new_conf).abs() > 1e-9 || old_origin != new_origin {
                        let reason = if matches!(kind, PersonaWriteKind::StaleDecay) && (old_conf - new_conf).abs() > 1e-9 { "stale_evidence" }
                            else if old_value != new_value { "value_display_updated" }
                            else if old_ev != new_ev { "evidence_merged_or_filtered" }
                            else if (old_conf - new_conf).abs() > 1e-9 { "confidence_updated" }
                            else { "origin_updated" };
                        changes.push(item_change(conn, cid, "updated", field, old_value, new_value, reason, new));
                    }
                }
            }
        }
    }

    let mut seen_new: HashSet<String> = HashSet::new();
    for new in new_items {
        let key = item_key(new);
        if !seen_new.insert(key.clone()) || prev_map.contains_key(&key) { continue; }
        let new_status = new.get("status").and_then(Value::as_str).unwrap_or("");
        if new_status == "deprecated" { continue; }
        let field = new.get("field").and_then(Value::as_str).unwrap_or("");
        let new_value = new.get("value").cloned().unwrap_or(Value::Null);
        let old_value = if matches!(kind, PersonaWriteKind::Default | PersonaWriteKind::Aggregate) {
            deprecated_by_field.get_mut(field).and_then(|values| {
                if values.is_empty() { None } else { Some(values.remove(0)) }
            })
        } else {
            None
        };
        if let Some(old_value) = old_value {
            changes.push(item_change(conn, cid, "superseded", field, json!(old_value), new_value,
                "conflict_superseded_by_higher_score", new));
        } else {
            changes.push(item_change(conn, cid, "added", field, Value::Null, new_value, added_reason, new));
        }
    }
    Ok(changes)
}

/// 写入一个新的人格 profile 版本（append-only）。
/// 参数用 `&Connection` 以便在调用方已持有的事务/保存点内执行（`&Transaction` 自动解引用兼容）；
/// 本函数不自行提交，事务边界由调用方控制。
pub(crate) fn write_persona_profile(tx: &Connection, cid: &str, items: &[Value]) -> Result<i64, ApiError> {
    write_persona_profile_with_kind(tx, cid, items, PersonaWriteKind::Default)
}

pub(crate) fn write_persona_profile_with_kind(tx: &Connection, cid: &str, items: &[Value], kind: PersonaWriteKind) -> Result<i64, ApiError> {
    let (_prev_pid, prev_version, prev_items) = latest_persona_items(tx, cid)?;
    let current: i64 = tx.query_row("SELECT COALESCE(MAX(version),0) FROM persona_profiles WHERE character_id=?", params![cid], |r| r.get(0))?;
    let version = current.max(prev_version) + 1;
    let pid = new_id("per"); let now = now_utc();
    // 写入前统一有效 norm 并去重：locked 行原样保留；非 locked 旧行规范化 stored norm；
    // 等价写法先按有效 norm 合并，避免 UNIQUE 冲突与误标冲突替代。
    let prepared_items = prepare_persona_items_for_write(items);
    let fields: std::collections::HashSet<&str> = prepared_items.iter().filter_map(|i| i.get("field").and_then(Value::as_str)).collect();
    let changes = build_persona_changes(tx, cid, version, prev_version, &prev_items, &prepared_items, kind)?;
    let pj = json!({
        "version": version, "generated_at": now, "write_kind": kind.as_str(),
        "summary": format!("共 {} 条人格条目，覆盖 {} 类", prepared_items.len(), fields.len()),
        "changes": changes,
    });
    tx.execute("INSERT INTO persona_profiles(id,character_id,version,profile_json,created_at) VALUES(?,?,?,?,?)", params![pid, cid, version, pj.to_string(), now])?;
    {
        let mut stmt = tx.prepare("INSERT INTO persona_items(id,character_id,profile_id,field,value,value_normalized,status,confidence,evidence_ids,created_at,origin) VALUES(?,?,?,?,?,?,?,?,?,?,?)")?;
        for item in &prepared_items {
            stmt.execute(params![new_id("pet"), cid, pid, item["field"].as_str().unwrap_or(""), item["value"].as_str().unwrap_or(""), item["value_normalized"].as_str().unwrap_or(""),
                item["status"].as_str().unwrap_or("inferred"), item["confidence"].as_f64().unwrap_or(0.5),
                item.get("evidence_ids").cloned().unwrap_or_else(|| json!([])).to_string(), now, item["origin"].as_str().unwrap_or("observed")])?;
        }
    }
    Ok(version)
}

pub(crate) fn latest_persona_items(conn: &Connection, cid: &str) -> Result<(Option<String>, i64, Vec<Value>), ApiError> {
    let profile = conn.query_row("SELECT id, version FROM persona_profiles WHERE character_id=? ORDER BY version DESC LIMIT 1", params![cid], |r| Ok((r.get::<_,String>(0)?, r.get::<_,i64>(1)?))).optional()?;
    let Some((pid, ver)) = profile else { return Ok((None, 0, Vec::new())); };
    let mut stmt = conn.prepare("SELECT id,field,value,value_normalized,status,confidence,evidence_ids,origin FROM persona_items WHERE profile_id=? ORDER BY field ASC, id ASC")?;
    let rows = stmt.query_map(params![pid], |r| {
        let ev: String = r.get(6)?;
        Ok(json!({"id": r.get::<_,String>(0)?, "field": r.get::<_,String>(1)?, "value": r.get::<_,String>(2)?, "value_normalized": r.get::<_,String>(3)?,
            "status": r.get::<_,String>(4)?, "confidence": r.get::<_,f64>(5)?, "evidence_ids": serde_json::from_str::<Value>(&ev).unwrap_or_else(|_| json!([])), "origin": r.get::<_,String>(7)?}))
    })?.collect::<Result<Vec<_>, _>>()?;
    Ok((Some(pid), ver, rows))
}

fn list_persona_profiles_view(conn: &Connection, cid: &str, limit: i64, cursor: Option<i64>) -> Result<Value, ApiError> {
    require_character_exists(conn, cid)?;
    let mut sql = String::from("SELECT p.id, p.version, p.created_at, (SELECT COUNT(*) FROM persona_items i WHERE i.profile_id=p.id) AS item_count, p.profile_json FROM persona_profiles p WHERE p.character_id=?");
    let mut p: Vec<SqlValue> = vec![SqlValue::Text(cid.to_string())];
    if let Some(c) = cursor { sql.push_str(" AND p.version < ?"); p.push(SqlValue::Integer(c)); }
    sql.push_str(" ORDER BY p.version DESC LIMIT ?"); p.push(SqlValue::Integer(limit + 1));
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(p.iter()), |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?, r.get::<_, String>(4)?))
    })?.collect::<Result<Vec<_>, _>>()?;
    let has_more = rows.len() as i64 > limit;
    let page: Vec<Value> = rows.into_iter().take(limit as usize).map(|(id, version, created_at, item_count, profile_json)| {
        let change_count = profile_changes_raw(&profile_json).len() as i64;
        json!({"id": id, "version": version, "created_at": created_at, "item_count": item_count, "change_count": change_count})
    }).collect();
    let next_cursor = if has_more { page.last().and_then(|v| v.get("version")).map(|v| v.to_string()) } else { None };
    Ok(json!({"items": page, "next_cursor": next_cursor}))
}

pub async fn list_persona_profiles(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Query(q): Query<HashMap<String, String>>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let limit = q.get("limit").and_then(|v| v.parse::<i64>().ok()).filter(|v| (1..=200).contains(v)).unwrap_or(50);
    let cursor = q.get("cursor").and_then(|v| v.parse::<i64>().ok());
    let value = db_task(&state, move |conn| list_persona_profiles_view(&conn, &cid, limit, cursor)).await?;
    Ok(Json(value))
}

fn persona_profile_items(conn: &Connection, pid: &str) -> Result<Vec<Value>, ApiError> {
    let mut stmt = conn.prepare("SELECT id,field,value,value_normalized,status,confidence,evidence_ids,origin FROM persona_items WHERE profile_id=? ORDER BY field ASC, id ASC")?;
    let items = stmt.query_map(params![pid], |r| {
        let ev: String = r.get(6)?;
        Ok(json!({"id": r.get::<_,String>(0)?, "field": r.get::<_,String>(1)?, "value": r.get::<_,String>(2)?, "value_normalized": r.get::<_,String>(3)?,
            "status": r.get::<_,String>(4)?, "confidence": r.get::<_,f64>(5)?, "evidence_ids": serde_json::from_str::<Value>(&ev).unwrap_or_else(|_| json!([])), "origin": r.get::<_,String>(7)?}))
    })?.collect::<Result<Vec<_>, _>>()?;
    Ok(items)
}

fn get_persona_profile_view(conn: &Connection, pid: &str) -> Result<Value, ApiError> {
    let (cid, ver, created, profile_json): (String, i64, String, String) = conn.query_row(
        "SELECT character_id, version, created_at, profile_json FROM persona_profiles WHERE id=?",
        params![pid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    ).optional()?.ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "profile_not_found", "Persona profile not found"))?;
    let items = persona_profile_items(conn, pid)?;
    let raw_changes = profile_changes_raw(&profile_json);
    let change_count = raw_changes.len();
    let changes = changes_with_evidence(conn, &cid, &raw_changes);
    Ok(json!({"character_id": cid, "profile_id": pid, "version": ver, "items": items, "created_at": created, "changes": changes, "change_count": change_count}))
}

pub async fn get_persona_profile(State(state): State<AppState>, headers: HeaderMap, AxumPath(pid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| get_persona_profile_view(&conn, &pid)).await?;
    Ok(Json(value))
}

pub async fn rebuild_persona(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |mut conn| {
        require_character_exists(&conn, &cid)?;
        let _persona_guard = PERSONA_WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let (_pid, version, current) = latest_persona_items(&tx, &cid)?;
        let mut changed_items = Vec::new();
        for mut item in current.clone() {
            // locked 锚点不参与自动重算、降级或替代。
            if item["status"].as_str() == Some("locked") { changed_items.push(item); continue; }
            let ev = unique_strings(str_array(item.get("evidence_ids")));
            let mut valid = Vec::new();
            for mid in ev {
                let st: Option<String> = tx.query_row("SELECT status FROM memories WHERE id=? AND character_id=?", params![mid, cid], |r| r.get(0)).optional()?;
                if let Some(status) = st { if status != "deprecated" { valid.push(mid); } }
            }
            if valid.is_empty() && item["origin"].as_str() == Some("seed") { changed_items.push(item); continue; }
            item["evidence_ids"] = json!(valid.clone());
            if !valid.is_empty() {
                let metas = crate::extraction::load_evidence_metas(&tx, &cid, &valid);
                let stable = crate::extraction::evidence_is_stable(&valid, &metas);
                item["status"] = json!(if stable { "observed" } else { "inferred" });
                let conf = (0.4 + 0.15 * (valid.len().min(4) as f64)).min(0.95);
                item["confidence"] = json!(item["confidence"].as_f64().unwrap_or(0.0).max(conf));
            } else { item["status"] = json!("deprecated"); }
            changed_items.push(item);
        }
        let sig = |items: &[Value]| { let mut s: Vec<String> = items.iter().map(|i| format!("{}|{}|{}|{}|{:.6}|{}", i["field"], effective_persona_norm(i), i["status"], i["origin"], i["confidence"].as_f64().unwrap_or(0.0), i.get("evidence_ids").cloned().unwrap_or_else(|| json!([])))).collect(); s.sort(); s };
        let changed = sig(&changed_items) != sig(&current);
        let mut new_ver = version;
        if changed { new_ver = write_persona_profile_with_kind(&tx, &cid, &changed_items, PersonaWriteKind::Rebuild)?; }
        tx.commit()?;
        Ok(json!({"version": new_ver, "changed": changed, "items_total": changed_items.len()}))
    }).await?;
    Ok(Json(value))
}

fn rollback_persona_in_tx(tx: &rusqlite::Transaction<'_>, cid: &str, target_ver: i64) -> Result<(i64, usize), ApiError> {
    let target: Option<(String,)> = tx.query_row("SELECT id FROM persona_profiles WHERE character_id=? AND version=?", params![cid, target_ver], |r| Ok((r.get(0)?,))).optional()?;
    let Some((target_pid,)) = target else { return Err(ApiError::new(StatusCode::NOT_FOUND, "profile_not_found", "Persona profile not found")); };
    let mut stmt = tx.prepare("SELECT field,value,value_normalized,status,confidence,evidence_ids,origin FROM persona_items WHERE profile_id=? ORDER BY field ASC, id ASC")?;
    let items = stmt.query_map(params![target_pid], |r| { let ev: String = r.get(5)?; Ok(json!({"field": r.get::<_,String>(0)?, "value": r.get::<_,String>(1)?, "value_normalized": r.get::<_,String>(2)?, "status": r.get::<_,String>(3)?, "confidence": r.get::<_,f64>(4)?, "evidence_ids": serde_json::from_str::<Value>(&ev).unwrap_or_else(|_| json!([])), "origin": r.get::<_,String>(6)?})) })?.collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let ver = write_persona_profile_with_kind(tx, cid, &items, PersonaWriteKind::Rollback { target_version: target_ver })?;
    Ok((ver, items.len()))
}

pub async fn rollback_persona(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let target_ver = body.get("version").and_then(Value::as_i64).ok_or_else(|| ApiError::validation("version is required"))?;
    let value = db_task(&state, move |mut conn| {
        require_character_exists(&conn, &cid)?;
        let _persona_guard = PERSONA_WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let (ver, total) = rollback_persona_in_tx(&tx, &cid, target_ver)?;
        tx.commit()?;
        Ok(json!({"version": ver, "changed": true, "items_total": total}))
    }).await?;
    Ok(Json(value))
}

fn str_array(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use std::path::PathBuf;
    use std::sync::Arc;

    struct TempDb { dir: PathBuf, path: PathBuf }
    impl TempDb {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("roleplay_compat_test_{}", crate::random_hex(8)));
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

    fn seed_character(conn: &Connection, cid: &str) {
        conn.execute("INSERT INTO characters(id,name,seed_json) VALUES(?,?,?)", params![cid, "测试角色", "{}"]).unwrap();
    }

    fn insert_memory(conn: &Connection, id: &str, status: &str, confidence: f64, created_at: &str, turns: &[&str]) {
        conn.execute(
            "INSERT INTO memories(id,character_id,type,content,keywords,aliases,evidence,confidence,status,importance,source_turns,created_at,updated_at,perspective) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            params![id, "c1", "cognition", format!("证据内容-{id}"), "[\"依据\",\"记忆\"]", "[]", "原话", confidence, status, 0.5,
                json!(turns).to_string(), created_at, created_at, "fact"],
        ).unwrap();
    }

    fn persona_item(field: &str, value: &str, status: &str, confidence: f64, evidence_ids: &[&str]) -> Value {
        json!({"field": field, "value": value, "value_normalized": value, "status": status,
            "confidence": confidence, "evidence_ids": evidence_ids, "origin": "observed"})
    }

    fn write_items(conn: &mut Connection, items: &[Value]) -> i64 {
        let tx = conn.transaction().unwrap();
        let version = write_persona_profile(&tx, "c1", items).unwrap();
        tx.commit().unwrap();
        version
    }

    fn profile_json(conn: &Connection, version: i64) -> Value {
        let raw: String = conn.query_row(
            "SELECT profile_json FROM persona_profiles WHERE character_id='c1' AND version=?",
            params![version], |r| r.get(0),
        ).unwrap();
        serde_json::from_str(&raw).unwrap()
    }

    #[test]
    fn profile_changes_record_old_new_reason_evidence_and_turns() {
        let db = TempDb::new();
        let mut conn = db.conn();
        seed_character(&conn, "c1");
        insert_memory(&conn, "old1", "inferred", 0.5, "2026-01-01T00:00:00.000Z", &["old_turn"]);
        // observed 记忆受触发器约束，每条都必须跨 ≥2 个不同轮次；两条证据共享 new_turn_2 以覆盖轮次去重。
        insert_memory(&conn, "new1", "observed", 0.9, "2026-01-05T00:00:00.000Z", &["new_turn_1", "new_turn_2"]);
        insert_memory(&conn, "new2", "observed", 0.9, "2026-02-05T00:00:00.000Z", &["new_turn_2", "new_turn_3"]);

        let old_item = persona_item("traits", "胆小", "inferred", 0.5, &["old1"]);
        assert_eq!(write_items(&mut conn, &[old_item.clone()]), 1);
        let legacy_changes = profile_json(&conn, 1)["changes"].as_array().unwrap().clone();
        assert_eq!(legacy_changes.len(), 1);
        assert_eq!(legacy_changes[0]["kind"].as_str(), Some("added"));

        let mut deprecated_item = old_item;
        deprecated_item["status"] = json!("deprecated");
        let new_item = persona_item("traits", "勇敢", "observed", 0.9, &["new1", "new2", "missing_mem"]);
        assert_eq!(write_items(&mut conn, &[deprecated_item, new_item]), 2);

        let changes = profile_json(&conn, 2)["changes"].as_array().unwrap().clone();
        let superseded = changes.iter().find(|c| c["kind"].as_str() == Some("superseded")).expect("superseded change");
        assert_eq!(superseded["field"].as_str(), Some("traits"));
        assert_eq!(superseded["old_value"].as_str(), Some("胆小"));
        assert_eq!(superseded["new_value"].as_str(), Some("勇敢"));
        assert!(!superseded["reason"].as_str().unwrap_or("").is_empty());
        assert_eq!(superseded["evidence_memory_ids"], json!(["new1", "new2", "missing_mem"]));
        assert_eq!(superseded["source_turn_ids"], json!(["new_turn_1", "new_turn_2", "new_turn_3"]));
        let deprecated = changes.iter().find(|c| c["kind"].as_str() == Some("deprecated")).expect("deprecated change");
        assert_eq!(deprecated["old_value"].as_str(), Some("胆小"));
        assert!(deprecated["new_value"].is_null());
        assert!(!deprecated["reason"].as_str().unwrap_or("").is_empty());
        assert_eq!(deprecated["evidence_memory_ids"], json!(["old1"]));
        assert_eq!(deprecated["source_turn_ids"], json!(["old_turn"]));

        let pid: String = conn.query_row("SELECT id FROM persona_profiles WHERE character_id='c1' AND version=2", [], |r| r.get(0)).unwrap();
        let api = get_persona_profile_view(&conn, &pid).unwrap();
        assert_eq!(api["profile_id"].as_str(), Some(pid.as_str()));
        assert_eq!(api["version"].as_i64(), Some(2));
        let api_changes = api["changes"].as_array().unwrap();
        let api_superseded = api_changes.iter().find(|c| c["kind"].as_str() == Some("superseded")).unwrap();
        let evidence = api_superseded["evidence"].as_array().unwrap();
        assert_eq!(evidence.len(), 3);
        assert_eq!(evidence[0]["memory_id"].as_str(), Some("new1"));
        assert_eq!(evidence[0]["content"].as_str(), Some("证据内容-new1"));
        assert_eq!(evidence[0]["status"].as_str(), Some("observed"));
        assert_eq!(evidence[0]["source_turns"], json!(["new_turn_1", "new_turn_2"]));
        let missing = evidence.iter().find(|e| e["memory_id"].as_str() == Some("missing_mem")).unwrap();
        assert_eq!(missing["content"].as_str(), Some(""));
        assert_eq!(missing["source_turns"], json!([]));
        assert_eq!(missing["status"].as_str(), Some("missing"));
    }

    #[test]
    fn profile_list_change_count_and_legacy_profile_json_compat() {
        let db = TempDb::new();
        let mut conn = db.conn();
        seed_character(&conn, "c1");
        // observed 记忆必须自带 ≥2 个不同轮次，才能通过 schema 触发器。
        insert_memory(&conn, "m1", "observed", 0.8, "2026-01-01T00:00:00.000Z", &["t1", "t1b"]);
        insert_memory(&conn, "m2", "observed", 0.8, "2026-02-01T00:00:00.000Z", &["t2", "t2b"]);
        // 模拟旧库直接写入的 profile_json：没有 changes 字段。
        conn.execute(
            "INSERT INTO persona_profiles(id,character_id,version,profile_json,created_at) VALUES(?,?,?,?,?)",
            params!["per_legacy", "c1", 1i64, r#"{"version":1,"generated_at":"2026-01-01T00:00:00.000Z","summary":"旧摘要"}"#, "2026-01-01T00:00:00.000Z"],
        ).unwrap();
        conn.execute(
            "INSERT INTO persona_items(id,character_id,profile_id,field,value,value_normalized,status,confidence,evidence_ids,created_at,origin) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
            params!["pet_legacy", "c1", "per_legacy", "traits", "温柔", "温柔", "observed", 0.8, "[\"m1\"]", "2026-01-01T00:00:00.000Z", "observed"],
        ).unwrap();

        let legacy_api = get_persona_profile_view(&conn, "per_legacy").unwrap();
        assert_eq!(legacy_api["changes"], json!([]));
        assert_eq!(legacy_api["items"].as_array().unwrap().len(), 1);
        let before = list_persona_profiles_view(&conn, "c1", 50, None).unwrap();
        assert_eq!(before["items"][0]["version"].as_i64(), Some(1));
        assert_eq!(before["items"][0]["item_count"].as_i64(), Some(1));
        assert_eq!(before["items"][0]["change_count"].as_i64(), Some(0));

        let v2 = write_items(&mut conn, &[persona_item("traits", "冷静", "observed", 0.9, &["m1", "m2"])]);
        assert_eq!(v2, 2);
        let after = list_persona_profiles_view(&conn, "c1", 50, None).unwrap();
        let items = after["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["version"].as_i64(), Some(2));
        assert!(items[0]["change_count"].as_i64().unwrap() >= 1);
        assert_eq!(items[0]["item_count"].as_i64(), Some(1));
        assert_eq!(items[1]["version"].as_i64(), Some(1));
        assert_eq!(items[1]["change_count"].as_i64(), Some(0));

        let current = get_character_persona_view(&conn, "c1").unwrap();
        assert_eq!(current["character_id"].as_str(), Some("c1"));
        assert_eq!(current["profile_id"].as_str(), Some(items[0]["id"].as_str().unwrap()));
        assert_eq!(current["version"].as_i64(), Some(2));
        assert_eq!(current["items"].as_array().unwrap().len(), 1);
        assert!(current["changes"].as_array().map(|a| !a.is_empty()).unwrap_or(false));
        // 旧版本仍然完整保留，没有被覆盖或删除。
        let old_row: i64 = conn.query_row("SELECT COUNT(*) FROM persona_profiles WHERE id='per_legacy'", [], |r| r.get(0)).unwrap();
        assert_eq!(old_row, 1);
    }

    #[test]
    fn rollback_keeps_history_and_records_rolled_back() {
        let db = TempDb::new();
        let mut conn = db.conn();
        seed_character(&conn, "c1");
        // observed 记忆必须自带 ≥2 个不同轮次，才能通过 schema 触发器。
        insert_memory(&conn, "m1", "observed", 0.8, "2026-01-01T00:00:00.000Z", &["t1", "t1b"]);
        insert_memory(&conn, "m2", "observed", 0.8, "2026-02-01T00:00:00.000Z", &["t2", "t2b"]);
        assert_eq!(write_items(&mut conn, &[persona_item("traits", "温柔", "observed", 0.9, &["m1", "m2"])]), 1);
        assert_eq!(write_items(&mut conn, &[persona_item("traits", "冷静", "observed", 0.9, &["m1", "m2"])]), 2);

        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).unwrap();
        let (new_ver, total) = rollback_persona_in_tx(&tx, "c1", 1).unwrap();
        tx.commit().unwrap();
        assert_eq!(new_ver, 3);
        assert_eq!(total, 1);

        let count: i64 = conn.query_row("SELECT COUNT(*) FROM persona_profiles WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 3);
        let v2_exists: i64 = conn.query_row("SELECT COUNT(*) FROM persona_profiles WHERE character_id='c1' AND version=2", [], |r| r.get(0)).unwrap();
        assert_eq!(v2_exists, 1);
        let v2_value: String = conn.query_row(
            "SELECT i.value FROM persona_items i JOIN persona_profiles p ON p.id=i.profile_id WHERE p.character_id='c1' AND p.version=2",
            [], |r| r.get(0),
        ).unwrap();
        assert_eq!(v2_value, "冷静");
        let latest = get_character_persona_view(&conn, "c1").unwrap();
        assert_eq!(latest["version"].as_i64(), Some(3));
        assert_eq!(latest["items"][0]["value"].as_str(), Some("温柔"));
        let changes = profile_json(&conn, 3)["changes"].as_array().unwrap().clone();
        let rolled = changes.iter().find(|c| c["kind"].as_str() == Some("rolled_back")).expect("rolled_back change");
        assert_eq!(rolled["field"].as_str(), Some("*"));
        assert_eq!(rolled["old_value"].as_str(), Some("v2"));
        assert_eq!(rolled["new_value"].as_str(), Some("v1"));
        assert!(rolled["reason"].as_str().unwrap_or("").contains("rollback"));
        assert_eq!(changes.iter().filter(|c| c["kind"].as_str() == Some("rolled_back")).count(), 1);
        // 回滚是显式版本切换，不得把旧值消失和新值出现误标为冲突替代。
        assert!(!changes.iter().any(|c| c["reason"].as_str() == Some("conflict_superseded_by_higher_score")));
        assert!(!changes.iter().any(|c| c["kind"].as_str() == Some("superseded")));
        let added = changes.iter().find(|c| c["kind"].as_str() == Some("added") && c["new_value"].as_str() == Some("温柔"))
            .expect("rollback added change");
        assert_eq!(added["reason"].as_str(), Some("rollback_item_added"));
        let removed = changes.iter().find(|c| c["kind"].as_str() == Some("deprecated") && c["old_value"].as_str() == Some("冷静"))
            .expect("rollback deprecated change");
        assert_eq!(removed["reason"].as_str(), Some("rollback_item_removed"));
    }

    #[tokio::test]
    async fn rebuild_keeps_locked_anchor_intact_and_records_rebuilt_changes() {
        let db = TempDb::new();
        let mut conn = db.conn();
        seed_character(&conn, "c1");
        // observed 记忆必须自带 ≥2 个不同轮次，才能通过 schema 触发器。
        insert_memory(&conn, "m1", "observed", 0.8, "2026-01-01T00:00:00.000Z", &["t1", "t1b"]);
        insert_memory(&conn, "m2", "observed", 0.8, "2026-02-01T00:00:00.000Z", &["t2", "t2b"]);
        let items = vec![
            json!({"field":"traits","value":"冷静","value_normalized":"冷静","status":"locked","confidence":0.6,"evidence_ids":["m1"],"origin":"seed"}),
            json!({"field":"habits","value":"喝茶","value_normalized":"喝茶","status":"observed","confidence":0.5,"evidence_ids":["m1"],"origin":"observed"}),
        ];
        assert_eq!(write_items(&mut conn, &items), 1);
        drop(conn);

        let state = db.state();
        let headers = auth_headers(&state);
        let Json(result) = rebuild_persona(State(state.clone()), headers.clone(), AxumPath("c1".into())).await.unwrap();
        assert_eq!(result["changed"].as_bool(), Some(true));
        assert_eq!(result["version"].as_i64(), Some(2));

        let conn = db.conn();
        let (_pid, version, current) = latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(version, 2);
        let locked = current.iter().find(|i| i["value"].as_str() == Some("冷静")).unwrap();
        // rebuild 路径必须保护 locked：状态、置信度、证据、值全部不变。
        assert_eq!(locked["status"].as_str(), Some("locked"));
        assert_eq!(locked["confidence"].as_f64(), Some(0.6));
        assert_eq!(locked["evidence_ids"], json!(["m1"]));
        assert_eq!(locked["value_normalized"].as_str(), Some("冷静"));
        let tea = current.iter().find(|i| i["value"].as_str() == Some("喝茶")).unwrap();
        assert_eq!(tea["status"].as_str(), Some("inferred"), "仅 1 条记忆不能靠 rebuild 稳定为 observed");

        let changes = profile_json(&conn, 2)["changes"].as_array().unwrap().clone();
        let rebuilt = changes.iter().find(|c| c["kind"].as_str() == Some("rebuilt")).expect("rebuilt change");
        assert_eq!(rebuilt["field"].as_str(), Some("*"));
        assert_eq!(rebuilt["old_value"].as_str(), Some("v1"));
        assert_eq!(rebuilt["new_value"].as_str(), Some("v2"));
        assert_eq!(rebuilt["reason"].as_str(), Some("persona_rebuild"));
        assert!(changes.iter().any(|c| c["kind"].as_str() == Some("status_changed") && c["field"].as_str() == Some("habits")));
        assert!(!changes.iter().any(|c| c["reason"].as_str() == Some("conflict_superseded_by_higher_score")), "rebuild 不是冲突配对");
        assert!(!changes.iter().any(|c| c["kind"].as_str() == Some("superseded")));

        // 旧版本完整保留。
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM persona_profiles WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 2);
        let old_locked_v1: String = conn.query_row(
            "SELECT i.status FROM persona_items i JOIN persona_profiles p ON p.id=i.profile_id WHERE p.character_id='c1' AND p.version=1 AND i.value='冷静'",
            [], |r| r.get(0),
        ).unwrap();
        assert_eq!(old_locked_v1, "locked");
    }

    #[test]
    fn persona_normalize_shared_handles_nfkc_whitespace_case_and_synonyms() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("config/persona_synonyms.json");
        let synonyms = load_persona_synonyms_from(&path);
        assert_eq!(synonyms.get("慎重").map(String::as_str), Some("谨慎"));
        assert_eq!(persona_normalize_with_synonyms("  慎重 ", &synonyms), "谨慎");
        assert_eq!(persona_normalize_with_synonyms("谨慎", &synonyms), "谨慎");
        assert_eq!(persona_normalize_with_synonyms("　ＡＢＣ　　　ＤＥＦ　", &synonyms), "abc def");
        assert_eq!(persona_normalize_with_synonyms("Kind", &synonyms), "kind");
        assert_eq!(persona_normalize_with_synonyms("ｋｉｎｄ", &synonyms), "kind");
        assert_eq!(persona_normalize_with_synonyms("  ", &synonyms), "");
        // 共享默认入口与训练/重置/初始去重使用同一口径（同义词按 crate 配置加载）。
        assert_eq!(persona_normalize("  慎重 "), "谨慎");
        assert_eq!(persona_normalize("谨慎"), "谨慎");
        assert_eq!(persona_normalize("  ＫＩＮＤ  "), "kind");
    }

    #[test]
    fn dedupe_seed_items_prefers_exact_anchor_then_norm_anchor() {
        let items = vec![
            ("traits".to_string(), "Kind".to_string()),
            ("traits".to_string(), "kind".to_string()),
            ("traits".to_string(), "ＫＩＮＤ".to_string()),
            ("traits".to_string(), "慎重".to_string()),
            ("traits".to_string(), "谨慎".to_string()),
            ("habits".to_string(), "喝茶".to_string()),
        ];
        let deduped = dedupe_seed_items_with_anchors(&items, &["kind".to_string()]);
        assert_eq!(deduped.len(), 3);
        let kind = deduped.iter().find(|row| row.0.as_str() == "traits" && row.2.as_str() == "kind").unwrap();
        assert_eq!(kind.1.as_str(), "kind", "原值精确命中 anchors 的项应胜出");
        assert!(kind.3, "锚点碰撞项保持 locked");
        let cautious = deduped.iter().find(|row| row.0.as_str() == "traits" && row.2.as_str() == "谨慎").unwrap();
        assert_eq!(cautious.1.as_str(), "慎重");
        // anchors 只有最终 norm 相同（全角/大小写不同）时，也锁定规范项。
        let norm_only = dedupe_seed_items_with_anchors(&items[..1], &["ＫＩＮＤ".to_string()]);
        assert_eq!(norm_only.len(), 1);
        assert!(norm_only[0].3);
    }

    #[test]
    fn legacy_stored_norm_is_compared_by_effective_norm_without_false_changes() {
        let db = TempDb::new();
        let mut conn = db.conn();
        seed_character(&conn, "c1");
        // observed 记忆必须自带 ≥2 个不同轮次且置信度 ≥ 0.8，才能通过 schema 触发器。
        insert_memory(&conn, "m1", "observed", 0.8, "2026-01-01T00:00:00.000Z", &["t1", "t1b"]);
        conn.execute(
            "INSERT INTO persona_profiles(id,character_id,version,profile_json,created_at) VALUES(?,?,?,?,?)",
            params!["per_legacy_norm", "c1", 1i64, r#"{"version":1,"generated_at":"2026-01-01T00:00:00.000Z","summary":"旧库"}"#, "2026-01-01T00:00:00.000Z"],
        ).unwrap();
        for (id, value, norm) in [("pet_old_cautious", "慎重", "慎重"), ("pet_old_kind", "Kind", "Kind")] {
            conn.execute(
                "INSERT INTO persona_items(id,character_id,profile_id,field,value,value_normalized,status,confidence,evidence_ids,created_at,origin) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
                params![id, "c1", "per_legacy_norm", "traits", value, norm, "observed", 0.8, "[\"m1\"]", "2026-01-01T00:00:00.000Z", "observed"],
            ).unwrap();
        }
        let (_pid, _ver, legacy_items) = latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(legacy_items.len(), 2);
        assert!(legacy_items.iter().any(|i| effective_persona_norm(i) == "谨慎"));
        assert!(legacy_items.iter().any(|i| effective_persona_norm(i) == "kind"));
        // 旧库历史 profile 的只读视图兼容：仍返回原 stored norm，不在读取时改写历史。
        let legacy_view = get_persona_profile_view(&conn, "per_legacy_norm").unwrap();
        assert_eq!(legacy_view["items"].as_array().unwrap().len(), 2);
        assert_eq!(legacy_view["changes"], json!([]));
        assert!(legacy_view["items"].as_array().unwrap().iter().any(|i| i["value_normalized"].as_str() == Some("慎重")));
        assert!(legacy_view["items"].as_array().unwrap().iter().any(|i| i["value_normalized"].as_str() == Some("Kind")));

        // 原样写回旧库条目：只规范化非 locked 的 stored norm，不产生移除/新增/冲突替代。
        assert_eq!(write_items(&mut conn, &legacy_items), 2);
        let (_pid2, _ver2, normalized) = latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(normalized.len(), 2, "有效 norm 等价的旧条目不得重复");
        let cautious = normalized.iter().find(|i| i["value"].as_str() == Some("慎重")).unwrap();
        assert_eq!(cautious["value_normalized"].as_str(), Some("谨慎"));
        let kind = normalized.iter().find(|i| i["value"].as_str() == Some("Kind")).unwrap();
        assert_eq!(kind["value_normalized"].as_str(), Some("kind"));
        let changes = profile_json(&conn, 2)["changes"].as_array().unwrap().clone();
        assert!(!changes.iter().any(|c| matches!(c["kind"].as_str(), Some("added" | "deprecated" | "superseded"))));
        assert!(!changes.iter().any(|c| c["reason"].as_str() == Some("conflict_superseded_by_higher_score")));

        // 仅显示值从旧写法变为新写法（慎重→谨慎、Kind→kind）：同值更新，不是移除+新增/冲突。
        let mut display_updated = normalized.clone();
        for item in &mut display_updated {
            if item["value"].as_str() == Some("慎重") { item["value"] = json!("谨慎"); item["value_normalized"] = json!("谨慎"); }
            if item["value"].as_str() == Some("Kind") { item["value"] = json!("kind"); item["value_normalized"] = json!("kind"); }
        }
        assert_eq!(write_items(&mut conn, &display_updated), 3);
        let (_pid3, _ver3, after) = latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(after.len(), 2, "慎重/谨慎、Kind/kind 不得生成重复条目");
        assert_eq!(after.iter().filter(|i| effective_persona_norm(i) == "谨慎").count(), 1);
        assert_eq!(after.iter().filter(|i| effective_persona_norm(i) == "kind").count(), 1);
        let changes = profile_json(&conn, 3)["changes"].as_array().unwrap().clone();
        assert!(!changes.iter().any(|c| matches!(c["kind"].as_str(), Some("added" | "deprecated" | "superseded"))));
        assert!(!changes.iter().any(|c| c["reason"].as_str() == Some("conflict_superseded_by_higher_score")));
        assert!(changes.iter().any(|c| c["reason"].as_str() == Some("value_display_updated")));
        // 旧库历史 profile 保持原样，没有被改写。
        let old_count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM persona_items WHERE profile_id='per_legacy_norm' AND value_normalized IN ('慎重','Kind')", [], |r| r.get(0),
        ).unwrap();
        assert_eq!(old_count, 2);
    }

    #[test]
    fn legacy_locked_stored_norm_is_kept_and_wins_dedupe_against_equivalent_item() {
        let db = TempDb::new();
        let mut conn = db.conn();
        seed_character(&conn, "c1");
        insert_memory(&conn, "m1", "locked", 0.8, "2026-01-01T00:00:00.000Z", &["t1"]);
        insert_memory(&conn, "m2", "observed", 0.8, "2026-02-01T00:00:00.000Z", &["t2", "t2b"]);
        conn.execute(
            "INSERT INTO persona_profiles(id,character_id,version,profile_json,created_at) VALUES(?,?,?,?,?)",
            params!["per_legacy_locked", "c1", 1i64, r#"{"version":1,"generated_at":"2026-01-01T00:00:00.000Z","summary":"旧库"}"#, "2026-01-01T00:00:00.000Z"],
        ).unwrap();
        // 旧库允许两条 stored norm 不同的等价写法同时存在：locked "慎重"（旧 stored）与 observed "谨慎"。
        conn.execute(
            "INSERT INTO persona_items(id,character_id,profile_id,field,value,value_normalized,status,confidence,evidence_ids,created_at,origin) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
            params!["pet_a_locked", "c1", "per_legacy_locked", "traits", "慎重", "慎重", "locked", 0.7, "[\"m1\"]", "2026-01-01T00:00:00.000Z", "seed"],
        ).unwrap();
        conn.execute(
            "INSERT INTO persona_items(id,character_id,profile_id,field,value,value_normalized,status,confidence,evidence_ids,created_at,origin) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
            params!["pet_b_observed", "c1", "per_legacy_locked", "traits", "谨慎", "谨慎", "observed", 0.9, "[\"m2\"]", "2026-01-01T00:00:00.000Z", "observed"],
        ).unwrap();
        let (_pid, _ver, legacy_items) = latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(legacy_items.len(), 2);

        assert_eq!(write_items(&mut conn, &legacy_items), 2);
        let (_pid2, _ver2, after) = latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(after.len(), 1, "有效 norm 等价项去重为一条，且不触发 UNIQUE 冲突");
        let kept = &after[0];
        assert_eq!(kept["status"].as_str(), Some("locked"));
        assert_eq!(kept["value"].as_str(), Some("慎重"));
        assert_eq!(kept["value_normalized"].as_str(), Some("慎重"), "locked stored 列只读，保持旧库原样");
        assert_eq!(kept["confidence"].as_f64(), Some(0.7), "非 locked 的置信度/证据不得并入 locked");
        assert_eq!(kept["evidence_ids"], json!(["m1"]));
        let changes = profile_json(&conn, 2)["changes"].as_array().unwrap().clone();
        assert!(!changes.iter().any(|c| matches!(c["kind"].as_str(), Some("added" | "deprecated" | "superseded"))));
        assert!(!changes.iter().any(|c| c["reason"].as_str() == Some("conflict_superseded_by_higher_score")));
        let old_rows: i64 = conn.query_row("SELECT COUNT(*) FROM persona_items WHERE profile_id='per_legacy_locked'", [], |r| r.get(0)).unwrap();
        assert_eq!(old_rows, 2, "旧版本历史保留两条原记录");
    }

    // ---- 词库统一整理规则（分号/换行、去空、去重、按完整词截断到 400 字符） ----

    #[test]
    fn normalize_lexicon_supports_semicolon_and_chinese_semicolon() {
        assert_eq!(normalize_lexicon("词一;词二；词三"), "词一；词二；词三");
        assert_eq!(normalize_lexicon("  词一 ;  词二； 词三  "), "词一；词二；词三");
    }

    #[test]
    fn normalize_lexicon_mixes_newlines_and_semicolons() {
        let raw = "词一\r\n词二；词三;词四\n词五";
        assert_eq!(normalize_lexicon(raw), "词一；词二；词三；词四；词五");
    }

    #[test]
    fn normalize_lexicon_empty_and_separator_only_inputs_become_empty() {
        assert_eq!(normalize_lexicon(""), "");
        assert_eq!(normalize_lexicon("   "), "");
        assert_eq!(normalize_lexicon(";；;；\n\r\n ; "), "");
    }

    #[test]
    fn normalize_lexicon_dedups_keeping_first_occurrence_order() {
        assert_eq!(normalize_lexicon("词二;词一;词二；词三\n词一；词三"), "词二；词一；词三");
        // 去重比较是 trim 后精确相等，不做语义改写。
        assert_eq!(normalize_lexicon(" alpha ;alpha; beta ;Alpha"), "alpha；beta；Alpha");
    }

    #[test]
    fn normalize_lexicon_legacy_newline_format_equals_semicolon_format() {
        let legacy = "一边一个\n一边\r\n小东西\n\n只属于我";
        let expected = "一边一个；一边；小东西；只属于我";
        assert_eq!(normalize_lexicon(legacy), expected);
        assert_eq!(normalize_lexicon("一边一个;一边；小东西；只属于我"), expected);
    }

    #[test]
    fn normalize_lexicon_truncates_by_whole_words_at_limit() {
        // 100 个 3 字符词：3*100 + 99 个分号 = 399 字符；再加入“尾巴”（2 字符）会到 402，必须整词舍弃并停止。
        let words: Vec<String> = (0..100).map(|i| format!("词{:02}", i)).collect();
        let kept = words.join("；");
        assert_eq!(kept.chars().count(), 399);
        let raw = format!("{kept}\n尾巴");
        let got = normalize_lexicon(&raw);
        assert_eq!(got, kept);
        assert_eq!(got.chars().count(), 399);
        assert!(!got.contains("尾巴"), "超限词不加入，且不切词中间");
    }

    #[test]
    fn normalize_lexicon_exact_400_char_boundary_is_kept() {
        let prefix = "a".repeat(398);
        let got = normalize_lexicon(&format!("{prefix};b"));
        assert_eq!(got.chars().count(), 400);
        assert!(got.ends_with("；b"));

        let exact_word = "x".repeat(400);
        assert_eq!(normalize_lexicon(&exact_word), exact_word);
        // 400 字符整词后还有词：不再加入，结果仍为合法 400 字符。
        assert_eq!(normalize_lexicon(&format!("{exact_word};y")), exact_word);
        // 下一词若加入会到 402：不切出部分字符（不能保留成前缀 + “b”/“bc”）。
        let too_long = normalize_lexicon(&format!("{prefix};bcd"));
        assert_eq!(too_long, prefix);
        assert_eq!(too_long.chars().count(), 398);
    }

    #[test]
    fn normalize_lexicon_oversized_single_word_stops_without_partial_word() {
        let oversized = "长".repeat(401);
        assert_eq!(normalize_lexicon(&format!("开头;{oversized};结尾")), "开头");
        assert_eq!(normalize_lexicon(&oversized), "");
    }

    #[tokio::test]
    async fn patch_settings_normalizes_lexicons_and_returns_single_line() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);

        let words: Vec<String> = (0..100).map(|i| format!("词{:02}", i)).collect();
        let kept = words.join("；");
        let long_input = format!("{}\n尾巴", words.join("\n"));
        let legacy_objectification = "  词一 ;词二；；\n词一\r\n词三  ";

        let Json(result) = patch_settings(
            State(state.clone()),
            headers.clone(),
            Json(json!({
                "nsfw_profanity_words": long_input,
                "nsfw_objectification_words": legacy_objectification,
            })),
        ).await.unwrap();

        assert_eq!(result["nsfw_profanity_words"].as_str(), Some(kept.as_str()));
        assert!(kept.chars().count() <= 400);
        assert_eq!(result["nsfw_objectification_words"].as_str(), Some("词一；词二；词三"));

        {
            let conn = db.conn();
            let stored_p: String = conn.query_row(
                "SELECT value FROM app_settings WHERE key='nsfw_profanity_words'", [], |r| r.get(0),
            ).unwrap();
            let stored_o: String = conn.query_row(
                "SELECT value FROM app_settings WHERE key='nsfw_objectification_words'", [], |r| r.get(0),
            ).unwrap();
            assert_eq!(stored_p, kept, "数据库保存的是单行分号格式，超长按完整词截断且不报错");
            assert_eq!(stored_o, "词一；词二；词三");
        }

        let Json(got) = get_settings(State(state.clone()), headers.clone()).await.unwrap();
        assert_eq!(got["nsfw_profanity_words"].as_str(), Some(kept.as_str()));
        assert_eq!(got["nsfw_objectification_words"].as_str(), Some("词一；词二；词三"));

        // 清空或只有分隔符时保存为空串。
        let Json(cleared) = patch_settings(
            State(state.clone()),
            headers.clone(),
            Json(json!({"nsfw_profanity_words": " ;；\n; "})),
        ).await.unwrap();
        assert_eq!(cleared["nsfw_profanity_words"].as_str(), Some(""));

        // 非字符串类型仍沿用原校验错误。
        let bad = patch_settings(
            State(state),
            headers,
            Json(json!({"nsfw_objectification_words": 123})),
        ).await;
        assert!(bad.is_err(), "非字符串词库仍应校验失败");
    }

    #[tokio::test]
    async fn set_character_state_clears_and_preserves_manual_status_and_timestamp() {
        let db = TempDb::new();
        {
            let conn = db.conn();
            seed_character(&conn, "c1");
            conn.execute(
                "INSERT INTO character_states(character_id,current_status,life_line,status_updated_at,updated_at) VALUES(?,?,?,?,?)",
                params!["c1", "上班", "旧生活线", "2026-01-01T00:00:00.000Z", "2026-01-01T00:00:00.000Z"],
            ).unwrap();
        }
        let state = db.state();
        let headers = auth_headers(&state);

        // 显式传入空 current_status：清除手动覆盖与 status_updated_at，其它字段保留。
        let Json(cleared) = set_character_state(
            State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({"current_status": "   "})),
        ).await.unwrap();
        assert_eq!(cleared["manual_status"], "");
        assert!(cleared["status_source"].as_str().unwrap_or("").starts_with("auto:"));
        {
            let conn = db.conn();
            let (status, status_updated, life): (String, Option<String>, String) = conn.query_row(
                "SELECT current_status, status_updated_at, life_line FROM character_states WHERE character_id='c1'",
                [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            ).unwrap();
            assert_eq!(status, "");
            assert_eq!(status_updated, None);
            assert_eq!(life, "旧生活线");
        }

        // 显式非空 current_status：保存并刷新 status_updated_at，manual_status 回显。
        let Json(set) = set_character_state(
            State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({"current_status": " 在开会 "})),
        ).await.unwrap();
        assert_eq!(set["current_status"], "在开会");
        assert_eq!(set["manual_status"], "在开会");
        assert_eq!(set["status_source"], "manual");
        let first_ts: String = {
            let conn = db.conn();
            conn.query_row("SELECT status_updated_at FROM character_states WHERE character_id='c1'", [], |r| r.get(0)).unwrap()
        };
        assert!(!first_ts.is_empty());

        // 请求体不含 current_status：保留旧 current_status 与旧 status_updated_at，其它字段正常更新。
        let Json(kept) = set_character_state(
            State(state.clone()), headers.clone(), AxumPath("c1".into()),
            Json(json!({"life_line": "新生活线", "location": "书房"})),
        ).await.unwrap();
        assert_eq!(kept["current_status"], "在开会");
        assert_eq!(kept["manual_status"], "在开会");
        assert_eq!(kept["life_line"], "新生活线");
        assert_eq!(kept["location"], "书房");
        {
            let conn = db.conn();
            let (status, status_updated, life, location): (String, Option<String>, String, String) = conn.query_row(
                "SELECT current_status, status_updated_at, life_line, location FROM character_states WHERE character_id='c1'",
                [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            ).unwrap();
            assert_eq!(status, "在开会");
            assert_eq!(status_updated.as_deref(), Some(first_ts.as_str()));
            assert_eq!(life, "新生活线");
            assert_eq!(location, "书房");
        }
    }

    #[tokio::test]
    async fn get_settings_normalizes_legacy_newlines_without_rewriting_db() {
        let db = TempDb::new();
        let legacy = "旧词一\n旧词二\r\n\n旧词一；旧词三";
        {
            let conn = db.conn();
            conn.execute(
                "INSERT INTO app_settings(key,value,updated_at) VALUES('nsfw_profanity_words',?,'2026-01-01T00:00:00.000Z')",
                params![legacy],
            ).unwrap();
        }
        let state = db.state();
        let headers = auth_headers(&state);
        let Json(got) = get_settings(State(state), headers).await.unwrap();
        assert_eq!(got["nsfw_profanity_words"].as_str(), Some("旧词一；旧词二；旧词三"));

        let conn = db.conn();
        let stored: String = conn.query_row(
            "SELECT value FROM app_settings WHERE key='nsfw_profanity_words'", [], |r| r.get(0),
        ).unwrap();
        assert_eq!(stored, legacy, "GET 只按统一规则整理返回，不改写数据库旧值");
    }

    #[tokio::test]
    async fn settings_levels_support_new_values_map_legacy_and_reject_old_patch() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        // 默认值：亲密程度 standard、物化程度 off、脏话 off。
        let Json(defaults) = get_settings(State(state.clone()), headers.clone()).await.unwrap();
        assert_eq!(defaults["nsfw_sex_description"].as_str(), Some("standard"));
        assert_eq!(defaults["nsfw_objectification_level"].as_str(), Some("off"));
        assert_eq!(defaults["nsfw_profanity_level"].as_str(), Some("off"));

        // 旧库已保存的 explicit/detailed、medium/heavy 读取映射为 card，不重写数据库。
        {
            let conn = db.conn();
            for (sex, obj) in [("explicit", "medium"), ("detailed", "heavy")] {
                conn.execute("INSERT OR REPLACE INTO app_settings(key,value,updated_at) VALUES('nsfw_sex_description',?,'2026-01-01T00:00:00.000Z')", rusqlite::params![sex]).unwrap();
                conn.execute("INSERT OR REPLACE INTO app_settings(key,value,updated_at) VALUES('nsfw_objectification_level',?,'2026-01-01T00:00:00.000Z')", rusqlite::params![obj]).unwrap();
                let Json(got) = get_settings(State(state.clone()), headers.clone()).await.unwrap();
                assert_eq!(got["nsfw_sex_description"].as_str(), Some("card"), "旧亲密值 {sex} 应映射为 card");
                assert_eq!(got["nsfw_objectification_level"].as_str(), Some("card"), "旧物化值 {obj} 应映射为 card");
            }
            let stored_obj: String = conn.query_row("SELECT value FROM app_settings WHERE key='nsfw_objectification_level'", [], |r| r.get(0)).unwrap();
            assert_eq!(stored_obj, "heavy", "GET 只做兼容映射，不重写数据库旧值");
        }

        // patch 只接受新三值。
        for sex in ["subtle", "standard", "card"] {
            let Json(v) = patch_settings(State(state.clone()), headers.clone(), Json(json!({"nsfw_sex_description": sex}))).await.unwrap();
            assert_eq!(v["nsfw_sex_description"].as_str(), Some(sex));
        }
        for sex in ["explicit", "detailed", "bad"] {
            let err = patch_settings(State(state.clone()), headers.clone(), Json(json!({"nsfw_sex_description": sex}))).await.unwrap_err();
            assert_eq!(err.code, "validation_error", "旧/非法亲密值 {sex} patch 应被拒绝");
        }
        for obj in ["off", "light", "card"] {
            let Json(v) = patch_settings(State(state.clone()), headers.clone(), Json(json!({"nsfw_objectification_level": obj}))).await.unwrap();
            assert_eq!(v["nsfw_objectification_level"].as_str(), Some(obj));
        }
        for obj in ["medium", "heavy", "bad"] {
            let err = patch_settings(State(state.clone()), headers.clone(), Json(json!({"nsfw_objectification_level": obj}))).await.unwrap_err();
            assert_eq!(err.code, "validation_error", "旧/非法物化值 {obj} patch 应被拒绝");
        }
        // 旧脏话字段仍接受旧客户端写入，仅兼容保存，不报错。
        let Json(legacy) = patch_settings(State(state.clone()), headers.clone(), Json(json!({"nsfw_profanity_level": "heavy", "nsfw_profanity_words": "词一;词二"}))).await.unwrap();
        assert_eq!(legacy["nsfw_profanity_level"].as_str(), Some("heavy"));
        assert_eq!(legacy["nsfw_profanity_words"].as_str(), Some("词一；词二"));
    }

}
