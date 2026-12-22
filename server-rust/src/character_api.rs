//! Character lifecycle, chat clearing, seed drafting and password change.

use super::*;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use base64::Engine;
use chrono::{SecondsFormat, Utc};
use serde_json::{json, Value};
use std::collections::HashMap;

fn now_utc() -> String { Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true) }
fn new_id(prefix: &str) -> String { format!("{prefix}_{}", random_hex(8)) }

const CHARACTER_GENDERS: [&str; 3] = ["女", "男", "其他"];

fn validate_character_gender(raw: Option<&Value>) -> Result<String, ApiError> {
    match raw.and_then(Value::as_str) {
        Some(value) if CHARACTER_GENDERS.contains(&value) => Ok(value.to_string()),
        _ => Err(ApiError::validation("gender must be one of: 女, 男, 其他")),
    }
}

/// seed-draft 的 gender 是可选参数：缺失或 null 时保持旧行为，其余值必须是受支持的选项。
fn validate_seed_draft_gender(raw: Option<&Value>) -> Result<Option<String>, ApiError> {
    match raw {
        None | Some(Value::Null) => Ok(None),
        Some(value) => validate_character_gender(Some(value)).map(Some),
    }
}

fn seed_draft_system_prompt(gender: Option<&str>) -> String {
    let mut system = String::from("你是角色种子生成器。根据用户描述生成一个角色种子，只输出 JSON 对象，所有键都必须有非空内容。键为 identity(身份), traits(性格数组，必须严格 1–5 条，绝不超过 5 条), speech_style(说话风格), boundaries(底线，必须写 1–3 条具体原则或不可触碰的事，禁止留空), weakness(软肋/弱点), initial_attitude(初始态度), anchors(锚点数组，从 traits/说话方式/底线/弱点/初始态度原文里选 1–9 条), user_relation(与用户关系)。每条 traits 用简短词或短语，不要用逗号拼接多条。不要输出解释或代码块。");
    if let Some(g) = gender {
        system.push_str(&format!("\n角色性别（固定）：{g}。生成结果的性别必须为「{g}」，身份、性格、说话风格与关系描写都要符合该性别，不得写反角色性别；不要根据角色性别推断用户性别，用户称呼仍为「你」。"));
        if g == "其他" {
            system.push_str("角色性别为「其他」时，不要强行套用男女专属的身体描写或称呼。");
        }
    }
    system
}

fn split_seed_items(raw: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut push_text = |text: &str| {
        for part in text.split(|c: char| matches!(c, ',' | '，' | '、' | '\n' | ';' | '；')) {
            let v = part.trim();
            if !v.is_empty() && !out.iter().any(|x: &String| x == v) { out.push(v.to_string()); }
        }
    };
    match raw {
        Value::Array(arr) => for item in arr { if let Some(s) = item.as_str() { push_text(s); } },
        Value::String(s) => push_text(s),
        _ => {}
    }
    out
}

fn seed_anchor_values(raw: &Value) -> Vec<String> {
    let mut out = Vec::new();
    match raw {
        Value::Array(arr) => for item in arr {
            if let Some(s) = item.as_str() {
                let v = s.trim();
                if !v.is_empty() && !out.iter().any(|x: &String| x == v) { out.push(v.to_string()); }
            }
        },
        Value::String(s) => {
            let v = s.trim();
            if !v.is_empty() { out.push(v.to_string()); }
        }
        _ => {}
    }
    out
}

fn boundary_parts(s: &str) -> Vec<String> {
    s.split(|c: char| matches!(c, '；' | ';' | '、' | ',' | '，'))
        .map(str::trim).filter(|x| !x.is_empty()).map(str::to_string).collect()
}

/// Canonical persona seed items shared by anchors and initial profile creation.
pub(crate) fn seed_canonical_items(seed: &Value) -> Vec<(String, String)> {
    let mut items: Vec<(String, String)> = Vec::new();
    let mut push = |field: &str, value: &str| {
        let v = value.trim();
        if !v.is_empty() && !items.iter().any(|(f, x)| f == field && x == v) {
            items.push((field.to_string(), v.to_string()));
        }
    };
    if let Some(arr) = seed.get("traits").and_then(Value::as_array) {
        for t in arr { if let Some(t) = t.as_str() { push("traits", t); } }
    }
    if let Some(s) = seed.get("speech_style").and_then(Value::as_str) { push("speech_style", s); }
    if let Some(s) = seed.get("boundaries").and_then(Value::as_str) {
        for part in boundary_parts(s) { push("boundaries", &part); }
    }
    if let Some(s) = seed.get("weakness").and_then(Value::as_str) { push("fears", s); }
    if let Some(s) = seed.get("initial_attitude").and_then(Value::as_str) { push("relationships", s); }
    if let Some(s) = seed.get("user_relation").and_then(Value::as_str) { push("relationships", s); }
    items
}

fn normalized_seed(raw: &Value, age: Option<i64>) -> Value {
    let mut seed = if raw.is_object() { raw.clone() } else { json!({}) };
    for key in ["identity","speech_style","boundaries","weakness","initial_attitude","user_relation"] {
        if let Some(arr) = seed.get(key).and_then(Value::as_array) {
            let joined = arr.iter().filter_map(Value::as_str).map(str::trim).filter(|x| !x.is_empty()).collect::<Vec<_>>().join("；");
            seed[key] = json!(joined);
        }
        if !seed.get(key).map(Value::is_string).unwrap_or(false) { seed[key] = json!(""); }
    }
    let mut traits = split_seed_items(seed.get("traits").unwrap_or(&Value::Null));
    if traits.is_empty() {
        if let Some(desc) = seed.get("identity").and_then(Value::as_str) {
            if desc.trim().is_empty() { traits.push("温和".to_string()); }
        } else { traits.push("温和".to_string()); }
    }
    if seed["boundaries"].as_str().unwrap_or("").trim().is_empty() {
        seed["boundaries"] = json!("有自己的原则，不接受被欺骗、强迫或轻慢；越线时会明确拒绝");
    }
    traits.truncate(5);
    seed["traits"] = json!(traits);
    let mut anchors = seed_anchor_values(seed.get("anchors").unwrap_or(&Value::Null));
    anchors.truncate(9);
    seed["anchors"] = json!(anchors);
    if let Some(a) = age { seed["age"] = json!(a); }
    seed
}

pub(crate) fn ensure_seed_anchors(seed: &mut Value) {
    let items = seed_canonical_items(seed);
    let values: Vec<String> = items.iter().map(|(_, v)| v.clone()).collect();
    let current = seed_anchor_values(seed.get("anchors").unwrap_or(&Value::Null));
    let mut cleaned: Vec<String> = Vec::new();
    for anchor in current {
        let mut candidates = boundary_parts(&anchor);
        if candidates.is_empty() { candidates.push(anchor.trim().to_string()); }
        for part in candidates {
            // 精确原值优先保留；没有精确项时按统一 norm 匹配 canonical 值。
            let matched = if values.iter().any(|v| v == &part) {
                Some(part.clone())
            } else {
                let part_norm = crate::compat::persona_normalize(&part);
                values.iter().find(|v| crate::compat::persona_normalize(v.as_str()) == part_norm).cloned()
            };
            if let Some(value) = matched {
                let norm = crate::compat::persona_normalize(&value);
                if !cleaned.iter().any(|x| x == &value || crate::compat::persona_normalize(x) == norm) {
                    cleaned.push(value);
                }
            }
        }
    }
    if cleaned.is_empty() {
        if let Some(first) = values.iter().find(|v| !v.is_empty()) { cleaned.push(first.clone()); }
    }
    cleaned.truncate(9);
    seed["anchors"] = json!(cleaned);
}

fn create_initial_profile(tx: &rusqlite::Transaction<'_>, cid: &str, seed: &Value) -> Result<(), ApiError> {
    let items = seed_canonical_items(seed);
    if items.is_empty() { return Ok(()); }
    let pid = new_id("per"); let now = now_utc();
    let anchors = seed_anchor_values(seed.get("anchors").unwrap_or(&Value::Null));
    // 初始人格每个条目都记录一条 added change，保证读取接口返回 changes；status/origin 仍按 seed/locked 规则。
    // 按统一 norm 分组去重，组内 anchors 命中项（原值优先，其次 norm）胜出；
    // rows 与 changes 都来自同一去重结果，保证两者同步且不触发 UNIQUE 冲突。
    let mut rows: Vec<(String, String, String, &'static str, f64)> = Vec::new();
    let mut changes: Vec<Value> = Vec::new();
    for (field, value, norm, locked) in crate::compat::dedupe_seed_items_with_anchors(&items, &anchors) {
        let status = if locked { "locked" } else { "observed" };
        let conf = if locked { 0.95 } else { 0.8 };
        changes.push(json!({
            "kind": "added", "field": field, "old_value": Value::Null, "new_value": value,
            "reason": "initial_profile", "evidence_memory_ids": [], "source_turn_ids": [],
        }));
        rows.push((field, value, norm, status, conf));
    }
    let pj = json!({
        "version": 1, "generated_at": now, "write_kind": "initial",
        "summary": format!("初种子人格 {} 条", rows.len()),
        "changes": changes,
    });
    tx.execute("INSERT INTO persona_profiles(id,character_id,version,profile_json,created_at) VALUES(?,?,1,?,?)", params![pid, cid, pj.to_string(), now])?;
    for (field, value, norm, status, conf) in rows {
        let iid = new_id("pet");
        tx.execute("INSERT OR IGNORE INTO persona_items(id,character_id,profile_id,field,value,value_normalized,status,confidence,evidence_ids,created_at,origin) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
            params![iid, cid, pid, field, value, norm, status, conf, "[]", now, "seed"])?;
    }
    Ok(())
}

pub async fn create_character(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let name = body.get("name").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if name.is_empty() || name.chars().count() > 40 { return Err(ApiError::validation("name must be 1..40 characters")); }
    let gender = validate_character_gender(body.get("gender"))?;
    let age = body.get("age").and_then(Value::as_i64);
    if let Some(a) = age { if !(1..=130).contains(&a) { return Err(ApiError::validation("age must be between 1 and 130")); } }
    let requested_nsfw = body.get("nsfw_enabled").and_then(Value::as_bool).unwrap_or(false);
    // F4：年龄为空或未满 18 岁都不得开启成人内容，必须先填 18+ 年龄。
    if requested_nsfw && crate::prompt::nsfw_age_locked(age) {
        return Err(ApiError::new(StatusCode::CONFLICT, "age_restricted", "开启深度内容前需要先为角色填写 18 岁及以上年龄"));
    }
    let nsfw = requested_nsfw;
    let mut seed = normalized_seed(body.get("seed").unwrap_or(&json!({})), age);
    ensure_seed_anchors(&mut seed);
    let value = db_task(&state, move |mut conn| {
        let tx = conn.transaction()?;
        let id = new_id("chr"); let now = now_utc();
        tx.execute("INSERT INTO characters(id,name,gender,created_at,updated_at,age,nsfw_enabled,seed_json) VALUES(?,?,?,?,?,?,?,?)",
            params![id, name, gender, now, now, age, if nsfw {1} else {0}, seed.to_string()])?;
        create_initial_profile(&tx, &id, &seed)?;
        tx.commit()?;
        let row = conn.query_row("SELECT id,name,created_at,updated_at FROM characters WHERE id=?", params![id], row_basic_character)?;
        Ok(character_json(&conn, row.0, row.1, row.2, row.3))
    }).await?;
    Ok(Json(value))
}

pub async fn patch_character(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, body: Result<Json<Value>, axum::extract::rejection::JsonRejection>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let body = body.map_err(|e| ApiError::validation(e.body_text()))?.0;
    let obj = body.as_object().ok_or_else(|| ApiError::validation("body must be an object"))?;
    for key in obj.keys() {
        if !["name", "age", "nsfw_enabled", "gender"].contains(&key.as_str()) {
            return Err(ApiError::validation(format!("unknown field: {key}")));
        }
    }
    let has_name = matches!(obj.get("name"), Some(v) if !v.is_null());
    let has_age = matches!(obj.get("age"), Some(v) if !v.is_null());
    let has_nsfw = matches!(obj.get("nsfw_enabled"), Some(v) if !v.is_null());
    let has_gender = matches!(obj.get("gender"), Some(v) if !v.is_null());
    if !has_name && !has_age && !has_nsfw && !has_gender { return Err(ApiError::validation("nothing to update")); }
    let value = db_task(&state, move |conn| {
        let (old_name, old_age, old_nsfw, old_gender): (String, Option<i64>, i64, String) = conn.query_row("SELECT name,age,nsfw_enabled,COALESCE(gender,'女') FROM characters WHERE id=?", params![cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .optional()?.ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found"))?;
        let new_name = match body.get("name") {
            Some(v) if !v.is_null() => {
                let s = v.as_str().ok_or_else(|| ApiError::validation("name must be a string"))?.trim().to_string();
                if s.is_empty() || s.chars().count() > 40 { return Err(ApiError::validation("name must be 1..40 characters")); }
                s
            }
            _ => old_name,
        };
        let new_age = match body.get("age") {
            Some(v) if !v.is_null() => {
                let a = v.as_i64().ok_or_else(|| ApiError::validation("age must be an integer"))?;
                if !(1..=130).contains(&a) { return Err(ApiError::validation("age must be between 1 and 130")); }
                Some(a)
            }
            _ => old_age,
        };
        let nsfw_req = match body.get("nsfw_enabled") {
            Some(v) if !v.is_null() => Some(v.as_bool().ok_or_else(|| ApiError::validation("深度内容开关必须是布尔值"))?),
            _ => None,
        };
        let new_gender = match body.get("gender") {
            Some(v) if !v.is_null() => validate_character_gender(Some(v))?,
            _ => old_gender,
        };
        if nsfw_req == Some(true) && crate::prompt::nsfw_age_locked(new_age) {
            return Err(ApiError::new(StatusCode::CONFLICT, "age_restricted", "开启深度内容前需要先为角色填写 18 岁及以上年龄"));
        }
        let new_nsfw = if crate::prompt::nsfw_age_locked(new_age) { false }
            else if let Some(v) = nsfw_req { v }
            else if crate::prompt::nsfw_age_locked(old_age) { false }
            else { old_nsfw != 0 };
        conn.execute("UPDATE characters SET name=?, age=?, nsfw_enabled=?, gender=?, updated_at=? WHERE id=?",
            params![new_name, new_age, if new_nsfw { 1 } else { 0 }, new_gender, now_utc(), cid])?;
        let row = conn.query_row("SELECT id,name,created_at,updated_at FROM characters WHERE id=?", params![cid], row_basic_character)?;
        let mut out = character_json(&conn, row.0, row.1, row.2, row.3);
        if let Some(obj) = out.as_object_mut() {
            obj.insert("age".to_string(), json!(new_age));
            obj.insert("nsfw_enabled".to_string(), json!(new_nsfw));
            obj.insert("nsfw_locked".to_string(), json!(crate::prompt::nsfw_age_locked(new_age)));
            obj.insert("gender".to_string(), json!(new_gender.clone()));
        }
        Ok(out)
    }).await?;
    Ok(Json(value))
}

const PURGE_TABLES: [&str; 29] = [
    "proactive_read_state","proactive_log","open_loops","proactive_settings","persona_verdicts",
    "training_events","growth_events","growth_goals","chapter_summaries","character_states",
    "character_addresses","character_diaries","character_milestones","character_invitations",
    "character_conflicts","character_album","character_openings","character_examples","turn_traces","jobs","persona_items","persona_profiles",
    "memory_terms","memory_versions","memories","messages","turns","chats","world_entries",
];

pub async fn delete_character(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |mut conn| {
        let tx = conn.transaction()?;
        if tx.query_row("SELECT 1 FROM characters WHERE id=?", params![cid], |_| Ok(())).optional()?.is_none() {
            return Err(ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found"));
        }
        tx.execute("UPDATE characters SET deleting_at=? WHERE id=?", params![now_utc(), cid])?;
        tx.execute_batch("PRAGMA defer_foreign_keys = ON")?;
        tx.execute("DELETE FROM memories_fts WHERE character_id=?", params![cid])?;
        for table in PURGE_TABLES { tx.execute(&format!("DELETE FROM {table} WHERE character_id=?"), params![cid])?; }
        tx.execute("DELETE FROM characters WHERE id=?", params![cid])?;
        tx.commit()?;
        Ok(json!({"deleted": true}))
    }).await?;
    Ok(Json(value))
}

pub async fn clear_chat(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Query(q): Query<HashMap<String, String>>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let clear_memories = q.get("clear_memories").map(|v| matches!(v.as_str(), "1"|"true"|"True"|"yes")).unwrap_or(false);
    let value = db_task(&state, move |mut conn| {
        let tx = conn.transaction()?;
        if tx.query_row("SELECT 1 FROM characters WHERE id=?", params![cid], |_| Ok(())).optional()?.is_none() {
            return Err(ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found"));
        }
        tx.execute_batch("PRAGMA defer_foreign_keys = ON")?;
        let now = now_utc();
        tx.execute("UPDATE characters SET deleting_at=? WHERE id=?", params![now, cid])?;
        tx.execute("UPDATE chats SET theater_status='ended', ended_at=COALESCE(ended_at, ?), updated_at=? WHERE character_id=? AND kind='theater' AND theater_status='active'", params![now, now, cid])?;
        if clear_memories {
            tx.execute("DELETE FROM memories_fts WHERE character_id=?", params![cid])?;
            tx.execute("UPDATE growth_events SET memory_id=NULL WHERE character_id=?", params![cid])?;
            for table in ["persona_verdicts","memory_terms","memory_versions","memories"] { tx.execute(&format!("DELETE FROM {table} WHERE character_id=?"), params![cid])?; }
        }
        let messages = tx.execute("DELETE FROM messages WHERE character_id=?", params![cid])?;
        for table in ["proactive_log","open_loops","proactive_read_state","turn_traces","turns","jobs"] { tx.execute(&format!("DELETE FROM {table} WHERE character_id=?"), params![cid])?; }
        tx.execute("UPDATE characters SET deleting_at=NULL WHERE id=?", params![cid])?;
        tx.commit()?;
        Ok(json!({"cleared": true, "messages_deleted": messages, "memories_cleared": clear_memories}))
    }).await?;
    Ok(Json(value))
}

pub async fn seed_draft(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let description = body.get("description").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let relation = body.get("relation").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if description.is_empty() { return Err(ApiError::validation("description is required")); }
    let gender = validate_seed_draft_gender(body.get("gender"))?;
    // 成人关闸（关闭态）：角色初稿尚无成年角色开关/年龄，按 effective_nsfw 口径恒为关闭态。
    let nsfw_active: bool = crate::db_task(&state, |conn| Ok::<bool, ApiError>(crate::adult_gate::draft_nsfw_active(&conn))).await?;
    if !nsfw_active && (crate::adult_gate::is_explicit_adult_content(&description) || crate::adult_gate::is_explicit_adult_content(&relation)) {
        return Err(crate::adult_gate::adult_content_blocked_error());
    }
    // 不再由 App 注入非成人提示词：角色初稿仅保留基础系统提示；离线输入/输出硬闸仍保留作非聊天草稿校验。
    let system = seed_draft_system_prompt(gender.as_deref());
    let user = match gender.as_deref() {
        Some(g) => json!({"description": description, "relation": relation, "gender": g}).to_string(),
        None => json!({"description": description, "relation": relation}).to_string(),
    };
    let (body, _channel) = crate::chat::chat_completion_failover("main", None, |ch| {
        let mut payload = json!({"model": ch.default_model, "messages": [{"role":"system","content":system.clone()},{"role":"user","content":&user}], "response_format": {"type":"json_object"}, "temperature": 0.5, "stream": false, "thinking": {"type":"disabled"}});
        if ch.max_tokens_field == "max_completion_tokens" { payload["max_completion_tokens"] = json!(1200); } else { payload["max_tokens"] = json!(1200); }
        payload
    }).await?;
    let content = body.get("choices").and_then(|c| c.get(0)).and_then(|c| c.get("message")).and_then(|m| m.get("content")).and_then(Value::as_str).unwrap_or("").trim();
    let cleaned = if content.starts_with("```") { content.split_once('\n').map(|(_, r)| r.trim().trim_end_matches("```").trim()).unwrap_or("") } else { content };
    // 关闭态输出兜底：角色初稿命中明确露骨内容时整条丢弃，不返回给前端、不写入任何数据。
    if !nsfw_active && (crate::adult_gate::is_explicit_adult_content(content) || crate::adult_gate::is_explicit_adult_content(cleaned)) {
        return Err(crate::adult_gate::adult_content_blocked_error());
    }
    let seed: Value = serde_json::from_str(cleaned).map_err(|_| ApiError::new(StatusCode::BAD_GATEWAY, "bad_response", "Invalid seed JSON"))?;
    let mut seed = normalized_seed(&seed, None);
    if seed["boundaries"].as_str().unwrap_or("").trim().is_empty() {
        seed["boundaries"] = json!("有自己的原则，不接受被欺骗、强迫或轻慢；越线时会明确拒绝");
    }
    ensure_seed_anchors(&mut seed);
    Ok(Json(json!({"seed": {
        "identity": seed["identity"], "traits": seed["traits"], "speech_style": seed["speech_style"],
        "boundaries": seed["boundaries"], "weakness": seed["weakness"], "initial_attitude": seed["initial_attitude"],
        "anchors": seed["anchors"], "user_relation": seed["user_relation"]
    }})))
}

// ── 导入酒馆角色卡（V1/V2 JSON，PNG 已在客户端解析成 JSON）+ 可选世界书 ──────────

fn card_text(data: &Value, key: &str) -> String {
    data.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string()
}

fn override_field<'a>(overrides: Option<&'a Value>, key: &str) -> Option<&'a Value> {
    overrides.and_then(|o| o.get(key))
}

fn parse_import_age(v: &Value) -> Result<i64, ApiError> {
    let age = match v {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }.ok_or_else(|| ApiError::validation("age must be an integer between 1 and 130"))?;
    if !(1..=130).contains(&age) { return Err(ApiError::validation("age must be between 1 and 130")); }
    Ok(age)
}

/// 从酒馆世界书 / character_book 里取条目列表：entries 可为 dict 或 array。
fn world_entry_list(source: &Value) -> Vec<Value> {
    if let Some(entries) = source.get("entries") {
        if let Some(obj) = entries.as_object() { return obj.values().cloned().collect(); }
        if let Some(arr) = entries.as_array() { return arr.clone(); }
        return Vec::new();
    }
    if let Some(arr) = source.as_array() { return arr.clone(); }
    Vec::new()
}

fn push_chunk(chunks: &mut Vec<String>, cur: &mut String, cur_len: &mut usize) {
    if !cur.is_empty() {
        chunks.push(std::mem::take(cur));
        *cur_len = 0;
    }
}

/// 按段落（单行）合并；单段超过 max_chars 时按长度硬切。每块不超过 max_chars 字符。
fn split_card_set_chunks(text: &str, max_chars: usize) -> Vec<String> {
    let mut chunks: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut cur_len = 0usize;
    for line in text.split('\n') {
        let p = line.trim();
        if p.is_empty() { continue; }
        let plen = p.chars().count();
        if plen > max_chars {
            push_chunk(&mut chunks, &mut cur, &mut cur_len);
            let chars: Vec<char> = p.chars().collect();
            let mut i = 0;
            while i < chars.len() {
                let end = (i + max_chars).min(chars.len());
                chunks.push(chars[i..end].iter().collect());
                i = end;
            }
            continue;
        }
        if cur_len == 0 {
            cur.push_str(p);
            cur_len = plen;
        } else if cur_len + 1 + plen <= max_chars {
            cur.push('\n');
            cur.push_str(p);
            cur_len += 1 + plen;
        } else {
            push_chunk(&mut chunks, &mut cur, &mut cur_len);
            cur.push_str(p);
            cur_len = plen;
        }
    }
    push_chunk(&mut chunks, &mut cur, &mut cur_len);
    chunks
}

pub async fn import_tavern_card(
    State(state): State<AppState>, headers: HeaderMap,
    body: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let body = body.map_err(|e| ApiError::validation(e.body_text()))?.0;
    let body_obj = body.as_object().ok_or_else(|| ApiError::validation("body must be an object"))?;
    let gender = validate_character_gender(body_obj.get("gender"))?;

    // 请求体：{ card, gender, worldbook?, overrides?, replace_world? }
    let card = body_obj.get("card").ok_or_else(|| ApiError::validation("card is required"))?;
    if !card.is_object() { return Err(ApiError::validation("card must be a JSON object")); }
    // V2: {spec, data}; V1: 顶层字段
    let data = match card.get("data") {
        Some(Value::Object(_)) if card.get("spec").is_some() || card.get("spec_version").is_some() || card.get("name").is_none() => &card["data"],
        _ => card,
    };
    if !data.is_object() { return Err(ApiError::validation("card data must be a JSON object")); }
    let overrides: Option<&Value> = match body_obj.get("overrides") {
        None | Some(Value::Null) => None,
        Some(v) if v.is_object() => Some(v),
        Some(_) => return Err(ApiError::validation("overrides must be an object")),
    };
    let worldbook: Option<&Value> = match body_obj.get("worldbook") {
        None | Some(Value::Null) => None,
        Some(v) if v.is_object() || v.is_array() => Some(v),
        Some(_) => return Err(ApiError::validation("worldbook must be an object")),
    };
    let replace_world = match body_obj.get("replace_world") {
        None | Some(Value::Null) => false,
        Some(v) => crate::data_api::parse_flag(v).ok_or_else(|| ApiError::validation("replace_world must be a boolean"))?,
    };

    // 名字：overrides.name 优先；1..40 字符
    let name = match override_field(overrides, "name") {
        Some(v) if !v.is_null() => v.as_str().ok_or_else(|| ApiError::validation("overrides.name must be a string"))?.trim().to_string(),
        _ => card_text(data, "name"),
    };
    if name.is_empty() || name.chars().count() > 40 { return Err(ApiError::validation("name must be 1..40 characters")); }

    // 年龄：overrides.age 提供或默认 25；NSFW 默认关，<18 不允许开启
    let age = match override_field(overrides, "age") {
        Some(v) if !v.is_null() => parse_import_age(v)?,
        _ => 25,
    };
    let requested_nsfw = match override_field(overrides, "nsfw_enabled") {
        Some(v) if !v.is_null() => crate::data_api::parse_flag(v).ok_or_else(|| ApiError::validation("深度内容开关必须是布尔值"))?,
        _ => false,
    };
    if age < 18 && requested_nsfw {
        return Err(ApiError::new(StatusCode::CONFLICT, "age_restricted", "开启深度内容前需要先为角色填写 18 岁及以上年龄"));
    }
    let nsfw = requested_nsfw && age >= 18;

    // seed_json 映射
    let description = card_text(data, "description");
    let personality = card_text(data, "personality");
    let identity: String = description.chars().take(600).collect();
    let desc_rest: String = description.chars().skip(600).collect();
    let speech_style: String = personality.chars().take(600).collect();
    let mut traits: Vec<String> = Vec::new();
    if let Some(tags) = data.get("tags").and_then(Value::as_array) {
        for t in tags {
            if let Some(t) = t.as_str() {
                let v = t.trim();
                if v.is_empty() || v.chars().count() > 24 { continue; }
                if traits.iter().any(|x: &String| x.eq_ignore_ascii_case(v)) { continue; }
                traits.push(v.to_string());
                if traits.len() >= 5 { break; }
            }
        }
    }
    if traits.is_empty() { traits.push("温和".to_string()); }
    let seed = json!({
        "identity": identity,
        "traits": traits,
        "speech_style": speech_style,
        "boundaries": "",
        "weakness": "",
        "initial_attitude": "",
        "user_relation": "",
        "anchors": [],
        "age": age,
    });

    // 开场白：first_mes → 开场白 1；alternate_greetings[] → 开场白 2..N
    let mut openings: Vec<(String, String)> = Vec::new();
    let first_mes = card_text(data, "first_mes");
    if !first_mes.is_empty() { openings.push(("开场白 1".to_string(), first_mes)); }
    if let Some(alts) = data.get("alternate_greetings").and_then(Value::as_array) {
        for alt in alts {
            if let Some(s) = alt.as_str() {
                let s = s.trim();
                if s.is_empty() { continue; }
                let title = if openings.is_empty() { "主开场白".to_string() } else { format!("开场白 {}", openings.len() + 1) };
                openings.push((title, s.to_string()));
            }
        }
    }

    // 示例：mes_example 含 <START> 分段，否则一条
    let mes_example = card_text(data, "mes_example");
    let mut examples: Vec<String> = Vec::new();
    if !mes_example.is_empty() {
        if mes_example.contains("<START>") {
            for seg in mes_example.split("<START>") {
                let s = seg.trim();
                if !s.is_empty() { examples.push(s.to_string()); }
            }
        } else {
            examples.push(mes_example);
        }
    }

    // 世界书：优先 body.worldbook；否则卡内 character_book
    let mut world_raw = worldbook.map(world_entry_list).unwrap_or_default();
    if world_raw.is_empty() {
        if let Some(book) = data.get("character_book") { world_raw = world_entry_list(book); }
    }

    // 卡里放不进 seed / 常驻蓝灯的长设定 → 拆成绿灯（constant=0）世界书条目
    let mut card_sections: Vec<(&str, String)> = Vec::new();
    if !desc_rest.trim().is_empty() { card_sections.push(("人物描述（续）", desc_rest)); }
    let scenario = card_text(data, "scenario");
    if !scenario.is_empty() { card_sections.push(("场景", scenario)); }
    // PHI 不再拆进绿灯世界书：导入即去掉 {{original}} 标记（保留其余原文/换行/首尾空白），
    // 独立保存到 characters.post_history_instructions，由提示词在历史末尾注入。
    let post_history = crate::prompt::strip_original_macro(
        data.get("post_history_instructions").and_then(Value::as_str).unwrap_or(""),
    );
    let system_prompt = card_text(data, "system_prompt");
    if !system_prompt.is_empty() { card_sections.push(("系统提示", system_prompt)); }
    let creator_notes = card_text(data, "creator_notes");
    if !creator_notes.is_empty() { card_sections.push(("作者备注", creator_notes)); }
    let mut card_set_entries: Vec<(String, String)> = Vec::new();
    for (label, text) in &card_sections {
        for chunk in split_card_set_chunks(text, 800) {
            card_set_entries.push((format!("角色卡设定 · {label}"), chunk));
        }
    }

    let value = db_task(&state, move |mut conn| {
        let tx = conn.transaction()?;
        let id = new_id("chr");
        let now = now_utc();
        tx.execute(
            "INSERT INTO characters(id,name,gender,created_at,updated_at,age,nsfw_enabled,seed_json,post_history_instructions) VALUES(?,?,?,?,?,?,?,?,?)",
            params![id, name, gender, now, now, Some(age), if nsfw {1} else {0}, seed.to_string(), post_history.clone()],
        )?;
        create_initial_profile(&tx, &id, &seed)?;

        let mut opening_count = 0i64;
        for (title, content) in openings.iter() {
            if content.trim().is_empty() { continue; }
            let oid = new_id("opn");
            tx.execute(
                "INSERT INTO character_openings(id,character_id,title,content,sort_order,source,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?)",
                params![oid, id, title, content, opening_count, "import", now, now],
            )?;
            opening_count += 1;
        }

        let mut example_count = 0i64;
        for content in examples.iter() {
            let eid = new_id("exm");
            let title = format!("卡内示例 {}", example_count + 1);
            tx.execute(
                "INSERT INTO character_examples(id,character_id,title,content,sort_order,enabled,source,created_at,updated_at) VALUES(?,?,?,?,?,1,'import',?,?)",
                params![eid, id, title, content, example_count, now, now],
            )?;
            example_count += 1;
        }

        // replace_world 只影响同一角色已有的书；新角色此处为空操作。
        if replace_world { tx.execute("DELETE FROM world_entries WHERE character_id = ?", params![id])?; }
        let mut world_count = 0i64;
        let mut world_disabled = 0i64;
        for (idx, raw) in world_raw.iter().enumerate() {
            let Some(e) = crate::data_api::parse_world_entry(raw, idx) else { continue; };
            let uid = crate::data_api::unique_world_uid(&tx, &id, &e.uid)?;
            let wid = new_id("we");
            tx.execute(
                "INSERT INTO world_entries(id,character_id,uid,keys_json,content,constant,disabled,position,scan_depth,comment,created_at,updated_at,keysecondary_json,selective,selective_logic,probability,insert_depth,insert_position,group_name,group_weight) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                params![wid, id, uid, serde_json::to_string(&e.keys).unwrap_or_else(|_| "[]".into()), e.content,
                    if e.constant {1} else {0}, if e.disabled {1} else {0}, e.position, e.scan_depth, e.comment, now, now,
                    serde_json::to_string(&e.keysecondary).unwrap_or_else(|_| "[]".into()), if e.selective {1} else {0},
                    e.selective_logic, e.probability, e.depth, e.insert_position, e.group, e.group_weight],
            )?;
            world_count += 1;
            if e.disabled { world_disabled += 1; }
        }

        let mut card_set_count = 0i64;
        for (comment, content) in card_set_entries.iter() {
            card_set_count += 1;
            let uid = crate::data_api::unique_world_uid(&tx, &id, &format!("cardset_{card_set_count:03}"))?;
            let wid = new_id("we");
            let keys_json = serde_json::to_string(&vec![name.clone()]).unwrap_or_else(|_| "[]".into());
            tx.execute(
                "INSERT INTO world_entries(id,character_id,uid,keys_json,content,constant,disabled,position,scan_depth,comment,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",
                params![wid, id, uid, keys_json, content, 0, 0, 100, 4, comment, now, now],
            )?;
        }
        let _ = crate::data_api::blue_budget(&tx, &id)?;

        tx.commit()?;
        Ok(json!({
            "character_id": id,
            "name": name,
            "gender": gender,
            "openings": opening_count,
            "examples": example_count,
            "world_entries": world_count,
            "world_entries_disabled": world_disabled,
            "card_set_entries": card_set_count,
        }))
    }).await?;
    Ok(Json(value))
}

const POST_HISTORY_MAX_CHARS: usize = 20000;

fn post_history_json(conn: &Connection, cid: &str) -> Result<Value, ApiError> {
    let (age, phi): (Option<i64>, String) = conn.query_row(
        "SELECT age, COALESCE(post_history_instructions,'') FROM characters WHERE id=?",
        params![cid], |r| Ok((r.get(0)?, r.get(1)?)),
    ).optional()?.ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found"))?;
    Ok(json!({
        "character_id": cid,
        // 已有角色可能存过 {{original}} 宏；GET/PATCH 响应统一去掉标记，不修改其余原文和换行。
        "post_history_instructions": crate::prompt::strip_original_macro(&phi),
        "age": age,
        "locked": crate::prompt::nsfw_age_locked(age),
        "max_chars": POST_HISTORY_MAX_CHARS,
    }))
}

pub async fn get_post_history(
    State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        let age: Option<i64> = conn.query_row("SELECT age FROM characters WHERE id=?", params![cid], |r| r.get(0))
            .optional()?.ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found"))?;
        if crate::prompt::nsfw_age_locked(age) {
            return Err(ApiError::new(StatusCode::CONFLICT, "age_restricted", "未满 18 岁或未填写年龄，不能读取或编辑角色卡后置指令"));
        }
        post_history_json(&conn, &cid)
    }).await?;
    Ok(Json(value))
}

pub async fn patch_post_history(
    State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>,
    body: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let body = body.map_err(|e| ApiError::validation(e.body_text()))?.0;
    let obj = body.as_object().ok_or_else(|| ApiError::validation("body must be an object"))?;
    for key in obj.keys() {
        if key != "post_history_instructions" {
            return Err(ApiError::validation(format!("unknown field: {key}")));
        }
    }
    let raw_phi = obj.get("post_history_instructions")
        .ok_or_else(|| ApiError::validation("post_history_instructions is required"))?
        .as_str().ok_or_else(|| ApiError::validation("post_history_instructions must be a string"))?
        .to_string();
    let phi = crate::prompt::strip_original_macro(&raw_phi);
    if phi.chars().count() > POST_HISTORY_MAX_CHARS {
        return Err(ApiError::validation(format!("post_history_instructions 不能超过 {POST_HISTORY_MAX_CHARS} 字")));
    }
    let value = db_task(&state, move |conn| {
        let age: Option<i64> = conn.query_row("SELECT age FROM characters WHERE id=?", params![cid], |r| r.get(0))
            .optional()?.ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found"))?;
        if crate::prompt::nsfw_age_locked(age) {
            return Err(ApiError::new(StatusCode::CONFLICT, "age_restricted", "未满 18 岁或未填写年龄，不能编辑角色卡后置指令"));
        }
        // 仅更新 PHI 独立字段，不改角色其它字段、世界书或聊天记录；空串表示清空。
        conn.execute("UPDATE characters SET post_history_instructions=? WHERE id=?", params![phi, cid])?;
        post_history_json(&conn, &cid)
    }).await?;
    Ok(Json(value))
}

pub async fn change_password(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let claims = require_auth(&headers, &state)?;
    let current = body.get("current_password").and_then(Value::as_str).unwrap_or("");
    let new_password = body.get("new_password").and_then(Value::as_str).unwrap_or("");
    if new_password.chars().count() < 8 || new_password.len() > 1024 { return Err(ApiError::validation("new password must be at least 8 characters")); }
    let db_path = state.db_path.clone(); let cfg = state.cfg.clone(); let username = claims.sub.clone();
    let current = current.to_string(); let new_password = new_password.to_string();
    tokio::task::spawn_blocking(move || {
        let mut conn = open_conn(&db_path)?;
        if !verify_login(&conn, &username, &current, &cfg)? { return Err(ApiError::new(StatusCode::BAD_REQUEST, "invalid_password", "Current password is incorrect")); }
        let mut salt = [0u8; 16]; rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut salt);
        let iterations = 120_000u32;
        let mut hash = vec![0u8; 32];
        pbkdf2_hmac::<Sha256>(new_password.as_bytes(), &salt, iterations, &mut hash);
        let stored = format!("pbkdf2_sha256${}${}${}", iterations, URL_SAFE_NO_PAD.encode(salt), URL_SAFE_NO_PAD.encode(hash));
        let tx = conn.transaction()?;
        tx.execute("INSERT INTO app_settings(key,value,updated_at) VALUES('auth_password_hash', ?, ?) ON CONFLICT(key) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at", params![stored, now_utc()])?;
        tx.commit()?;
        Ok(json!({"changed": true}))
    }).await.map_err(|_| ApiError::internal())?
    .map(Json)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    struct TempDb { dir: PathBuf, path: PathBuf }
    impl TempDb {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("roleplay_character_test_{}", crate::random_hex(8)));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("test.db");
            crate::init_db(&path).unwrap();
            Self { dir, path }
        }
        fn conn(&self) -> rusqlite::Connection { crate::open_conn(&self.path).unwrap() }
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

    #[tokio::test]
    async fn initial_profile_records_added_changes_and_read_api_returns_them() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let Json(created) = create_character(State(state.clone()), headers.clone(), Json(json!({
            "name": "小满",
            "gender": "女",
            "age": 20,
            "nsfw_enabled": false,
            "seed": {
                "identity": "学生",
                "traits": ["温柔", "爱笑"],
                "speech_style": "轻声",
                "boundaries": "不说谎",
                "weakness": "怕黑",
                "initial_attitude": "友好",
                "anchors": ["温柔"]
            }
        }))).await.unwrap();
        let cid = created["id"].as_str().unwrap().to_string();

        let conn = db.conn();
        let (profile_id, version, raw): (String, i64, String) = conn.query_row(
            "SELECT id, version, profile_json FROM persona_profiles WHERE character_id=? ORDER BY version DESC LIMIT 1",
            rusqlite::params![cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).unwrap();
        assert_eq!(version, 1, "初始 profile 版本号必须保持为 1");
        let pj: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(pj["write_kind"].as_str(), Some("initial"), "初始种子 profile 必须带可识别的 write_kind=initial");
        let changes = pj["changes"].as_array().unwrap();
        let item_count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM persona_items WHERE profile_id=?", rusqlite::params![profile_id], |r| r.get(0),
        ).unwrap();
        assert_eq!(item_count, 6);
        assert_eq!(changes.len() as i64, item_count, "初始 profile_json.changes 必须覆盖每个条目");
        for change in changes {
            assert_eq!(change["kind"].as_str(), Some("added"));
            assert_eq!(change["reason"].as_str(), Some("initial_profile"));
            assert!(change["old_value"].is_null());
            assert!(change["field"].is_string());
            assert!(change["new_value"].is_string());
            assert_eq!(change["evidence_memory_ids"], json!([]));
            assert_eq!(change["source_turn_ids"], json!([]));
        }

        drop(conn);
        let Json(view) = crate::compat::get_character_persona(State(state.clone()), headers.clone(), AxumPath(cid.clone())).await.unwrap();
        assert_eq!(view["version"].as_i64(), Some(1));
        let view_changes = view["changes"].as_array().unwrap();
        assert_eq!(view_changes.len(), changes.len());
        assert_eq!(view["change_count"].as_i64(), Some(changes.len() as i64));
        let items = view["items"].as_array().unwrap();
        assert_eq!(items.len(), changes.len());
        for item in items {
            let field = item["field"].as_str().unwrap();
            let value = item["value"].as_str().unwrap();
            let matched = view_changes.iter().any(|c| {
                c["kind"].as_str() == Some("added") && c["reason"].as_str() == Some("initial_profile")
                    && c["field"].as_str() == Some(field) && c["new_value"].as_str() == Some(value)
            });
            assert!(matched, "读取接口缺少条目对应的 change: {field}={value}");
            assert_eq!(item["origin"].as_str(), Some("seed"));
            if value == "温柔" {
                assert_eq!(item["status"].as_str(), Some("locked"), "锚点条目保持 locked");
            } else {
                assert_eq!(item["status"].as_str(), Some("observed"), "非锚点条目保持 observed");
            }
        }
    }

    #[tokio::test]
    async fn initial_profile_dedupes_normalized_collisions_and_keeps_changes_in_sync() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let Json(created) = create_character(State(state.clone()), headers.clone(), Json(json!({
            "name": "小满",
            "gender": "女",
            "age": 20,
            "nsfw_enabled": false,
            "seed": {
                "traits": ["Kind", "kind", "KIND", "爱  笑", "爱 笑"],
                "boundaries": "不说谎"
            }
        }))).await.unwrap();
        let cid = created["id"].as_str().unwrap().to_string();
        let conn = db.conn();
        let (profile_id, version, raw): (String, i64, String) = conn.query_row(
            "SELECT id, version, profile_json FROM persona_profiles WHERE character_id=? ORDER BY version DESC LIMIT 1",
            rusqlite::params![cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).unwrap();
        assert_eq!(version, 1, "初始 profile 版本号必须保持为 1");
        let pj: Value = serde_json::from_str(&raw).unwrap();
        let changes = pj["changes"].as_array().unwrap();
        let mut item_rows: Vec<(String, String, String)> = Vec::new();
        {
            let mut stmt = conn.prepare("SELECT field, value, value_normalized FROM persona_items WHERE profile_id=? ORDER BY field ASC, value_normalized ASC").unwrap();
            let rows = stmt.query_map(rusqlite::params![profile_id], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?, r.get::<_,String>(2)?))).unwrap();
            for row in rows { item_rows.push(row.unwrap()); }
        }
        // 仅空白/大小写差异的种子值按规范化键去重，只保留首项。
        let trait_values: Vec<&str> = item_rows.iter().filter(|(f, _, _)| f == "traits").map(|(_, v, _)| v.as_str()).collect();
        assert_eq!(trait_values, vec!["Kind", "爱  笑"]);
        let trait_norms: Vec<&str> = item_rows.iter().filter(|(f, _, _)| f == "traits").map(|(_, _, n)| n.as_str()).collect();
        assert_eq!(trait_norms, vec!["kind", "爱 笑"]);
        let boundary_norms: Vec<&str> = item_rows.iter().filter(|(f, _, _)| f == "boundaries").map(|(_, _, n)| n.as_str()).collect();
        assert_eq!(boundary_norms, vec!["不说谎"]);
        // changes 与 rows 同源：数量一致，且每条 added change 都能对应一个条目。
        assert_eq!(changes.len(), item_rows.len(), "changes 与 persona_items 数量必须一致");
        for change in changes {
            assert_eq!(change["kind"].as_str(), Some("added"));
            assert_eq!(change["reason"].as_str(), Some("initial_profile"));
            let field = change["field"].as_str().unwrap();
            let value = change["new_value"].as_str().unwrap();
            assert!(item_rows.iter().any(|(f, v, _)| f == field && v == value), "缺少对应条目: {field}={value}");
        }
        // 首项 Kind 被自动补为锚点，状态为 locked；其余保留 observed。
        let status_kind: String = conn.query_row(
            "SELECT status FROM persona_items WHERE profile_id=? AND field='traits' AND value='Kind'",
            rusqlite::params![profile_id], |r| r.get(0),
        ).unwrap();
        assert_eq!(status_kind, "locked");
        let status_other: String = conn.query_row(
            "SELECT status FROM persona_items WHERE profile_id=? AND field='traits' AND value='爱  笑'",
            rusqlite::params![profile_id], |r| r.get(0),
        ).unwrap();
        assert_eq!(status_other, "observed");
    }

    #[tokio::test]
    async fn initial_profile_anchor_collision_wins_and_changes_stay_synced() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let Json(created) = create_character(State(state.clone()), headers.clone(), Json(json!({
            "name": "小满",
            "gender": "女",
            "age": 20,
            "nsfw_enabled": false,
            "seed": {
                "traits": ["Kind", "kind", "ＫＩＮＤ", "爱笑"],
                "anchors": ["kind"],
                "boundaries": "不说谎"
            }
        }))).await.unwrap();
        let cid = created["id"].as_str().unwrap().to_string();
        let conn = db.conn();
        let (profile_id, version, raw): (String, i64, String) = conn.query_row(
            "SELECT id, version, profile_json FROM persona_profiles WHERE character_id=? ORDER BY version DESC LIMIT 1",
            rusqlite::params![cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).unwrap();
        assert_eq!(version, 1, "初始 profile 版本号必须保持为 1");
        let pj: Value = serde_json::from_str(&raw).unwrap();
        let changes = pj["changes"].as_array().unwrap();
        let mut item_rows: Vec<(String, String, String, String)> = Vec::new();
        {
            let mut stmt = conn.prepare("SELECT field, value, value_normalized, status FROM persona_items WHERE profile_id=? ORDER BY field ASC, value_normalized ASC").unwrap();
            let rows = stmt.query_map(rusqlite::params![profile_id], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?, r.get::<_,String>(2)?, r.get::<_,String>(3)?))).unwrap();
            for row in rows { item_rows.push(row.unwrap()); }
        }
        let traits: Vec<&(String, String, String, String)> = item_rows.iter().filter(|row| row.0.as_str() == "traits").collect();
        assert_eq!(traits.len(), 2, "Kind/kind/ＫＩＮＤ 按统一 norm 合并为一条，爱笑另计");
        let kind = traits.iter().find(|row| row.2.as_str() == "kind").expect("kind 碰撞组条目");
        assert_eq!(kind.1.as_str(), "kind", "原值命中 anchors 的 kind 应胜出，不能丢掉锚点项");
        assert_eq!(kind.3.as_str(), "locked", "锚点命中项保持 locked 语义");
        let smile = traits.iter().find(|row| row.2.as_str() == "爱笑").expect("爱笑条目");
        assert_eq!(smile.3.as_str(), "observed");
        assert_eq!(changes.len(), item_rows.len(), "changes 与 items 数量必须同步");
        for change in changes {
            assert_eq!(change["kind"].as_str(), Some("added"));
            assert_eq!(change["reason"].as_str(), Some("initial_profile"));
            let field = change["field"].as_str().unwrap();
            let value = change["new_value"].as_str().unwrap();
            assert!(item_rows.iter().any(|(f, v, _, _)| f == field && v == value), "缺少对应条目: {field}={value}");
        }
        let kind_change = changes.iter().find(|c| c["field"].as_str() == Some("traits") && c["new_value"].as_str() == Some("kind"))
            .expect("锚点项对应的 added change");
        assert_eq!(kind_change["kind"].as_str(), Some("added"));
    }

    #[tokio::test]
    async fn initial_profile_compares_anchors_by_unified_norm() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let Json(created) = create_character(State(state.clone()), headers.clone(), Json(json!({
            "name": "小满",
            "gender": "女",
            "age": 20,
            "nsfw_enabled": false,
            "seed": {
                "traits": ["Kind"],
                "anchors": ["ＫＩＮＤ"],
                "boundaries": "不说谎"
            }
        }))).await.unwrap();
        let cid = created["id"].as_str().unwrap().to_string();
        let conn = db.conn();
        let status: String = conn.query_row(
            "SELECT status FROM persona_items WHERE character_id=? AND field='traits' AND value='Kind'",
            rusqlite::params![cid], |r| r.get(0),
        ).unwrap();
        assert_eq!(status, "locked", "全角/大小写不同的锚点应按统一 norm 命中并保持 locked");
    }

    fn patch_body(value: Value) -> Result<Json<Value>, axum::extract::rejection::JsonRejection> {
        Ok(Json(value))
    }

    #[tokio::test]
    async fn create_character_requires_valid_gender_and_persists_supported_values() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);

        let missing = create_character(State(state.clone()), headers.clone(), Json(json!({"name": "缺性别"}))).await.unwrap_err();
        assert_eq!(missing.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(missing.code, "validation_error");
        for bad in [json!("未知"), json!(""), json!(1), json!(null), json!(true)] {
            let err = create_character(State(state.clone()), headers.clone(), Json(json!({"name": "非法性别", "gender": bad}))).await.unwrap_err();
            assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(err.code, "validation_error");
        }
        let count: i64 = db.conn().query_row("SELECT COUNT(*) FROM characters", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 0, "缺 gender 或非法 gender 的请求不应创建角色");

        let mut created_ids = Vec::new();
        for gender in ["女", "男", "其他"] {
            let expected_name = format!("性别{gender}");
            let Json(created) = create_character(State(state.clone()), headers.clone(), Json(json!({"name": &expected_name, "gender": gender}))).await.unwrap();
            let id = created["id"].as_str().unwrap().to_string();
            assert_eq!(created["gender"].as_str(), Some(gender));
            let stored: String = db.conn().query_row("SELECT gender FROM characters WHERE id=?", rusqlite::params![id], |r| r.get(0)).unwrap();
            assert_eq!(stored, gender);
            let Json(detail) = crate::get_character(State(state.clone()), headers.clone(), AxumPath(id.clone())).await.unwrap();
            assert_eq!(detail["gender"].as_str(), Some(gender));
            assert_eq!(detail["name"].as_str(), Some(expected_name.as_str()));
            created_ids.push((id, gender));
        }
        let Json(list) = crate::list_characters(State(state.clone()), headers.clone(), Query(std::collections::HashMap::new())).await.unwrap();
        let items = list["items"].as_array().unwrap();
        for (id, gender) in created_ids {
            let item = items.iter().find(|x| x["id"].as_str() == Some(id.as_str())).expect("创建的角色应出现在列表");
            assert_eq!(item["gender"].as_str(), Some(gender));
            assert!(item.get("created_at").is_some());
            assert!(item.get("updated_at").is_some());
            assert!(item.get("name").is_some());
        }
    }

    #[tokio::test]
    async fn patch_character_updates_gender_and_rejects_invalid_values() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let Json(created) = create_character(State(state.clone()), headers.clone(), Json(json!({"name": "补丁角色", "gender": "女"}))).await.unwrap();
        let cid = created["id"].as_str().unwrap().to_string();

        let Json(patched) = patch_character(State(state.clone()), headers.clone(), AxumPath(cid.clone()), patch_body(json!({"gender": "男"}))).await.unwrap();
        assert_eq!(patched["gender"].as_str(), Some("男"));
        assert_eq!(patched["name"].as_str(), Some("补丁角色"));
        let stored: String = db.conn().query_row("SELECT gender FROM characters WHERE id=?", rusqlite::params![cid], |r| r.get(0)).unwrap();
        assert_eq!(stored, "男");

        for bad in [json!("未知"), json!(""), json!(123)] {
            let err = patch_character(State(state.clone()), headers.clone(), AxumPath(cid.clone()), patch_body(json!({"gender": bad}))).await.unwrap_err();
            assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(err.code, "validation_error");
        }
        let stored: String = db.conn().query_row("SELECT gender FROM characters WHERE id=?", rusqlite::params![cid], |r| r.get(0)).unwrap();
        assert_eq!(stored, "男", "非法 gender 不得覆盖已保存值");
    }

    #[test]
    fn seed_draft_gender_validation_accepts_optional_supported_values() {
        assert_eq!(validate_seed_draft_gender(None).unwrap(), None::<String>);
        assert_eq!(validate_seed_draft_gender(Some(&Value::Null)).unwrap(), None::<String>);
        for gender in ["女", "男", "其他"] {
            let value = json!(gender);
            assert_eq!(validate_seed_draft_gender(Some(&value)).unwrap(), Some(gender.to_string()));
        }
        for bad in [json!("未知"), json!(""), json!(1), json!(true)] {
            let err = validate_seed_draft_gender(Some(&bad)).unwrap_err();
            assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(err.code, "validation_error");
        }
    }

    #[test]
    fn seed_draft_prompt_writes_confirmed_gender_without_guessing_user_gender() {
        let base = seed_draft_system_prompt(None);
        assert!(!base.contains("角色性别"));
        let male = seed_draft_system_prompt(Some("男"));
        assert!(male.contains("角色性别（固定）：男"));
        assert!(male.contains("不得写反角色性别"));
        assert!(male.contains("不要根据角色性别推断用户性别"));
        assert!(male.contains("用户称呼仍为「你」"));
        let other = seed_draft_system_prompt(Some("其他"));
        assert!(other.contains("角色性别（固定）：其他"));
        assert!(other.contains("不要强行套用男女专属"));
    }

    #[test]
    fn legacy_database_migration_adds_gender_with_female_default() {
        let dir = std::env::temp_dir().join(format!("roleplay_legacy_gender_test_{}", crate::random_hex(8)));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("legacy.db");
        let db = TempDb { dir, path };
        {
            let conn = rusqlite::Connection::open(&db.path).unwrap();
            conn.execute_batch(
                "CREATE TABLE characters (\
                   id TEXT PRIMARY KEY, name TEXT NOT NULL, created_at TEXT NOT NULL DEFAULT '', updated_at TEXT NOT NULL DEFAULT '',\
                   age INTEGER, nsfw_enabled INTEGER NOT NULL DEFAULT 0, seed_json TEXT NOT NULL DEFAULT '{}');\
                 INSERT INTO characters(id,name,created_at,updated_at) VALUES('old1','旧角色','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z');",
            ).unwrap();
        }
        crate::init_db(&db.path).unwrap();
        crate::init_db(&db.path).unwrap();
        let conn = db.conn();
        let cols: Vec<String> = {
            let mut stmt = conn.prepare("PRAGMA table_info(characters)").unwrap();
            let rows = stmt.query_map([], |r| r.get::<_, String>(1)).unwrap();
            rows.map(|r| r.unwrap()).collect()
        };
        assert!(cols.iter().any(|c| c == "gender"), "旧库应补出 gender 列");
        let old_gender: String = conn.query_row("SELECT gender FROM characters WHERE id='old1'", [], |r| r.get(0)).unwrap();
        assert_eq!(old_gender, "女", "旧角色应默认迁移为女");
        conn.execute("INSERT INTO characters(id,name) VALUES('new1','新角色')", []).unwrap();
        let new_gender: String = conn.query_row("SELECT gender FROM characters WHERE id='new1'", [], |r| r.get(0)).unwrap();
        assert_eq!(new_gender, "女", "未显式指定 gender 时新角色默认女");
    }

    fn import_body(value: Value) -> Result<Json<Value>, axum::extract::rejection::JsonRejection> {
        Ok(Json(value))
    }

    #[tokio::test]
    async fn import_tavern_card_requires_gender_and_rejects_invalid_values() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);

        let missing = import_tavern_card(State(state.clone()), headers.clone(), import_body(json!({
            "card": {"name": "缺性别导入", "description": "学生", "personality": "安静"}
        }))).await.unwrap_err();
        assert_eq!(missing.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(missing.code, "validation_error");
        for bad in [json!("未知"), json!(""), json!(1), json!(null), json!(true)] {
            let err = import_tavern_card(State(state.clone()), headers.clone(), import_body(json!({
                "card": {"name": "非法性别导入", "description": "学生"},
                "gender": bad
            }))).await.unwrap_err();
            assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(err.code, "validation_error");
        }
        let count: i64 = db.conn().query_row("SELECT COUNT(*) FROM characters", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 0, "缺 gender 或非法 gender 的导入不应创建角色");
    }

    #[tokio::test]
    async fn import_tavern_card_under_18_nsfw_rejected_with_neutral_chinese_message() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let err = import_tavern_card(
            State(state.clone()), headers,
            import_body(json!({"card": {"name": "未成年角色"}, "gender": "女", "overrides": {"age": 17, "nsfw_enabled": true}})),
        ).await.unwrap_err();
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, "age_restricted");
        assert_eq!(err.message, "开启深度内容前需要先为角色填写 18 岁及以上年龄");
        assert!(!err.message.contains("Under-18") && !err.message.contains("adult"), "用户可见错误不得残留英文旧词");
    }

    #[tokio::test]
    async fn import_tavern_card_stores_and_returns_male_gender() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let Json(imported) = import_tavern_card(State(state.clone()), headers.clone(), import_body(json!({
            "gender": "男",
            "card": {"name": "男性导入角色", "description": "学生", "personality": "冷静", "first_mes": "你好。"}
        }))).await.unwrap();
        assert_eq!(imported["name"].as_str(), Some("男性导入角色"));
        assert_eq!(imported["gender"].as_str(), Some("男"));
        let cid = imported["character_id"].as_str().unwrap().to_string();
        let stored: String = db.conn().query_row("SELECT gender FROM characters WHERE id=?", rusqlite::params![cid], |r| r.get(0)).unwrap();
        assert_eq!(stored, "男");
        let Json(detail) = crate::get_character(State(state.clone()), headers.clone(), AxumPath(cid.clone())).await.unwrap();
        assert_eq!(detail["gender"].as_str(), Some("男"));
    }

    #[tokio::test]
    async fn create_character_requires_adult_age_to_enable_nsfw() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        for (name, age) in [("未填年龄", Value::Null), ("未成年", json!(17))] {
            let mut body = json!({"name": name, "gender": "女", "nsfw_enabled": true});
            if !age.is_null() { body["age"] = age; }
            let err = create_character(State(state.clone()), headers.clone(), Json(body)).await.unwrap_err();
            assert_eq!(err.status, StatusCode::CONFLICT);
            assert_eq!(err.code, "age_restricted");
            assert!(err.message.contains("18") && err.message.contains("年龄"), "message={}", err.message);
        }
        let count: i64 = db.conn().query_row("SELECT COUNT(*) FROM characters", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 0, "被拒绝的请求不得创建角色");

        let Json(plain) = create_character(
            State(state.clone()), headers.clone(),
            Json(json!({"name": "未填年龄普通", "gender": "女", "nsfw_enabled": false})),
        ).await.unwrap();
        let plain_id = plain["id"].as_str().unwrap().to_string();
        let (age, nsfw): (Option<i64>, i64) = db.conn().query_row(
            "SELECT age, nsfw_enabled FROM characters WHERE id=?", rusqlite::params![plain_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(age, None);
        assert_eq!(nsfw, 0);

        let Json(adult) = create_character(
            State(state.clone()), headers.clone(),
            Json(json!({"name": "刚满成年", "gender": "女", "age": 18, "nsfw_enabled": true})),
        ).await.unwrap();
        let adult_id = adult["id"].as_str().unwrap().to_string();
        let (age2, nsfw2): (Option<i64>, i64) = db.conn().query_row(
            "SELECT age, nsfw_enabled FROM characters WHERE id=?", rusqlite::params![adult_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(age2, Some(18));
        assert_eq!(nsfw2, 1, "明确填写 18 岁及以上才允许保存 nsfw_enabled=true");
    }

    #[tokio::test]
    async fn patch_character_requires_adult_age_for_nsfw_and_locks_missing_age() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        db.conn().execute(
            "INSERT INTO characters(id,name,gender,created_at,updated_at,age,nsfw_enabled,seed_json) \
             VALUES('c-none','无年龄','女','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z',NULL,1,'{}')",
            [],
        ).unwrap();

        let err = patch_character(
            State(state.clone()), headers.clone(), AxumPath("c-none".to_string()),
            patch_body(json!({"nsfw_enabled": true})),
        ).await.unwrap_err();
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, "age_restricted");
        assert!(err.message.contains("18") && err.message.contains("年龄"), "message={}", err.message);

        // 历史遗留 age 为空且 nsfw_enabled=1：任何 patch 保存后都必须按锁定关闭，并在响应里标明锁定。
        let Json(patched) = patch_character(
            State(state.clone()), headers.clone(), AxumPath("c-none".to_string()),
            patch_body(json!({"name": "无年龄改名"})),
        ).await.unwrap();
        assert_eq!(patched["nsfw_enabled"].as_bool(), Some(false));
        assert_eq!(patched["nsfw_locked"].as_bool(), Some(true), "age 为空时 nsfw_locked 必须为 true");
        assert!(patched["age"].is_null());
        let stored: i64 = db.conn().query_row("SELECT nsfw_enabled FROM characters WHERE id='c-none'", [], |r| r.get(0)).unwrap();
        assert_eq!(stored, 0);

        let err = patch_character(
            State(state.clone()), headers.clone(), AxumPath("c-none".to_string()),
            patch_body(json!({"age": 17, "nsfw_enabled": true})),
        ).await.unwrap_err();
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, "age_restricted");
        assert!(err.message.contains("18"), "message={}", err.message);

        let Json(patched_minor) = patch_character(
            State(state.clone()), headers.clone(), AxumPath("c-none".to_string()),
            patch_body(json!({"age": 17})),
        ).await.unwrap();
        assert_eq!(patched_minor["age"].as_i64(), Some(17));
        assert_eq!(patched_minor["nsfw_enabled"].as_bool(), Some(false));
        assert_eq!(patched_minor["nsfw_locked"].as_bool(), Some(true));

        db.conn().execute(
            "INSERT INTO characters(id,name,gender,created_at,updated_at,age,nsfw_enabled,seed_json) \
             VALUES('c-adult','成年','女','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z',20,0,'{}')",
            [],
        ).unwrap();
        let Json(adult_patch) = patch_character(
            State(state.clone()), headers.clone(), AxumPath("c-adult".to_string()),
            patch_body(json!({"nsfw_enabled": true})),
        ).await.unwrap();
        assert_eq!(adult_patch["nsfw_enabled"].as_bool(), Some(true));
        assert_eq!(adult_patch["nsfw_locked"].as_bool(), Some(false));
        assert_eq!(adult_patch["age"].as_i64(), Some(20));
    }

    type CharSeen = Arc<Mutex<Vec<Value>>>;
    struct CharEnvRestore { saved: Vec<(String, Option<String>)> }
    impl CharEnvRestore {
        fn set(pairs: Vec<(&str, String)>) -> Self {
            let mut saved = Vec::new();
            for (key, value) in pairs {
                saved.push((key.to_string(), std::env::var(key).ok()));
                std::env::set_var(key, value);
            }
            Self { saved }
        }
    }
    impl Drop for CharEnvRestore {
        fn drop(&mut self) {
            for (key, value) in self.saved.drain(..) {
                match value { Some(v) => std::env::set_var(&key, v), None => std::env::remove_var(&key) }
            }
        }
    }
    fn install_char_mock_provider(db: &TempDb, base: &str) -> CharEnvRestore {
        let providers_path = db.dir.join("providers.json");
        let keys_path = db.dir.join("keys.json");
        std::fs::write(&providers_path, json!({
            "main": {
                "type": "openai", "base_url": base, "api_key_env": "MAIN_API_KEY",
                "default_model": "mock-model", "timeout_s": 5.0, "stream": false, "max_tokens_field": "max_tokens"
            }
        }).to_string()).unwrap();
        std::fs::write(&keys_path, "{}").unwrap();
        CharEnvRestore::set(vec![
            ("PROVIDERS_CONFIG", providers_path.to_string_lossy().to_string()),
            ("PROVIDER_KEYS_FILE", keys_path.to_string_lossy().to_string()),
            ("UPSTREAM_ALLOW_PRIVATE", "1".to_string()),
            ("MAIN_API_KEY", "sk-char-test-key".to_string()),
        ])
    }
    async fn serve_char_mock(router: axum::Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let _ = tokio::spawn(async move { let _ = axum::serve(listener, router).await; });
        format!("http://127.0.0.1:{}/v1", addr.port())
    }
    async fn mock_seed_explicit_choice(
        axum::extract::State(seen): axum::extract::State<CharSeen>,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::Json<Value> {
        seen.lock().unwrap().push(body);
        axum::Json(json!({"choices":[{"message":{"content": r#"{"identity":"她脱光衣服，和我做爱","traits":["温柔"],"speech_style":"轻声","boundaries":"有原则","weakness":"怕黑","initial_attitude":"友好","anchors":["温柔"],"user_relation":"朋友"}"#}}]}))
    }
    async fn mock_seed_normal_choice(
        axum::extract::State(seen): axum::extract::State<CharSeen>,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::Json<Value> {
        seen.lock().unwrap().push(body);
        axum::Json(json!({"choices":[{"message":{"content": r#"{"identity":"温柔的学生","traits":["温柔"],"speech_style":"轻声","boundaries":"有原则","weakness":"怕黑","initial_attitude":"友好","anchors":["温柔"],"user_relation":"朋友"}"#}}]}))
    }

    #[tokio::test]
    async fn seed_draft_blocks_explicit_input_and_output_when_adult_disabled() {
        let _lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let seen: CharSeen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_seed_explicit_choice)).with_state(seen.clone());
        let base = serve_char_mock(router).await;
        let _env = install_char_mock_provider(&db, &base);
        // 关闭态输入命中：直接拦截，不调用上游。
        let err = match seed_draft(State(state.clone()), headers.clone(), Json(json!({"description":"我们来做爱吧","relation":"朋友"}))).await {
            Ok(_) => panic!("关闭态露骨初稿输入应被拦截"),
            Err(e) => e,
        };
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, "adult_content_blocked");
        assert!(seen.lock().unwrap().is_empty(), "初稿输入拦截不得调用上游");
        // 普通输入 + 上游返回露骨初稿：命中输出兜底，整条丢弃，不返回 seed、不写库。
        let err2 = match seed_draft(State(state.clone()), headers.clone(), Json(json!({"description":"一个温柔的学生","relation":"朋友"}))).await {
            Ok(_) => panic!("关闭态露骨初稿输出应被拦截"),
            Err(e) => e,
        };
        assert_eq!(err2.status, StatusCode::CONFLICT);
        assert_eq!(err2.code, "adult_content_blocked");
        assert!(err2.message.contains("本次回复未采用"), "message={}", err2.message);
        let requests = seen.lock().unwrap().clone();
        assert_eq!(requests.len(), 1, "初稿生成应调用一次上游");
        let messages = requests[0]["messages"].as_array().unwrap();
        assert!(!messages[0]["content"].as_str().unwrap().contains("禁止任何露骨性描写") && !messages[0]["content"].as_str().unwrap().contains("仅非成人内容"), "角色初稿不再注入 App 非成人提示词");
        let prompt = messages[1]["content"].as_str().unwrap();
        assert!(!prompt.contains("脱光衣服") && !prompt.contains("做爱"), "初稿提示词不应包含露骨内容");
        let chars: i64 = db.conn().query_row("SELECT COUNT(*) FROM characters", [], |r| r.get(0)).unwrap();
        assert_eq!(chars, 0, "角色初稿不写库");
    }

    #[tokio::test]
    async fn seed_draft_returns_normal_seed_without_app_non_adult_instruction() {
        let _lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let seen: CharSeen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_seed_normal_choice)).with_state(seen.clone());
        let base = serve_char_mock(router).await;
        let _env = install_char_mock_provider(&db, &base);
        let Json(v) = seed_draft(State(state.clone()), headers, Json(json!({"description":"一个温柔的学生","relation":"朋友"}))).await.unwrap();
        assert_eq!(v["seed"]["identity"].as_str(), Some("温柔的学生"));
        let requests = seen.lock().unwrap().clone();
        assert_eq!(requests.len(), 1);
        let system = requests[0]["messages"][0]["content"].as_str().unwrap();
        assert!(!system.contains("禁止任何露骨性描写") && !system.contains("仅非成人内容"), "角色初稿默认不注入 App 非成人指令");
    }


    #[tokio::test]
    async fn import_tavern_card_keeps_post_history_instructions_out_of_worldbook() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let phi = " \n【后置硬规则】\n不得忘记；{{original}}  \n";
        let Json(imported) = import_tavern_card(State(state.clone()), headers.clone(), import_body(json!({
            "gender": "女",
            "card": {"name": "后置卡测试", "description": "普通描述", "post_history_instructions": phi}
        }))).await.unwrap();
        let cid = imported["character_id"].as_str().unwrap().to_string();
        let conn = db.conn();
        let stored: String = conn.query_row("SELECT post_history_instructions FROM characters WHERE id=?", rusqlite::params![cid], |r| r.get(0)).unwrap();
        assert_eq!(stored, " \n【后置硬规则】\n不得忘记；  \n", "导入去掉 {{{{original}}}} 标记，其余原文/换行/首尾空白不 trim");
        let legacy_entries: i64 = conn.query_row("SELECT COUNT(*) FROM world_entries WHERE character_id=? AND comment='角色卡设定 · 历史后置指令'", rusqlite::params![cid], |r| r.get(0)).unwrap();
        assert_eq!(legacy_entries, 0, "新导入不再生成历史后置指令绿灯世界书条目");
    }

    #[tokio::test]
    async fn post_history_get_strips_original_macro_for_existing_character_and_preserves_other_text() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            conn.execute(
                "INSERT INTO characters(id,name,gender,created_at,updated_at,age,nsfw_enabled,post_history_instructions) \
                 VALUES('c-old-phi','旧角色','女','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z',25,1,?)",
                rusqlite::params!["{{original}}\n第一行\n第二行 {{ original }} 尾{{unknown}}"],
            ).unwrap();
        }
        let Json(view) = get_post_history(State(state.clone()), headers.clone(), AxumPath("c-old-phi".into())).await.unwrap();
        let phi = view["post_history_instructions"].as_str().unwrap();
        assert!(!phi.to_lowercase().contains("{{original}}") && !phi.to_lowercase().contains("{{ original }}"));
        assert!(phi.contains("\n第一行\n第二行") && phi.ends_with(" 尾{{unknown}}"), "其余正文、换行和未知宏必须保留: {phi:?}");
        let Json(patched) = patch_post_history(State(state.clone()), headers.clone(), AxumPath("c-old-phi".into()), Ok(Json(json!({"post_history_instructions": "  新行{{ORIGINAL}}\n第二行  "})))).await.unwrap();
        assert_eq!(patched["post_history_instructions"].as_str(), Some("  新行\n第二行  "));
        let stored: String = db.conn().query_row("SELECT post_history_instructions FROM characters WHERE id='c-old-phi'", [], |r| r.get(0)).unwrap();
        assert_eq!(stored, "  新行\n第二行  ");
    }

    #[tokio::test]
    async fn imported_character_can_update_user_relation_and_relation_axis() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let Json(imported) = import_tavern_card(State(state.clone()), headers.clone(), import_body(json!({
            "gender": "女",
            "card": {"name": "导入关系测试", "description": "普通导入卡"}
        }))).await.unwrap();
        let cid = imported["character_id"].as_str().unwrap().to_string();
        let before = crate::growth_api::growth_view(&db.conn(), &cid).unwrap();
        assert_eq!(before["user_relation"].as_str(), Some(""), "导入卡初始 user_relation 为空");
        assert_eq!(before["nsfw_active"].as_bool(), Some(false), "导入卡默认不开启深度内容");
        let Json(relation) = crate::growth_api::set_relation(
            State(state.clone()), headers.clone(), AxumPath(cid.clone()),
            Ok(Json(json!({"stage": "熟悉", "user_relation": " 搭档 "}))),
        ).await.unwrap();
        assert_eq!(relation["user_relation"].as_str(), Some("搭档"));
        assert_eq!(relation["relation_stage"].as_str(), Some("熟悉"));
        let after = crate::growth_api::growth_view(&db.conn(), &cid).unwrap();
        assert_eq!(after["user_relation"].as_str(), Some("搭档"), "保存后重新读取关系应保留");
        assert_eq!(after["relation_stage"].as_str(), Some("熟悉"));
        let mut axes = after["growth_axes"].clone();
        axes["relation"]["custom"] = json!(true);
        axes["relation"]["name"] = json!("导入卡感情轴");
        let Json(saved_axes) = crate::growth_api::set_growth_axes(
            State(state.clone()), headers.clone(), AxumPath(cid.clone()), Json(json!({"axes": axes})),
        ).await.unwrap();
        assert_eq!(saved_axes["axes"]["relation"]["name"].as_str(), Some("导入卡感情轴"));
        let axes_reloaded = crate::growth_api::growth_view(&db.conn(), &cid).unwrap();
        assert_eq!(axes_reloaded["growth_axes"]["relation"]["custom"].as_bool(), Some(true));
        assert_eq!(axes_reloaded["user_relation"].as_str(), Some("搭档"), "保存自定义轴不应覆盖 user_relation");
    }

    #[tokio::test]
    async fn legacy_post_history_split_entries_migrate_idempotently() {
        let db = TempDb::new();
        let conn = db.conn();
        conn.execute("INSERT INTO characters(id,name) VALUES('c1','旧卡')", []).unwrap();
        conn.execute("INSERT INTO characters(id,name) VALUES('c2','已重建卡')", []).unwrap();
        conn.execute("UPDATE characters SET post_history_instructions='已存在的新PHI' WHERE id='c2'", []).unwrap();
        for (id, uid, content) in [
            ("we-1", "cardset_001", "第一条后置规则"),
            ("we-2", "cardset_002", "第二条后置规则"),
            ("we-3", "cardset_003", "第三条后置规则"),
        ] {
            conn.execute(
                "INSERT INTO world_entries(id,character_id,uid,keys_json,content,constant,disabled,position,scan_depth,comment,created_at,updated_at) VALUES(?,'c1',?,'[\"旧卡\"]',?,0,0,100,4,'角色卡设定 · 历史后置指令','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')",
                rusqlite::params![id, uid, content],
            ).unwrap();
        }
        conn.execute(
            "INSERT INTO world_entries(id,character_id,uid,keys_json,content,constant,disabled,position,scan_depth,comment,created_at,updated_at) VALUES('we-other','c1','cardset_004','[\"旧卡\"]','其它世界书内容',0,0,100,4,'普通世界书','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')",
            [],
        ).unwrap();
        conn.execute(
            "INSERT INTO world_entries(id,character_id,uid,keys_json,content,constant,disabled,position,scan_depth,comment,created_at,updated_at) VALUES('we-c2-old','c2','cardset_001','[\"已重建卡\"]','旧拆分残留',0,0,100,4,'角色卡设定 · 历史后置指令','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')",
            [],
        ).unwrap();
        // 长行硬切块（上一块恰好 800 字）应直接相连，后续普通块再补换行。
        conn.execute("INSERT INTO characters(id,name) VALUES('c3','长行卡')", []).unwrap();
        let long_chunk = "甲".repeat(800);
        for (id, uid, content) in [("we-long-1", "cardset_001", long_chunk.as_str()), ("we-long-2", "cardset_002", "乙乙"), ("we-long-3", "cardset_003", "丙")] {
            conn.execute(
                "INSERT INTO world_entries(id,character_id,uid,keys_json,content,constant,disabled,position,scan_depth,comment,created_at,updated_at) VALUES(?,'c3',?,'[\"长行卡\"]',?,0,0,100,4,'角色卡设定 · 历史后置指令','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')",
                rusqlite::params![id, uid, content],
            ).unwrap();
        }
        // TempDb::new 已跑过一次 init_db 并写入迁移标记；这里已插入旧块，再清掉标记（模拟旧库尚未迁移），重新 init_db 触发首次迁移。
        conn.execute("DELETE FROM app_settings WHERE key='migration_legacy_post_history_v1'", []).unwrap();
        drop(conn);
        crate::init_db(&db.path).unwrap();
        let conn = db.conn();
        let phi: String = conn.query_row("SELECT post_history_instructions FROM characters WHERE id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(phi, "第一条后置规则\n第二条后置规则\n第三条后置规则", "普通旧块按行边界启发式补回换行，不 trim 块内原文");
        let disabled_legacy: i64 = conn.query_row("SELECT COUNT(*) FROM world_entries WHERE character_id='c1' AND comment='角色卡设定 · 历史后置指令' AND disabled=1", [], |r| r.get(0)).unwrap();
        assert_eq!(disabled_legacy, 3, "旧历史后置指令条目全部禁用");
        let (other_disabled, other_content): (i64, String) = conn.query_row("SELECT disabled, content FROM world_entries WHERE id='we-other'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(other_disabled, 0, "其它世界书不受影响");
        assert_eq!(other_content, "其它世界书内容");
        let c2_phi: String = conn.query_row("SELECT post_history_instructions FROM characters WHERE id='c2'", [], |r| r.get(0)).unwrap();
        assert_eq!(c2_phi, "已存在的新PHI", "已有新字段不被旧块覆盖");
        let c2_disabled: i64 = conn.query_row("SELECT disabled FROM world_entries WHERE id='we-c2-old'", [], |r| r.get(0)).unwrap();
        assert_eq!(c2_disabled, 1, "已有新字段时旧块仅禁用去重");
        let long_phi: String = conn.query_row("SELECT post_history_instructions FROM characters WHERE id='c3'", [], |r| r.get(0)).unwrap();
        assert_eq!(long_phi, format!("{long_chunk}乙乙\n丙"), "800 字硬切块直接相连，下一普通块补换行");
        // 二次执行幂等：字段与禁用状态不变，不重复拼接。
        drop(conn);
        crate::init_db(&db.path).unwrap();
        let conn = db.conn();
        let phi_again: String = conn.query_row("SELECT post_history_instructions FROM characters WHERE id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(phi_again, phi, "重复迁移不重复拼接");
        let still_disabled: i64 = conn.query_row("SELECT COUNT(*) FROM world_entries WHERE character_id='c1' AND comment='角色卡设定 · 历史后置指令' AND disabled=1", [], |r| r.get(0)).unwrap();
        assert_eq!(still_disabled, 3);
        let marker: String = conn.query_row("SELECT value FROM app_settings WHERE key='migration_legacy_post_history_v1'", [], |r| r.get(0)).unwrap();
        assert_eq!(marker, "1", "一次性迁移标记应写入");
        // 用户清空 PHI 后再次 init_db：一次性迁移不再执行，不能从旧块回填。
        conn.execute("UPDATE characters SET post_history_instructions='' WHERE id='c1'", []).unwrap();
        drop(conn);
        crate::init_db(&db.path).unwrap();
        let conn = db.conn();
        let cleared: String = conn.query_row("SELECT post_history_instructions FROM characters WHERE id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(cleared, "", "迁移标记生效后清空 PHI 必须保持为空");
    }


    #[tokio::test]
    async fn post_history_api_auth_age_lock_update_clear_length_and_prompt_injection() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            conn.execute("INSERT INTO characters(id,name,created_at,updated_at) VALUES('c-null','无年龄','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')", []).unwrap();
            conn.execute("INSERT INTO characters(id,name,created_at,updated_at,age,nsfw_enabled,post_history_instructions) VALUES('c-minor','未成年','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z',17,1,'未成年旧PHI')", []).unwrap();
            conn.execute("INSERT INTO characters(id,name,gender,created_at,updated_at,age,nsfw_enabled,post_history_instructions) VALUES('c-adult','成年','女','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z',25,1,'成年旧PHI')", []).unwrap();
            conn.execute("INSERT INTO world_entries(id,character_id,uid,keys_json,content,constant,disabled,position,scan_depth,comment,created_at,updated_at) VALUES('we-keep','c-adult','u1','[\"阿\"]','世界书不动',0,0,100,4,'','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')", []).unwrap();
            conn.execute("INSERT INTO chats(id,character_id,title,kind,created_at,updated_at) VALUES('chat-keep','c-adult','普通','normal','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')", []).unwrap();
            conn.execute("INSERT INTO messages(id,chat_id,character_id,role,content,turn_id,created_at) VALUES('m-keep','chat-keep','c-adult','user','聊天记录不动','t1','2026-01-01T00:00:00.000Z')", []).unwrap();
        }
        // 认证必须。
        let unauth = get_post_history(State(state.clone()), HeaderMap::new(), AxumPath("c-adult".into())).await;
        assert!(unauth.is_err(), "未认证读取 PHI 应失败");
        let unauth_patch = patch_post_history(State(state.clone()), HeaderMap::new(), AxumPath("c-adult".into()), Ok(Json(json!({"post_history_instructions": "x"})))).await;
        assert!(unauth_patch.is_err(), "未认证修改 PHI 应失败");

        // GET：成年可编辑 locked=false；未填年龄/未成年 locked=true。
        let Json(adult_view) = get_post_history(State(state.clone()), headers.clone(), AxumPath("c-adult".into())).await.unwrap();
        assert_eq!(adult_view["post_history_instructions"].as_str(), Some("成年旧PHI"));
        assert_eq!(adult_view["locked"].as_bool(), Some(false));
        assert_eq!(adult_view["max_chars"].as_i64(), Some(20000));
        for cid in ["c-null", "c-minor"] {
            let err = get_post_history(State(state.clone()), headers.clone(), AxumPath(cid.into())).await.unwrap_err();
            assert_eq!(err.status, StatusCode::CONFLICT, "case {cid} GET 应拒绝");
            assert_eq!(err.code, "age_restricted", "case {cid}");
            assert!(!err.message.contains("未成年旧PHI") && !err.message.contains("成年旧PHI"), "拒绝响应不得泄露 PHI: {}", err.message);
        }
        // PATCH：未填年龄/未成年拒绝，数据库旧 PHI 不变。
        for cid in ["c-null", "c-minor"] {
            let err = patch_post_history(State(state.clone()), headers.clone(), AxumPath(cid.into()), Ok(Json(json!({"post_history_instructions": "不应写入"})))).await.unwrap_err();
            assert_eq!(err.status, StatusCode::CONFLICT, "case {cid}");
            assert_eq!(err.code, "age_restricted", "case {cid}");
        }
        let conn = db.conn();
        let minor_phi: String = conn.query_row("SELECT post_history_instructions FROM characters WHERE id='c-minor'", [], |r| r.get(0)).unwrap();
        assert_eq!(minor_phi, "未成年旧PHI", "锁定角色 PHI 不得被修改");

        // PATCH：保存时去掉 {{original}} 标记，保留首尾空白/多行/其它正文，只改 PHI 不改其它字段/世界书/聊天。
        let new_phi = "  新PHI第一行\n新PHI第二行；{{original}}  \n";
        let expected_phi = "  新PHI第一行\n新PHI第二行；  \n";
        let Json(saved) = patch_post_history(State(state.clone()), headers.clone(), AxumPath("c-adult".into()), Ok(Json(json!({"post_history_instructions": new_phi})))).await.unwrap();
        assert_eq!(saved["post_history_instructions"].as_str(), Some(expected_phi));
        assert_eq!(saved["locked"].as_bool(), Some(false));
        let conn = db.conn();
        let (stored, name, age, nsfw): (String, String, Option<i64>, i64) = conn.query_row("SELECT post_history_instructions,name,age,nsfw_enabled FROM characters WHERE id='c-adult'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap();
        assert_eq!(stored, expected_phi);
        assert_eq!((name.as_str(), age, nsfw), ("成年", Some(25), 1), "只改 PHI 字段");
        let world_count: i64 = conn.query_row("SELECT COUNT(*) FROM world_entries WHERE character_id='c-adult' AND content='世界书不动'", [], |r| r.get(0)).unwrap();
        assert_eq!(world_count, 1, "世界书不受影响");
        let msg_count: i64 = conn.query_row("SELECT COUNT(*) FROM messages WHERE chat_id='chat-keep' AND content='聊天记录不动'", [], |r| r.get(0)).unwrap();
        assert_eq!(msg_count, 1, "聊天记录不受影响");

        // 更新后提示词：小剧场成人+破甲 standard 注入新 PHI；破甲 off 不注入；普通聊天不注入。
        conn.execute("INSERT OR REPLACE INTO app_settings(key,value,updated_at) VALUES('nsfw_global_enabled','1','2026-01-01T00:00:00.000Z')", []).unwrap();
        conn.execute("INSERT OR REPLACE INTO app_settings(key,value,updated_at) VALUES('nsfw_jailbreak_mode','standard','2026-01-01T00:00:00.000Z')", []).unwrap();
        conn.execute("INSERT INTO chats(id,character_id,title,kind,theater_status,created_at,updated_at) VALUES('theater-phi-edit','c-adult','小剧场','theater','active','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')", []).unwrap();
        let all_prompt = |msgs: &[Value]| msgs.iter().filter_map(|m| m["content"].as_str()).collect::<Vec<_>>().join("\n");
        let (theater_msgs, _) = crate::prompt::build_messages_with_effective_budget(&conn, "c-adult", Some("theater-phi-edit"), "你好", &[], "story", false, "off", Some(8000), Some(500), &[]).unwrap();
        assert!(all_prompt(&theater_msgs).contains("新PHI第一行\n新PHI第二行"), "小剧场成人+破甲非 off 应使用编辑后的新 PHI");
        assert!(!all_prompt(&theater_msgs).contains("成年旧PHI"));
        conn.execute("UPDATE app_settings SET value='off' WHERE key='nsfw_jailbreak_mode'", []).unwrap();
        let (theater_off, _) = crate::prompt::build_messages_with_effective_budget(&conn, "c-adult", Some("theater-phi-edit"), "你好", &[], "story", false, "off", Some(8000), Some(500), &[]).unwrap();
        assert!(!all_prompt(&theater_off).contains("新PHI第一行"), "破甲 off 不注入 PHI");
        conn.execute("UPDATE app_settings SET value='standard' WHERE key='nsfw_jailbreak_mode'", []).unwrap();
        let (normal_msgs, _) = crate::prompt::build_messages_with_effective_budget(&conn, "c-adult", Some("chat-keep"), "你好", &[], "chat", false, "off", Some(8000), Some(500), &[]).unwrap();
        assert!(!all_prompt(&normal_msgs).contains("新PHI第一行"), "普通聊天不注入 PHI");

        // 空串清空；超长/未知字段/非字符串校验。
        let Json(cleared) = patch_post_history(State(state.clone()), headers.clone(), AxumPath("c-adult".into()), Ok(Json(json!({"post_history_instructions": ""})))).await.unwrap();
        assert_eq!(cleared["post_history_instructions"].as_str(), Some(""), "空串应清空");
        let too_long = "长".repeat(20001);
        let err = patch_post_history(State(state.clone()), headers.clone(), AxumPath("c-adult".into()), Ok(Json(json!({"post_history_instructions": too_long})))).await.unwrap_err();
        assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY, "超长应校验失败");
        let err = patch_post_history(State(state.clone()), headers.clone(), AxumPath("c-adult".into()), Ok(Json(json!({"post_history_instructions": 123})))).await.unwrap_err();
        assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY, "非字符串应校验失败");
        let err = patch_post_history(State(state.clone()), headers.clone(), AxumPath("c-adult".into()), Ok(Json(json!({"post_history_instructions": "x", "name": "改别的"})))).await.unwrap_err();
        assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY, "禁止借 PHI 接口改其它字段");
    }

}
