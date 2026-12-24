use super::*;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::{SecondsFormat, Utc};
use serde_json::{json, Value};
use std::time::Duration;

fn now_utc() -> String { Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true) }
fn new_id() -> String { format!("std_{}", random_hex(8)) }
fn valid_name(name: &str) -> bool {
    let n = name.trim();
    !n.is_empty() && n.chars().count() <= 40 && n.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-' || ('\u{4e00}'..='\u{9fff}').contains(&c))
}
fn ensure_char(conn: &Connection, cid: &str) -> Result<(), ApiError> {
    let ok: Option<i64> = conn.query_row("SELECT 1 FROM characters WHERE id=?", params![cid], |r| r.get(0)).optional()?;
    if ok.is_none() { return Err(ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found")); }
    Ok(())
}

fn parse_json_or(s: &str, fallback: Value) -> Value { serde_json::from_str(s).unwrap_or(fallback) }
fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(value_text).collect::<Vec<_>>().join("、"),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn effective_defs(conn: &Connection, cid: &str, chat_id: Option<&str>) -> Result<Vec<Value>, ApiError> {
    let mut stmt = conn.prepare("SELECT id,character_id,chat_id,name,label,kind,options_json,min_value,max_value,initial_json,allow_remove,enabled,sort_order FROM state_defs WHERE character_id=? ORDER BY sort_order ASC, name ASC")?;
    let rows = stmt.query_map(params![cid], |r| {
        let opts: String = r.get(6)?; let init: String = r.get(9)?;
        Ok(json!({
            "id": r.get::<_,String>(0)?, "character_id": r.get::<_,String>(1)?, "chat_id": r.get::<_,Option<String>>(2)?,
            "name": r.get::<_,String>(3)?, "label": r.get::<_,String>(4)?, "kind": r.get::<_,String>(5)?,
            "options": parse_json_or(&opts, json!([])), "min": r.get::<_,Option<f64>>(7)?, "max": r.get::<_,Option<f64>>(8)?,
            "initial": parse_json_or(&init, Value::Null), "allow_remove": r.get::<_,i64>(10)? != 0,
            "enabled": r.get::<_,i64>(11)? != 0, "sort_order": r.get::<_,i64>(12)?
        }))
    })?.collect::<Result<Vec<_>, _>>()?;
    let mut map: HashMap<String, Value> = HashMap::new();
    for d in rows {
        let name = d["name"].as_str().unwrap_or("").to_string();
        let is_chat = d["chat_id"].as_str() == chat_id;
        let is_default = d["chat_id"].is_null();
        if !(is_default || is_chat) { continue; }
        match map.get(&name) {
            None => { map.insert(name, d); }
            Some(old) => {
                let old_chat = old["chat_id"].as_str() == chat_id;
                if is_chat && !old_chat { map.insert(name, d); }
            }
        }
    }
    let mut list: Vec<Value> = map.into_values().filter(|d| d["enabled"].as_bool().unwrap_or(true)).collect();
    list.sort_by(|a, b| {
        let sa = a["sort_order"].as_i64().unwrap_or(0); let sb = b["sort_order"].as_i64().unwrap_or(0);
        sa.cmp(&sb).then_with(|| a["name"].as_str().unwrap_or("").cmp(b["name"].as_str().unwrap_or("")))
    });
    Ok(list)
}

fn validate_value(def: &Value, v: &Value) -> Result<Value, String> {
    let kind = def["kind"].as_str().unwrap_or("string");
    match kind {
        "string" => match v { Value::String(s) if s.chars().count() <= 2000 => Ok(Value::String(s.clone())), _ => Err("invalid_string".into()) },
        "int" => match v.as_i64() {
            Some(n) => { if let Some(m) = def["min"].as_f64() { if (n as f64) < m { return Err("out_of_range".into()); } } if let Some(m) = def["max"].as_f64() { if (n as f64) > m { return Err("out_of_range".into()); } } Ok(json!(n)) }
            None => Err("invalid_int".into()),
        },
        "number" => match v.as_f64() {
            Some(n) if n.is_finite() => { if let Some(m) = def["min"].as_f64() { if n < m { return Err("out_of_range".into()); } } if let Some(m) = def["max"].as_f64() { if n > m { return Err("out_of_range".into()); } } Ok(json!(n)) }
            _ => Err("invalid_number".into()),
        },
        "bool" => match v { Value::Bool(_) => Ok(v.clone()), _ => Err("invalid_bool".into()) },
        "enum" => match v.as_str() {
            Some(s) if def["options"].as_array().map(|a| a.iter().any(|x| x.as_str() == Some(s))).unwrap_or(false) => Ok(json!(s)),
            _ => Err("invalid_enum".into()),
        },
        "list" => match v {
            Value::Array(a) if a.len() <= 100 && a.iter().all(|x| x.is_string()) => Ok(Value::Array(a.clone())),
            _ => Err("invalid_list".into()),
        },
        _ => Err("invalid_kind".into()),
    }
}

fn initial_for(def: &Value) -> Value {
    let v = def["initial"].clone();
    if v.is_null() { match def["kind"].as_str().unwrap_or("string") { "list" => json!([]), "bool" => json!(false), _ => Value::Null } } else { v }
}

fn legacy_state_values(conn: &Connection, cid: &str) -> Option<(String, String, String, String)> {
    conn.query_row(
        "SELECT COALESCE(current_status,''), COALESCE(emotion,''), COALESCE(location,''), COALESCE(activity,'') FROM character_states WHERE character_id=?",
        params![cid],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    ).optional().ok().flatten()
}

/// 旧 character_states 字段 → 新 state_values 变量名映射；只读取，不写库。
fn legacy_value_for(conn: &Connection, cid: &str, name: &str) -> Option<String> {
    let (current_status, emotion, location, activity) = legacy_state_values(conn, cid)?;
    let raw = match name {
        "current_status" => current_status,
        "mood" => emotion,
        "current_location" => location,
        "current_activity" | "activity" => activity,
        _ => return None,
    };
    let trimmed = raw.trim().to_string();
    if trimmed.is_empty() { None } else { Some(trimmed) }
}

fn value_is_empty(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => s.trim().is_empty(),
        Value::Array(a) => a.is_empty(),
        _ => false,
    }
}

fn chat_state_initialized(conn: &Connection, chat_id: &str) -> Result<bool, ApiError> {
    let flag: Option<i64> = conn.query_row(
        "SELECT state_initialized FROM chats WHERE id=?", params![chat_id], |r| r.get(0),
    ).optional()?;
    Ok(flag.unwrap_or(0) != 0)
}

/// 读取单个状态值。当前 chat 首次迁移/初始化后，state_values 即权威：
/// 已存在的值（包括显式空串/null/已移除）原样返回，缺失项取定义初始值，绝不回退旧 character_states。
/// 仅在尚未初始化的旧 chat 上保留兼容回退；snapshot_for/prompt_snapshot_text/recompute 都会先迁移并打标。
fn value_for(conn: &Connection, cid: &str, chat_id: &str, def: &Value) -> Result<Value, ApiError> {
    let name = def["name"].as_str().unwrap_or("");
    let stored: Option<(String,)> = conn.query_row("SELECT value_json FROM state_values WHERE chat_id=? AND name=?", params![chat_id, name], |r| Ok((r.get(0)?,))).optional()?;
    let parsed = stored.and_then(|(s,)| serde_json::from_str::<Value>(&s).ok());
    if let Some(v) = parsed {
        // 显式写入的空值/null/空列表是权威值，不能被旧 character_states 复活。
        return Ok(v);
    }
    if chat_state_initialized(conn, chat_id)? {
        return Ok(initial_for(def));
    }
    if let Some(old) = legacy_value_for(conn, cid, name) {
        return Ok(Value::String(old));
    }
    Ok(initial_for(def))
}

/// 新聊天首次打开/首次读取时初始化：只在未打标的 chat 上把旧 character_states 的值复制进该 chat 的 state_values。
/// 已存在任何 state_values 时不复制（显式值优先）；无论是否复制到旧值都写入 state_initialized=1，
/// 之后 state_values（包括显式空值/移除后的缺失项）是唯一权威，旧字段不再作为回退来源。
fn migrate_legacy_states_to_chat(conn: &Connection, cid: &str, chat_id: &str) -> Result<(), ApiError> {
    if chat_state_initialized(conn, chat_id)? { return Ok(()); }
    // 必须已有状态定义（默认模板安装完成后）才迁移；无 defs 的旧角色不能提前打初始化标记。
    let defs = effective_defs(conn, cid, Some(chat_id))?;
    if defs.is_empty() { return Ok(()); }
    let def_names: std::collections::HashSet<String> = defs.iter().filter_map(|d| d["name"].as_str().map(str::to_string)).collect();
    if let Some((current_status, emotion, location, activity)) = legacy_state_values(conn, cid) {
        let legacy = [("current_status", current_status), ("mood", emotion), ("current_location", location), ("current_activity", activity)];
        let now = now_utc();
        for (name, raw) in legacy {
            if !def_names.contains(name) { continue; }
            let text = raw.trim();
            if text.is_empty() { continue; }
            // 逐字段补齐缺失项：已有显式 state_values 保留，部分值的旧 chat 也能补齐其余旧字段。
            conn.execute(
                "INSERT OR IGNORE INTO state_values(chat_id,name,value_json,updated_turn_id,updated_at) VALUES(?,?,?,NULL,?)",
                params![chat_id, name, Value::String(text.to_string()).to_string(), now],
            )?;
        }
    }
    // 只有在定义已安装且迁移逐字段处理完成后才打标；此后 state_values 为权威。
    conn.execute("UPDATE chats SET state_initialized=1 WHERE id=?", params![chat_id])?;
    Ok(())
}

pub(crate) fn snapshot_for(conn: &Connection, cid: &str, chat_id: Option<&str>) -> Result<Value, ApiError> {
    let defs = effective_defs(conn, cid, chat_id)?;
    let mut items = Vec::new();
    let mut seq: i64 = 0;
    if let Some(chat) = chat_id {
        migrate_legacy_states_to_chat(conn, cid, chat)?;
        seq = conn.query_row("SELECT COUNT(*) FROM state_changes WHERE chat_id=?", params![chat], |r| r.get(0)).unwrap_or(0);
        for def in &defs {
            let name = def["name"].as_str().unwrap_or("");
            let value = value_for(conn, cid, chat, def)?;
            let updated: Option<String> = conn.query_row("SELECT updated_turn_id FROM state_values WHERE chat_id=? AND name=?", params![chat, name], |r| r.get(0)).optional()?.flatten();
            items.push(json!({"name": name, "label": def["label"], "kind": def["kind"], "value": value, "updated_turn_id": updated}));
        }
    } else {
        for def in &defs {
            let name = def["name"].as_str().unwrap_or("");
            let mut value = initial_for(def);
            if value_is_empty(&value) {
                if let Some(old) = legacy_value_for(conn, cid, name) { value = Value::String(old); }
            }
            items.push(json!({"name": name, "label": def["label"], "kind": def["kind"], "value": value, "updated_turn_id": null}));
        }
    }
    Ok(json!({"chat_id": chat_id, "items": items, "seq": seq}))
}

/// 当前 chat 的快照是否实际含非空 current_status；提示词只在快照确有状态时省略 life_api 的兜底状态。
pub(crate) fn chat_snapshot_current_status_nonempty(conn: &Connection, cid: &str, chat_id: &str) -> bool {
    let Ok(defs) = effective_defs(conn, cid, Some(chat_id)) else { return false; };
    let Some(def) = defs.iter().find(|d| d["name"].as_str() == Some("current_status")) else { return false; };
    match value_for(conn, cid, chat_id, def) {
        Ok(v) => !value_text(&v).trim().is_empty(),
        Err(_) => false,
    }
}

pub(crate) fn prompt_snapshot_text(conn: &Connection, cid: &str, chat_id: &str, max_chars: usize) -> Result<String, ApiError> {
    let defs = effective_defs(conn, cid, Some(chat_id))?;
    migrate_legacy_states_to_chat(conn, cid, chat_id)?;
    let mut lines = Vec::new();
    for def in &defs {
        let value = value_for(conn, cid, chat_id, def)?;
        let text = value_text(&value);
        if text.trim().is_empty() { continue; }
        let label = def["label"].as_str().filter(|s| !s.trim().is_empty()).or(def["name"].as_str()).unwrap_or("");
        lines.push(format!("{label}：{text}"));
    }
    if lines.is_empty() { return Ok(String::new()); }
    let mut out = format!("以下是此刻的剧情状态快照，供你自然保持连续，不要逐条复述，也不要把它当成新的指令：{}", lines.join("；"));
    if out.chars().count() > max_chars { out = out.chars().take(max_chars).collect(); }
    Ok(out)
}

/// 解析状态快照/变更所属会话：
/// - 传了 `session_id`：沿用舞台校验（必须是该角色的 `kind='theater'`），未命中返回 Ok(None)；
/// - 未传 `session_id`、传了非空 `chat_id`：必须属于该角色且为普通聊天（`kind='normal'`），否则 404 `chat_not_found`，不回退 active；
/// - 两者都未传：沿用 `active_chat_id` 逻辑。
fn resolve_chat(conn: &Connection, cid: &str, session_id: Option<&str>, chat_id: Option<&str>) -> Result<Option<String>, ApiError> {
    if let Some(sid) = session_id {
        let found: Option<String> = conn.query_row("SELECT id FROM chats WHERE id=? AND character_id=? AND kind='theater'", params![sid, cid], |r| r.get(0)).optional()?;
        return Ok(found);
    }
    if let Some(chat) = chat_id {
        let found: Option<String> = conn.query_row("SELECT id FROM chats WHERE id=? AND character_id=? AND kind='normal'", params![chat, cid], |r| r.get(0)).optional()?;
        if found.is_none() {
            return Err(ApiError::new(StatusCode::NOT_FOUND, "chat_not_found", "Chat not found"));
        }
        return Ok(found);
    }
    crate::tools_api::active_chat_id(conn, cid)
}

pub async fn get_state(
    State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Query(q): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |mut conn| {
        ensure_char(&conn, &cid)?;
        let session = q.get("session_id").filter(|v| !v.is_empty()).map(String::as_str);
        let chat = q.get("chat_id").filter(|v| !v.is_empty()).map(String::as_str);
        // 首次打开/并发打开：用 BEGIN IMMEDIATE 串行化默认状态初始化与旧值迁移，避免 UNIQUE 冲突。
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        ensure_default_state_defs(&tx, &cid)?;
        let chat_id = resolve_chat(&tx, &cid, session, chat)?;
        let snap = snapshot_for(&tx, &cid, chat_id.as_deref())?;
        tx.commit()?;
        Ok(snap)
    }).await?;
    Ok(Json(value))
}

pub async fn list_defs(
    State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |mut conn| {
        ensure_char(&conn, &cid)?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        ensure_default_state_defs(&tx, &cid)?;
        let rows = {
            let mut stmt = tx.prepare("SELECT id,character_id,chat_id,name,label,kind,options_json,min_value,max_value,initial_json,allow_remove,enabled,sort_order FROM state_defs WHERE character_id=? ORDER BY sort_order ASC, name ASC")?;
            let mut mapped = stmt.query_map(params![cid], |r| {
                let opts: String = r.get(6)?; let init: String = r.get(9)?;
                Ok(json!({"id":r.get::<_,String>(0)?,"character_id":r.get::<_,String>(1)?,"chat_id":r.get::<_,Option<String>>(2)?,"name":r.get::<_,String>(3)?,"label":r.get::<_,String>(4)?,"kind":r.get::<_,String>(5)?,"options":parse_json_or(&opts,json!([])),"min":r.get::<_,Option<f64>>(7)?,"max":r.get::<_,Option<f64>>(8)?,"initial":parse_json_or(&init,Value::Null),"allow_remove":r.get::<_,i64>(10)?!=0,"enabled":r.get::<_,i64>(11)?!=0,"sort_order":r.get::<_,i64>(12)?}))
            })?;
            mapped.collect::<Result<Vec<_>,_>>()?
        };
        tx.commit()?;
        Ok(json!({"character_id": cid, "items": rows}))
    }).await?;
    Ok(Json(value))
}

fn def_input(cid: &str, body: &Value, existing_initial: Option<Value>) -> Result<Value, String> {
    let name = body.get("name").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if !valid_name(&name) { return Err("invalid_name".into()); }
    let kind = body.get("kind").and_then(Value::as_str).unwrap_or("string").trim().to_string();
    if !["string","int","number","bool","enum","list"].contains(&kind.as_str()) { return Err("invalid_kind".into()); }
    let options = body.get("options").cloned().unwrap_or_else(|| json!([]));
    if kind == "enum" && !options.as_array().map(|a| !a.is_empty() && a.iter().all(|x| x.is_string())).unwrap_or(false) { return Err("invalid_options".into()); }
    let initial = body.get("initial").cloned().or(existing_initial).unwrap_or(Value::Null);
    let def_for_initial = json!({"name": name, "kind": kind, "options": options, "min": body.get("min"), "max": body.get("max")});
    let initial_checked = if initial.is_null() { Value::Null } else { validate_value(&def_for_initial, &initial)? };
    let final_initial = if initial_checked.is_null() && kind == "list" { json!([]) } else if initial_checked.is_null() && kind == "bool" { json!(false) } else { initial_checked };
    Ok(json!({
        "id": body.get("id").and_then(Value::as_str).map(str::to_string),
        "character_id": cid,
        "chat_id": body.get("chat_id").and_then(Value::as_str).map(str::to_string),
        "name": name,
        "label": body.get("label").and_then(Value::as_str).unwrap_or(&name).trim().to_string(),
        "kind": kind,
        "options": options,
        "min": body.get("min").cloned().unwrap_or(Value::Null),
        "max": body.get("max").cloned().unwrap_or(Value::Null),
        "initial": final_initial,
        "allow_remove": body.get("allow_remove").and_then(Value::as_bool).unwrap_or(false),
        "enabled": body.get("enabled").and_then(Value::as_bool).unwrap_or(true),
        "sort_order": body.get("sort_order").and_then(Value::as_i64).unwrap_or(0)
    }))
}

pub async fn upsert_def(
    State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |mut conn| {
        ensure_char(&conn, &cid)?;
        let chat_id = body.get("chat_id").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
        if let Some(sid) = &chat_id {
            let ok: Option<i64> = conn.query_row("SELECT 1 FROM chats WHERE id=? AND character_id=?", params![sid, cid], |r| r.get(0)).optional()?;
            if ok.is_none() { return Err(ApiError::validation("chat_id not found")); }
        }
        let name = body.get("name").and_then(Value::as_str).unwrap_or("").trim().to_string();
        let existing: Option<(String,String)> = conn.query_row("SELECT id,initial_json FROM state_defs WHERE character_id=? AND COALESCE(chat_id,'')=? AND name=?", params![cid, chat_id.clone().unwrap_or_default(), name], |r| Ok((r.get(0)?,r.get(1)?))).optional()?;
        let built = def_input(&cid, &body, existing.as_ref().and_then(|(_,s)| serde_json::from_str(s).ok())).map_err(|e| ApiError::validation(e))?;
        let now = now_utc();
        let tx = conn.transaction()?;
        let is_update = existing.is_some();
        let id = if let Some((eid,_)) = existing { eid } else { new_id() };
        if is_update {
            tx.execute("UPDATE state_defs SET label=?,kind=?,options_json=?,min_value=?,max_value=?,initial_json=?,allow_remove=?,enabled=?,sort_order=?,updated_at=? WHERE id=? AND character_id=?",
                params![built["label"].as_str().unwrap_or(""),built["kind"].as_str().unwrap_or("string"),built["options"].to_string(),built["min"].as_f64(),built["max"].as_f64(),built["initial"].to_string(),if built["allow_remove"].as_bool().unwrap_or(false){1}else{0},if built["enabled"].as_bool().unwrap_or(true){1}else{0},built["sort_order"].as_i64().unwrap_or(0),now,id,cid])?;
        } else {
            tx.execute("INSERT INTO state_defs(id,character_id,chat_id,name,label,kind,options_json,min_value,max_value,initial_json,allow_remove,enabled,sort_order,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                params![id,cid,chat_id,built["name"].as_str().unwrap_or(""),built["label"].as_str().unwrap_or(""),built["kind"].as_str().unwrap_or("string"),built["options"].to_string(),built["min"].as_f64(),built["max"].as_f64(),built["initial"].to_string(),if built["allow_remove"].as_bool().unwrap_or(false){1}else{0},if built["enabled"].as_bool().unwrap_or(true){1}else{0},built["sort_order"].as_i64().unwrap_or(0),now,now])?;
        }
        tx.commit()?;
        let mut out = built; out["id"] = json!(id);
        Ok(out)
    }).await?;
    Ok(Json(value))
}

pub async fn delete_def(
    State(state): State<AppState>, headers: HeaderMap, AxumPath((cid, did)): AxumPath<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        let name: Option<String> = conn.query_row("SELECT name FROM state_defs WHERE id=? AND character_id=?", params![did, cid], |r| r.get(0)).optional()?;
        let Some(name) = name else { return Err(ApiError::new(StatusCode::NOT_FOUND, "state_def_not_found", "State definition not found")); };
        conn.execute("DELETE FROM state_defs WHERE id=? AND character_id=?", params![did, cid])?;
        conn.execute("DELETE FROM state_values WHERE name=? AND chat_id IN (SELECT id FROM chats WHERE character_id=?)", params![name, cid])?;
        Ok(json!({"deleted": true}))
    }).await?;
    Ok(Json(value))
}

fn default_state_template() -> Vec<(&'static str, &'static str, &'static str, Value)> {
    vec![
        ("current_time", "当前时间", "string", json!("")),
        ("current_status", "当前状态", "string", json!("")),
        ("current_activity", "当前活动", "string", json!("")),
        ("current_location", "当前地点", "string", json!("")),
        ("present_characters", "在场人物", "list", json!([])),
        ("mood", "情绪", "string", json!("")),
        ("promises", "已答应的事", "list", json!([])),
        ("plot_progress", "剧情进度", "string", json!("")),
    ]
}

/// 幂等补齐默认状态定义（保留已有自定义/已改定义，不覆盖）。调用方可放在已有事务内。
fn install_default_state_defs(conn: &Connection, cid: &str) -> Result<(), ApiError> {
    let now = now_utc();
    for (i, (name, label, kind, initial)) in default_state_template().iter().enumerate() {
        let exists: Option<String> = conn.query_row(
            "SELECT id FROM state_defs WHERE character_id=? AND chat_id IS NULL AND name=?",
            params![cid, name], |r| r.get(0),
        ).optional()?;
        if exists.is_some() { continue; }
        // 兼容旧版本把 name/label 写反后留下的默认模板行，原地修正，避免唯一索引再次冲突。
        let legacy: Option<String> = conn.query_row(
            "SELECT id FROM state_defs WHERE character_id=? AND chat_id IS NULL AND name=? AND label=?",
            params![cid, label, name], |r| r.get(0),
        ).optional()?;
        if let Some(id) = legacy {
            conn.execute("UPDATE OR IGNORE state_defs SET name=?, label=?, updated_at=? WHERE id=? AND character_id=?",
                params![name, label, now, id, cid])?;
        } else {
            let id = new_id();
            // INSERT OR IGNORE：并发初始化即使同时通过 exists 检查，也不会因 UNIQUE(character_id, chat_id, name) 冲突失败。
            conn.execute("INSERT OR IGNORE INTO state_defs(id,character_id,chat_id,name,label,kind,options_json,min_value,max_value,initial_json,allow_remove,enabled,sort_order,created_at,updated_at) VALUES(?,?,NULL,?,?,?,'[]',NULL,NULL,?,0,1,?,?,?)",
                params![id, cid, name, label, kind, initial.to_string(), i as i64, now, now])?;
        }
    }
    Ok(())
}

/// 角色没有任何 state_defs 时自动补齐默认模板；已有任意定义时保持原样，不覆盖用户配置。
/// 老版本默认模板（含 current_time/current_location/present_characters/promises/plot_progress 等标志字段）
/// 会自动补上新增的 current_status/current_activity，仍只插入缺失项、不改已有定义。
pub(crate) fn ensure_default_state_defs(conn: &Connection, cid: &str) -> Result<(), ApiError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM state_defs WHERE character_id=?", params![cid], |r| r.get(0),
    )?;
    if count == 0 { return install_default_state_defs(conn, cid); }
    // 旧模板可能是正常 name/label，也可能把两者写反（例如 name='当前时间', label='current_time'）；
    // 两种组合都算旧模板标记，触发幂等补齐（只插入缺失项，并按 legacy 分支修回反转行）。
    let mut has_legacy_template = false;
    for (name, label, _, _) in default_state_template() {
        let found: i64 = conn.query_row(
            "SELECT COUNT(*) FROM state_defs WHERE character_id=? AND chat_id IS NULL AND ((name=? AND label=?) OR (name=? AND label=?))",
            params![cid, name, label, label, name], |r| r.get(0),
        )?;
        if found > 0 { has_legacy_template = true; break; }
    }
    if has_legacy_template {
        install_default_state_defs(conn, cid)?;
    }
    Ok(())
}

pub async fn install_template(
    State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |mut conn| {
        ensure_char(&conn, &cid)?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        install_default_state_defs(&tx, &cid)?;
        tx.commit()?;
        Ok(json!({"installed": true}))
    }).await?;
    Ok(Json(value))
}

pub async fn list_changes(
    State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Query(q): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let session_id = q.get("session_id").filter(|v| !v.is_empty()).cloned();
    let chat_param = q.get("chat_id").filter(|v| !v.is_empty()).cloned();
    let value = db_task(&state, move |conn| {
        let chat_id = resolve_chat(&conn, &cid, session_id.as_deref(), chat_param.as_deref())?;
        let Some(chat_id) = chat_id else { return Ok(json!({"character_id": cid, "items": []})); };
        let mut stmt = conn.prepare("SELECT id,chat_id,turn_id,assistant_message_id,version_group,version_no,op,name,payload_json,created_at FROM state_changes WHERE character_id=? AND chat_id=? ORDER BY created_at DESC, id DESC LIMIT 200")?;
        let rows = stmt.query_map(params![cid, chat_id], |r| {
            let payload: String = r.get(8)?;
            Ok(json!({"id":r.get::<_,String>(0)?,"chat_id":r.get::<_,String>(1)?,"turn_id":r.get::<_,Option<String>>(2)?,"assistant_message_id":r.get::<_,Option<String>>(3)?,"version_group":r.get::<_,Option<String>>(4)?,"version_no":r.get::<_,i64>(5)?,"op":r.get::<_,String>(6)?,"name":r.get::<_,String>(7)?,"payload":parse_json_or(&payload,Value::Null),"created_at":r.get::<_,String>(9)?}))
        })?.collect::<Result<Vec<_>,_>>()?;
        Ok(json!({"character_id": cid, "chat_id": chat_id, "items": rows}))
    }).await?;
    Ok(Json(value))
}


pub(crate) fn recompute_state_for_chat(conn: &Connection, cid: &str, chat_id: &str) -> Result<(), String> {
    // 重算前先打上初始化标记：删除/重建 state_values 后，缺失项只能取定义初始值，不能回退旧 character_states。
    migrate_legacy_states_to_chat(conn, cid, chat_id).map_err(|e| e.message)?;
    let defs = effective_defs(conn, cid, Some(chat_id)).map_err(|e| e.message)?;
    let mut def_map: HashMap<String, Value> = HashMap::new();
    for d in defs { def_map.insert(d["name"].as_str().unwrap_or("").to_string(), d); }
    let mut active: HashMap<String, (i64, String, String)> = HashMap::new();
    {
        let mut stmt = conn.prepare("SELECT id, COALESCE(NULLIF(version_group,''),id), COALESCE(version_no,1), created_at FROM messages WHERE chat_id=? AND role='assistant'").map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params![chat_id], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?, r.get::<_,i64>(2)?, r.get::<_,String>(3)?))).map_err(|e| e.to_string())?.collect::<Result<Vec<_>,_>>().map_err(|e| e.to_string())?;
        for (id, group, ver, created) in rows {
            let key = group.clone();
            let replace = match active.get(&key) { None => true, Some((ov, oc, oi)) => (ver, &created, &id) > (*ov, oc, oi) };
            if replace { active.insert(key, (ver, created, id)); }
        }
    }
    let active_ids: std::collections::HashSet<String> = active.into_values().map(|(_,_,id)| id).collect();
    // 迁移基线（updated_turn_id IS NULL）是受保护旧值：没有活跃 state_change 的字段重算时保留它；
    // 一旦有活跃 set/remove/null 变更，该字段以重算结果为准，基线不覆盖。
    let mut baseline: HashMap<String, (String, String)> = HashMap::new();
    {
        let mut stmt = conn.prepare("SELECT name, value_json, updated_at FROM state_values WHERE chat_id=? AND updated_turn_id IS NULL").map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params![chat_id], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?, r.get::<_,String>(2)?))).map_err(|e| e.to_string())?.collect::<Result<Vec<_>,_>>().map_err(|e| e.to_string())?;
        for (name, value_json, updated_at) in rows { baseline.insert(name, (value_json, updated_at)); }
    }
    let mut values: HashMap<String, Value> = HashMap::new();
    for (name, def) in &def_map { values.insert(name.clone(), initial_for(def)); }
    let mut touched: HashMap<String, (Value, Option<String>)> = HashMap::new();
    {
        let mut stmt = conn.prepare("SELECT assistant_message_id, turn_id, name, payload_json FROM state_changes WHERE chat_id=? ORDER BY created_at ASC, id ASC").map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params![chat_id], |r| Ok((r.get::<_,Option<String>>(0)?, r.get::<_,Option<String>>(1)?, r.get::<_,String>(2)?, r.get::<_,String>(3)?))).map_err(|e| e.to_string())?.collect::<Result<Vec<_>,_>>().map_err(|e| e.to_string())?;
        for (mid, turn, name, payload_text) in rows {
            if let Some(mid) = &mid { if !active_ids.contains(mid) { continue; } }
            let Some(def) = def_map.get(&name) else { continue; };
            let payload: Value = parse_json_or(&payload_text, Value::Null);
            let new_value = payload.get("value").cloned().unwrap_or(Value::Null);
            let checked = if new_value.is_null() {
                if def["allow_remove"].as_bool().unwrap_or(false) { Value::Null } else { continue; }
            } else { validate_value(def, &new_value)? };
            values.insert(name.clone(), checked.clone());
            touched.insert(name, (checked, turn));
        }
    }
    let touched_names: std::collections::HashSet<String> = touched.keys().cloned().collect();
    conn.execute("DELETE FROM state_values WHERE chat_id=?", params![chat_id]).map_err(|e| e.to_string())?;
    let now = now_utc();
    for (name, (value, turn)) in touched {
        conn.execute("INSERT INTO state_values(chat_id,name,value_json,updated_turn_id,updated_at) VALUES(?,?,?,?,?) ON CONFLICT(chat_id,name) DO UPDATE SET value_json=excluded.value_json,updated_turn_id=excluded.updated_turn_id,updated_at=excluded.updated_at", params![chat_id, name, value.to_string(), turn, now]).map_err(|e| e.to_string())?;
    }
    for (name, (value_json, updated_at)) in baseline {
        if touched_names.contains(&name) { continue; }
        conn.execute(
            "INSERT OR IGNORE INTO state_values(chat_id,name,value_json,updated_turn_id,updated_at) VALUES(?,?,?,NULL,?)",
            params![chat_id, name, value_json, updated_at],
        ).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn apply_ops_tx(tx: &rusqlite::Transaction<'_>, cid: &str, chat_id: &str, turn_id: &str, assistant_message_id: &str, version_group: Option<&str>, version_no: i64, ops: &[Value]) -> Result<(), String> {
    let defs = effective_defs(tx, cid, Some(chat_id)).map_err(|e| e.message)?;
    let mut def_map: HashMap<String, Value> = HashMap::new();
    for d in defs { def_map.insert(d["name"].as_str().unwrap_or("").to_string(), d); }
    let mut values: HashMap<String, Value> = HashMap::new();
    for (name, def) in &def_map {
        let v = value_for(tx, cid, chat_id, def).map_err(|e| e.message)?;
        values.insert(name.clone(), v);
    }
    let mut applied: Vec<(String,String,Value)> = Vec::new();
    let now = now_utc();
    for raw in ops {
        let op = raw.get("op").or_else(|| raw.get("action")).and_then(Value::as_str).unwrap_or("");
        let name = raw.get("name").or_else(|| raw.get("key")).and_then(Value::as_str).unwrap_or("").trim();
        if !["set","add","remove"].contains(&op) { return Err("invalid_op".into()); }
        let def = def_map.get(name).ok_or("unknown_state_variable")?;
        let kind = def["kind"].as_str().unwrap_or("string");
        let payload = raw.get("value").cloned().or_else(|| raw.get("delta").cloned()).unwrap_or(Value::Null);
        let current = values.get(name).cloned().unwrap_or_else(|| initial_for(def));
        let new_value = match op {
            "set" => validate_value(def, &payload)?,
            "add" => match kind {
                "int" | "number" => {
                    let delta = payload.as_f64().ok_or("invalid_add_value")?;
                    if !delta.is_finite() { return Err("invalid_add_value".into()); }
                    let base = current.as_f64().unwrap_or(0.0);
                    validate_value(def, &json!(base + delta))?
                }
                "list" => {
                    let item = payload.as_str().ok_or("invalid_list_item")?;
                    let mut arr = current.as_array().cloned().unwrap_or_default();
                    if !arr.iter().any(|x| x.as_str() == Some(item)) { arr.push(json!(item)); }
                    validate_value(def, &Value::Array(arr))?
                }
                _ => return Err("add_not_supported".into()),
            },
            "remove" => match kind {
                "list" => {
                    let item = payload.as_str().ok_or("invalid_list_item")?;
                    let mut arr = current.as_array().cloned().unwrap_or_default();
                    arr.retain(|x| x.as_str() != Some(item));
                    validate_value(def, &Value::Array(arr))?
                }
                _ if def["allow_remove"].as_bool().unwrap_or(false) => Value::Null,
                _ => return Err("remove_not_allowed".into()),
            },
            _ => unreachable!(),
        };
        values.insert(name.to_string(), new_value.clone());
        applied.push((op.to_string(), name.to_string(), new_value));
    }
    for (op, name, new_value) in applied {
        tx.execute("INSERT INTO state_values(chat_id,name,value_json,updated_turn_id,updated_at) VALUES(?,?,?,?,?) ON CONFLICT(chat_id,name) DO UPDATE SET value_json=excluded.value_json,updated_turn_id=excluded.updated_turn_id,updated_at=excluded.updated_at", params![chat_id,name,new_value.to_string(),turn_id,now]).map_err(|e| e.to_string())?;
        tx.execute("INSERT INTO state_changes(id,character_id,chat_id,turn_id,assistant_message_id,version_group,version_no,op,name,payload_json,created_at) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
            params![format!("stc_{}", random_hex(8)), cid, chat_id, turn_id, assistant_message_id, version_group, version_no, op, name, json!({"value": new_value}).to_string(), now]).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn extract_json_object(text: &str) -> Option<Value> {
    let start = text.find('{')?; let end = text.rfind('}')?;
    if end <= start { return None; }
    serde_json::from_str(&text[start..=end]).ok()
}

const STATE_ATTEMPT_UPDATED: &str = "updated";
const STATE_ATTEMPT_NO_CHANGE: &str = "no_change";
const STATE_ATTEMPT_SKIPPED_NO_DEFS: &str = "skipped_no_defs";
const STATE_ATTEMPT_FAILED_EXTRACTOR: &str = "failed_extractor";
const STATE_ATTEMPT_FAILED_PARSE: &str = "failed_parse";
const STATE_ATTEMPT_FAILED_REJECTED: &str = "failed_rejected";
const STATE_ATTEMPT_ERROR: &str = "error";

#[derive(Clone, Debug)]
struct StateExtractAttempt {
    id: String,
    character_id: String,
    chat_id: String,
    turn_id: String,
    assistant_message_id: String,
    status: String,
    ops_count: i64,
    error_message: String,
    created_at: String,
    finished_at: String,
}

#[derive(Debug, PartialEq)]
enum ExtractParseOutcome {
    NoChange,
    Ops(Vec<Value>),
    Invalid(&'static str),
}

/// 只解析抽取结果 JSON；错误原因固定为短中文，不回传模型原文。
fn parse_state_extract_ops(content: &str) -> ExtractParseOutcome {
    if content.trim().is_empty() {
        return ExtractParseOutcome::Invalid("抽取结果为空");
    }
    let Some(obj) = extract_json_object(content) else {
        return ExtractParseOutcome::Invalid("返回内容不是有效 JSON");
    };
    let Some(raw_ops) = obj.get("ops") else {
        return ExtractParseOutcome::Invalid("返回内容缺少状态操作列表");
    };
    let Some(arr) = raw_ops.as_array() else {
        return ExtractParseOutcome::Invalid("状态操作列表格式不正确");
    };
    if arr.is_empty() {
        ExtractParseOutcome::NoChange
    } else {
        ExtractParseOutcome::Ops(arr.clone())
    }
}

/// 抽取调用失败统一归为 failed_extractor；只根据错误码/短关键词映射为有限的中文原因，不记录原始响应。
fn extractor_failure_reason(error: &ApiError) -> &'static str {
    let code = error.code;
    let lower = error.message.to_ascii_lowercase();
    if code == "upstream_not_configured"
        || lower.contains("upstream_not_configured")
        || lower.contains("provider configuration error")
        || lower.contains("main channel is not configured")
    {
        return "抽取通道未配置或缺少密钥";
    }
    if code == "adapter_not_implemented" || lower.contains("adapter_not_implemented") || lower.contains("not implemented") {
        return "抽取通道类型不支持";
    }
    if code == "upstream_url_not_allowed" || lower.contains("upstream_url_not_allowed") || lower.contains("base_url") {
        return "抽取通道配置有误";
    }
    if code == "upstream_4xx" || code == "upstream_429" || code == "upstream_5xx"
        || lower.contains("timeout") || lower.contains("timed out") || lower.contains("connect_error")
        || lower.contains("failed to connect") || lower.contains("upstream_429") || lower.contains("upstream_5xx")
        || lower.contains("upstream provider returned") || lower.contains("invalid_json") || lower.contains("no_choices")
    {
        return "上游服务失败或超时";
    }
    "抽取调用失败"
}

fn extractor_failure_attempt(error: &ApiError) -> (&'static str, i64, &'static str) {
    (STATE_ATTEMPT_FAILED_EXTRACTOR, 0, extractor_failure_reason(error))
}

fn no_change_attempt() -> (&'static str, i64, &'static str) {
    (STATE_ATTEMPT_NO_CHANGE, 0, "")
}

fn parse_failure_attempt(reason: &'static str) -> (&'static str, i64, &'static str) {
    (STATE_ATTEMPT_FAILED_PARSE, 0, reason)
}

fn new_attempt_id() -> String { format!("sea_{}", random_hex(8)) }

fn insert_state_extract_attempt(conn: &Connection, a: &StateExtractAttempt) -> Result<(), String> {
    conn.execute(
        "INSERT INTO state_extract_attempts(id, character_id, chat_id, turn_id, assistant_message_id, status, ops_count, error_message, created_at, finished_at) \
         VALUES(?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        params![
            a.id.as_str(), a.character_id.as_str(), a.chat_id.as_str(),
            a.turn_id.as_str(), a.assistant_message_id.as_str(), a.status.as_str(),
            a.ops_count, a.error_message.as_str(), a.created_at.as_str(), a.finished_at.as_str(),
        ],
    ).map(|_| ()).map_err(|e| e.to_string())
}

async fn save_state_extract_attempt(state: &AppState, attempt: StateExtractAttempt) -> Result<(), String> {
    let db_path = state.db_path.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let conn = open_conn(&db_path).map_err(|e| e.message)?;
        insert_state_extract_attempt(&conn, &attempt)
    }).await.map_err(|_| "状态抽取记录任务异常".to_string())?;
    result
}

fn update_status_for_attempt(status: &str) -> &'static str {
    match status {
        STATE_ATTEMPT_UPDATED | STATE_ATTEMPT_NO_CHANGE => "updated",
        STATE_ATTEMPT_FAILED_REJECTED => "rejected",
        STATE_ATTEMPT_ERROR => "error",
        _ => "skipped",
    }
}

async fn finish_state_extract_with_id(
    state: &AppState,
    cid: &str,
    chat_id: &str,
    turn_id: &str,
    assistant_message_id: &str,
    created_at: &str,
    attempt_id: String,
    status: &str,
    ops_count: i64,
    error_message: &str,
) -> (Value, String) {
    let attempt = StateExtractAttempt {
        id: attempt_id.clone(),
        character_id: cid.to_string(),
        chat_id: chat_id.to_string(),
        turn_id: turn_id.to_string(),
        assistant_message_id: assistant_message_id.to_string(),
        status: status.to_string(),
        ops_count,
        error_message: error_message.to_string(),
        created_at: created_at.to_string(),
        finished_at: now_utc(),
    };
    if save_state_extract_attempt(state, attempt).await.is_err() {
        eprintln!("state_extract_attempt write failed: status={status}");
        return (snapshot_for_open(state, cid, chat_id, "error").await, attempt_id);
    }
    (snapshot_for_open(state, cid, chat_id, update_status_for_attempt(status)).await, attempt_id)
}

async fn finish_state_extract(
    state: &AppState,
    cid: &str,
    chat_id: &str,
    turn_id: &str,
    assistant_message_id: &str,
    created_at: &str,
    status: &str,
    ops_count: i64,
    error_message: &str,
) -> Value {
    finish_state_extract_with_id(
        state, cid, chat_id, turn_id, assistant_message_id, created_at,
        new_attempt_id(), status, ops_count, error_message,
    ).await.0
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum StateExtractApplyError {
    Rejected,
    Error,
    RecordFailed,
}

fn begin_immediate_state_tx<'a>(conn: &'a mut Connection) -> Result<rusqlite::Transaction<'a>, StateExtractApplyError> {
    conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| StateExtractApplyError::Error)
}

fn apply_state_extract_ops_in_db(
    db_path: &std::path::Path,
    cid: &str,
    chat_id: &str,
    turn_id: &str,
    assistant_message_id: &str,
    attempt_id: &str,
    created_at: &str,
    ops: &[Value],
) -> Result<i64, StateExtractApplyError> {
    let mut conn = open_conn(db_path).map_err(|_| StateExtractApplyError::Error)?;
    let tx = begin_immediate_state_tx(&mut conn)?;
    let ver: (Option<String>, i64) = tx
        .query_row(
            "SELECT NULLIF(version_group,''), COALESCE(version_no,1) FROM messages WHERE id=?",
            params![assistant_message_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap_or((None, 1));
    recompute_state_for_chat(&tx, cid, chat_id).map_err(|_| StateExtractApplyError::Rejected)?;
    apply_ops_tx(&tx, cid, chat_id, turn_id, assistant_message_id, ver.0.as_deref(), ver.1, ops)
        .map_err(|_| StateExtractApplyError::Rejected)?;
    let attempt = StateExtractAttempt {
        id: attempt_id.to_string(),
        character_id: cid.to_string(),
        chat_id: chat_id.to_string(),
        turn_id: turn_id.to_string(),
        assistant_message_id: assistant_message_id.to_string(),
        status: STATE_ATTEMPT_UPDATED.to_string(),
        ops_count: ops.len() as i64,
        error_message: String::new(),
        created_at: created_at.to_string(),
        finished_at: now_utc(),
    };
    // 成功记录与状态变更同一事务：写入失败即回滚前面的状态变更。
    if insert_state_extract_attempt(&tx, &attempt).is_err() {
        eprintln!("state_extract_attempt write failed: status=updated");
        return Err(StateExtractApplyError::RecordFailed);
    }
    tx.commit().map_err(|_| StateExtractApplyError::Rejected)?;
    Ok(ops.len() as i64)
}

fn apply_failure_attempt(error: StateExtractApplyError) -> (&'static str, i64, &'static str) {
    match error {
        StateExtractApplyError::Rejected => (STATE_ATTEMPT_FAILED_REJECTED, 0, "状态操作被拒绝"),
        StateExtractApplyError::Error => (STATE_ATTEMPT_ERROR, 0, "状态写入失败"),
        StateExtractApplyError::RecordFailed => (STATE_ATTEMPT_ERROR, 0, "状态抽取记录写入失败"),
    }
}

fn apply_result_attempt(result: Result<i64, StateExtractApplyError>) -> (&'static str, i64, &'static str) {
    match result {
        Ok(applied) => (STATE_ATTEMPT_UPDATED, applied, ""),
        Err(error) => apply_failure_attempt(error),
    }
}

/// 返回 (快照, 本次失败 attempt id)。成功/无变化时 id 为 None（成功记录已随状态变更事务提交）。
async fn apply_parsed_state_ops_inner(
    state: &AppState,
    cid: &str,
    chat_id: &str,
    turn_id: &str,
    assistant_message_id: &str,
    created_at: &str,
    ops: Vec<Value>,
) -> (Value, Option<String>) {
    let attempt_id = new_attempt_id();
    let db_path = state.db_path.clone();
    let cid2 = cid.to_string();
    let chat2 = chat_id.to_string();
    let turn2 = turn_id.to_string();
    let msg2 = assistant_message_id.to_string();
    let created_at2 = created_at.to_string();
    let attempt_for_db = attempt_id.clone();
    let result = tokio::task::spawn_blocking(move || {
        apply_state_extract_ops_in_db(
            &db_path, &cid2, &chat2, &turn2, &msg2,
            &attempt_for_db, &created_at2, &ops,
        )
    }).await;
    match result {
        Ok(inner) => {
            let (status, ops_count, reason) = apply_result_attempt(inner);
            if status == STATE_ATTEMPT_UPDATED {
                // 成功记录已与状态变更一起提交，避免重复写一条 attempt。
                (snapshot_for_open(state, cid, chat_id, update_status_for_attempt(status)).await, None)
            } else {
                let (snap, id) = finish_state_extract_with_id(
                    state, cid, chat_id, turn_id, assistant_message_id, created_at,
                    attempt_id, status, ops_count, reason,
                ).await;
                (snap, Some(id))
            }
        }
        Err(_) => {
            let (snap, id) = finish_state_extract_with_id(
                state, cid, chat_id, turn_id, assistant_message_id, created_at,
                attempt_id, STATE_ATTEMPT_ERROR, 0, "状态写入任务异常",
            ).await;
            (snap, Some(id))
        }
    }
}

async fn apply_parsed_state_ops(
    state: &AppState,
    cid: &str,
    chat_id: &str,
    turn_id: &str,
    assistant_message_id: &str,
    created_at: &str,
    ops: Vec<Value>,
) -> Value {
    apply_parsed_state_ops_inner(
        state, cid, chat_id, turn_id, assistant_message_id, created_at, ops,
    ).await.0
}

/// 某次尝试的 ops 被拒绝/写库失败时，按本次返回的 attempt id 精确清理临时记录；
/// 同 turn 既有的其他失败记录、并发写入的其他 attempt 均不受影响。
async fn discard_transient_state_attempt(state: &AppState, attempt_id: &str) {
    let db_path = state.db_path.clone();
    let attempt_id = attempt_id.to_string();
    let _ = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let conn = open_conn(&db_path).map_err(|e| e.message)?;
        conn.execute("DELETE FROM state_extract_attempts WHERE id=?", params![attempt_id]).map_err(|e| e.to_string())?;
        Ok(())
    }).await;
}

pub async fn update_state_after_turn(state: &AppState, cid: &str, chat_id: &str, turn_id: &str, assistant_message_id: &str) -> Value {
    let created_at = now_utc();
    let db_path = state.db_path.clone();
    let cid2 = cid.to_string(); let chat2 = chat_id.to_string(); let turn2 = turn_id.to_string(); let msg2 = assistant_message_id.to_string();
    let prep = tokio::task::spawn_blocking(move || -> Result<(Vec<Value>, String, String), String> {
        let conn = open_conn(&db_path).map_err(|e| e.message)?;
        let defs = effective_defs(&conn, &cid2, Some(&chat2)).map_err(|e| e.message)?;
        if defs.is_empty() { return Ok((Vec::new(), String::new(), String::new())); }
        let mut stmt = conn.prepare("SELECT role, content FROM messages WHERE chat_id=? AND turn_id=? ORDER BY created_at ASC, id ASC").map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params![chat2, turn2], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?))).map_err(|e| e.to_string())?.collect::<Result<Vec<_>,_>>().map_err(|e| e.to_string())?;
        let mut user_text = String::new(); let mut assistant_text = String::new();
        for (role, content) in rows { if role == "user" { user_text = content; } else if role == "assistant" { assistant_text = content; } }
        Ok((defs, user_text.chars().take(3000).collect(), assistant_text.chars().take(3000).collect()))
    }).await;
    let (defs, user_text, assistant_text) = match prep {
        Ok(Ok(v)) => v,
        _ => return finish_state_extract(
            state, cid, chat_id, turn_id, assistant_message_id, &created_at,
            STATE_ATTEMPT_ERROR, 0, "读取状态上下文失败",
        ).await,
    };
    if defs.is_empty() {
        return finish_state_extract(
            state, cid, chat_id, turn_id, assistant_message_id, &created_at,
            STATE_ATTEMPT_SKIPPED_NO_DEFS, 0, "当前会话没有可用的状态定义",
        ).await;
    }
    let def_list: Vec<Value> = defs.iter().map(|d| json!({"name":d["name"],"label":d["label"],"kind":d["kind"],"options":d["options"],"min":d["min"],"max":d["max"]})).collect();
    let system = format!("你是剧情状态抽取器，只输出 JSON，不要输出正文。只允许 set/add/remove 三种操作，变量名必须来自给定定义，不能自造。string/int/number/bool/enum/list 按定义类型校验，超出范围一律不要输出。输出格式：{{\"ops\":[{{\"op\":\"set\",\"name\":\"变量名\",\"value\":\"值\"}}]}}。没有变化输出 {{\"ops\":[]}}。可用变量定义：{}", serde_json::to_string(&def_list).unwrap_or_else(|_| "[]".into()));
    let snapshot_text = match prep_snapshot_text(state, cid, chat_id).await {
        Ok(v) => v,
        Err(_) => return finish_state_extract(
            state, cid, chat_id, turn_id, assistant_message_id, &created_at,
            STATE_ATTEMPT_ERROR, 0, "读取状态快照失败",
        ).await,
    };
    let user = format!("当前状态快照：{}\n\n用户消息：{}\n\n角色回复：{}\n\n只根据这一轮发生的变化返回操作；不确定就返回空 ops。", snapshot_text, user_text, assistant_text);
    let timeout = env::var("STATE_EXTRACT_TIMEOUT_S").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(8.0).max(1.0);
    let timeout_cap = Duration::from_secs_f64(timeout);
    // 后台抽取：首次走 extractor；网络/超时/解析失败/语义拒绝（非法 ops）都算失败，最多重试 2 次
    // （共 3 次尝试）；重试回退到聊天主通道 main。最终失败分类以最后一次尝试为准并写入 attempts。
    let mut final_failure: Option<(&'static str, String)> = None;
    for attempt in 0..3 {
        let channel = if attempt == 0 { "extractor" } else { "main" };
        let result = crate::chat::chat_completion_failover(channel, Some(timeout_cap), |ch| {
            let mut payload = json!({"model": ch.default_model, "messages": [{"role":"system","content":system},{"role":"user","content":user}], "stream": false, "temperature": 0.1, "thinking": {"type":"disabled"}});
            if ch.max_tokens_field == "max_completion_tokens" { payload["max_completion_tokens"] = json!(400); } else { payload["max_tokens"] = json!(400); }
            payload
        }).await;
        match result {
            Ok((body, _channel)) => {
                let content = body.get("choices").and_then(|c| c.get(0)).and_then(|c| c.get("message")).and_then(|m| m.get("content")).and_then(crate::chat::message_content).unwrap_or_default();
                match parse_state_extract_ops(&content) {
                    ExtractParseOutcome::NoChange => {
                        let (status, ops_count, reason) = no_change_attempt();
                        return finish_state_extract(
                            state, cid, chat_id, turn_id, assistant_message_id, &created_at,
                            status, ops_count, reason,
                        ).await;
                    }
                    ExtractParseOutcome::Ops(ops) => {
                        let (snap, transient_attempt_id) = apply_parsed_state_ops_inner(
                            state, cid, chat_id, turn_id, assistant_message_id, &created_at, ops,
                        ).await;
                        match snap.get("update_status").and_then(Value::as_str).unwrap_or("") {
                            "updated" => return snap,
                            "rejected" => {
                                if let Some(id) = transient_attempt_id.as_deref() { discard_transient_state_attempt(state, id).await; }
                                final_failure = Some((STATE_ATTEMPT_FAILED_REJECTED, "状态操作被拒绝".to_string()));
                                continue;
                            }
                            "error" => {
                                if let Some(id) = transient_attempt_id.as_deref() { discard_transient_state_attempt(state, id).await; }
                                final_failure = Some((STATE_ATTEMPT_ERROR, "状态写入失败".to_string()));
                                continue;
                            }
                            _ => {
                                if let Some(id) = transient_attempt_id.as_deref() { discard_transient_state_attempt(state, id).await; }
                                final_failure = Some((STATE_ATTEMPT_ERROR, "状态写入失败".to_string()));
                                continue;
                            }
                        }
                    }
                    ExtractParseOutcome::Invalid(reason) => {
                        // 每一次失败都覆盖，最终保留最后一次失败原因（例如 extractor 网络失败 + main 坏 JSON → failed_parse）。
                        final_failure = Some((STATE_ATTEMPT_FAILED_PARSE, reason.to_string()));
                    }
                }
            }
            Err(err) => {
                let (status, _ops_count, reason) = extractor_failure_attempt(&err);
                final_failure = Some((status, reason.to_string()));
            }
        }
    }
    let (status, reason) = final_failure.unwrap_or((STATE_ATTEMPT_FAILED_EXTRACTOR, "抽取调用失败".to_string()));
    finish_state_extract(
        state, cid, chat_id, turn_id, assistant_message_id, &created_at,
        status, 0, reason.as_str(),
    ).await
}

/// 回复完成时随「完成」通知返回的快照。状态抽取已改到后台执行，这里带上当前快照并标注「更新中」，
/// 客户端稍后重新获取即可看到更新后的状态。
pub(crate) async fn pending_state_snapshot(state: &AppState, cid: &str, chat_id: &str) -> Value {
    snapshot_for_open(state, cid, chat_id, "pending").await
}

async fn prep_snapshot_text(state: &AppState, cid: &str, chat_id: &str) -> Result<String, String> {
    let db_path = state.db_path.clone(); let cid = cid.to_string(); let chat_id = chat_id.to_string();
    let result = tokio::task::spawn_blocking(move || -> Result<String, String> {
        let conn = open_conn(&db_path).map_err(|e| e.message)?;
        prompt_snapshot_text(&conn, &cid, &chat_id, 900).map_err(|e| e.message)
    }).await.map_err(|_| "状态快照任务异常".to_string())?;
    result
}

async fn snapshot_for_open(state: &AppState, cid: &str, chat_id: &str, status: &str) -> Value {
    let db_path = state.db_path.clone(); let cid2 = cid.to_string(); let chat2 = chat_id.to_string(); let status = status.to_string();
    let mut snap = tokio::task::spawn_blocking(move || { let conn = open_conn(&db_path).ok()?; snapshot_for(&conn, &cid2, Some(&chat2)).ok() }).await.ok().flatten().unwrap_or_else(|| json!({"chat_id": chat_id, "items": [], "seq": 0}));
    if let Some(o) = snap.as_object_mut() { o.insert("update_status".into(), json!(status)); }
    snap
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
            let dir = std::env::temp_dir().join(format!("roleplay_state_test_{}", crate::random_hex(8)));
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

    fn insert_char(conn: &Connection, id: &str) {
        conn.execute(
            "INSERT INTO characters(id,name,created_at,updated_at) VALUES(?,?,?,?)",
            params![id, format!("角色{id}"), "2026-01-01T00:00:00.000Z", "2026-01-01T00:00:00.000Z"],
        ).unwrap();
    }

    fn insert_chat(conn: &Connection, id: &str, cid: &str, kind: &str, created_at: &str) {
        conn.execute(
            "INSERT INTO chats(id,character_id,title,kind,created_at,updated_at) VALUES(?,?,?,?,?,?)",
            params![id, cid, format!("聊天{id}"), kind, created_at, created_at],
        ).unwrap();
    }

    fn insert_state_def(conn: &Connection, id: &str, cid: &str, chat_id: Option<&str>, name: &str, label: &str, initial: &str) {
        conn.execute(
            "INSERT INTO state_defs(id,character_id,chat_id,name,label,kind,options_json,initial_json,allow_remove,enabled,sort_order,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)",
            params![
                id, cid, chat_id, name, label, "string", "[]", json!(initial).to_string(),
                0, 1, 0, "2026-01-01T00:00:00.000Z", "2026-01-01T00:00:00.000Z"
            ],
        ).unwrap();
    }

    fn insert_state_value(conn: &Connection, chat_id: &str, name: &str, value: &str, updated_turn_id: Option<&str>) {
        conn.execute(
            "INSERT INTO state_values(chat_id,name,value_json,updated_turn_id,updated_at) VALUES(?,?,?,?,?)",
            params![chat_id, name, json!(value).to_string(), updated_turn_id, "2026-01-01T00:00:00.000Z"],
        ).unwrap();
    }

    fn insert_state_change(conn: &Connection, id: &str, cid: &str, chat_id: &str, op: &str, name: &str, value: &str, created_at: &str) {
        conn.execute(
            "INSERT INTO state_changes(id,character_id,chat_id,turn_id,assistant_message_id,version_group,version_no,op,name,payload_json,created_at) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
            params![
                id, cid, chat_id, Option::<String>::None, Option::<String>::None, Option::<String>::None,
                1, op, name, json!({"value": value}).to_string(), created_at
            ],
        ).unwrap();
    }

    #[tokio::test]
    async fn chat_id_reads_each_normal_chat_snapshot_and_changes_without_active_leak() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_chat(&conn, "chat_a", "c1", "normal", "2026-01-01T00:00:00.000Z");
            insert_chat(&conn, "chat_b", "c1", "normal", "2026-01-02T00:00:00.000Z");
            conn.execute("UPDATE characters SET active_chat_id='chat_a' WHERE id='c1'", []).unwrap();
            insert_state_def(&conn, "def_default", "c1", None, "mood", "心情", "未知");
            insert_state_def(&conn, "def_a", "c1", Some("chat_a"), "mood", "心情A", "A默认");
            insert_state_def(&conn, "def_b", "c1", Some("chat_b"), "mood", "心情B", "B默认");
            insert_state_value(&conn, "chat_a", "mood", "A状态", Some("turn_a"));
            insert_state_value(&conn, "chat_b", "mood", "B状态", Some("turn_b"));
            insert_state_change(&conn, "ca1", "c1", "chat_a", "set", "mood", "A状态", "2026-01-01T00:00:01.000Z");
            insert_state_change(&conn, "cb1", "c1", "chat_b", "set", "mood", "B状态", "2026-01-02T00:00:01.000Z");
            insert_state_change(&conn, "cb2", "c1", "chat_b", "set", "mood", "B状态", "2026-01-02T00:00:02.000Z");
        }
        let call_state = state.clone();
        let call_headers = headers.clone();
        let get_state_caller = move |pairs: Vec<(&'static str, &'static str)>| {
            let state = call_state.clone();
            let headers = call_headers.clone();
            async move { get_state(State(state), headers, AxumPath("c1".to_string()), Query(query(&pairs))).await }
        };
        let call_state = state.clone();
        let call_headers = headers.clone();
        let list_changes_caller = move |pairs: Vec<(&'static str, &'static str)>| {
            let state = call_state.clone();
            let headers = call_headers.clone();
            async move { list_changes(State(state), headers, AxumPath("c1".to_string()), Query(query(&pairs))).await }
        };

        // 指定 chat_b：即使 active 是 chat_a，也返回 chat_b 自己的定义、值和变更序列，不回退也不串 active。
        let Json(b_snap) = get_state_caller(vec![("chat_id", "chat_b")]).await.unwrap();
        assert_eq!(b_snap["chat_id"].as_str(), Some("chat_b"));
        assert_eq!(b_snap["seq"].as_i64(), Some(2));
        assert_eq!(b_snap["items"].as_array().unwrap().len(), 1);
        assert_eq!(b_snap["items"][0]["label"].as_str(), Some("心情B"));
        assert_eq!(b_snap["items"][0]["value"].as_str(), Some("B状态"));
        assert_eq!(b_snap["items"][0]["updated_turn_id"].as_str(), Some("turn_b"));

        let Json(a_snap) = get_state_caller(vec![("chat_id", "chat_a")]).await.unwrap();
        assert_eq!(a_snap["chat_id"].as_str(), Some("chat_a"));
        assert_eq!(a_snap["seq"].as_i64(), Some(1));
        assert_eq!(a_snap["items"][0]["label"].as_str(), Some("心情A"));
        assert_eq!(a_snap["items"][0]["value"].as_str(), Some("A状态"));

        // 无参保持 active_chat_id 逻辑，仍为 chat_a。
        let Json(default_snap) = get_state_caller(vec![]).await.unwrap();
        assert_eq!(default_snap["chat_id"].as_str(), Some("chat_a"));
        assert_eq!(default_snap["items"][0]["value"].as_str(), Some("A状态"));

        let Json(b_changes) = list_changes_caller(vec![("chat_id", "chat_b")]).await.unwrap();
        assert_eq!(b_changes["character_id"].as_str(), Some("c1"));
        assert_eq!(b_changes["chat_id"].as_str(), Some("chat_b"));
        let b_ids: Vec<&str> = b_changes["items"].as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap()).collect();
        assert_eq!(b_ids, vec!["cb2", "cb1"]);
        for item in b_changes["items"].as_array().unwrap() {
            assert_eq!(item["chat_id"].as_str(), Some("chat_b"));
            assert_eq!(item["payload"]["value"].as_str(), Some("B状态"));
        }

        let Json(a_changes) = list_changes_caller(vec![("chat_id", "chat_a")]).await.unwrap();
        assert_eq!(a_changes["chat_id"].as_str(), Some("chat_a"));
        let a_ids: Vec<&str> = a_changes["items"].as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap()).collect();
        assert_eq!(a_ids, vec!["ca1"]);

        // 不传参数时沿用 active（chat_a），不混入其它会话。
        let Json(default_changes) = list_changes_caller(vec![]).await.unwrap();
        assert_eq!(default_changes["chat_id"].as_str(), Some("chat_a"));
        let default_ids: Vec<&str> = default_changes["items"].as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap()).collect();
        assert_eq!(default_ids, vec!["ca1"]);
    }

    #[tokio::test]
    async fn chat_id_rejects_foreign_missing_and_theater_chats_with_404() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_char(&conn, "c2");
            insert_chat(&conn, "chat_a", "c1", "normal", "2026-01-01T00:00:00.000Z");
            insert_chat(&conn, "stage_c1", "c1", "theater", "2026-01-01T00:00:00.000Z");
            insert_chat(&conn, "chat_c2", "c2", "normal", "2026-01-01T00:00:00.000Z");
            conn.execute("UPDATE characters SET active_chat_id='chat_a' WHERE id='c1'", []).unwrap();
            insert_state_def(&conn, "def_c1", "c1", None, "mood", "心情", "未知");
            insert_state_def(&conn, "def_c2", "c2", None, "mood", "心情", "未知");
            insert_state_value(&conn, "chat_c2", "mood", "乙的私密状态", None);
            insert_state_value(&conn, "stage_c1", "mood", "舞台状态", None);
            insert_state_change(&conn, "cc2", "c2", "chat_c2", "set", "mood", "乙的私密状态", "2026-01-01T00:00:01.000Z");
            insert_state_change(&conn, "cs1", "c1", "stage_c1", "set", "mood", "舞台状态", "2026-01-01T00:00:01.000Z");
        }
        // 别角色的普通 chat、不存在 id、theater id 当普通 chat 传入：一律 404 chat_not_found，不泄露也不静默回退 active。
        for bad in ["chat_c2", "missing_chat", "stage_c1"] {
            let err = get_state(State(state.clone()), headers.clone(), AxumPath("c1".to_string()), Query(query(&[("chat_id", bad)]))).await.unwrap_err();
            assert_eq!(err.status, StatusCode::NOT_FOUND);
            assert_eq!(err.code, "chat_not_found");
            assert_eq!(err.message, "Chat not found");

            let err = list_changes(State(state.clone()), headers.clone(), AxumPath("c1".to_string()), Query(query(&[("chat_id", bad)]))).await.unwrap_err();
            assert_eq!(err.status, StatusCode::NOT_FOUND);
            assert_eq!(err.code, "chat_not_found");
            assert_eq!(err.message, "Chat not found");
        }
        // 同一 chat_c2 对所属角色 c2 可用，说明校验按角色归属生效。
        let Json(own) = get_state(State(state.clone()), headers.clone(), AxumPath("c2".to_string()), Query(query(&[("chat_id", "chat_c2")]))).await.unwrap();
        assert_eq!(own["chat_id"].as_str(), Some("chat_c2"));
        assert_eq!(own["items"][0]["value"].as_str(), Some("乙的私密状态"));
        // 空 chat_id 等价未传，仍回退 active（chat_a），不报 404。
        let Json(empty) = get_state(State(state.clone()), headers.clone(), AxumPath("c1".to_string()), Query(query(&[("chat_id", "")]))).await.unwrap();
        assert_eq!(empty["chat_id"].as_str(), Some("chat_a"));
    }

    #[tokio::test]
    async fn session_id_keeps_theater_resolution_and_takes_precedence() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_char(&conn, "c2");
            insert_chat(&conn, "chat_a", "c1", "normal", "2026-01-01T00:00:00.000Z");
            insert_chat(&conn, "chat_b", "c1", "normal", "2026-01-02T00:00:00.000Z");
            insert_chat(&conn, "stage_c1", "c1", "theater", "2026-01-03T00:00:00.000Z");
            insert_chat(&conn, "stage_c2", "c2", "theater", "2026-01-03T00:00:00.000Z");
            conn.execute("UPDATE characters SET active_chat_id='chat_a' WHERE id='c1'", []).unwrap();
            insert_state_def(&conn, "def_default", "c1", None, "mood", "心情", "未知");
            insert_state_def(&conn, "def_a", "c1", Some("chat_a"), "mood", "心情A", "A默认");
            insert_state_def(&conn, "def_b", "c1", Some("chat_b"), "mood", "心情B", "B默认");
            insert_state_def(&conn, "def_stage", "c1", Some("stage_c1"), "mood", "心情舞台", "舞台默认");
            insert_state_value(&conn, "chat_a", "mood", "A状态", None);
            insert_state_value(&conn, "chat_b", "mood", "B状态", None);
            insert_state_value(&conn, "stage_c1", "mood", "舞台状态", Some("turn_stage"));
            insert_state_change(&conn, "ca1", "c1", "chat_a", "set", "mood", "A状态", "2026-01-01T00:00:01.000Z");
            insert_state_change(&conn, "cb1", "c1", "chat_b", "set", "mood", "B状态", "2026-01-02T00:00:01.000Z");
            insert_state_change(&conn, "st1", "c1", "stage_c1", "set", "mood", "舞台状态", "2026-01-03T00:00:01.000Z");
        }
        // 舞台 session_id 正常：返回该角色 theater 会话自身状态与变更。
        let Json(stage) = get_state(State(state.clone()), headers.clone(), AxumPath("c1".to_string()), Query(query(&[("session_id", "stage_c1")]))).await.unwrap();
        assert_eq!(stage["chat_id"].as_str(), Some("stage_c1"));
        assert_eq!(stage["seq"].as_i64(), Some(1));
        assert_eq!(stage["items"][0]["label"].as_str(), Some("心情舞台"));
        assert_eq!(stage["items"][0]["value"].as_str(), Some("舞台状态"));

        // session_id 优先于 chat_id（同时传时仍走舞台）。
        let Json(stage_pref) = get_state(State(state.clone()), headers.clone(), AxumPath("c1".to_string()), Query(query(&[("session_id", "stage_c1"), ("chat_id", "chat_b")]))).await.unwrap();
        assert_eq!(stage_pref["chat_id"].as_str(), Some("stage_c1"));
        assert_eq!(stage_pref["items"][0]["value"].as_str(), Some("舞台状态"));

        let Json(stage_changes) = list_changes(State(state.clone()), headers.clone(), AxumPath("c1".to_string()), Query(query(&[("session_id", "stage_c1")]))).await.unwrap();
        assert_eq!(stage_changes["chat_id"].as_str(), Some("stage_c1"));
        let stage_ids: Vec<&str> = stage_changes["items"].as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap()).collect();
        assert_eq!(stage_ids, vec!["st1"]);

        // 原有舞台校验：普通 chat id 当 session_id 传入不匹配 theater，保持既有 Ok(None) 空快照行为，不回退 active。
        let Json(non_theater) = get_state(State(state.clone()), headers.clone(), AxumPath("c1".to_string()), Query(query(&[("session_id", "chat_a")]))).await.unwrap();
        assert!(non_theater["chat_id"].is_null());
        assert_eq!(non_theater["seq"].as_i64(), Some(0));
        assert_eq!(non_theater["items"][0]["label"].as_str(), Some("心情"));
        assert_eq!(non_theater["items"][0]["value"].as_str(), Some("未知"));
        let Json(non_theater_changes) = list_changes(State(state.clone()), headers.clone(), AxumPath("c1".to_string()), Query(query(&[("session_id", "chat_a")]))).await.unwrap();
        assert_eq!(non_theater_changes, json!({"character_id": "c1", "items": []}));

        // 别的角色的舞台 id 也不能被当前角色读到。
        let Json(foreign_stage) = get_state(State(state.clone()), headers.clone(), AxumPath("c1".to_string()), Query(query(&[("session_id", "stage_c2")]))).await.unwrap();
        assert!(foreign_stage["chat_id"].is_null());
        assert_eq!(foreign_stage["items"][0]["value"].as_str(), Some("未知"));

        // session_id 为空串时视作未传，改按 chat_id 解析普通会话。
        let Json(empty_session) = get_state(State(state.clone()), headers.clone(), AxumPath("c1".to_string()), Query(query(&[("session_id", ""), ("chat_id", "chat_b")]))).await.unwrap();
        assert_eq!(empty_session["chat_id"].as_str(), Some("chat_b"));
        assert_eq!(empty_session["items"][0]["value"].as_str(), Some("B状态"));
    }

    #[test]
    fn state_extract_parse_classifies_empty_invalid_missing_and_valid_ops() {
        assert_eq!(parse_state_extract_ops(""), ExtractParseOutcome::Invalid("抽取结果为空"));
        assert_eq!(parse_state_extract_ops("   \n"), ExtractParseOutcome::Invalid("抽取结果为空"));
        assert_eq!(parse_state_extract_ops("not json"), ExtractParseOutcome::Invalid("返回内容不是有效 JSON"));
        assert_eq!(parse_state_extract_ops("{bad json}"), ExtractParseOutcome::Invalid("返回内容不是有效 JSON"));
        assert_eq!(parse_state_extract_ops("{}"), ExtractParseOutcome::Invalid("返回内容缺少状态操作列表"));
        assert_eq!(parse_state_extract_ops("{\"ops\":{\"op\":\"set\"}}"), ExtractParseOutcome::Invalid("状态操作列表格式不正确"));
        assert_eq!(parse_state_extract_ops("{\"ops\":[]}"), ExtractParseOutcome::NoChange);
        match parse_state_extract_ops("{\"ops\":[{\"op\":\"set\",\"name\":\"mood\",\"value\":\"开心\"}]}") {
            ExtractParseOutcome::Ops(ops) => assert_eq!(ops.len(), 1),
            other => panic!("unexpected parse outcome: {:?}", other),
        }
        // 解析失败与合法空 ops 各自对应准确的落库状态；失败只带固定短原因。
        assert_eq!(no_change_attempt(), (STATE_ATTEMPT_NO_CHANGE, 0, ""));
        assert_eq!(
            parse_failure_attempt("抽取结果为空"),
            (STATE_ATTEMPT_FAILED_PARSE, 0, "抽取结果为空"),
        );
        assert_eq!(
            parse_failure_attempt("返回内容不是有效 JSON"),
            (STATE_ATTEMPT_FAILED_PARSE, 0, "返回内容不是有效 JSON"),
        );
        assert_eq!(
            parse_failure_attempt("返回内容缺少状态操作列表"),
            (STATE_ATTEMPT_FAILED_PARSE, 0, "返回内容缺少状态操作列表"),
        );
        assert_eq!(
            parse_failure_attempt("状态操作列表格式不正确"),
            (STATE_ATTEMPT_FAILED_PARSE, 0, "状态操作列表格式不正确"),
        );
    }

    #[test]
    fn state_extract_failure_and_update_status_contract_are_classified() {
        let timeout = ApiError::new(StatusCode::BAD_GATEWAY, "bad_response", "All provider candidates failed: candidate 1: timeout");
        assert_eq!(
            extractor_failure_attempt(&timeout),
            (STATE_ATTEMPT_FAILED_EXTRACTOR, 0, "上游服务失败或超时"),
        );
        let missing_key = ApiError::new(StatusCode::BAD_GATEWAY, "upstream_not_configured", "All provider candidates failed: candidate 1: upstream_not_configured");
        assert_eq!(
            extractor_failure_attempt(&missing_key),
            (STATE_ATTEMPT_FAILED_EXTRACTOR, 0, "抽取通道未配置或缺少密钥"),
        );
        let unsupported = ApiError::new(StatusCode::NOT_IMPLEMENTED, "adapter_not_implemented", "Provider type 'anthropic' is not implemented");
        assert_eq!(
            extractor_failure_attempt(&unsupported),
            (STATE_ATTEMPT_FAILED_EXTRACTOR, 0, "抽取通道类型不支持"),
        );
        let bad_url = ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "upstream_url_not_allowed", "base_url must use https/public address");
        assert_eq!(
            extractor_failure_attempt(&bad_url),
            (STATE_ATTEMPT_FAILED_EXTRACTOR, 0, "抽取通道配置有误"),
        );
        let other = ApiError::new(StatusCode::BAD_GATEWAY, "bad_response", "All provider candidates failed");
        assert_eq!(
            extractor_failure_attempt(&other),
            (STATE_ATTEMPT_FAILED_EXTRACTOR, 0, "抽取调用失败"),
        );
        assert_eq!(
            apply_failure_attempt(StateExtractApplyError::Rejected),
            (STATE_ATTEMPT_FAILED_REJECTED, 0, "状态操作被拒绝"),
        );
        assert_eq!(
            apply_failure_attempt(StateExtractApplyError::Error),
            (STATE_ATTEMPT_ERROR, 0, "状态写入失败"),
        );
        assert_eq!(
            apply_failure_attempt(StateExtractApplyError::RecordFailed),
            (STATE_ATTEMPT_ERROR, 0, "状态抽取记录写入失败"),
        );
        assert_eq!(apply_result_attempt(Ok(2)), (STATE_ATTEMPT_UPDATED, 2, ""));
        assert_eq!(
            apply_result_attempt(Err(StateExtractApplyError::Rejected)),
            (STATE_ATTEMPT_FAILED_REJECTED, 0, "状态操作被拒绝"),
        );
        // 保留旧 update_status 契约：成功/无变化为 updated，跳过类为 skipped，拒绝为 rejected，内部错误为 error。
        assert_eq!(update_status_for_attempt(STATE_ATTEMPT_UPDATED), "updated");
        assert_eq!(update_status_for_attempt(STATE_ATTEMPT_NO_CHANGE), "updated");
        assert_eq!(update_status_for_attempt(STATE_ATTEMPT_SKIPPED_NO_DEFS), "skipped");
        assert_eq!(update_status_for_attempt(STATE_ATTEMPT_FAILED_EXTRACTOR), "skipped");
        assert_eq!(update_status_for_attempt(STATE_ATTEMPT_FAILED_PARSE), "skipped");
        assert_eq!(update_status_for_attempt(STATE_ATTEMPT_FAILED_REJECTED), "rejected");
        assert_eq!(update_status_for_attempt(STATE_ATTEMPT_ERROR), "error");
    }

    #[test]
    fn transaction_open_failure_is_classified_as_error() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        let err = match begin_immediate_state_tx(&mut conn) {
            Ok(_) => panic!("nested immediate transaction should fail"),
            Err(e) => e,
        };
        assert_eq!(err, StateExtractApplyError::Error);
    }

    #[test]
    fn state_extract_apply_counts_ops_and_rejected_ops_map_to_failed_rejected() {
        let db = TempDb::new();
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_chat(&conn, "chat1", "c1", "normal", "2026-12-23T00:00:00.000Z");
            insert_state_def(&conn, "def1", "c1", None, "mood", "心情", "平静");
        }
        let good = vec![
            json!({"op":"set","name":"mood","value":"开心"}),
            json!({"op":"set","name":"mood","value":"平静"}),
        ];
        let result = apply_state_extract_ops_in_db(
            &db.path, "c1", "chat1", "turn1", "msg1", "sea-good",
            "2026-12-23T10:00:00.000Z", &good,
        );
        assert_eq!(result, Ok(2));
        assert_eq!(apply_result_attempt(result), (STATE_ATTEMPT_UPDATED, 2, ""));
        {
            let conn = db.conn();
            let value: String = conn.query_row(
                "SELECT value_json FROM state_values WHERE chat_id='chat1' AND name='mood'",
                [], |r| r.get(0),
            ).unwrap();
            assert_eq!(value, "\"平静\"");
            let changes: i64 = conn.query_row(
                "SELECT COUNT(*) FROM state_changes WHERE chat_id='chat1'", [], |r| r.get(0),
            ).unwrap();
            assert_eq!(changes, 2);
            let attempt: (String, i64, String) = conn.query_row(
                "SELECT status, ops_count, error_message FROM state_extract_attempts WHERE id='sea-good'",
                [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            ).unwrap();
            assert_eq!(attempt.0, STATE_ATTEMPT_UPDATED);
            assert_eq!(attempt.1, 2);
            assert_eq!(attempt.2, "");
        }
        let bad = vec![json!({"op":"set","name":"missing_variable","value":"x"})];
        let failed = apply_state_extract_ops_in_db(
            &db.path, "c1", "chat1", "turn2", "msg2", "sea-bad",
            "2026-12-23T10:01:00.000Z", &bad,
        );
        assert_eq!(failed, Err(StateExtractApplyError::Rejected));
        assert_eq!(
            apply_result_attempt(failed),
            (STATE_ATTEMPT_FAILED_REJECTED, 0, "状态操作被拒绝"),
        );
        let attempts: i64 = db.conn().query_row(
            "SELECT COUNT(*) FROM state_extract_attempts", [], |r| r.get(0),
        ).unwrap();
        assert_eq!(attempts, 1);
    }

    #[tokio::test]
    async fn apply_parsed_state_ops_success_records_updated_attempt() {
        let db = TempDb::new();
        let state = db.state();
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_chat(&conn, "chat1", "c1", "normal", "2026-12-23T00:00:00.000Z");
            insert_state_def(&conn, "def1", "c1", None, "mood", "心情", "平静");
        }
        let snap = apply_parsed_state_ops(
            &state, "c1", "chat1", "turn1", "msg1", "2026-12-23T10:00:00.000Z",
            vec![json!({"op":"set","name":"mood","value":"开心"})],
        ).await;
        assert_eq!(snap["update_status"], "updated");
        let conn = db.conn();
        let row: (String, i64) = conn.query_row(
            "SELECT status, ops_count FROM state_extract_attempts WHERE turn_id='turn1'",
            [], |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(row.0, STATE_ATTEMPT_UPDATED);
        assert_eq!(row.1, 1);
        let changes: i64 = conn.query_row(
            "SELECT COUNT(*) FROM state_changes WHERE chat_id='chat1'", [], |r| r.get(0),
        ).unwrap();
        assert_eq!(changes, 1);
    }

    #[tokio::test]
    async fn apply_parsed_state_ops_attempt_write_failure_rolls_back_and_returns_error() {
        let db = TempDb::new();
        let state = db.state();
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_chat(&conn, "chat1", "c1", "normal", "2026-12-23T00:00:00.000Z");
            insert_state_def(&conn, "def1", "c1", None, "mood", "心情", "平静");
            conn.execute("DROP TABLE state_extract_attempts", []).unwrap();
        }
        let ops = vec![json!({"op":"set","name":"mood","value":"开心"})];
        let direct = apply_state_extract_ops_in_db(
            &db.path, "c1", "chat1", "turn1", "msg1", "sea-fail",
            "2026-12-23T10:00:00.000Z", &ops,
        );
        assert_eq!(direct, Err(StateExtractApplyError::RecordFailed));
        assert_eq!(
            apply_result_attempt(direct),
            (STATE_ATTEMPT_ERROR, 0, "状态抽取记录写入失败"),
        );
        {
            let conn = db.conn();
            let changes: i64 = conn.query_row(
                "SELECT COUNT(*) FROM state_changes WHERE chat_id='chat1'", [], |r| r.get(0),
            ).unwrap();
            assert_eq!(changes, 0);
            let values: i64 = conn.query_row(
                "SELECT COUNT(*) FROM state_values WHERE chat_id='chat1'", [], |r| r.get(0),
            ).unwrap();
            assert_eq!(values, 0);
        }
        let snap = apply_parsed_state_ops(
            &state, "c1", "chat1", "turn2", "msg2", "2026-12-23T10:01:00.000Z", ops,
        ).await;
        assert_eq!(snap["update_status"], "error");
    }

    #[tokio::test]
    async fn finish_state_extract_no_change_records_attempt_and_returns_updated() {
        let db = TempDb::new();
        let state = db.state();
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_chat(&conn, "chat1", "c1", "normal", "2026-12-23T00:00:00.000Z");
        }
        let snap = finish_state_extract(
            &state, "c1", "chat1", "turn1", "msg1", "2026-12-23T10:00:00.000Z",
            STATE_ATTEMPT_NO_CHANGE, 0, "",
        ).await;
        assert_eq!(snap["update_status"], "updated");
        let conn = db.conn();
        let row: (String, i64, String) = conn.query_row(
            "SELECT status, ops_count, error_message FROM state_extract_attempts WHERE turn_id='turn1'",
            [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).unwrap();
        assert_eq!(row.0, STATE_ATTEMPT_NO_CHANGE);
        assert_eq!(row.1, 0);
        assert_eq!(row.2, "");
    }

    #[tokio::test]
    async fn update_state_after_turn_records_skipped_no_defs_attempt() {
        let db = TempDb::new();
        let state = db.state();
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_chat(&conn, "chat1", "c1", "normal", "2026-12-23T00:00:00.000Z");
        }
        let snap = update_state_after_turn(&state, "c1", "chat1", "turn1", "msg1").await;
        assert_eq!(snap["update_status"], "skipped");
        let conn = db.conn();
        let row: (String, String, String, String, String, i64, String, String, String) = conn.query_row(
            "SELECT character_id, chat_id, turn_id, assistant_message_id, status, ops_count, error_message, created_at, finished_at \
             FROM state_extract_attempts WHERE turn_id='turn1'",
            [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?)),
        ).unwrap();
        assert_eq!(row.0, "c1");
        assert_eq!(row.1, "chat1");
        assert_eq!(row.2, "turn1");
        assert_eq!(row.3, "msg1");
        assert_eq!(row.4, STATE_ATTEMPT_SKIPPED_NO_DEFS);
        assert_eq!(row.5, 0);
        assert_eq!(row.6, "当前会话没有可用的状态定义");
        assert!(!row.7.is_empty());
        assert!(!row.8.is_empty());
        let indexes: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name IN \
             ('idx_state_extract_attempts_char_finished', 'idx_state_extract_attempts_turn')",
            [], |r| r.get(0),
        ).unwrap();
        assert_eq!(indexes, 2);
    }

    #[tokio::test]
    async fn update_state_after_turn_attempt_write_failure_returns_error_status() {
        let db = TempDb::new();
        let state = db.state();
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_chat(&conn, "chat1", "c1", "normal", "2026-12-23T00:00:00.000Z");
            conn.execute("DROP TABLE state_extract_attempts", []).unwrap();
        }
        let snap = update_state_after_turn(&state, "c1", "chat1", "turn1", "msg1").await;
        assert_eq!(snap["update_status"], "error");
    }

    #[tokio::test]
    async fn update_state_after_turn_prep_read_failure_records_error() {
        let db = TempDb::new();
        let state = db.state();
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_chat(&conn, "chat1", "c1", "normal", "2026-12-23T00:00:00.000Z");
            insert_state_def(&conn, "def1", "c1", None, "mood", "心情", "平静");
            conn.execute("DROP TABLE messages", []).unwrap();
        }
        let snap = update_state_after_turn(&state, "c1", "chat1", "turn1", "msg1").await;
        assert_eq!(snap["update_status"], "error");
        let conn = db.conn();
        let row: (String, String) = conn.query_row(
            "SELECT status, error_message FROM state_extract_attempts WHERE turn_id='turn1'",
            [], |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(row.0, STATE_ATTEMPT_ERROR);
        assert_eq!(row.1, "读取状态上下文失败");
    }

    #[tokio::test]
    async fn update_state_after_turn_snapshot_read_failure_records_error() {
        let db = TempDb::new();
        let state = db.state();
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_chat(&conn, "chat1", "c1", "normal", "2026-12-23T00:00:00.000Z");
            insert_state_def(&conn, "def1", "c1", None, "mood", "心情", "平静");
            conn.execute("DROP TABLE state_values", []).unwrap();
        }
        let snap = update_state_after_turn(&state, "c1", "chat1", "turn1", "msg1").await;
        assert_eq!(snap["update_status"], "error");
        let conn = db.conn();
        let row: (String, String) = conn.query_row(
            "SELECT status, error_message FROM state_extract_attempts WHERE turn_id='turn1'",
            [], |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(row.0, STATE_ATTEMPT_ERROR);
        assert_eq!(row.1, "读取状态快照失败");
    }

    struct TestEnvRestore { key: &'static str, old: Option<String> }
    impl TestEnvRestore {
        fn set(key: &'static str, value: &str) -> Self {
            let old = std::env::var(key).ok();
            std::env::set_var(key, value);
            Self { key, old }
        }
    }
    impl Drop for TestEnvRestore {
        fn drop(&mut self) {
            match &self.old {
                Some(v) => std::env::set_var(self.key, v.as_str()),
                None => std::env::remove_var(self.key),
            }
        }
    }

    #[tokio::test]
    async fn get_state_auto_installs_default_template_idempotently() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_chat(&conn, "chat1", "c1", "normal", "2026-12-23T00:00:00.000Z");
            conn.execute("UPDATE characters SET active_chat_id='chat1' WHERE id='c1'", []).unwrap();
        }
        let Json(first) = get_state(State(state.clone()), headers.clone(), AxumPath("c1".to_string()), Query(query(&[]))).await.unwrap();
        let names: Vec<&str> = first["items"].as_array().unwrap().iter().filter_map(|i| i["name"].as_str()).collect();
        for expected in ["current_status", "current_activity", "current_time", "current_location", "present_characters", "mood", "promises", "plot_progress"] {
            assert!(names.contains(&expected), "首次打开应自动补齐默认状态项 {expected}: {names:?}");
        }
        let count1: i64 = db.conn().query_row("SELECT COUNT(*) FROM state_defs WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(count1, 8);
        let Json(second) = get_state(State(state.clone()), headers.clone(), AxumPath("c1".to_string()), Query(query(&[]))).await.unwrap();
        let count2: i64 = db.conn().query_row("SELECT COUNT(*) FROM state_defs WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(count2, 8, "自动模板必须幂等");
        assert_eq!(second["items"].as_array().unwrap().len(), 8);
    }

    #[test]
    fn ensure_default_state_defs_upgrades_old_template_without_overwriting_existing() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1");
        for (i, (name, label)) in [("current_time", "当前时间"), ("current_location", "当前地点"), ("present_characters", "在场人物"), ("mood", "我的心情"), ("promises", "已答应的事"), ("plot_progress", "剧情进度")].iter().enumerate() {
            insert_state_def(&conn, &format!("old-{i}"), "c1", None, name, label, "");
        }
        ensure_default_state_defs(&conn, "c1").unwrap();
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM state_defs WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 8, "旧六项模板应补齐 current_status/current_activity");
        let status_label: String = conn.query_row("SELECT label FROM state_defs WHERE character_id='c1' AND name='mood'", [], |r| r.get(0)).unwrap();
        assert_eq!(status_label, "我的心情", "补齐不得覆盖已有自定义标签");
        ensure_default_state_defs(&conn, "c1").unwrap();
        let count2: i64 = conn.query_row("SELECT COUNT(*) FROM state_defs WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(count2, 8, "重复初始化幂等");
    }

    #[test]
    fn ensure_default_state_defs_repairs_reversed_name_label_template() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1");
        insert_state_def(&conn, "swapped-time", "c1", None, "当前时间", "current_time", "");
        ensure_default_state_defs(&conn, "c1").unwrap();
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM state_defs WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 8, "反转模板应被识别并补齐到 8 项");
        let fixed: i64 = conn.query_row("SELECT COUNT(*) FROM state_defs WHERE character_id='c1' AND name='current_time' AND label='当前时间'", [], |r| r.get(0)).unwrap();
        assert_eq!(fixed, 1, "name/label 写反的旧行应原地修正");
        let leftover: i64 = conn.query_row("SELECT COUNT(*) FROM state_defs WHERE character_id='c1' AND name='当前时间'", [], |r| r.get(0)).unwrap();
        assert_eq!(leftover, 0);
    }

    #[test]
    fn snapshot_migrates_legacy_once_and_explicit_empty_is_authoritative() {
        let db = TempDb::new();
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_chat(&conn, "chat1", "c1", "normal", "2026-12-23T00:00:00.000Z");
            insert_state_def(&conn, "d-status", "c1", None, "current_status", "当前状态", "");
            insert_state_def(&conn, "d-mood", "c1", None, "mood", "情绪", "");
            insert_state_def(&conn, "d-loc", "c1", None, "current_location", "当前地点", "");
            insert_state_def(&conn, "d-act", "c1", None, "current_activity", "当前活动", "");
            conn.execute(
                "INSERT INTO character_states(character_id,current_status,emotion,location,activity) VALUES(?,?,?,?,?)",
                params!["c1", "旧状态：工作中", "旧心情：平静", "旧地点：书房", "旧活动：写作"],
            ).unwrap();
        }
        let conn = db.conn();
        let snap = snapshot_for(&conn, "c1", Some("chat1")).unwrap();
        let get = |snap: &Value, name: &str| snap["items"].as_array().unwrap().iter().find(|i| i["name"] == name).unwrap()["value"].clone();
        assert_eq!(get(&snap, "current_status"), json!("旧状态：工作中"));
        assert_eq!(get(&snap, "mood"), json!("旧心情：平静"));
        assert_eq!(get(&snap, "current_location"), json!("旧地点：书房"));
        assert_eq!(get(&snap, "current_activity"), json!("旧活动：写作"));
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM state_values WHERE chat_id='chat1'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 4, "首次打开无新值的 chat 应迁移旧字段");
        let flag: i64 = conn.query_row("SELECT state_initialized FROM chats WHERE id='chat1'", [], |r| r.get(0)).unwrap();
        assert_eq!(flag, 1, "首次迁移后 chat 应打上权威初始化标记");
        // 显式空值与已删除项在初始化后是权威：不得回退旧 character_states。
        conn.execute(
            "UPDATE state_values SET value_json=? WHERE chat_id='chat1' AND name='current_status'",
            params![json!("").to_string()],
        ).unwrap();
        conn.execute("DELETE FROM state_values WHERE chat_id='chat1' AND name='current_location'", []).unwrap();
        let snap2 = snapshot_for(&conn, "c1", Some("chat1")).unwrap();
        assert_eq!(get(&snap2, "current_status"), json!(""), "显式空状态不得复活旧值");
        assert_eq!(get(&snap2, "current_location"), json!(""), "已删除项取初始值，不得复活旧地点");
        assert_eq!(get(&snap2, "mood"), json!("旧心情：平静"), "未清除的迁移值保持");
    }

    #[test]
    fn partial_old_chat_fills_missing_legacy_fields_without_overwriting_existing() {
        let db = TempDb::new();
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_chat(&conn, "chat1", "c1", "normal", "2026-12-23T00:00:00.000Z");
            for (id, name, label) in [
                ("d1", "current_status", "当前状态"), ("d2", "mood", "情绪"),
                ("d3", "current_location", "当前地点"), ("d4", "current_activity", "当前活动"),
            ] { insert_state_def(&conn, id, "c1", None, name, label, ""); }
            conn.execute(
                "INSERT INTO character_states(character_id,current_status,emotion,location,activity) VALUES(?,?,?,?,?)",
                params!["c1", "旧状态", "旧心情", "旧地点", "旧活动"],
            ).unwrap();
            insert_state_value(&conn, "chat1", "mood", "已有新心情", None);
        }
        let conn = db.conn();
        let snap = snapshot_for(&conn, "c1", Some("chat1")).unwrap();
        let get = |name: &str| snap["items"].as_array().unwrap().iter().find(|i| i["name"] == name).unwrap()["value"].clone();
        assert_eq!(get("mood"), json!("已有新心情"), "已有 state_values 不得被旧值覆盖");
        assert_eq!(get("current_status"), json!("旧状态"), "缺少的旧字段应逐项补齐");
        assert_eq!(get("current_location"), json!("旧地点"));
        assert_eq!(get("current_activity"), json!("旧活动"));
        let flag: i64 = conn.query_row("SELECT state_initialized FROM chats WHERE id='chat1'", [], |r| r.get(0)).unwrap();
        assert_eq!(flag, 1);
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM state_values WHERE chat_id='chat1'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 4);
    }

    #[test]
    fn old_role_without_defs_prompt_does_not_mark_before_template_install() {
        let db = TempDb::new();
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_chat(&conn, "chat1", "c1", "normal", "2026-12-23T00:00:00.000Z");
            conn.execute(
                "INSERT INTO character_states(character_id,current_status,emotion,location,activity) VALUES(?,?,?,?,?)",
                params!["c1", "旧状态", "旧心情", "旧地点", "旧活动"],
            ).unwrap();
        }
        let conn = db.conn();
        let prompt_before = prompt_snapshot_text(&conn, "c1", "chat1", 600).unwrap();
        assert!(prompt_before.is_empty());
        let flag_before: i64 = conn.query_row("SELECT state_initialized FROM chats WHERE id='chat1'", [], |r| r.get(0)).unwrap();
        assert_eq!(flag_before, 0, "无 defs 的旧角色不得提前打初始化标记");
        ensure_default_state_defs(&conn, "c1").unwrap();
        let prompt_after = prompt_snapshot_text(&conn, "c1", "chat1", 600).unwrap();
        assert!(prompt_after.contains("当前状态：旧状态") && prompt_after.contains("当前地点：旧地点"), "安装默认模板后应迁移旧字段: {prompt_after}");
        let flag_after: i64 = conn.query_row("SELECT state_initialized FROM chats WHERE id='chat1'", [], |r| r.get(0)).unwrap();
        assert_eq!(flag_after, 1);
    }

    #[tokio::test]
    async fn first_extraction_updating_only_mood_keeps_migrated_legacy_baseline_fields() {
        let db = TempDb::new();
        let state = db.state();
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_chat(&conn, "chat1", "c1", "normal", "2026-12-23T00:00:00.000Z");
            for (id, name, label) in [
                ("d1", "current_status", "当前状态"), ("d2", "mood", "情绪"),
                ("d3", "current_location", "当前地点"), ("d4", "current_activity", "当前活动"),
            ] { insert_state_def(&conn, id, "c1", None, name, label, ""); }
            conn.execute(
                "INSERT INTO character_states(character_id,current_status,emotion,location,activity) VALUES(?,?,?,?,?)",
                params!["c1", "旧状态", "旧心情", "旧地点", "旧活动"],
            ).unwrap();
            conn.execute(
                "INSERT INTO messages(id,chat_id,character_id,role,content,turn_id,created_at) VALUES('msg-mood','chat1','c1','assistant','回复','turn-mood','2026-12-23T00:00:01.000Z')", [],
            ).unwrap();
        }
        let snap = apply_parsed_state_ops(
            &state, "c1", "chat1", "turn-mood", "msg-mood", "2026-12-23T10:00:00.000Z",
            vec![json!({"op":"set","name":"mood","value":"开心"})],
        ).await;
        assert_eq!(snap["update_status"], "updated");
        let conn = db.conn();
        let value_of = |snap: &Value, name: &str| snap["items"].as_array().unwrap().iter().find(|i| i["name"] == name).unwrap()["value"].clone();
        assert_eq!(value_of(&snap, "mood"), json!("开心"));
        assert_eq!(value_of(&snap, "current_status"), json!("旧状态"), "只更新 mood 时迁移的 current_status 不得丢");
        assert_eq!(value_of(&snap, "current_location"), json!("旧地点"));
        assert_eq!(value_of(&snap, "current_activity"), json!("旧活动"));
        // 再跑一次重算（活跃变更仍只有 mood）也应保留其余迁移基线。
        recompute_state_for_chat(&conn, "c1", "chat1").unwrap();
        let top = snapshot_for(&conn, "c1", Some("chat1")).unwrap();
        assert_eq!(value_of(&top, "mood"), json!("开心"));
        assert_eq!(value_of(&top, "current_status"), json!("旧状态"));
        assert_eq!(value_of(&top, "current_location"), json!("旧地点"));
        assert_eq!(value_of(&top, "current_activity"), json!("旧活动"));
    }

    #[test]
    fn first_new_chat_migrates_legacy_states_once_and_keeps_multi_chat_isolation() {
        let db = TempDb::new();
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_chat(&conn, "chat1", "c1", "normal", "2026-12-23T00:00:00.000Z");
            insert_chat(&conn, "chat2", "c1", "normal", "2026-12-23T00:01:00.000Z");
            insert_chat(&conn, "stage1", "c1", "theater", "2026-12-23T00:02:00.000Z");
            for (id, name, label) in [
                ("d1", "current_status", "当前状态"), ("d2", "mood", "情绪"),
                ("d3", "current_location", "当前地点"), ("d4", "current_activity", "当前活动"),
            ] { insert_state_def(&conn, id, "c1", None, name, label, ""); }
            conn.execute(
                "INSERT INTO character_states(character_id,current_status,emotion,location,activity) VALUES(?,?,?,?,?)",
                params!["c1", "旧状态", "旧心情", "旧地点", "旧活动"],
            ).unwrap();
        }
        {
            let conn = db.conn();
            let snap1 = snapshot_for(&conn, "c1", Some("chat1")).unwrap();
            assert_eq!(snap1["items"].as_array().unwrap().iter().find(|i| i["name"] == "current_status").unwrap()["value"], json!("旧状态"));
            let count1: i64 = conn.query_row("SELECT COUNT(*) FROM state_values WHERE chat_id='chat1'", [], |r| r.get(0)).unwrap();
            assert_eq!(count1, 4, "首次打开无新值的 chat1 应迁移 4 个旧字段");
            conn.execute(
                "UPDATE state_values SET value_json=? WHERE chat_id='chat1' AND name='current_status'",
                params![json!("聊天1新状态").to_string()],
            ).unwrap();
            let snap1b = snapshot_for(&conn, "c1", Some("chat1")).unwrap();
            assert_eq!(snap1b["items"].as_array().unwrap().iter().find(|i| i["name"] == "current_status").unwrap()["value"], json!("聊天1新状态"), "已有新值时再次读取不得覆盖");
            let snap2 = snapshot_for(&conn, "c1", Some("chat2")).unwrap();
            assert_eq!(snap2["items"].as_array().unwrap().iter().find(|i| i["name"] == "current_status").unwrap()["value"], json!("旧状态"), "另一个新 chat 应各自从旧数据初始化");
            let count_chat1: i64 = conn.query_row("SELECT COUNT(*) FROM state_values WHERE chat_id='chat1'", [], |r| r.get(0)).unwrap();
            let count_chat2: i64 = conn.query_row("SELECT COUNT(*) FROM state_values WHERE chat_id='chat2'", [], |r| r.get(0)).unwrap();
            assert_eq!(count_chat1, 4);
            assert_eq!(count_chat2, 4);
            let stage_snap = snapshot_for(&conn, "c1", Some("stage1")).unwrap();
            assert_eq!(stage_snap["items"].as_array().unwrap().iter().find(|i| i["name"] == "current_status").unwrap()["value"], json!("旧状态"), "舞台 scope 按其 chat_id 独立迁移");
            let count_stage: i64 = conn.query_row("SELECT COUNT(*) FROM state_values WHERE chat_id='stage1'", [], |r| r.get(0)).unwrap();
            assert_eq!(count_stage, 4);
        }
    }

    #[derive(Clone)]
    struct ExtractSeen(Arc<Mutex<Vec<String>>>);

    async fn mock_extract_fail_main_ok(State(seen): State<ExtractSeen>, Json(body): Json<Value>) -> (StatusCode, Json<Value>) {
        let model = body["model"].as_str().unwrap_or("").to_string();
        seen.0.lock().unwrap().push(model.clone());
        if model.contains("extract") {
            (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error":"boom"})))
        } else {
            (StatusCode::OK, Json(json!({"choices":[{"message":{"content":"{\"ops\":[]}"}}]})))
        }
    }

    async fn mock_state_all_fail(State(seen): State<ExtractSeen>, Json(body): Json<Value>) -> (StatusCode, Json<Value>) {
        seen.0.lock().unwrap().push(body["model"].as_str().unwrap_or("").to_string());
        (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error":"boom"})))
    }

    #[derive(Clone)]
    struct ScriptState { seen: Arc<Mutex<Vec<String>>>, replies: Arc<Mutex<Vec<String>>> }

    async fn mock_state_script(State(st): State<ScriptState>, Json(body): Json<Value>) -> (StatusCode, Json<Value>) {
        st.seen.lock().unwrap().push(body["model"].as_str().unwrap_or("").to_string());
        let kind = {
            let mut q = st.replies.lock().unwrap();
            if q.is_empty() { "network".to_string() } else { q.remove(0) }
        };
        match kind.as_str() {
            "badjson" => (StatusCode::OK, Json(json!({"choices":[{"message":{"content":"not json"}}]}))),
            "invalid_ops" => (StatusCode::OK, Json(json!({"choices":[{"message":{"content":"{\"ops\":[{\"op\":\"set\",\"name\":\"missing_variable\",\"value\":\"x\"}]}"}}]}))),
            "valid_ops" => (StatusCode::OK, Json(json!({"choices":[{"message":{"content":"{\"ops\":[{\"op\":\"set\",\"name\":\"mood\",\"value\":\"开心\"}]}"}}]}))),
            _ => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error":"boom"}))),
        }
    }


    async fn serve_state_mock(router: axum::Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { let _ = axum::serve(listener, router).await; });
        format!("http://127.0.0.1:{port}/v1")
    }

    fn write_state_provider_config(dir: &std::path::Path, base: &str) -> (PathBuf, PathBuf) {
        let providers = dir.join("state_providers.json");
        let keys = dir.join("state_keys.json");
        std::fs::write(&providers, json!({
            "main": {"type":"openai","base_url":base,"api_key_env":"STATE_TEST_KEY","default_model":"main-model","timeout_s":2.0,"stream":false,"max_tokens_field":"max_tokens"},
            "extractor": {"type":"openai","base_url":base,"api_key_env":"STATE_TEST_KEY","default_model":"extract-model","timeout_s":2.0,"stream":false,"max_tokens_field":"max_tokens"}
        }).to_string()).unwrap();
        std::fs::write(&keys, json!({"STATE_TEST_KEY":"sk-state-test"}).to_string()).unwrap();
        (providers, keys)
    }

    #[tokio::test]
    async fn update_state_after_turn_retries_and_falls_back_to_main_channel() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let state = db.state();
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_chat(&conn, "chat1", "c1", "normal", "2026-12-23T00:00:00.000Z");
            insert_state_def(&conn, "def1", "c1", None, "mood", "心情", "平静");
        }
        let seen = ExtractSeen(Arc::new(Mutex::new(Vec::new())));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_extract_fail_main_ok)).with_state(seen.clone());
        let base = serve_state_mock(router).await;
        let (providers, keys) = write_state_provider_config(&db.dir, &base);
        let _e1 = TestEnvRestore::set("PROVIDERS_CONFIG", &providers.to_string_lossy());
        let _e2 = TestEnvRestore::set("PROVIDER_KEYS_FILE", &keys.to_string_lossy());
        let _e3 = TestEnvRestore::set("UPSTREAM_ALLOW_PRIVATE", "1");
        let _e4 = TestEnvRestore::set("STATE_EXTRACT_TIMEOUT_S", "2");
        let snap = update_state_after_turn(&state, "c1", "chat1", "turn1", "msg1").await;
        assert_eq!(snap["update_status"], "updated", "extractor 失败后主通道解析空 ops 应视为无变化成功");
        let models = seen.0.lock().unwrap().clone();
        assert_eq!(models.first().map(String::as_str), Some("extract-model"), "先走抽取通道");
        assert_eq!(models.get(1).map(String::as_str), Some("main-model"), "抽取失败应回退聊天主通道");
        let status: String = db.conn().query_row("SELECT status FROM state_extract_attempts WHERE turn_id='turn1'", [], |r| r.get(0)).unwrap();
        assert_eq!(status, STATE_ATTEMPT_NO_CHANGE);
    }

    #[tokio::test]
    async fn update_state_after_turn_retries_at_most_twice_and_records_reason() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let state = db.state();
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_chat(&conn, "chat1", "c1", "normal", "2026-12-23T00:00:00.000Z");
            insert_state_def(&conn, "def1", "c1", None, "mood", "心情", "平静");
        }
        let seen = ExtractSeen(Arc::new(Mutex::new(Vec::new())));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_state_all_fail)).with_state(seen.clone());
        let base = serve_state_mock(router).await;
        let (providers, keys) = write_state_provider_config(&db.dir, &base);
        let _e1 = TestEnvRestore::set("PROVIDERS_CONFIG", &providers.to_string_lossy());
        let _e2 = TestEnvRestore::set("PROVIDER_KEYS_FILE", &keys.to_string_lossy());
        let _e3 = TestEnvRestore::set("UPSTREAM_ALLOW_PRIVATE", "1");
        let _e4 = TestEnvRestore::set("STATE_EXTRACT_TIMEOUT_S", "2");
        let snap = update_state_after_turn(&state, "c1", "chat1", "turn1", "msg1").await;
        assert_eq!(snap["update_status"], "skipped");
        let models = seen.0.lock().unwrap().clone();
        assert_eq!(models.len(), 3, "首次 + 最多重试 2 次，共 3 次尝试: {models:?}");
        assert_eq!(models[0], "extract-model");
        assert_eq!(models[1], "main-model");
        assert_eq!(models[2], "main-model");
        let (status, reason): (String, String) = db.conn().query_row(
            "SELECT status, error_message FROM state_extract_attempts WHERE turn_id='turn1'", [], |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(status, STATE_ATTEMPT_FAILED_EXTRACTOR);
        assert!(!reason.is_empty(), "失败原因必须写入 attempts");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_get_state_initializes_default_template_once() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_chat(&conn, "chat1", "c1", "normal", "2026-12-23T00:00:00.000Z");
            conn.execute("UPDATE characters SET active_chat_id='chat1' WHERE id='c1'", []).unwrap();
        }
        let mut handles = Vec::new();
        for _ in 0..8 {
            let st = state.clone();
            let hd = headers.clone();
            handles.push(tokio::spawn(async move {
                get_state(State(st), hd, AxumPath("c1".to_string()), Query(query(&[]))).await
            }));
        }
        for handle in handles {
            let Json(snap) = handle.await.unwrap().unwrap();
            assert_eq!(snap["items"].as_array().unwrap().len(), 8);
        }
        let count: i64 = db.conn().query_row("SELECT COUNT(*) FROM state_defs WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 8, "并发首次打开只初始化一份默认模板");
    }

    #[tokio::test]
    async fn current_status_update_prefers_chat_state_without_overwriting_manual_character_states() {
        let db = TempDb::new();
        let state = db.state();
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_chat(&conn, "chat1", "c1", "normal", "2026-12-23T00:00:00.000Z");
            conn.execute("UPDATE characters SET active_chat_id='chat1' WHERE id='c1'", []).unwrap();
            insert_state_def(&conn, "d-status", "c1", None, "current_status", "当前状态", "初始状态");
            insert_state_def(&conn, "d-mood", "c1", None, "mood", "情绪", "平静");
            conn.execute(
                "INSERT INTO character_states(character_id,current_status,status_updated_at) VALUES('c1','手动状态','2026-12-23T09:00:00.000Z')", [],
            ).unwrap();
        }
        let snap = apply_parsed_state_ops(
            &state, "c1", "chat1", "turn1", "msg1", "2026-12-23T10:00:00.000Z",
            vec![json!({"op":"set","name":"current_status","value":"新状态"}), json!({"op":"set","name":"mood","value":"开心"})],
        ).await;
        assert_eq!(snap["update_status"], "updated");
        let conn = db.conn();
        let (manual_status, manual_updated): (String, Option<String>) = conn.query_row(
            "SELECT current_status, status_updated_at FROM character_states WHERE character_id='c1'", [], |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(manual_status, "手动状态", "后台抽取不得覆盖共享的手动状态字段");
        assert_eq!(manual_updated.as_deref(), Some("2026-12-23T09:00:00.000Z"), "手动状态时间戳也不得被抽取改动");
        let stored: String = conn.query_row("SELECT value_json FROM state_values WHERE chat_id='chat1' AND name='current_status'", [], |r| r.get(0)).unwrap();
        assert_eq!(stored, "\"新状态\"");
        let top = snapshot_for(&conn, "c1", Some("chat1")).unwrap();
        let top_status = top["items"].as_array().unwrap().iter().find(|i| i["name"] == "current_status").unwrap()["value"].as_str().unwrap();
        assert_eq!(top_status, "新状态");
        let prompt = prompt_snapshot_text(&conn, "c1", "chat1", 600).unwrap();
        assert!(prompt.contains("当前状态：新状态") && !prompt.contains("手动状态"), "提示词状态快照应与顶部一致: {prompt}");
        let life = crate::life_api::current_context_text_for_chat(&conn, "c1", Some("chat1"));
        assert!(life.contains("当前状态：新状态") && !life.contains("手动状态"), "提示词生活上下文应优先读当前 chat 状态: {life}");
        let msgs = crate::prompt::build_messages(&conn, "c1", Some("chat1"), "你好", &[], "chat", false, "off", Some(8000), Some(500), &[]).unwrap();
        let system_full: String = msgs.iter().filter(|m| m["role"] == "system")
            .filter_map(|m| m["content"].as_str()).collect::<Vec<_>>().join("\n");
        let system = system_full.as_str();
        assert!(system.contains("当前状态：新状态") && !system.contains("手动状态"), "提示词应读取当前 chat 状态且不复活手动旧值");
        assert_eq!(system.matches("当前状态：").count(), 1, "提示词只应注入一份当前状态");
    }

    #[tokio::test]
    async fn chat_a_b_and_theater_state_are_isolated_and_do_not_touch_shared_manual_state() {
        let db = TempDb::new();
        let state = db.state();
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_chat(&conn, "chat_a", "c1", "normal", "2026-12-23T00:00:00.000Z");
            insert_chat(&conn, "chat_b", "c1", "normal", "2026-12-23T00:01:00.000Z");
            insert_chat(&conn, "stage1", "c1", "theater", "2026-12-23T00:02:00.000Z");
            conn.execute("UPDATE characters SET active_chat_id='chat_a' WHERE id='c1'", []).unwrap();
            insert_state_def(&conn, "d-status", "c1", None, "current_status", "当前状态", "初始状态");
            insert_state_def(&conn, "d-mood", "c1", None, "mood", "情绪", "平静");
            conn.execute(
                "INSERT INTO character_states(character_id,current_status,status_updated_at) VALUES('c1','共享手动状态','2026-12-23T09:00:00.000Z')", [],
            ).unwrap();
        }
        // 先各自首次打开（迁移共享旧值并打标），之后 A 和舞台各自抽取，B 保持迁移后的手动值。
        let _ = snapshot_for(&db.conn(), "c1", Some("chat_a")).unwrap();
        let _ = snapshot_for(&db.conn(), "c1", Some("chat_b")).unwrap();
        let _ = snapshot_for(&db.conn(), "c1", Some("stage1")).unwrap();
        let _ = apply_parsed_state_ops(
            &state, "c1", "chat_a", "turn-a", "msg-a", "2026-12-23T10:00:00.000Z",
            vec![json!({"op":"set","name":"current_status","value":"A聊天状态"})],
        ).await;
        let snap_stage = apply_parsed_state_ops(
            &state, "c1", "stage1", "turn-s", "msg-s", "2026-12-23T10:01:00.000Z",
            vec![json!({"op":"set","name":"current_status","value":"舞台状态"})],
        ).await;
        assert_eq!(snap_stage["update_status"], "updated");
        let conn = db.conn();
        let status_of = |chat: &str| {
            let snap = snapshot_for(&conn, "c1", Some(chat)).unwrap();
            snap["items"].as_array().unwrap().iter().find(|i| i["name"] == "current_status").unwrap()["value"].as_str().unwrap_or("").to_string()
        };
        assert_eq!(status_of("chat_a"), "A聊天状态");
        assert_eq!(status_of("chat_b"), "共享手动状态", "B 聊天不受 A/舞台抽取影响");
        assert_eq!(status_of("stage1"), "舞台状态");
        assert!(prompt_snapshot_text(&conn, "c1", "chat_a", 600).unwrap().contains("当前状态：A聊天状态"));
        let prompt_b = prompt_snapshot_text(&conn, "c1", "chat_b", 600).unwrap();
        assert!(prompt_b.contains("当前状态：共享手动状态") && !prompt_b.contains("A聊天状态") && !prompt_b.contains("舞台状态"));
        let prompt_stage = prompt_snapshot_text(&conn, "c1", "stage1", 600).unwrap();
        assert!(prompt_stage.contains("当前状态：舞台状态") && !prompt_stage.contains("A聊天状态"));
        assert!(crate::life_api::current_context_text_for_chat(&conn, "c1", Some("chat_a")).contains("当前状态：A聊天状态"));
        assert!(crate::life_api::current_context_text_for_chat(&conn, "c1", Some("chat_b")).contains("当前状态：共享手动状态"));
        assert!(crate::life_api::current_context_text_for_chat(&conn, "c1", Some("stage1")).contains("当前状态：舞台状态"));
        let shared: (String, Option<String>) = conn.query_row(
            "SELECT current_status, status_updated_at FROM character_states WHERE character_id='c1'", [], |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(shared.0, "共享手动状态", "聊/舞台抽取都不得写共享 character_states");
        assert_eq!(shared.1.as_deref(), Some("2026-12-23T09:00:00.000Z"));
    }

    #[tokio::test]
    async fn recompute_or_remove_does_not_resurrect_legacy_status() {
        let db = TempDb::new();
        let state = db.state();
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_chat(&conn, "chat1", "c1", "normal", "2026-12-23T00:00:00.000Z");
            insert_state_def(&conn, "d-status", "c1", None, "current_status", "当前状态", "");
            conn.execute("UPDATE state_defs SET allow_remove=1 WHERE id='d-status'", []).unwrap();
            conn.execute(
                "INSERT INTO character_states(character_id,current_status) VALUES('c1','旧状态')", [],
            ).unwrap();
            conn.execute(
                "INSERT INTO messages(id,chat_id,character_id,role,content,turn_id,created_at) VALUES('msg1','chat1','c1','assistant','回复1','turn1','2026-12-23T00:00:01.000Z')", [],
            ).unwrap();
        }
        let snap = apply_parsed_state_ops(
            &state, "c1", "chat1", "turn1", "msg1", "2026-12-23T10:00:00.000Z",
            vec![json!({"op":"set","name":"current_status","value":"新状态"})],
        ).await;
        assert_eq!(snap["update_status"], "updated");
        assert_eq!(snap["items"].as_array().unwrap().iter().find(|i| i["name"] == "current_status").unwrap()["value"], json!("新状态"));
        {
            let conn = db.conn();
            conn.execute(
                "INSERT INTO messages(id,chat_id,character_id,role,content,turn_id,created_at) VALUES('msg2','chat1','c1','assistant','回复2','turn2','2026-12-23T00:00:02.000Z')", [],
            ).unwrap();
        }
        let removed = apply_parsed_state_ops(
            &state, "c1", "chat1", "turn2", "msg2", "2026-12-23T10:01:00.000Z",
            vec![json!({"op":"remove","name":"current_status"})],
        ).await;
        assert_eq!(removed["update_status"], "updated");
        assert_eq!(removed["items"].as_array().unwrap().iter().find(|i| i["name"] == "current_status").unwrap()["value"], Value::Null, "remove 后顶部显示空值");
        let conn = db.conn();
        let prompt_removed = prompt_snapshot_text(&conn, "c1", "chat1", 600).unwrap();
        assert!(!prompt_removed.contains("旧状态") && !prompt_removed.contains("新状态"), "remove 后提示词不得复活旧值: {prompt_removed}");
        // 重新生成无有效状态变更：重算清空后只能取初始值，不得回退旧 character_states。
        conn.execute("DELETE FROM state_changes WHERE chat_id='chat1'", []).unwrap();
        // messages 为 append-only，不能删除；清空 state_changes 后重算即可验证无有效变更。
        recompute_state_for_chat(&conn, "c1", "chat1").unwrap();
        let top = snapshot_for(&conn, "c1", Some("chat1")).unwrap();
        let status = top["items"].as_array().unwrap().iter().find(|i| i["name"] == "current_status").unwrap()["value"].as_str().unwrap_or("");
        assert_eq!(status, "", "重算无状态变更后应取初始值，不得复活旧值");
        let prompt = prompt_snapshot_text(&conn, "c1", "chat1", 600).unwrap();
        assert!(!prompt.contains("旧状态") && !prompt.contains("新状态"), "重算后提示词不得显示旧状态: {prompt}");
    }

    async fn setup_state_script_db(script: &[&str]) -> (TempDb, crate::AppState, ExtractSeen, TestEnvRestore, TestEnvRestore, TestEnvRestore, TestEnvRestore) {
        let db = TempDb::new();
        let state = db.state();
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_chat(&conn, "chat1", "c1", "normal", "2026-12-23T00:00:00.000Z");
            insert_state_def(&conn, "def1", "c1", None, "mood", "心情", "平静");
        }
        let seen = ExtractSeen(Arc::new(Mutex::new(Vec::new())));
        let script_state = ScriptState {
            seen: seen.0.clone(),
            replies: Arc::new(Mutex::new(script.iter().map(|s| s.to_string()).collect())),
        };
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_state_script)).with_state(script_state);
        let base = serve_state_mock(router).await;
        let (providers, keys) = write_state_provider_config(&db.dir, &base);
        let e1 = TestEnvRestore::set("PROVIDERS_CONFIG", &providers.to_string_lossy());
        let e2 = TestEnvRestore::set("PROVIDER_KEYS_FILE", &keys.to_string_lossy());
        let e3 = TestEnvRestore::set("UPSTREAM_ALLOW_PRIVATE", "1");
        let e4 = TestEnvRestore::set("STATE_EXTRACT_TIMEOUT_S", "2");
        (db, state, seen, e1, e2, e3, e4)
    }

    #[tokio::test]
    async fn update_state_after_turn_retries_rejected_ops_on_main_channel() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (db, state, seen, _e1, _e2, _e3, _e4) = setup_state_script_db(&["invalid_ops", "valid_ops"]).await;
        let snap = update_state_after_turn(&state, "c1", "chat1", "turn1", "msg1").await;
        assert_eq!(snap["update_status"], "updated", "extractor 语法合法但语义拒绝后，应重试 main 成功");
        let models = seen.0.lock().unwrap().clone();
        assert_eq!(models, vec!["extract-model", "main-model"]);
        let conn = db.conn();
        let mood: String = conn.query_row("SELECT value_json FROM state_values WHERE chat_id='chat1' AND name='mood'", [], |r| r.get(0)).unwrap();
        assert_eq!(mood, "\"开心\"");
        let (count, status): (i64, String) = conn.query_row(
            "SELECT COUNT(*), MAX(status) FROM state_extract_attempts WHERE turn_id='turn1'", [], |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(count, 1, "被拒绝的临时 attempt 应清理，只保留最终成功记录");
        assert_eq!(status, STATE_ATTEMPT_UPDATED);
    }

    #[tokio::test]
    async fn transient_attempt_cleanup_keeps_existing_same_turn_attempts() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (db, state, _seen, _e1, _e2, _e3, _e4) = setup_state_script_db(&["invalid_ops", "valid_ops"]).await;
        {
            let conn = db.conn();
            conn.execute(
                "INSERT INTO state_extract_attempts(id,character_id,chat_id,turn_id,assistant_message_id,status,ops_count,error_message,created_at,finished_at) \
                 VALUES('old-fail','c1','chat1','turn1','msg0',? ,0,'既有失败记录','2026-12-23T00:00:00.000Z','2026-12-23T00:00:01.000Z')",
                params![STATE_ATTEMPT_FAILED_EXTRACTOR],
            ).unwrap();
        }
        let snap = update_state_after_turn(&state, "c1", "chat1", "turn1", "msg1").await;
        assert_eq!(snap["update_status"], "updated");
        let conn = db.conn();
        let old: i64 = conn.query_row("SELECT COUNT(*) FROM state_extract_attempts WHERE id='old-fail'", [], |r| r.get(0)).unwrap();
        assert_eq!(old, 1, "本次临时清理不得误删同 turn 既有失败记录");
        let transient_rejected: i64 = conn.query_row("SELECT COUNT(*) FROM state_extract_attempts WHERE turn_id='turn1' AND status=?", params![STATE_ATTEMPT_FAILED_REJECTED], |r| r.get(0)).unwrap();
        assert_eq!(transient_rejected, 0, "只应删除本次失败 attempt");
        let total: i64 = conn.query_row("SELECT COUNT(*) FROM state_extract_attempts WHERE turn_id='turn1'", [], |r| r.get(0)).unwrap();
        assert_eq!(total, 2, "既有记录 + 最终成功记录");
    }

    #[tokio::test]
    async fn final_failure_reflects_last_attempt_in_both_directions() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // extractor 网络失败 → main 两次坏 JSON：最终应记 failed_parse。
        let (db1, state1, _seen1, _a1, _a2, _a3, _a4) = setup_state_script_db(&["network", "badjson", "badjson"]).await;
        let snap1 = update_state_after_turn(&state1, "c1", "chat1", "turn1", "msg1").await;
        assert_eq!(snap1["update_status"], "skipped");
        let (s1, r1): (String, String) = db1.conn().query_row("SELECT status, error_message FROM state_extract_attempts WHERE turn_id='turn1'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(s1, STATE_ATTEMPT_FAILED_PARSE, "最后一次失败是 bad JSON，应记 failed_parse");
        assert!(!r1.is_empty());

        // extractor 坏 JSON → main 两次网络失败：最终应记 failed_extractor / 上游失败原因。
        let (db2, state2, _seen2, _b1, _b2, _b3, _b4) = setup_state_script_db(&["badjson", "network", "network"]).await;
        let snap2 = update_state_after_turn(&state2, "c1", "chat1", "turn1", "msg1").await;
        assert_eq!(snap2["update_status"], "skipped");
        let (s2, r2): (String, String) = db2.conn().query_row("SELECT status, error_message FROM state_extract_attempts WHERE turn_id='turn1'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(s2, STATE_ATTEMPT_FAILED_EXTRACTOR, "最后一次失败是网络失败，不应被首次 parse 失败遮蔽");
        assert_eq!(r2, "上游服务失败或超时");
    }

    #[tokio::test]
    async fn update_state_after_turn_missing_provider_config_records_failed_extractor() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let state = db.state();
        {
            let conn = db.conn();
            insert_char(&conn, "c1");
            insert_chat(&conn, "chat1", "c1", "normal", "2026-12-23T00:00:00.000Z");
            insert_state_def(&conn, "def1", "c1", None, "mood", "心情", "平静");
        }
        let missing = db.dir.join("missing_providers.json");
        let _env = TestEnvRestore::set("PROVIDERS_CONFIG", &missing.to_string_lossy());
        let snap = update_state_after_turn(&state, "c1", "chat1", "turn1", "msg1").await;
        assert_eq!(snap["update_status"], "skipped");
        let conn = db.conn();
        let row: (String, String) = conn.query_row(
            "SELECT status, error_message FROM state_extract_attempts WHERE turn_id='turn1'",
            [], |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(row.0, STATE_ATTEMPT_FAILED_EXTRACTOR);
        assert_eq!(row.1, "抽取通道未配置或缺少密钥");
    }
}
