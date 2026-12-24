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
    let mut system = String::from("你是角色种子生成器。根据用户描述生成一个角色种子，只输出 JSON 对象，除 anchors 可为空数组外其余键都必须有非空内容。键为 identity(身份), traits(性格数组，必须严格 1–5 条，绝不超过 5 条), speech_style(说话风格), boundaries(底线，必须写 1–3 条具体原则或不可触碰的事，禁止留空；可返回字符串或字符串数组), weakness(软肋/弱点), initial_attitude(初始态度), anchors(锚点数组，可选，从 traits/说话方式/底线/弱点/初始态度原文里选 0–9 条，用户未明确固定时可返回空数组), user_relation(与用户关系)。每条 traits 用简短词或短语，不要用逗号拼接多条。不要输出解释或代码块。");
    if let Some(g) = gender {
        system.push_str(&format!("\n角色性别（固定）：{g}。生成结果的性别必须为「{g}」，身份、性格、说话风格与关系描写都要符合该性别，不得写反角色性别；不要根据角色性别推断用户性别，用户称呼仍为「你」。"));
        if g == "其他" {
            system.push_str("角色性别为「其他」时，不要强行套用男女专属的身体描写或称呼。");
        }
    }
    system
}

const SEED_PROFILE_MAX_PERSONALITIES: usize = 3;

#[derive(Debug, Clone, Default)]
struct SeedProfileInput {
    name: String,
    age: Option<i64>,
    gender: Option<String>,
    relation: String,
    profession: String,
    personalities: Vec<String>,
    supplement: String,
    description: String,
}

impl SeedProfileInput {
    fn brief(&self) -> String {
        let mut parts = Vec::new();
        if !self.name.is_empty() { parts.push(format!("名字：{}", self.name)); }
        if let Some(age) = self.age { parts.push(format!("年龄：{age}")); }
        if let Some(gender) = &self.gender { parts.push(format!("性别：{gender}")); }
        if !self.relation.is_empty() { parts.push(format!("与用户的关系：{}", self.relation)); }
        if !self.personalities.is_empty() { parts.push(format!("性格气质：{}", self.personalities.join("、"))); }
        if !self.profession.is_empty() { parts.push(format!("职业方向：{}", self.profession)); }
        if !self.description.is_empty() { parts.push(format!("描述：{}", self.description)); }
        if !self.supplement.is_empty() { parts.push(format!("补充描述：{}", self.supplement)); }
        parts.join("\n")
    }

    fn has_structured_input(&self) -> bool {
        !self.name.is_empty() || self.age.is_some() || self.gender.is_some()
            || !self.relation.is_empty() || !self.profession.is_empty()
            || !self.personalities.is_empty() || !self.supplement.is_empty()
    }

    fn all_input_text(&self) -> String { self.brief() }

    /// V2 表单的特征字段；旧 seed-draft 只带 description/relation/gender 时不算 V2。
    fn has_v2_fields(&self) -> bool {
        !self.name.is_empty() || self.age.is_some() || !self.profession.is_empty()
            || !self.personalities.is_empty() || !self.supplement.is_empty()
    }
}

fn parse_seed_opt_string(body: &Value, key: &str) -> Result<String, ApiError> {
    match body.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.trim().to_string()),
        Some(_) => Err(ApiError::validation(format!("{key} must be a string"))),
    }
}

fn validate_seed_personalities(raw: Option<&Value>) -> Result<Vec<String>, ApiError> {
    let mut out: Vec<String> = Vec::new();
    let mut push_text = |text: &str| {
        for part in text.split(|c: char| matches!(c, ',' | '，' | '、' | '\n' | ';' | '；')) {
            let v = part.trim();
            if !v.is_empty() && !out.iter().any(|x: &String| x == v) { out.push(v.to_string()); }
        }
    };
    match raw {
        None | Some(Value::Null) => {}
        Some(Value::Array(arr)) => {
            for item in arr {
                let text = item.as_str().ok_or_else(|| ApiError::validation("personalities must be strings"))?;
                push_text(text);
            }
        }
        Some(Value::String(text)) => push_text(text),
        Some(_) => return Err(ApiError::validation("personalities must be an array")),
    }
    if out.len() > SEED_PROFILE_MAX_PERSONALITIES {
        return Err(ApiError::validation("personalities must have at most 3 items"));
    }
    Ok(out)
}

/// 解析 V2 基础信息；同时保留旧 seed-draft 的 description 调用方式。
fn parse_seed_profile_input(body: &Value, require_content: bool) -> Result<SeedProfileInput, ApiError> {
    if !body.is_object() { return Err(ApiError::validation("body must be an object")); }
    let name = parse_seed_opt_string(body, "name")?;
    if name.chars().count() > 40 { return Err(ApiError::validation("name must be 1..40 characters")); }
    let age = match body.get("age") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let age = v.as_i64().ok_or_else(|| ApiError::validation("age must be an integer between 1 and 130"))?;
            if !(1..=130).contains(&age) { return Err(ApiError::validation("age must be between 1 and 130")); }
            Some(age)
        }
    };
    let gender = validate_seed_draft_gender(body.get("gender"))?;
    let relation = parse_seed_opt_string(body, "relation")?;
    let profession = parse_seed_opt_string(body, "profession")?;
    let personalities = validate_seed_personalities(body.get("personalities"))?;
    let supplement = parse_seed_opt_string(body, "supplement")?;
    let description = parse_seed_opt_string(body, "description")?;
    let input = SeedProfileInput { name, age, gender, relation, profession, personalities, supplement, description };
    if require_content && input.description.is_empty() && !input.has_structured_input() {
        return Err(ApiError::validation("description is required"));
    }
    Ok(input)
}

fn strip_seed_json_fence(content: &str) -> String {
    let trimmed = content.trim();
    if trimmed.starts_with("```") {
        trimmed.split_once('\n').map(|(_, r)| r.trim().trim_end_matches("```").trim()).unwrap_or("").to_string()
    } else { trimmed.to_string() }
}

fn bad_seed_ai_response(message: &str) -> ApiError {
    ApiError::new(StatusCode::BAD_GATEWAY, "bad_response", message)
}

async fn draft_nsfw_active(state: &AppState) -> Result<bool, ApiError> {
    crate::db_task(state, |conn| Ok::<bool, ApiError>(crate::adult_gate::draft_nsfw_active(&conn))).await
}

fn guard_draft_input(active: bool, text: &str) -> Result<(), ApiError> {
    if !active && crate::adult_gate::is_explicit_adult_content(text) {
        return Err(crate::adult_gate::adult_content_blocked_error());
    }
    Ok(())
}

fn guard_draft_output(active: bool, raw: &str, cleaned: &str) -> Result<(), ApiError> {
    if !active && (crate::adult_gate::is_explicit_adult_content(raw) || crate::adult_gate::is_explicit_adult_content(cleaned)) {
        return Err(crate::adult_gate::adult_content_blocked_error());
    }
    Ok(())
}

async fn seed_chat_content_and_json(
    system: String, user: String, max_tokens: i64, parse_error: &str,
) -> Result<(String, String, Value), ApiError> {
    let (body, _channel) = crate::chat::chat_completion_failover("main", None, |ch| {
        let mut payload = json!({
            "model": ch.default_model,
            "messages": [{"role":"system","content":system.clone()},{"role":"user","content":user.clone()}],
            "response_format": {"type": "json_object"},
            "temperature": 0.5,
            "stream": false,
            "thinking": {"type":"disabled"},
        });
        if ch.max_tokens_field == "max_completion_tokens" { payload["max_completion_tokens"] = json!(max_tokens); }
        else { payload["max_tokens"] = json!(max_tokens); }
        payload
    }).await?;
    let raw = body.get("choices").and_then(|c| c.get(0)).and_then(|c| c.get("message"))
        .and_then(|m| m.get("content")).and_then(crate::chat::message_content).unwrap_or_default();
    let cleaned = strip_seed_json_fence(&raw);
    let parsed: Value = serde_json::from_str(&cleaned)
        .map_err(|_| bad_seed_ai_response(parse_error))?;
    Ok((raw, cleaned, parsed))
}

fn parse_seed_name_value(value: &Value) -> Result<String, ApiError> {
    let name = value.get("name").and_then(Value::as_str).map(str::trim).unwrap_or("");
    if name.is_empty() || name.chars().count() > 40 {
        return Err(bad_seed_ai_response("AI 起名结果不合适，请重试"));
    }
    Ok(name.to_string())
}

fn parse_inspiration_item(item: &Value) -> Result<Value, ApiError> {
    if !item.is_object() { return Err(bad_seed_ai_response("AI 返回的灵感格式不对，请重试")); }
    let name = item.get("name").and_then(Value::as_str).map(str::trim).unwrap_or("");
    if name.is_empty() || name.chars().count() > 40 {
        return Err(bad_seed_ai_response("AI 返回的灵感格式不对，请重试"));
    }
    let age = item.get("age").and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok())))
        .filter(|a| (1..=130).contains(a))
        .ok_or_else(|| bad_seed_ai_response("AI 返回的灵感年龄不合适，请重试"))?;
    let gender = item.get("gender").and_then(Value::as_str).map(str::trim).unwrap_or("");
    if !CHARACTER_GENDERS.contains(&gender) {
        return Err(bad_seed_ai_response("AI 返回的灵感格式不对，请重试"));
    }
    let personalities = validate_seed_personalities(item.get("personalities"))
        .map_err(|_| bad_seed_ai_response("AI 返回的灵感格式不对，请重试"))?;
    let text_field = |key: &str| -> Result<String, ApiError> {
        match item.get(key) {
            None | Some(Value::Null) => Ok(String::new()),
            Some(Value::String(s)) => Ok(s.trim().to_string()),
            Some(_) => Err(bad_seed_ai_response("AI 返回的灵感格式不对，请重试")),
        }
    };
    Ok(json!({
        "name": name,
        "age": age,
        "gender": gender,
        "relation": text_field("relation")?,
        "personalities": personalities,
        "profession": text_field("profession")?,
        "supplement": text_field("supplement")?,
    }))
}

fn parse_inspiration_items(value: &Value, count: usize) -> Result<Vec<Value>, ApiError> {
    let arr = value.get("items").and_then(Value::as_array)
        .ok_or_else(|| bad_seed_ai_response("AI 返回的灵感格式不对，请重试"))?;
    if arr.len() < count {
        return Err(bad_seed_ai_response("AI 返回的灵感数量不够，请重试"));
    }
    let mut out = Vec::with_capacity(count);
    for item in arr.iter().take(count) {
        out.push(parse_inspiration_item(item)?);
    }
    Ok(out)
}

fn parse_inspiration_text(items: &[Value]) -> String {
    items.iter().map(|v| v.to_string()).collect::<Vec<_>>().join("\n")
}

fn parse_regenerated_text(value: &Value, max_chars: usize) -> Result<String, ApiError> {
    let text = value.get("value").and_then(Value::as_str).map(str::trim).unwrap_or("");
    if text.is_empty() || text.chars().count() > max_chars {
        return Err(bad_seed_ai_response("AI 改写结果不合适，请重试"));
    }
    Ok(text.to_string())
}

fn parse_regenerated_traits(value: &Value) -> Result<Vec<String>, ApiError> {
    let arr = value.get("traits").or_else(|| value.get("values")).and_then(Value::as_array)
        .ok_or_else(|| bad_seed_ai_response("AI 改写结果格式不对，请重试"))?;
    let mut out: Vec<String> = Vec::new();
    for item in arr {
        let text = item.as_str().map(str::trim).unwrap_or("");
        if text.is_empty() || text.chars().count() > 40 {
            return Err(bad_seed_ai_response("AI 改写结果不合适，请重试"));
        }
        if !out.iter().any(|x| x == text) { out.push(text.to_string()); }
    }
    if out.is_empty() || out.len() > 5 {
        return Err(bad_seed_ai_response("AI 返回的性格数量不对，请重试"));
    }
    Ok(out)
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

fn bad_seed_json() -> ApiError {
    ApiError::new(StatusCode::BAD_GATEWAY, "bad_response", "Invalid seed JSON")
}

fn valid_seed_text_value(value: Option<&Value>) -> bool {
    match value {
        Some(Value::String(s)) => !s.trim().is_empty(),
        Some(Value::Array(items)) => !items.is_empty() && items.iter().all(|item| {
            item.as_str().map(|s| !s.trim().is_empty()).unwrap_or(false)
        }),
        _ => false,
    }
}

fn valid_seed_traits_value(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Array(items)) => {
            let raw_ok = !items.is_empty() && items.len() <= 5 && items.iter().all(|item| {
                item.as_str().map(|s| !s.trim().is_empty()).unwrap_or(false)
            });
            if !raw_ok { return false; }
            let traits = split_seed_items(&Value::Array(items.clone()));
            !traits.is_empty() && traits.len() <= 5
        }
        Some(Value::String(s)) => {
            let traits = split_seed_items(&Value::String(s.clone()));
            !traits.is_empty() && traits.len() <= 5
        }
        _ => false,
    }
}

/// 模型初稿必须是对象并带齐核心字段；文本字段允许非空字符串或非空字符串数组，
/// 数组元素必须全部是非空字符串，traits 必须 1–5 条；其它形态一律视为坏响应。
fn validate_seed_object_value(seed: &Value) -> Result<(), ApiError> {
    let obj = seed.as_object().ok_or_else(bad_seed_json)?;
    for key in ["identity", "speech_style", "boundaries", "weakness", "initial_attitude", "user_relation"] {
        if !valid_seed_text_value(obj.get(key)) { return Err(bad_seed_json()); }
    }
    if !valid_seed_traits_value(obj.get("traits")) { return Err(bad_seed_json()); }
    Ok(())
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
    ensure_seed_anchors_with_fallback(seed, true);
}

/// 字段感知锚点匹配：完整候选（含带逗号的说话方式/软肋/初始态度）先精确或规范化命中；
/// 只有完整匹配不到时，才允许按底线拆分规则回退到 boundaries 的片段。
fn seed_anchor_matches(anchor: &str, items: &[(String, String)]) -> Vec<String> {
    let text = anchor.trim();
    if text.is_empty() { return Vec::new(); }
    if let Some((_, value)) = items.iter().find(|(_, v)| v.as_str() == text) {
        return vec![value.clone()];
    }
    let norm = crate::compat::persona_normalize(text);
    if let Some((_, value)) = items.iter().find(|(_, v)| crate::compat::persona_normalize(v.as_str()) == norm) {
        return vec![value.clone()];
    }
    let boundary_values: Vec<&String> = items.iter()
        .filter(|(field, _)| field == "boundaries")
        .map(|(_, value)| value).collect();
    let mut out = Vec::new();
    for part in boundary_parts(text) {
        let matched = if boundary_values.iter().any(|v| v.as_str() == part.as_str()) {
            Some(part)
        } else {
            let part_norm = crate::compat::persona_normalize(&part);
            boundary_values.iter()
                .find(|v| crate::compat::persona_normalize(v.as_str()) == part_norm)
                .map(|v| (*v).clone())
        };
        if let Some(value) = matched {
            if !out.iter().any(|x: &String| x == &value) { out.push(value); }
        }
    }
    out
}

/// fill_first_for_legacy：旧创建调用完全不传 anchors 时保留自动锁定首项；
/// V2 客户端显式传 anchors（包括空数组）时绝不自动补选，保证固定设定可选。
fn ensure_seed_anchors_with_fallback(seed: &mut Value, fill_first_for_legacy: bool) {
    let items = seed_canonical_items(seed);
    let values: Vec<String> = items.iter().map(|(_, v)| v.clone()).collect();
    let current = seed_anchor_values(seed.get("anchors").unwrap_or(&Value::Null));
    let mut cleaned: Vec<String> = Vec::new();
    for anchor in current {
        for value in seed_anchor_matches(&anchor, &items) {
            let norm = crate::compat::persona_normalize(&value);
            if !cleaned.iter().any(|x| x == &value || crate::compat::persona_normalize(x) == norm) {
                cleaned.push(value);
            }
        }
    }
    if fill_first_for_legacy && cleaned.is_empty() {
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
    let anchors_explicit = body.get("seed").and_then(Value::as_object)
        .map(|obj| matches!(obj.get("anchors"), Some(Value::Array(_))))
        .unwrap_or(false);
    let mut seed = normalized_seed(body.get("seed").unwrap_or(&json!({})), age);
    ensure_seed_anchors_with_fallback(&mut seed, !anchors_explicit);
    let value = db_task(&state, move |mut conn| {
        let tx = conn.transaction()?;
        let id = new_id("chr"); let now = now_utc();
        tx.execute("INSERT INTO characters(id,name,gender,created_at,updated_at,age,nsfw_enabled,seed_json) VALUES(?,?,?,?,?,?,?,?)",
            params![id, name, gender, now, now, age, if nsfw {1} else {0}, seed.to_string()])?;
        crate::state_api::ensure_default_state_defs(&tx, &id)?;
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

const PURGE_TABLES: [&str; 41] = [
    "proactive_read_state","proactive_log","open_loops","proactive_settings","persona_verdicts",
    "training_events","growth_events","growth_goals","chapter_summaries","character_states",
    "character_addresses","character_diaries","character_milestones","character_invitations",
    "character_conflicts","character_album","character_openings","character_examples","turn_traces","jobs","persona_items","persona_profiles",
    "memory_terms","memory_versions","memories","messages","turns","chats","world_entries",
    "state_defs","state_changes","state_extract_attempts","character_life_schedule","character_life_overrides",
    "character_relations","character_relation_events","theater_recaps","character_diary_settings","story_saves",
    "chat_group_members","group_messages",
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
        // state_values 没有 character_id，按该角色所有 chats 清理，且必须早于 chats 删除。
        tx.execute(
            "DELETE FROM state_values WHERE chat_id IN (SELECT id FROM chats WHERE character_id=?)",
            params![cid],
        )?;
        for table in PURGE_TABLES { tx.execute(&format!("DELETE FROM {table} WHERE character_id=?"), params![cid])?; }
        // 另一角色指向被删角色的关系/事件也一并清理，避免留下悬空引用。
        tx.execute("DELETE FROM character_relation_events WHERE target_character_id=?", params![cid])?;
        tx.execute("DELETE FROM character_relations WHERE target_character_id=?", params![cid])?;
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
        // 清空聊天：清掉该角色所有 chat 的状态值与状态抽取结果；保留 state_defs 配置和 character_states。
        tx.execute(
            "DELETE FROM state_values WHERE chat_id IN (SELECT id FROM chats WHERE character_id=?)",
            params![cid],
        )?;
        for table in ["state_changes","state_extract_attempts","theater_recaps"] {
            tx.execute(&format!("DELETE FROM {table} WHERE character_id=?"), params![cid])?;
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
    let input = parse_seed_profile_input(&body, true)?;
    let nsfw_active = draft_nsfw_active(&state).await?;
    guard_draft_input(nsfw_active, &input.all_input_text())?;
    // 不再由 App 注入非成人提示词：角色初稿仅保留基础系统提示；离线输入/输出硬闸仍保留作非聊天草稿校验。
    let system = seed_draft_system_prompt(input.gender.as_deref());
    let user = json!({
        "description": input.brief(),
        "relation": input.relation,
        "gender": input.gender,
        "name": input.name,
        "age": input.age,
        "profession": input.profession,
        "personalities": input.personalities,
        "supplement": input.supplement,
    }).to_string();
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
    let parsed_seed: Value = serde_json::from_str(cleaned).map_err(|_| bad_seed_json())?;
    validate_seed_object_value(&parsed_seed)?;
    let mut seed = normalized_seed(&parsed_seed, None);
    if seed["boundaries"].as_str().unwrap_or("").trim().is_empty() {
        seed["boundaries"] = json!("有自己的原则，不接受被欺骗、强迫或轻慢；越线时会明确拒绝");
    }
    // V2 结构化调用保留 AI 返回的空/缺失 anchors；只有旧 description 调用保留历史 fallback。
    ensure_seed_anchors_with_fallback(&mut seed, !input.has_v2_fields());
    let seed_text = seed.to_string();
    guard_draft_output(nsfw_active, &seed_text, &seed_text)?;
    Ok(Json(json!({"seed": {
        "identity": seed["identity"], "traits": seed["traits"], "speech_style": seed["speech_style"],
        "boundaries": seed["boundaries"], "weakness": seed["weakness"], "initial_attitude": seed["initial_attitude"],
        "anchors": seed["anchors"], "user_relation": seed["user_relation"]
    }})))
}

/// V2：根据当前基础信息让 AI 只起一个名字；不写入任何角色数据。
pub async fn seed_name(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let input = parse_seed_profile_input(&body, false)?;
    let nsfw_active = draft_nsfw_active(&state).await?;
    guard_draft_input(nsfw_active, &input.all_input_text())?;
    let system = String::from("你是中文角色起名助手。根据用户提供的基础信息，为虚构角色起一个自然、简洁的中文名字（2–8 个汉字，避免俗套网文名），不要重复当前名字。只输出 JSON 对象：{\"name\":\"名字\"}。不要输出解释或代码块。");
    let brief = input.brief();
    let user = format!("当前基础信息：\n{}\n请给出一个新名字。", if brief.is_empty() { "（还没有填写具体信息）" } else { brief.as_str() });
    let (raw, cleaned, parsed) = seed_chat_content_and_json(system, user, 120, "AI 起名结果格式不对，请重试").await?;
    guard_draft_output(nsfw_active, &raw, &cleaned)?;
    let name = parse_seed_name_value(&parsed)?;
    guard_draft_output(nsfw_active, &name, &name)?;
    Ok(Json(json!({"name": name})))
}

/// V2：灵感接口；count=1 时“让 AI 帮我编”复用同一结构化契约。
pub async fn seed_inspirations(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let input = parse_seed_profile_input(&body, false)?;
    let count = match body.get("count") {
        None | Some(Value::Null) => 3usize,
        Some(v) => {
            let n = v.as_i64().ok_or_else(|| ApiError::validation("count must be an integer between 1 and 3"))?;
            if !(1..=3).contains(&n) { return Err(ApiError::validation("count must be an integer between 1 and 3")); }
            n as usize
        }
    };
    let nsfw_active = draft_nsfw_active(&state).await?;
    guard_draft_input(nsfw_active, &input.all_input_text())?;
    let system = format!("你是角色灵感生成器。根据用户当前填写的线索，生成 {count} 条彼此不同、适合新建角色的灵感。只输出 JSON 对象：{{\"items\":[{{\"name\":\"名字\",\"age\":24,\"gender\":\"女\",\"relation\":\"同事\",\"personalities\":[\"慢热\",\"嘴硬心软\"],\"profession\":\"古画修复师\",\"supplement\":\"说话很短，总记得你随口提过的小事。\"}}]}}。每条必须包含 name、age(1–130 的整数)、gender(只能是 女、男、其他 之一)、relation、personalities(最多 3 个短词，尽量从 温柔、慢热、嘴硬心软、直率、高冷、阳光、理性、爱开玩笑 中选)、profession、supplement；不要输出解释或代码块。");
    let brief = input.brief();
    let user = format!("当前基础信息：\n{}\n请生成 {count} 条结构化灵感。", if brief.is_empty() { "（还没有填写具体信息，可以自由发挥）" } else { brief.as_str() });
    let (raw, cleaned, parsed) = seed_chat_content_and_json(system, user, 1400, "AI 返回的灵感格式不对，请重试").await?;
    guard_draft_output(nsfw_active, &raw, &cleaned)?;
    let items = parse_inspiration_items(&parsed, count)?;
    let items_text = parse_inspiration_text(&items);
    guard_draft_output(nsfw_active, &items_text, &items_text)?;
    Ok(Json(json!({"items": items})))
}

/// V2：只重拟单个字段或单条性格；当前 seed 上下文必须由客户端带来。
pub async fn seed_regenerate(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    if !body.is_object() { return Err(ApiError::validation("body must be an object")); }
    let field = body.get("field").and_then(Value::as_str).map(str::trim).unwrap_or("");
    if !["identity", "traits", "trait", "speech_style", "boundaries", "weakness", "initial_attitude"].contains(&field) {
        return Err(ApiError::validation("不支持的替换字段"));
    }
    let seed_raw = body.get("seed").cloned().unwrap_or_else(|| body.clone());
    if !seed_raw.is_object() { return Err(ApiError::validation("seed must be an object")); }
    let normalized = normalized_seed(&seed_raw, None);
    let index = match body.get("index") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().ok_or_else(|| ApiError::validation("index 必须是非负整数"))? as usize),
    };
    // trait 范围必须来自客户端原始 seed，不能让 normalized_seed 的默认「温和」/截断改变合法性。
    let raw_traits = split_seed_items(seed_raw.get("traits").unwrap_or(&Value::Null));
    let trait_len = raw_traits.len();
    if field == "trait" {
        let Some(i) = index else { return Err(ApiError::validation("trait 字段必须带 index")); };
        if i >= trait_len { return Err(ApiError::validation("trait index 超出当前性格范围")); }
    } else if index.is_some() {
        return Err(ApiError::validation("只有 field=trait 才允许带 index"));
    }
    let current_value = body.get("current_value").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let nsfw_active = draft_nsfw_active(&state).await?;
    let input_text = format!("{}\n{}", normalized.to_string(), current_value);
    guard_draft_input(nsfw_active, &input_text)?;
    let instruction = match field {
        "identity" => "只重拟 identity（身份，一句话说清她是谁）。只返回 {\"value\":\"...\"}。",
        "traits" => "重拟完整 traits 数组（1–5 个简短性格词或短语，不能重复）。只返回 {\"traits\":[\"...\"]}。",
        "trait" => "只重拟 traits 中的一条（简短性格词或短语，不能与其它已有性格重复）。只返回 {\"value\":\"...\"}。",
        "speech_style" => "只重拟 speech_style（说话方式，一句话描述平时怎么开口）。只返回 {\"value\":\"...\"}。",
        "boundaries" => "只重拟 boundaries（底线，一句或几条具体原则）。只返回 {\"value\":\"...\"}。",
        "weakness" => "只重拟 weakness（软肋）。只返回 {\"value\":\"...\"}。",
        "initial_attitude" => "只重拟 initial_attitude（她一开始对待用户的方式/态度）。只返回 {\"value\":\"...\"}。",
        _ => "",
    };
    let system = format!("你是角色设定改写助手。根据当前角色 seed 上下文只改写指定字段，其他设定保持一致。{instruction} 不要输出解释或代码块。");
    let user = json!({
        "field": field,
        "seed": normalized,
        "index": index,
        "current_value": current_value,
        "instruction": instruction,
    }).to_string();
    let (raw, cleaned, parsed) = seed_chat_content_and_json(system, user, 1000, "AI 改写结果格式不对，请重试").await?;
    guard_draft_output(nsfw_active, &raw, &cleaned)?;
    let result = match field {
        "trait" => {
            let value = parse_regenerated_text(&parsed, 80)?;
            let existing: Vec<String> = normalized.get("traits").and_then(Value::as_array).map(|arr| {
                arr.iter().filter_map(Value::as_str).map(|s| s.trim().to_string()).collect()
            }).unwrap_or_default();
            if existing.iter().enumerate().any(|(i, t)| Some(i) != index && t.eq_ignore_ascii_case(&value)) {
                return Err(bad_seed_ai_response("AI 返回的性格和已有内容重复，请重试"));
            }
            json!({"field": "trait", "value": value, "index": index})
        }
        "traits" => json!({"field": "traits", "values": parse_regenerated_traits(&parsed)?}),
        _ => {
            let value = parse_regenerated_text(&parsed, 2000)?;
            json!({"field": field, "value": value})
        }
    };
    let result_text = result.to_string();
    guard_draft_output(nsfw_active, &result_text, &result_text)?;
    Ok(Json(result))
}

// ── 导入酒馆角色卡（V1/V2 JSON，PNG 已在客户端解析成 JSON）+ 可选世界书 ──────────

fn card_text(data: &Value, key: &str) -> String {
    data.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string()
}

/// 角色卡里部分版本会把作者/版本写成数字；字符串和数字都按文本保存。
fn card_text_or_number(data: &Value, key: &str) -> String {
    match data.get(key) {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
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
    let world_mode = match body_obj.get("world_mode") {
        None | Some(Value::Null) => "card",
        Some(Value::String(s)) => match s.trim() {
            "card" => "card", "external" => "external", "merge" => "merge",
            _ => return Err(ApiError::validation("world_mode 必须是 card、external 或 merge")),
        },
        Some(_) => return Err(ApiError::validation("world_mode 必须是 card、external 或 merge")),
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

    // seed_json 映射：personality 保存为性格/人物描述并注入提示词，不再冒充说话方式；
    // speech_style 留空，由示例对话与模型自然表现。旧角色 seed_json 里的 speech_style 保持原样兼容。
    let description = card_text(data, "description");
    let personality = card_text(data, "personality");
    let identity: String = description.chars().take(600).collect();
    let desc_rest: String = description.chars().skip(600).collect();
    let personality_description: String = personality.chars().take(2000).collect();
    let mut all_tags: Vec<String> = Vec::new();
    let mut traits: Vec<String> = Vec::new();
    if let Some(tags) = data.get("tags").and_then(Value::as_array) {
        for t in tags {
            if let Some(t) = t.as_str() {
                let v = t.trim();
                if v.is_empty() { continue; }
                // 全部 tags 按精确字符串去重（保留大小写不同）；旧 traits 仍按原规则取前 5 个。
                if all_tags.iter().any(|x: &String| x.as_str() == v) { continue; }
                all_tags.push(v.to_string());
                // 旧 seed.traits 行为保留：最多取前 5 个短标签作为初始性格。
                if v.chars().count() <= 24 && traits.len() < 5
                    && !traits.iter().any(|x: &String| x.eq_ignore_ascii_case(v)) {
                    traits.push(v.to_string());
                }
            }
        }
    }
    if traits.is_empty() { traits.push("温和".to_string()); }
    let tags_json = serde_json::to_string(&all_tags).unwrap_or_else(|_| "[]".into());
    let creator = card_text_or_number(data, "creator").chars().take(200).collect::<String>();
    let character_version = card_text_or_number(data, "character_version").chars().take(100).collect::<String>();
    let creator_notes = card_text(data, "creator_notes");
    let seed = json!({
        "identity": identity,
        "traits": traits,
        "speech_style": "",
        "personality_description": personality_description,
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

    // 世界书三选一：card 只用卡内；external 只用外部；merge 两边保留。
    // 外部文件未选时统一按只用卡内处理。解析/uid 去重沿用现有 parse_world_entry + unique_world_uid。
    let card_world = data.get("character_book").map(world_entry_list).unwrap_or_default();
    let external_world = worldbook.map(world_entry_list).unwrap_or_default();
    let effective_world_mode = if worldbook.is_none() { "card" } else { world_mode };
    let mut world_raw = match effective_world_mode {
        "external" => external_world,
        "merge" => {
            let mut merged = card_world;
            merged.extend(external_world);
            merged
        }
        _ => card_world,
    };

    // 卡里放不进 seed 的长设定 → 拆成绿灯（constant=0）世界书条目；作者备注只存角色资料，不进世界书/提示词。
    let mut card_sections: Vec<(&str, String)> = Vec::new();
    if !desc_rest.trim().is_empty() { card_sections.push(("人物描述（续）", desc_rest)); }
    let scenario = card_text(data, "scenario");
    if !scenario.is_empty() { card_sections.push(("场景", scenario)); }
    // PHI 不再拆进绿灯世界书：导入即去掉 {{original}} 标记（保留其余原文/换行/首尾空白），
    // 独立保存到 characters.post_history_instructions，由提示词在历史末尾注入。
    let post_history = crate::prompt::strip_original_macro(
        data.get("post_history_instructions").and_then(Value::as_str).unwrap_or(""),
    );
    let mut card_set_entries: Vec<(String, String)> = Vec::new();
    for (label, text) in &card_sections {
        for chunk in split_card_set_chunks(text, 800) {
            card_set_entries.push((format!("角色卡设定 · {label}"), chunk));
        }
    }

    // system_prompt：整段作为常驻规则（constant=1），只按长度分块，不做关键词触发。
    // 这些条目由角色卡生成，不参与原始世界书的严格预算门槛，统一在原始世界书校验通过后再插入。
    let mut generated_world: Vec<Value> = Vec::new();
    let system_prompt = card_text(data, "system_prompt");
    if !system_prompt.is_empty() {
        for (i, chunk) in split_card_set_chunks(&system_prompt, 800).into_iter().enumerate() {
            generated_world.push(json!({
                "uid": format!("card_system_prompt_{:02}", i + 1),
                "keys": [],
                "content": chunk,
                "constant": true,
                "disabled": false,
                "position": 90 + i as i64,
                "comment": format!("角色卡 · 系统提示（常驻 {}）", i + 1),
            }));
        }
    }
    // extensions.depth_prompt：按 depth/role 映射为深度插入世界书条目（constant=1 + position=4）。
    // 字段缺失或 prompt 为空时不生成，兼容旧卡。
    if let Some(dp) = data.get("extensions").and_then(|e| e.get("depth_prompt")) {
        let prompt = dp.get("prompt").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if !prompt.is_empty() {
            let depth = dp.get("depth").and_then(Value::as_i64).unwrap_or(4).clamp(0, 100);
            let role = crate::data_api::normalize_world_insert_role(dp.get("role"));
            generated_world.push(json!({
                "uid": "card_depth_prompt",
                "keys": [],
                "content": prompt,
                "constant": true,
                "disabled": false,
                "position": 4,
                "depth": depth,
                "role": role,
                "comment": "角色卡 · 深度提示",
            }));
        }
    }

    let value = db_task(&state, move |mut conn| {
        let tx = conn.transaction()?;
        let id = new_id("chr");
        let now = now_utc();
        tx.execute(
            "INSERT INTO characters(id,name,gender,created_at,updated_at,age,nsfw_enabled,seed_json,post_history_instructions,creator,character_version,tags_json,creator_notes) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)",
            params![id, name, gender, now, now, Some(age), if nsfw {1} else {0}, seed.to_string(), post_history.clone(),
                creator.clone(), character_version.clone(), tags_json.clone(), creator_notes.clone()],
        )?;
        crate::state_api::ensure_default_state_defs(&tx, &id)?;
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
        // 先插入原始 character_book / 外部 / 合并世界书条目。
        for (idx, raw) in world_raw.iter().enumerate() {
            let Some(e) = crate::data_api::parse_world_entry(raw, idx) else { continue; };
            let uid = crate::data_api::unique_world_uid(&tx, &id, &e.uid)?;
            let wid = new_id("we");
            tx.execute(
                "INSERT INTO world_entries(id,character_id,uid,keys_json,content,constant,disabled,position,scan_depth,comment,created_at,updated_at,keysecondary_json,selective,selective_logic,probability,insert_depth,insert_position,insert_role,group_name,group_weight) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                params![wid, id, uid, serde_json::to_string(&e.keys).unwrap_or_else(|_| "[]".into()), e.content,
                    if e.constant {1} else {0}, if e.disabled {1} else {0}, e.position, e.scan_depth, e.comment, now, now,
                    serde_json::to_string(&e.keysecondary).unwrap_or_else(|_| "[]".into()), if e.selective {1} else {0},
                    e.selective_logic, e.probability, e.depth, e.insert_position, e.insert_role, e.group, e.group_weight],
            )?;
            world_count += 1;
            if e.disabled { world_disabled += 1; }
        }
        // 原始世界书常量按严格预算校验（不按 comment/uid 豁免，防伪造）；超预算事务回滚、不创建角色。
        let _ = crate::data_api::blue_budget(&tx, &id)?;

        // 校验通过后再插入卡生成的 system_prompt / depth_prompt 常驻条目，由 prompt.rs L1 前缀裁剪控制发送量。
        for (idx, raw) in generated_world.iter().enumerate() {
            let Some(e) = crate::data_api::parse_world_entry(raw, idx) else { continue; };
            let uid = crate::data_api::unique_world_uid(&tx, &id, &e.uid)?;
            let wid = new_id("we");
            tx.execute(
                "INSERT INTO world_entries(id,character_id,uid,keys_json,content,constant,disabled,position,scan_depth,comment,created_at,updated_at,keysecondary_json,selective,selective_logic,probability,insert_depth,insert_position,insert_role,group_name,group_weight) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                params![wid, id, uid, serde_json::to_string(&e.keys).unwrap_or_else(|_| "[]".into()), e.content,
                    if e.constant {1} else {0}, if e.disabled {1} else {0}, e.position, e.scan_depth, e.comment, now, now,
                    serde_json::to_string(&e.keysecondary).unwrap_or_else(|_| "[]".into()), if e.selective {1} else {0},
                    e.selective_logic, e.probability, e.depth, e.insert_position, e.insert_role, e.group, e.group_weight],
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
        for col in ["creator", "character_version", "tags_json", "creator_notes"] {
            assert!(cols.iter().any(|c| c == col), "旧库应补出角色卡导入资料列: {col}");
        }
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
        install_char_mock_provider_with_timeout(db, base, 5.0)
    }
    fn install_char_mock_provider_with_timeout(db: &TempDb, base: &str, timeout_s: f64) -> CharEnvRestore {
        let providers_path = db.dir.join("providers.json");
        let keys_path = db.dir.join("keys.json");
        std::fs::write(&providers_path, json!({
            "main": {
                "type": "openai", "base_url": base, "api_key_env": "MAIN_API_KEY",
                "default_model": "mock-model", "timeout_s": timeout_s, "stream": false, "max_tokens_field": "max_tokens"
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

    #[derive(Clone)]
    struct CharMockControl {
        seen: CharSeen,
        reply: Arc<Mutex<String>>,
        fail: Arc<Mutex<bool>>,
        slow: Arc<Mutex<bool>>,
    }
    async fn mock_seed_control(
        axum::extract::State(ctrl): axum::extract::State<CharMockControl>,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::response::Response {
        use axum::response::IntoResponse;
        ctrl.seen.lock().unwrap().push(body);
        if *ctrl.slow.lock().unwrap() {
            tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
        }
        if *ctrl.fail.lock().unwrap() {
            return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": {"message": "mock upstream failure"}}))).into_response();
        }
        let content = ctrl.reply.lock().unwrap().clone();
        Json(json!({"choices":[{"message":{"content": content}}]})).into_response()
    }
    fn char_control_state() -> CharMockControl {
        CharMockControl {
            seen: Arc::new(Mutex::new(Vec::new())),
            reply: Arc::new(Mutex::new(String::new())),
            fail: Arc::new(Mutex::new(false)),
            slow: Arc::new(Mutex::new(false)),
        }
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

    fn query(pairs: &[(&str, &str)]) -> std::collections::HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn seed_character_scope(conn: &rusqlite::Connection, cid: &str, suffix: &str, target_cid: &str) {
        let chat_id = format!("chat-{suffix}");
        let turn_id = format!("turn-{suffix}");
        conn.execute(
            "INSERT INTO character_states(character_id,current_status,life_line) VALUES(?,?,?)",
            rusqlite::params![cid, "平静", "日常"],
        ).unwrap();
        conn.execute(
            "INSERT INTO chats(id,character_id,title,kind,created_at,updated_at) VALUES(?,?,?,'normal','2026-12-23T09:00:00.000Z','2026-12-23T09:00:00.000Z')",
            rusqlite::params![chat_id, cid, format!("会话{suffix}")],
        ).unwrap();
        conn.execute(
            "INSERT INTO turns(id,character_id,chat_id,seq,status,created_at,completed_at) VALUES(?,?,?,1,'done','2026-12-23T09:00:00.000Z','2026-12-23T09:01:00.000Z')",
            rusqlite::params![turn_id, cid, chat_id],
        ).unwrap();
        conn.execute(
            "INSERT INTO messages(id,chat_id,character_id,role,content,turn_id,created_at) VALUES(?,?,?,'user','测试消息',?,'2026-12-23T09:00:01.000Z')",
            rusqlite::params![format!("msg-{suffix}"), chat_id, cid, turn_id],
        ).unwrap();
        conn.execute(
            "INSERT INTO character_diary_settings(character_id) VALUES(?)",
            rusqlite::params![cid],
        ).unwrap();
        conn.execute(
            "INSERT INTO state_defs(id,character_id,name,label,initial_json,created_at,updated_at) VALUES(?,?,'mood','心情',?,'2026-12-23T09:00:00.000Z','2026-12-23T09:00:00.000Z')",
            rusqlite::params![format!("sd-{suffix}"), cid, r#""平静""#],
        ).unwrap();
        conn.execute(
            "INSERT INTO state_values(chat_id,name,value_json,updated_turn_id,updated_at) VALUES(?,'mood',?,?,'2026-12-23T09:00:02.000Z')",
            rusqlite::params![chat_id, r#""平静""#, turn_id],
        ).unwrap();
        conn.execute(
            "INSERT INTO state_changes(id,character_id,chat_id,turn_id,assistant_message_id,op,name,payload_json,created_at) VALUES(?,?,?,?,?,'set','mood',?,'2026-12-23T09:00:02.000Z')",
            rusqlite::params![format!("sc-{suffix}"), cid, chat_id, turn_id, format!("assistant-{suffix}"), r#"{"value":"平静"}"#],
        ).unwrap();
        conn.execute(
            "INSERT INTO state_extract_attempts(id,character_id,chat_id,turn_id,assistant_message_id,status,ops_count,error_message,created_at,finished_at) VALUES(?,?,?,?,?,'updated',1,'','2026-12-23T09:00:01.000Z','2026-12-23T09:00:02.000Z')",
            rusqlite::params![format!("sea-{suffix}"), cid, chat_id, turn_id, format!("assistant-{suffix}")],
        ).unwrap();
        conn.execute(
            "INSERT INTO character_life_schedule(id,character_id,weekday,start_time,end_time,activity,availability,allow_proactive,created_at,updated_at) VALUES(?,?,1,'09:00','10:00','散步','free',1,'2026-12-23T09:00:00.000Z','2026-12-23T09:00:00.000Z')",
            rusqlite::params![format!("ls-{suffix}"), cid],
        ).unwrap();
        conn.execute(
            "INSERT INTO character_life_overrides(character_id,date,activity,availability,allow_proactive,note,updated_at) VALUES(?,'2026-12-23','休息','free',1,'测试','2026-12-23T09:00:00.000Z')",
            rusqlite::params![cid],
        ).unwrap();
        conn.execute(
            "INSERT INTO character_relations(id,character_id,target_character_id,target_name,updated_at) VALUES(?,?,?,?, '2026-12-23T09:00:00.000Z')",
            rusqlite::params![format!("rel-{suffix}"), cid, target_cid, format!("角色{target_cid}")],
        ).unwrap();
        conn.execute(
            "INSERT INTO character_relation_events(id,character_id,target_character_id,target_name,created_at) VALUES(?,?,?,?, '2026-12-23T09:00:01.000Z')",
            rusqlite::params![format!("ev-{suffix}"), cid, target_cid, format!("角色{target_cid}")],
        ).unwrap();
        conn.execute(
            "INSERT INTO theater_recaps(id,character_id,chat_id,content,ended_at,created_at) VALUES(?,?,?,'回顾内容','2026-12-23T09:00:00.000Z','2026-12-23T09:00:00.000Z')",
            rusqlite::params![format!("rec-{suffix}"), cid, chat_id],
        ).unwrap();
        conn.execute(
            "INSERT INTO character_openings(id,character_id,content) VALUES(?,?,?)",
            rusqlite::params![format!("open-{suffix}"), cid, "开场白内容"],
        ).unwrap();
        conn.execute(
            "INSERT INTO character_examples(id,character_id,content) VALUES(?,?,?)",
            rusqlite::params![format!("ex-{suffix}"), cid, "示例内容"],
        ).unwrap();
        conn.execute(
            "INSERT INTO story_saves(id,character_id,name,snapshot_json,created_at,updated_at) VALUES(?,?,'存档','{}','2026-12-23T09:00:00.000Z','2026-12-23T09:00:00.000Z')",
            rusqlite::params![format!("save-{suffix}"), cid],
        ).unwrap();
        conn.execute(
            "INSERT INTO turn_traces(turn_id,character_id,chat_id,layers_json,created_at) VALUES(?,?,?,'[]','2026-12-23T09:00:00.000Z')",
            rusqlite::params![format!("trace-{suffix}"), cid, chat_id],
        ).unwrap();
        conn.execute(
            "INSERT INTO jobs(id,character_id,chat_id) VALUES(?,?,?)",
            rusqlite::params![format!("job-{suffix}"), cid, chat_id],
        ).unwrap();
        conn.execute(
            "INSERT INTO proactive_log(id,character_id,chat_id,trigger,dedupe_key,created_at) VALUES(?,?,?,'test',?,'2026-12-23T09:00:00.000Z')",
            rusqlite::params![format!("plog-{suffix}"), cid, chat_id, format!("dedupe-{suffix}")],
        ).unwrap();
        conn.execute(
            "INSERT INTO memories(id,character_id,type,content) VALUES(?,?,'cognition',?)",
            rusqlite::params![format!("mem-{suffix}"), cid, "测试记忆"],
        ).unwrap();
    }

    #[tokio::test]
    async fn delete_character_purges_all_owned_and_target_rows_without_touching_other_character() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            conn.execute("INSERT INTO characters(id,name) VALUES('c1','甲'),('c2','乙')", []).unwrap();
            seed_character_scope(&conn, "c1", "c1", "c2");
            seed_character_scope(&conn, "c2", "c2", "c1");
            conn.execute(
                "INSERT INTO character_relations(id,character_id,target_character_id,updated_at) VALUES('rel-c2-keep','c2','c2','2026-12-23T09:00:00.000Z')",
                [],
            ).unwrap();
            conn.execute(
                "INSERT INTO character_relation_events(id,character_id,target_character_id,created_at) VALUES('ev-c2-keep','c2','c2','2026-12-23T09:00:01.000Z')",
                [],
            ).unwrap();
        }
        let Json(result) = delete_character(State(state.clone()), headers, AxumPath("c1".into())).await.unwrap();
        assert_eq!(result["deleted"], true);
        let conn = db.conn();
        let count = |sql: &str| -> i64 { conn.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(count("SELECT COUNT(*) FROM characters WHERE id='c1'"), 0);
        assert_eq!(count("SELECT COUNT(*) FROM characters WHERE id='c2'"), 1);
        for sql in [
            "SELECT COUNT(*) FROM chats WHERE character_id='c1'",
            "SELECT COUNT(*) FROM messages WHERE character_id='c1'",
            "SELECT COUNT(*) FROM turns WHERE character_id='c1'",
            "SELECT COUNT(*) FROM turn_traces WHERE character_id='c1'",
            "SELECT COUNT(*) FROM state_defs WHERE character_id='c1'",
            "SELECT COUNT(*) FROM state_values WHERE chat_id IN (SELECT id FROM chats WHERE character_id='c1')",
            "SELECT COUNT(*) FROM state_changes WHERE character_id='c1'",
            "SELECT COUNT(*) FROM state_extract_attempts WHERE character_id='c1'",
            "SELECT COUNT(*) FROM character_life_schedule WHERE character_id='c1'",
            "SELECT COUNT(*) FROM character_life_overrides WHERE character_id='c1'",
            "SELECT COUNT(*) FROM character_relations WHERE character_id='c1' OR target_character_id='c1'",
            "SELECT COUNT(*) FROM character_relation_events WHERE character_id='c1' OR target_character_id='c1'",
            "SELECT COUNT(*) FROM theater_recaps WHERE character_id='c1'",
            "SELECT COUNT(*) FROM character_openings WHERE character_id='c1'",
            "SELECT COUNT(*) FROM character_examples WHERE character_id='c1'",
            "SELECT COUNT(*) FROM character_diary_settings WHERE character_id='c1'",
            "SELECT COUNT(*) FROM story_saves WHERE character_id='c1'",
            "SELECT COUNT(*) FROM jobs WHERE character_id='c1'",
            "SELECT COUNT(*) FROM proactive_log WHERE character_id='c1'",
            "SELECT COUNT(*) FROM character_states WHERE character_id='c1'",
            "SELECT COUNT(*) FROM memories WHERE character_id='c1'",
        ] {
            assert_eq!(count(sql), 0, "deleted character row remained: {sql}");
        }
        for sql in [
            "SELECT COUNT(*) FROM chats WHERE character_id='c2'",
            "SELECT COUNT(*) FROM messages WHERE character_id='c2'",
            "SELECT COUNT(*) FROM turns WHERE character_id='c2'",
            "SELECT COUNT(*) FROM turn_traces WHERE character_id='c2'",
            "SELECT COUNT(*) FROM state_defs WHERE character_id='c2'",
            "SELECT COUNT(*) FROM state_values WHERE chat_id='chat-c2'",
            "SELECT COUNT(*) FROM state_changes WHERE character_id='c2'",
            "SELECT COUNT(*) FROM state_extract_attempts WHERE character_id='c2'",
            "SELECT COUNT(*) FROM character_life_schedule WHERE character_id='c2'",
            "SELECT COUNT(*) FROM character_life_overrides WHERE character_id='c2'",
            "SELECT COUNT(*) FROM character_relations WHERE id='rel-c2-keep'",
            "SELECT COUNT(*) FROM character_relation_events WHERE id='ev-c2-keep'",
            "SELECT COUNT(*) FROM theater_recaps WHERE character_id='c2'",
            "SELECT COUNT(*) FROM character_openings WHERE character_id='c2'",
            "SELECT COUNT(*) FROM character_examples WHERE character_id='c2'",
            "SELECT COUNT(*) FROM character_diary_settings WHERE character_id='c2'",
            "SELECT COUNT(*) FROM story_saves WHERE character_id='c2'",
            "SELECT COUNT(*) FROM jobs WHERE character_id='c2'",
            "SELECT COUNT(*) FROM proactive_log WHERE character_id='c2'",
            "SELECT COUNT(*) FROM character_states WHERE character_id='c2'",
            "SELECT COUNT(*) FROM memories WHERE character_id='c2'",
        ] {
            assert_eq!(count(sql), 1, "other character row was touched: {sql}");
        }
    }

    #[tokio::test]
    async fn clear_chat_clears_state_rows_keeps_defs_and_states_and_preserves_other_character() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            conn.execute("INSERT INTO characters(id,name) VALUES('c1','甲'),('c2','乙')", []).unwrap();
            seed_character_scope(&conn, "c1", "c1", "c2");
            seed_character_scope(&conn, "c2", "c2", "c1");
            conn.execute(
                "INSERT INTO chats(id,character_id,title,kind,theater_status,created_at,updated_at) VALUES('chat-theater-c1','c1','小剧场','theater','active','2026-12-23T09:00:00.000Z','2026-12-23T09:00:00.000Z')",
                [],
            ).unwrap();
            conn.execute(
                r#"INSERT INTO state_values(chat_id,name,value_json,updated_at) VALUES('chat-theater-c1','mood','"平静"','2026-12-23T09:00:02.000Z')"#,
                [],
            ).unwrap();
        }
        let Json(cleared) = clear_chat(
            State(state.clone()), headers.clone(), AxumPath("c1".into()), Query(query(&[])),
        ).await.unwrap();
        assert_eq!(cleared["cleared"], true);
        assert_eq!(cleared["memories_cleared"], false);
        let conn = db.conn();
        let count = |sql: &str| -> i64 { conn.query_row(sql, [], |r| r.get(0)).unwrap() };
        for sql in [
            "SELECT COUNT(*) FROM state_values WHERE chat_id IN (SELECT id FROM chats WHERE character_id='c1')",
            "SELECT COUNT(*) FROM state_changes WHERE character_id='c1'",
            "SELECT COUNT(*) FROM state_extract_attempts WHERE character_id='c1'",
            "SELECT COUNT(*) FROM theater_recaps WHERE character_id='c1'",
            "SELECT COUNT(*) FROM messages WHERE character_id='c1'",
            "SELECT COUNT(*) FROM turns WHERE character_id='c1'",
            "SELECT COUNT(*) FROM turn_traces WHERE character_id='c1'",
            "SELECT COUNT(*) FROM jobs WHERE character_id='c1'",
            "SELECT COUNT(*) FROM proactive_log WHERE character_id='c1'",
        ] {
            assert_eq!(count(sql), 0, "clear_chat row remained: {sql}");
        }
        assert_eq!(count("SELECT COUNT(*) FROM state_defs WHERE character_id='c1'"), 1);
        assert_eq!(count("SELECT COUNT(*) FROM character_states WHERE character_id='c1'"), 1);
        assert_eq!(count("SELECT COUNT(*) FROM memories WHERE character_id='c1'"), 1);
        assert_eq!(count("SELECT COUNT(*) FROM chats WHERE character_id='c1'"), 2);
        let (status, ended_at): (String, Option<String>) = conn.query_row(
            "SELECT theater_status, ended_at FROM chats WHERE id='chat-theater-c1'", [], |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(status, "ended");
        assert!(ended_at.is_some());
        for sql in [
            "SELECT COUNT(*) FROM state_values WHERE chat_id='chat-c2'",
            "SELECT COUNT(*) FROM state_changes WHERE character_id='c2'",
            "SELECT COUNT(*) FROM state_extract_attempts WHERE character_id='c2'",
            "SELECT COUNT(*) FROM theater_recaps WHERE character_id='c2'",
            "SELECT COUNT(*) FROM state_defs WHERE character_id='c2'",
            "SELECT COUNT(*) FROM character_states WHERE character_id='c2'",
            "SELECT COUNT(*) FROM messages WHERE character_id='c2'",
            "SELECT COUNT(*) FROM turns WHERE character_id='c2'",
            "SELECT COUNT(*) FROM turn_traces WHERE character_id='c2'",
            "SELECT COUNT(*) FROM jobs WHERE character_id='c2'",
            "SELECT COUNT(*) FROM proactive_log WHERE character_id='c2'",
            "SELECT COUNT(*) FROM memories WHERE character_id='c2'",
        ] {
            assert_eq!(count(sql), 1, "other character row was touched: {sql}");
        }
        drop(conn);
        let Json(cleared_memories) = clear_chat(
            State(state.clone()), headers, AxumPath("c1".into()), Query(query(&[("clear_memories", "1")])),
        ).await.unwrap();
        assert_eq!(cleared_memories["cleared"], true);
        assert_eq!(cleared_memories["memories_cleared"], true);
        let conn = db.conn();
        assert_eq!(conn.query_row::<i64, _, _>("SELECT COUNT(*) FROM memories WHERE character_id='c1'", [], |r| r.get(0)).unwrap(), 0);
        assert_eq!(conn.query_row::<i64, _, _>("SELECT COUNT(*) FROM memories WHERE character_id='c2'", [], |r| r.get(0)).unwrap(), 1);
        assert_eq!(conn.query_row::<i64, _, _>("SELECT COUNT(*) FROM state_defs WHERE character_id='c1'", [], |r| r.get(0)).unwrap(), 1);
        assert_eq!(conn.query_row::<i64, _, _>("SELECT COUNT(*) FROM character_states WHERE character_id='c1'", [], |r| r.get(0)).unwrap(), 1);
    }

    #[test]
    fn seed_profile_input_builds_brief_from_structured_fields_without_description() {
        let body = json!({
            "name": "林夏", "age": 24, "gender": "女", "relation": "同事",
            "profession": "古画修复师", "personalities": ["慢热", "嘴硬心软", "直率"],
            "supplement": "话不多，总记得你随口提过的小事。"
        });
        let input = parse_seed_profile_input(&body, true).unwrap();
        let brief = input.brief();
        assert!(brief.contains("名字：林夏"));
        assert!(brief.contains("职业方向：古画修复师"));
        assert!(brief.contains("性格气质：慢热、嘴硬心软、直率"));
        assert!(brief.contains("补充描述：话不多"));
        assert_eq!(input.personalities.len(), 3);
    }

    #[test]
    fn seed_profile_input_rejects_bad_age_and_too_many_personalities_and_keeps_legacy_description() {
        let too_many = json!({"name": "测试", "personalities": ["一", "二", "三", "四"]});
        let err = parse_seed_profile_input(&too_many, true).unwrap_err();
        assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(err.code, "validation_error");
        let bad_age = json!({"name": "测试", "age": 131});
        assert!(parse_seed_profile_input(&bad_age, true).is_err());
        let legacy = parse_seed_profile_input(&json!({"description": "一个温柔的学生", "relation": "朋友"}), true).unwrap();
        assert_eq!(legacy.description, "一个温柔的学生");
        assert!(parse_seed_profile_input(&json!({}), true).is_err());
    }

    #[test]
    fn seed_ai_parsers_validate_name_inspirations_and_field_results() {
        assert_eq!(parse_seed_name_value(&json!({"name": "林夏"})).unwrap(), "林夏");
        assert_eq!(parse_seed_name_value(&json!({"name": ""})).unwrap_err().code, "bad_response");

        let items = parse_inspiration_items(&json!({"items": [{
            "name": "林夏", "age": 24, "gender": "女", "relation": "同事",
            "personalities": ["慢热", "细心"], "profession": "设计师", "supplement": "话少"
        }, {
            "name": "周谨", "age": "29", "gender": "男", "relation": "邻居",
            "personalities": ["直率"], "profession": "医生", "supplement": ""
        }]}), 2).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[1]["age"], json!(29));
        assert!(parse_inspiration_items(&json!({"items": []}), 1).is_err());
        let bad_item = json!({"items": [{"name": "测试", "age": 200, "gender": "女"}]});
        assert_eq!(parse_inspiration_items(&bad_item, 1).unwrap_err().code, "bad_response");

        assert_eq!(parse_regenerated_text(&json!({"value": "新的身份"}), 2000).unwrap(), "新的身份");
        assert!(parse_regenerated_text(&json!({"value": ""}), 2000).is_err());
        let traits = parse_regenerated_traits(&json!({"traits": ["慢热", "细心", "慢热"]})).unwrap();
        assert_eq!(traits, vec!["慢热".to_string(), "细心".to_string()]);
        assert!(parse_regenerated_traits(&json!({"traits": []})).is_err());
    }

    #[tokio::test]
    async fn create_character_accepts_empty_anchors_and_keeps_all_profile_items_unlocked() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let Json(created) = create_character(State(state.clone()), headers, Json(json!({
            "name": "不选固定设定", "gender": "女", "age": 24,
            "seed": {
                "identity": "古画修复师", "traits": ["慢热", "嘴硬心软"],
                "speech_style": "话不多", "boundaries": "不接受被命令",
                "weakness": "怕被丢下", "initial_attitude": "表面淡淡的",
                "anchors": []
            }
        }))).await.unwrap();
        let cid = created["id"].as_str().unwrap().to_string();
        let conn = db.conn();
        let locked: i64 = conn.query_row(
            "SELECT COUNT(*) FROM persona_items WHERE character_id=? AND status='locked'",
            rusqlite::params![cid], |r| r.get(0),
        ).unwrap();
        assert_eq!(locked, 0, "用户不选固定设定时不能自动锁定任何条目");
        let stored: String = conn.query_row("SELECT seed_json FROM characters WHERE id=?", rusqlite::params![cid], |r| r.get(0)).unwrap();
        let seed: Value = serde_json::from_str(&stored).unwrap();
        assert_eq!(seed["anchors"], json!([]));
    }

    #[tokio::test]
    async fn seed_regenerate_rejects_unknown_field_and_bad_index_before_provider() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let err = seed_regenerate(State(state.clone()), headers.clone(), Json(json!({
            "field": "unknown", "seed": {}
        }))).await.unwrap_err();
        assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(err.code, "validation_error");
        let err2 = seed_regenerate(State(state.clone()), headers, Json(json!({
            "field": "identity", "seed": {}, "index": -1
        }))).await.unwrap_err();
        assert_eq!(err2.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(err2.code, "validation_error");
    }

    #[tokio::test]
    async fn seed_draft_accepts_v2_structured_input_without_description() {
        let _lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let seen: CharSeen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_seed_normal_choice)).with_state(seen.clone());
        let base = serve_char_mock(router).await;
        let _env = install_char_mock_provider(&db, &base);
        let Json(v) = seed_draft(State(state.clone()), headers, Json(json!({
            "name": "林夏", "age": 24, "gender": "女", "relation": "同事",
            "profession": "古画修复师", "personalities": ["慢热", "嘴硬心软"],
            "supplement": "话不多，总记得你的小事"
        }))).await.unwrap();
        assert_eq!(v["seed"]["identity"].as_str(), Some("温柔的学生"));
        let requests = seen.lock().unwrap().clone();
        assert_eq!(requests.len(), 1);
        let prompt = requests[0]["messages"][1]["content"].as_str().unwrap();
        assert!(prompt.contains("林夏"));
        assert!(prompt.contains("古画修复师"));
        assert!(prompt.contains("慢热"));
    }

    #[test]
    fn ensure_seed_anchors_keeps_full_comma_fields_and_splits_only_boundaries() {
        let speech = "话不多，偶尔嘴硬";
        let weakness = "嘴上说不在乎，其实怕被丢下";
        let attitude = "表面淡淡的，但会记住你的习惯";
        let mut seed = json!({
            "traits": ["慢热", "嘴硬心软"],
            "speech_style": speech,
            "boundaries": "不接受被命令；不喜欢被冷落,不能欺骗、随便碰",
            "weakness": weakness,
            "initial_attitude": attitude,
            "anchors": [speech, weakness, attitude, "不接受被命令；不喜欢被冷落", "话不多"]
        });
        ensure_seed_anchors(&mut seed);
        assert_eq!(seed["anchors"], json!([speech, weakness, attitude, "不接受被命令", "不喜欢被冷落"]));
        // 规范化匹配也先命中完整候选，不拆分带逗号的字段。
        let mut normalized = json!({
            "traits": ["Kind"],
            "speech_style": speech,
            "weakness": weakness,
            "initial_attitude": attitude,
            "anchors": ["  ＫＩＮＤ  ", "  话不多，偶尔嘴硬  "]
        });
        ensure_seed_anchors(&mut normalized);
        assert_eq!(normalized["anchors"], json!(["Kind", speech]));
    }

    #[tokio::test]
    async fn seed_draft_blocks_escaped_json_adult_output_when_disabled() {
        let _lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let ctrl = char_control_state();
        *ctrl.reply.lock().unwrap() = r#"{"identity":"\u505a\u7231","traits":["温柔"],"speech_style":"轻声","boundaries":"有原则","weakness":"怕黑","initial_attitude":"友好","anchors":["温柔"],"user_relation":"朋友"}"#.to_string();
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_seed_control)).with_state(ctrl);
        let base = serve_char_mock(router).await;
        let _env = install_char_mock_provider(&db, &base);
        let err = seed_draft(State(state.clone()), headers, Json(json!({
            "name": "林夏", "age": 24, "gender": "女", "relation": "同事"
        }))).await.unwrap_err();
        assert_eq!(err.code, "adult_content_blocked");
        assert_eq!(db.conn().query_row::<i64, _, _>("SELECT COUNT(*) FROM characters", [], |r| r.get(0)).unwrap(), 0);
    }

    #[tokio::test]
    async fn seed_draft_v2_preserves_empty_anchors_while_legacy_description_keeps_fallback() {
        let _lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let ctrl = char_control_state();
        *ctrl.reply.lock().unwrap() = r#"{"identity":"温柔的学生","traits":["温柔"],"speech_style":"轻声","boundaries":"有原则","weakness":"怕黑","initial_attitude":"友好","anchors":[],"user_relation":"朋友"}"#.to_string();
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_seed_control)).with_state(ctrl);
        let base = serve_char_mock(router).await;
        let _env = install_char_mock_provider(&db, &base);
        let Json(v2) = seed_draft(State(state.clone()), headers.clone(), Json(json!({
            "name": "林夏", "age": 24, "gender": "女", "profession": "设计师"
        }))).await.unwrap();
        assert_eq!(v2["seed"]["anchors"], json!([]), "V2 结构化响应必须保留空 anchors");
        let Json(legacy) = seed_draft(State(state.clone()), headers, Json(json!({
            "description": "一个温柔的学生", "relation": "朋友"
        }))).await.unwrap();
        assert_eq!(legacy["seed"]["anchors"], json!(["温柔"]), "旧 description 路径保留历史首项 fallback");
    }

    #[tokio::test]
    async fn seed_draft_rejects_non_object_or_missing_required_fields() {
        let _lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let ctrl = char_control_state();
        let reply = ctrl.reply.clone();
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_seed_control)).with_state(ctrl);
        let base = serve_char_mock(router).await;
        let _env = install_char_mock_provider(&db, &base);
        let body = || Json(json!({"name": "林夏", "age": 24, "gender": "女"}));
        for bad in ["[]", r#""just a string""#, r#"{"seed":{"identity":"包装对象"}}"#] {
            *reply.lock().unwrap() = bad.to_string();
            let err = seed_draft(State(state.clone()), headers.clone(), body()).await.unwrap_err();
            assert_eq!(err.status, StatusCode::BAD_GATEWAY, "bad={bad}");
            assert_eq!(err.code, "bad_response", "bad={bad}");
        }
        // 对象但缺少必要字段：identity / traits / speech_style 等。
        let complete = json!({
            "identity": "温柔的学生", "traits": ["温柔"], "speech_style": "轻声",
            "boundaries": "有原则", "weakness": "怕黑", "initial_attitude": "友好",
            "anchors": [], "user_relation": "朋友"
        });
        for (label, bad_obj) in [
            ("identity", { let mut v = complete.clone(); v["identity"] = json!(""); v }),
            ("user_relation_missing", { let mut v = complete.clone(); v.as_object_mut().unwrap().remove("user_relation"); v }),
            ("user_relation_empty", { let mut v = complete.clone(); v["user_relation"] = json!(""); v }),
            ("traits_more_than_5", { let mut v = complete.clone(); v["traits"] = json!(["一", "二", "三", "四", "五", "六"]); v }),
            ("traits_split_more_than_5", { let mut v = complete.clone(); v["traits"] = json!(["一,二,三,四,五", "六"]); v }),
            ("boundaries_array_empty_item", { let mut v = complete.clone(); v["boundaries"] = json!(["有原则", "  "]); v }),
            ("boundaries_array_non_string", { let mut v = complete.clone(); v["boundaries"] = json!(["有原则", 1]); v }),
            ("boundaries_array_empty", { let mut v = complete.clone(); v["boundaries"] = json!([]); v }),
        ] {
            *reply.lock().unwrap() = bad_obj.to_string();
            let err = seed_draft(State(state.clone()), headers.clone(), body()).await.unwrap_err();
            assert_eq!(err.status, StatusCode::BAD_GATEWAY, "case={label}");
            assert_eq!(err.code, "bad_response", "case={label}");
        }
        assert_eq!(db.conn().query_row::<i64, _, _>("SELECT COUNT(*) FROM characters", [], |r| r.get(0)).unwrap(), 0);
    }

    #[tokio::test]
    async fn seed_draft_accepts_boundaries_array_and_keeps_matching_anchors() {
        let _lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let ctrl = char_control_state();
        *ctrl.reply.lock().unwrap() = json!({
            "identity": "温柔的学生", "traits": ["慢热"], "speech_style": "轻声",
            "boundaries": ["不接受被命令", "不喜欢被冷落"],
            "weakness": "怕黑", "initial_attitude": "友好", "anchors": ["不接受被命令", "不喜欢被冷落"],
            "user_relation": "朋友"
        }).to_string();
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_seed_control)).with_state(ctrl);
        let base = serve_char_mock(router).await;
        let _env = install_char_mock_provider(&db, &base);
        let Json(v) = seed_draft(State(state.clone()), headers, Json(json!({
            "name": "林夏", "age": 24, "gender": "女"
        }))).await.unwrap();
        assert_eq!(v["seed"]["boundaries"], json!("不接受被命令；不喜欢被冷落"));
        assert_eq!(v["seed"]["anchors"], json!(["不接受被命令", "不喜欢被冷落"]));
    }

    #[test]
    fn seed_object_validation_accepts_all_text_arrays_and_rejects_malformed_traits() {
        let mut seed = json!({
            "identity": ["学生"], "traits": ["慢热"],
            "speech_style": ["轻声"], "boundaries": ["有原则", "不接受欺骗"],
            "weakness": ["怕黑"], "initial_attitude": ["友好", "会照顾人"],
            "user_relation": ["朋友"]
        });
        assert!(validate_seed_object_value(&seed).is_ok());
        seed["traits"] = json!([1]);
        assert!(validate_seed_object_value(&seed).is_err());
        seed["traits"] = json!(["一,二,三,四,五", "六"]);
        assert!(validate_seed_object_value(&seed).is_err());
        seed["traits"] = json!(["慢热", ""]);
        assert!(validate_seed_object_value(&seed).is_err());
        seed["traits"] = json!("一,二,三,四,五,六");
        assert!(validate_seed_object_value(&seed).is_err());
        seed["traits"] = json!(["慢热"]);
        seed["boundaries"] = json!("   ");
        assert!(validate_seed_object_value(&seed).is_err());
    }

    #[tokio::test]
    async fn seed_regenerate_enforces_trait_index_contract() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let seed = json!({"identity": "设计师", "traits": ["慢热", "细心"], "speech_style": "话少", "boundaries": "有原则", "weakness": "怕黑", "initial_attitude": "友好"});
        for (field, index) in [
            ("trait", None),
            ("trait", Some(json!(2))),
            ("identity", Some(json!(0))),
            ("traits", Some(json!(0))),
            ("traits", Some(json!(-1))),
        ] {
            let mut body = json!({"field": field, "seed": seed.clone()});
            if let Some(i) = &index { body["index"] = i.clone(); }
            let err = seed_regenerate(State(state.clone()), headers.clone(), Json(body)).await.unwrap_err();
            assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY, "field={field} index={index:?}");
            assert_eq!(err.code, "validation_error", "field={field} index={index:?}");
        }
        // 原始 seed 没有 traits 或 traits 为空时，不能因 normalized_seed 注入默认「温和」而通过 index=0。
        for empty_seed in [json!({}), json!({"traits": []})] {
            let err = seed_regenerate(State(state.clone()), headers.clone(), Json(json!({
                "field": "trait", "seed": empty_seed, "index": 0
            }))).await.unwrap_err();
            assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(err.code, "validation_error");
        }
    }

    #[tokio::test]
    async fn seed_ai_endpoints_mock_success_bad_json_and_upstream_failure_do_not_write() {
        let _lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let ctrl = char_control_state();
        let reply = ctrl.reply.clone();
        let fail = ctrl.fail.clone();
        let slow = ctrl.slow.clone();
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_seed_control)).with_state(ctrl);
        let base = serve_char_mock(router).await;
        let _env = install_char_mock_provider_with_timeout(&db, &base, 1.0);
        let seed_ctx = json!({"identity": "设计师", "traits": ["慢热"], "speech_style": "话少", "boundaries": "有原则", "weakness": "怕黑", "initial_attitude": "友好"});

        // seed-name 成功 → 坏 JSON → 上游失败。
        *reply.lock().unwrap() = r#"{"name":"林夏"}"#.to_string();
        let Json(name) = seed_name(State(state.clone()), headers.clone(), Json(json!({"name": "旧名", "age": 24, "gender": "女"}))).await.unwrap();
        assert_eq!(name["name"], json!("林夏"));
        *reply.lock().unwrap() = r#"{"name":"\u505a\u7231"}"#.to_string();
        let err = seed_name(State(state.clone()), headers.clone(), Json(json!({}))).await.unwrap_err();
        assert_eq!(err.code, "adult_content_blocked");
        *reply.lock().unwrap() = "not json".to_string();
        let err = seed_name(State(state.clone()), headers.clone(), Json(json!({}))).await.unwrap_err();
        assert_eq!(err.code, "bad_response");
        *fail.lock().unwrap() = true;
        assert!(seed_name(State(state.clone()), headers.clone(), Json(json!({}))).await.is_err());
        *fail.lock().unwrap() = false;

        // seed-inspirations 成功 → 坏 JSON → 上游失败。
        *reply.lock().unwrap() = json!({"items": [{"name": "林夏", "age": 24, "gender": "女", "relation": "同事", "personalities": ["慢热"], "profession": "设计师", "supplement": "话少"}]}).to_string();
        let Json(insp) = seed_inspirations(State(state.clone()), headers.clone(), Json(json!({"count": 1}))).await.unwrap();
        assert_eq!(insp["items"].as_array().unwrap().len(), 1);
        *reply.lock().unwrap() = "not json".to_string();
        let err = seed_inspirations(State(state.clone()), headers.clone(), Json(json!({"count": 1}))).await.unwrap_err();
        assert_eq!(err.code, "bad_response");
        *fail.lock().unwrap() = true;
        assert!(seed_inspirations(State(state.clone()), headers.clone(), Json(json!({"count": 1}))).await.is_err());
        *fail.lock().unwrap() = false;

        // seed-regenerate 成功 → 坏 JSON → 上游失败。
        *reply.lock().unwrap() = r#"{"value":"新的身份"}"#.to_string();
        let Json(regen) = seed_regenerate(State(state.clone()), headers.clone(), Json(json!({"field": "identity", "seed": seed_ctx.clone()}))).await.unwrap();
        assert_eq!(regen["value"], json!("新的身份"));
        *reply.lock().unwrap() = r#"{"value":"细心"}"#.to_string();
        let Json(regen_trait) = seed_regenerate(State(state.clone()), headers.clone(), Json(json!({"field": "trait", "seed": seed_ctx.clone(), "index": 0}))).await.unwrap();
        assert_eq!(regen_trait["value"], json!("细心"));
        *reply.lock().unwrap() = "not json".to_string();
        let err = seed_regenerate(State(state.clone()), headers.clone(), Json(json!({"field": "identity", "seed": seed_ctx.clone()}))).await.unwrap_err();
        assert_eq!(err.code, "bad_response");
        *fail.lock().unwrap() = true;
        assert!(seed_regenerate(State(state.clone()), headers.clone(), Json(json!({"field": "identity", "seed": seed_ctx.clone()}))).await.is_err());
        *fail.lock().unwrap() = false;

        // 超时：候选自身 timeout_s=1s，mock 延迟 1.2s，不返回成功且不写库。
        *slow.lock().unwrap() = true;
        *reply.lock().unwrap() = r#"{"name":"超时"}"#.to_string();
        let timeout_result = seed_name(State(state.clone()), headers.clone(), Json(json!({}))).await;
        assert!(timeout_result.is_err(), "超时的上游调用不能成功");
        *reply.lock().unwrap() = json!({"items": [{"name": "林夏", "age": 24, "gender": "女", "relation": "", "personalities": ["慢热"], "profession": "", "supplement": ""}]}).to_string();
        let insp_timeout = seed_inspirations(State(state.clone()), headers.clone(), Json(json!({"count": 1}))).await;
        assert!(insp_timeout.is_err(), "灵感接口超时不能成功");
        *reply.lock().unwrap() = r#"{"value":"超时身份"}"#.to_string();
        let regen_timeout = seed_regenerate(State(state.clone()), headers.clone(), Json(json!({"field": "identity", "seed": seed_ctx}))).await;
        assert!(regen_timeout.is_err(), "单项重拟超时不能成功");
        *slow.lock().unwrap() = false;

        // 这些接口均不应写入 characters；同轮也验证解析失败不产生数据。
        let count: i64 = db.conn().query_row("SELECT COUNT(*) FROM characters", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn import_tavern_card_maps_personality_metadata_and_creator_notes() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let long_personality = format!("{}【性格描述末尾】", "观察".repeat(750));
        let Json(imported) = import_tavern_card(State(state.clone()), headers.clone(), import_body(json!({
            "gender": "女",
            "card": {
                "name": "资料映射测试",
                "description": "第一段人物描述",
                "personality": long_personality,
                "creator": "作者甲",
                "character_version": "2.3.4",
                "creator_notes": "作者备注：只在资料里展示，不参与对话。",
                "tags": ["AI", "ai", "温柔", "安静", "细心", "直率", "好奇", "第六个标签", "第七个标签"],
                "system_prompt": "【系统固定规则】始终冷静。",
                "extensions": {"depth_prompt": {"prompt": "【深度提示】记住旧约定。", "depth": 2, "role": "2"}},
                "character_book": {"entries": [{"uid": "card-book-1", "key": ["卡内词"], "content": "卡内世界书正文"}]}
            }
        }))).await.unwrap();
        let cid = imported["character_id"].as_str().unwrap().to_string();
        assert!(!cid.is_empty(), "导入接口必须返回新角色 id");
        let conn = db.conn();
        let (seed_json, creator, version, tags_json, creator_notes): (String, String, String, String, String) = conn.query_row(
            "SELECT seed_json, creator, character_version, tags_json, creator_notes FROM characters WHERE id=?",
            rusqlite::params![cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        ).unwrap();
        let seed: Value = serde_json::from_str(&seed_json).unwrap();
        assert_eq!(seed["speech_style"], json!(""), "personality 不得再写入 speech_style");
        let saved_personality = seed["personality_description"].as_str().unwrap();
        assert!(saved_personality.starts_with("观察观察") && saved_personality.ends_with("【性格描述末尾】"), "1500 字 personality 应完整保存（上限 2000）: {seed}");
        assert!(saved_personality.chars().count() > 1500, "长 personality 不得被 1000 字截断: {}", saved_personality.chars().count());
        assert_eq!(seed["traits"].as_array().unwrap().len(), 5, "旧 traits 取前 5 个短标签的行为保持兼容");
        assert_eq!(creator, "作者甲");
        assert_eq!(version, "2.3.4");
        assert_eq!(creator_notes, "作者备注：只在资料里展示，不参与对话。");
        let all_tags: Vec<String> = serde_json::from_str(&tags_json).unwrap();
        assert_eq!(all_tags.len(), 9, "全部标签都应保存（含大小写不同）: {tags_json}");
        assert!(all_tags.contains(&"AI".to_string()) && all_tags.contains(&"ai".to_string()), "大小写不同的标签不得互相去重: {all_tags:?}");
        assert!(all_tags.contains(&"第七个标签".to_string()));

        let note_entries: i64 = conn.query_row(
            "SELECT COUNT(*) FROM world_entries WHERE character_id=? AND (content LIKE '%作者备注%' OR comment LIKE '%作者备注%')",
            rusqlite::params![cid], |r| r.get(0),
        ).unwrap();
        assert_eq!(note_entries, 0, "creator_notes 不得生成世界书条目");
        let system_entries: Vec<(String, i64, i64)> = {
            let mut stmt = conn.prepare("SELECT content, constant, disabled FROM world_entries WHERE character_id=? AND comment LIKE '角色卡 · 系统提示%' ORDER BY position, uid").unwrap();
            let mapped = stmt.query_map(rusqlite::params![cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
            mapped.map(|r| r.unwrap()).collect()
        };
        assert!(!system_entries.is_empty(), "system_prompt 应生成常驻世界书条目");
        assert!(system_entries.iter().all(|(_, constant, disabled)| *constant == 1 && *disabled == 0), "系统提示必须常驻启用: {system_entries:?}");
        assert!(system_entries.iter().any(|(text, _, _)| text.contains("系统固定规则")));
        let (depth_text, depth_depth, depth_pos, depth_role, depth_constant): (String, i64, i64, String, i64) = conn.query_row(
            "SELECT content, insert_depth, insert_position, insert_role, constant FROM world_entries WHERE character_id=? AND uid='card_depth_prompt'",
            rusqlite::params![cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        ).unwrap();
        assert!(depth_text.contains("深度提示") && depth_text.contains("旧约定"));
        assert_eq!((depth_depth, depth_pos, depth_role.as_str(), depth_constant), (2, 4, "assistant", 1), "depth/role 应映射为深度插入世界书条目");

        // 端到端：系统提示作为常驻内容进入提示词；深度提示使用 assistant 角色；作者备注不参与对话。
        let messages = crate::prompt::build_messages(
            &conn, &cid, None, "你好", &[], "chat", false, "off", Some(8000), Some(500), &[],
        ).unwrap();
        let all_prompt: String = messages.iter().filter_map(|m| m["content"].as_str()).collect::<Vec<_>>().join("\n");
        assert!(all_prompt.contains("系统固定规则"), "system_prompt 应作为常驻规则进入提示词");
        assert!(all_prompt.contains("性格与人物描述（固定）"), "personality 描述应作为人物描述注入提示词");
        assert!(!all_prompt.contains("作者备注：只在资料里展示"), "creator_notes 不应进入提示词");
        let deep_msg = messages.iter().find(|m| m["content"].as_str().map(|c| c.contains("深度提示")).unwrap_or(false))
            .expect("深度提示应进入提示词");
        assert_eq!(deep_msg["role"], json!("assistant"), "深度提示 role 应映射到消息角色");

        let Json(detail) = crate::get_character(State(state.clone()), headers, AxumPath(cid)).await.unwrap();
        assert_eq!(detail["creator"], json!("作者甲"));
        assert_eq!(detail["character_version"], json!("2.3.4"));
        let detail_tags: Vec<String> = detail["tags"].as_array().unwrap().iter().filter_map(|v| v.as_str().map(str::to_string)).collect();
        assert_eq!(detail_tags.len(), 9, "详情应返回全部 9 个标签: {detail_tags:?}");
        assert!(detail_tags.contains(&"AI".to_string()) && detail_tags.contains(&"ai".to_string()), "详情应保留大小写不同的标签");
        assert!(detail["creator_notes"].as_str().unwrap().contains("作者备注"));
    }

    #[tokio::test]
    async fn import_tavern_card_supports_three_worldbook_modes_and_uid_dedup() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let card = json!({
            "name": "世界书模式卡",
            "description": "人物",
            "character_book": {"entries": [
                {"uid": "same", "key": ["卡键"], "content": "卡内世界书条目"},
                {"uid": "card-only", "key": ["卡二"], "content": "仅卡内条目"}
            ]}
        });
        let external = json!({"entries": [
            {"uid": "same", "key": ["外键"], "content": "外部世界书条目"},
            {"uid": "ext-only", "key": ["外二"], "content": "仅外部条目"}
        ]});
        for (mode, include_external, want_card, want_external, want_merge) in [
            ("card", true, true, false, false),
            ("external", true, false, true, false),
            ("merge", true, true, true, true),
            ("external", false, true, false, false),
        ] {
            let mut body = json!({"gender": "女", "card": card.clone(), "world_mode": mode});
            if include_external { body["worldbook"] = external.clone(); }
            let Json(imported) = import_tavern_card(State(state.clone()), headers.clone(), import_body(body)).await.unwrap();
            let cid = imported["character_id"].as_str().unwrap().to_string();
            let conn = db.conn();
            let contents: Vec<String> = {
                let mut stmt = conn.prepare("SELECT content FROM world_entries WHERE character_id=? AND comment NOT LIKE '角色卡 · %'").unwrap();
                let mapped = stmt.query_map(rusqlite::params![cid], |r| r.get(0)).unwrap();
                mapped.map(|r| r.unwrap()).collect()
            };
            assert_eq!(contents.iter().any(|x| x == "卡内世界书条目"), want_card, "mode={mode} include={include_external}: {contents:?}");
            assert_eq!(contents.iter().any(|x| x == "外部世界书条目"), want_external, "mode={mode} include={include_external}: {contents:?}");
            if want_merge {
                let uid_count: i64 = conn.query_row("SELECT COUNT(*) FROM world_entries WHERE character_id=? AND uid IN ('same','same-2')", rusqlite::params![cid], |r| r.get(0)).unwrap();
                assert_eq!(uid_count, 2, "合并时两侧同 uid 条目都要保留，后者按现有机制加后缀: {contents:?}");
            }
        }
        let err = import_tavern_card(State(state.clone()), headers, import_body(json!({
            "gender": "女", "card": card, "worldbook": external, "world_mode": "unknown"
        }))).await.unwrap_err();
        assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(err.code, "validation_error");
    }

    #[tokio::test]
    async fn legacy_character_import_metadata_defaults_to_empty() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        db.conn().execute(
            "INSERT INTO characters(id,name,gender,created_at,updated_at,age,nsfw_enabled,seed_json) VALUES('c-old-meta','旧卡','女','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z',25,0,?)",
            rusqlite::params![r#"{"identity":"学生","speech_style":"旧说话方式","traits":["温柔"]}"#],
        ).unwrap();
        let Json(detail) = crate::get_character(State(state.clone()), headers, AxumPath("c-old-meta".into())).await.unwrap();
        assert_eq!(detail["creator"], json!(""));
        assert_eq!(detail["character_version"], json!(""));
        assert_eq!(detail["tags"], json!([]));
        assert_eq!(detail["creator_notes"], json!(""));
    }

    #[tokio::test]
    async fn long_system_prompt_import_succeeds_and_is_saved_without_l1_rejection() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let long_system = format!("【长系统开头】{}【长系统末尾不应发送】", "规".repeat(1300));
        let long_depth = format!("【长深度提示开头】{}【长深度提示末尾】", "深".repeat(1300));
        let Json(imported) = import_tavern_card(State(state.clone()), headers.clone(), import_body(json!({
            "gender": "女",
            "card": {
                "name": "长系统提示卡",
                "description": "人物",
                "system_prompt": long_system,
                "extensions": {"depth_prompt": {"prompt": long_depth, "depth": 1, "role": "user"}}
            }
        }))).await.unwrap();
        let cid = imported["character_id"].as_str().unwrap().to_string();
        let conn = db.conn();
        let entries: i64 = conn.query_row(
            "SELECT COUNT(*) FROM world_entries WHERE character_id=? AND comment LIKE '角色卡 · 系统提示%' AND constant=1",
            rusqlite::params![cid], |r| r.get(0),
        ).unwrap();
        assert!(entries >= 2, "长 system_prompt 应完整保存为多个常驻条目，不得因 L1 预算导入失败: {entries}");
        let saved_tail: i64 = conn.query_row(
            "SELECT COUNT(*) FROM world_entries WHERE character_id=? AND content LIKE '%长系统末尾不应发送%'",
            rusqlite::params![cid], |r| r.get(0),
        ).unwrap();
        assert_eq!(saved_tail, 1, "完整长 system_prompt 应保存在库中，而不是在导入时被 L1 预算拒绝");
        let depth_saved: i64 = conn.query_row(
            "SELECT COUNT(*) FROM world_entries WHERE character_id=? AND comment='角色卡 · 深度提示' AND insert_role='user' AND content LIKE '%长深度提示末尾%'",
            rusqlite::params![cid], |r| r.get(0),
        ).unwrap();
        assert_eq!(depth_saved, 1, "长 depth_prompt 生成条目也应可导入并完整保存");
    }

    #[tokio::test]
    async fn import_rejects_over_budget_original_worldbook_constants() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let huge = "卡常".repeat(700);
        // 原始卡内世界书伪造系统提示 comment：不得绕过严格预算。
        let err = import_tavern_card(State(state.clone()), headers.clone(), import_body(json!({
            "gender": "女",
            "card": {"name": "伪造系统注释卡内书", "description": "人物", "character_book": {"entries": [
                {"uid": "card-big", "content": huge.clone(), "constant": true, "comment": "角色卡 · 系统提示（常驻 1）"}
            ]}}
        }))).await.unwrap_err();
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, "world_blue_budget_exceeded");

        // 原始外部世界书伪造深度提示 comment：不得绕过严格预算。
        let err2 = import_tavern_card(State(state.clone()), headers.clone(), import_body(json!({
            "gender": "女",
            "card": {"name": "伪造深度注释外部书", "description": "人物"},
            "worldbook": {"entries": [{"uid": "ext-big", "content": huge.clone(), "constant": true, "comment": "角色卡 · 深度提示"}]},
            "world_mode": "external"
        }))).await.unwrap_err();
        assert_eq!(err2.status, StatusCode::CONFLICT);
        assert_eq!(err2.code, "world_blue_budget_exceeded");

        // 原始世界书默认 comment 超预算仍严格拒绝。
        let err3 = import_tavern_card(State(state.clone()), headers.clone(), import_body(json!({
            "gender": "女",
            "card": {"name": "默认超预算卡内书", "description": "人物", "character_book": {"entries": [
                {"uid": "card-big-default", "content": huge.clone(), "constant": true}
            ]}}
        }))).await.unwrap_err();
        assert_eq!(err3.status, StatusCode::CONFLICT);
        assert_eq!(err3.code, "world_blue_budget_exceeded");

        let count: i64 = db.conn().query_row("SELECT COUNT(*) FROM characters", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 0, "超预算原始世界书导入不得创建角色");
    }

    #[tokio::test]
    async fn manual_worldbook_create_still_rejects_over_budget_constants() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            conn.execute(
                "INSERT INTO characters(id,name,gender,created_at,updated_at,age,nsfw_enabled,seed_json) VALUES('c-manual-budget','手动角色','女','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z',25,0,'{}')",
                [],
            ).unwrap();
        }
        let huge = "手常".repeat(700);
        let err = crate::data_api::create_world_entry(
            State(state.clone()), headers, AxumPath("c-manual-budget".into()),
            Json(json!({"uid": "manual-big", "content": huge, "constant": true})),
        ).await.unwrap_err();
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, "world_blue_budget_exceeded", "手动世界书创建仍必须严格拒绝超预算常驻条目");
    }

}
