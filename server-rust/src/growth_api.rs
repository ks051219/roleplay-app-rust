//! Growth configuration/read endpoints: addresses, relation, story time,
//! goals, events, unlock list, weekly report.

use super::*;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap, HashSet};

fn now_utc() -> String { Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true) }
fn new_id(prefix: &str) -> String { format!("{prefix}_{}", random_hex(8)) }
fn require_char(conn: &Connection, cid: &str) -> Result<(), ApiError> {
    conn.query_row("SELECT 1 FROM characters WHERE id = ?", params![cid], |_| Ok(()))
        .optional()?.ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found"))
}

const STAGES: [&str; 5] = ["初识", "熟悉", "亲近", "信任", "依赖"];
const THRESHOLDS: [f64; 5] = [0.0, 6.0, 18.0, 40.0, 70.0];
const UNLOCKS: [(&str, [&str; 2]); 5] = [
    ("初识", ["基础聊天", "日常问候"]),
    ("熟悉", ["生活状态分享", "主动小事件"]),
    ("亲近", ["主动邀约", "共同纪念日"]),
    ("信任", ["称呼成长", "前情提要"]),
    ("依赖", ["成长周报", "长期生活线"]),
];

pub(crate) fn growth_view(conn: &Connection, cid: &str) -> Result<Value, ApiError> {
    let (id, age, nsfw_enabled, seed_json, rel_stage, train_stage, story_days, heart_stage): (String, Option<i64>, i64, String, String, String, f64, String) =
        conn.query_row("SELECT id,age,nsfw_enabled,seed_json,relation_stage,training_stage,story_days,COALESCE(heart_defense_stage,'戒备') FROM characters WHERE id = ?",
            params![cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))
        .optional()?.ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found"))?;
    let mut seed: Value = serde_json::from_str(&seed_json).unwrap_or_else(|_| json!({}));
    if !seed.is_object() { seed = json!({}); }
    for key in ["identity","speech_style","boundaries","weakness","initial_attitude","user_relation"] {
        if !seed.get(key).map(Value::is_string).unwrap_or(false) { seed[key] = json!(""); }
    }
    if !seed.get("traits").map(Value::is_array).unwrap_or(false) { seed["traits"] = json!([]); }
    if !seed.get("anchors").map(Value::is_array).unwrap_or(false) { seed["anchors"] = json!([]); }
    let rel = if STAGES.contains(&rel_stage.as_str()) { rel_stage } else { "初识".to_string() };
    let train_stages = ["未服","试探","松动","依从","习惯","自发"];
    let train = if train_stages.contains(&train_stage.as_str()) { train_stage } else { "未服".to_string() };
    let nsfw_active = crate::prompt::effective_nsfw(conn, nsfw_enabled != 0, age);
    let rel_idx = STAGES.iter().position(|s| *s == rel).unwrap_or(0) as i64;
    let train_idx = train_stages.iter().position(|s| *s == train).unwrap_or(0) as i64;
    let can_self_grow = if nsfw_active { train_idx >= 4 } else { rel_idx >= 3 };
    let axes = load_growth_axes(conn, cid);
    let (relation_axis_index, training_axis_index, heart_axis_index, guide_axis_index) = growth_axis_indices(conn, cid, &axes, &rel, &train, &heart_stage);
    Ok(json!({
        "character_id": id, "age": age, "nsfw_enabled": nsfw_enabled != 0, "nsfw_active": nsfw_active,
        "nsfw_locked": crate::prompt::nsfw_age_locked(age), "seed": seed,
        "anchors": seed.get("anchors").cloned().unwrap_or_else(|| json!([])),
        "user_relation": seed.get("user_relation").cloned().unwrap_or_else(|| json!("")),
        "relation_stage": rel, "training_stage": train, "heart_defense_stage": heart_stage,
        "growth_axes": axes, "training_stage_index": training_axis_index, "heart_defense_stage_index": heart_axis_index,
        "relation_stage_index": relation_axis_index,
        "guide_stage_index": guide_axis_index,
        "adult_mode": nsfw_active,
        "can_self_grow": can_self_grow, "story_days": story_days
    }))
}


fn default_growth_axes() -> Value {
    json!({
        "training": {"name": "相处模式", "custom": false, "stages": [
            {"name":"客客气气","desc":""},{"name":"试探着来","desc":""},{"name":"摸清脾气","desc":""},
            {"name":"能接上话","desc":""},{"name":"互相照应","desc":""},{"name":"不用多话","desc":""}
        ]},
        "heart": {"name": "心门", "custom": false, "stages": [
            {"name":"紧闭着","desc":""},{"name":"留着缝","desc":""},{"name":"试着打开","desc":""},
            {"name":"暂不设防","desc":""},{"name":"坦然敞开","desc":""}
        ]},
        "guide": {"name": "攻略进度", "custom": false, "stages": [
            {"name":"未动心","desc":""},{"name":"留意","desc":""},{"name":"心动","desc":""},
            {"name":"失守","desc":""},{"name":"主动靠近","desc":""},{"name":"完全攻略","desc":""}
        ]},
        "relation": {"name": "感情阶段", "custom": false, "stages": [
            {"name":"初见心动","desc":""},{"name":"试探靠近","desc":""},{"name":"暧昧亲近","desc":""},
            {"name":"信任交付","desc":""},{"name":"依赖相守","desc":""}
        ]}
    })
}

fn parse_custom_axis(value: &Value) -> Option<Value> {
    let obj = value.as_object()?;
    let name = obj.get("name")?.as_str()?.trim();
    if name.is_empty() || name.chars().count() > 20 { return None; }
    let raw_stages = obj.get("stages")?.as_array()?;
    if raw_stages.len() < 2 || raw_stages.len() > 8 { return None; }
    let mut stages = Vec::new();
    for raw in raw_stages {
        let so = raw.as_object()?;
        let sname = so.get("name")?.as_str()?.trim();
        if sname.is_empty() || sname.chars().count() > 20 { return None; }
        let desc = so.get("desc").and_then(Value::as_str).unwrap_or("").trim();
        if desc.chars().count() > 200 { return None; }
        stages.push(json!({"name": sname, "desc": desc}));
    }
    Some(json!({"name": name, "custom": true, "stages": stages}))
}

pub(crate) fn load_growth_axes(conn: &Connection, cid: &str) -> Value {
    let mut axes = default_growth_axes();
    let key = format!("growth_axes:{cid}");
    let stored: Option<String> = conn.query_row("SELECT value FROM app_settings WHERE key = ?", params![key], |r| r.get(0)).optional().ok().flatten();
    if let Some(raw) = stored {
        if let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(&raw) {
            if let Some(v) = obj.get("training").and_then(parse_custom_axis) { axes["training"] = v; }
            if let Some(v) = obj.get("heart").and_then(parse_custom_axis) { axes["heart"] = v; }
            if let Some(v) = obj.get("relation").and_then(parse_custom_axis) {
                if v.get("stages").and_then(Value::as_array).map(|a| a.len()) == Some(5) { axes["relation"] = v; }
            }
            if let Some(v) = obj.get("guide").and_then(parse_custom_axis) { axes["guide"] = v; }
        }
    }
    axes
}

fn axis_stage_names(axes: &Value, axis: &str) -> Vec<String> {
    axes.get(axis).and_then(|a| a.get("stages")).and_then(Value::as_array).cloned().unwrap_or_default()
        .into_iter().filter_map(|s| s.get("name").and_then(Value::as_str).map(str::to_string)).collect()
}

fn legacy_training_index(raw: &str) -> usize {
    match raw { "未服" | "陌生" | "生疏" => 0, "试探" => 1, "松动" | "磨合" => 2, "依从" | "合拍" => 3, "习惯" => 4, "自发" | "自如" => 5, _ => 0 }
}

fn legacy_heart_index(raw: &str) -> usize {
    match raw { "戒备" => 0, "试探" => 1, "松动" => 2, "放下" => 3, "交心" => 4, _ => 0 }
}

fn legacy_relation_index(raw: &str) -> usize {
    match raw { "初识" => 0, "熟悉" => 1, "亲近" => 2, "信任" => 3, "依赖" => 4, _ => 0 }
}

fn axis_percent(idx: usize, len: usize) -> f64 {
    if len <= 1 { 0.0 } else { (idx as f64 / (len - 1) as f64) * 100.0 }
}

fn clamp_index_to_window(idx: usize, len: usize, low_pct: f64, high_pct: f64) -> i64 {
    if len == 0 { return 0; }
    let idx = idx.min(len - 1);
    let low = low_pct.max(0.0); let high = high_pct.min(100.0);
    let orig_pct = axis_percent(idx, len);
    if orig_pct >= low - 0.001 && orig_pct <= high + 0.001 { return idx as i64; }
    let mut best = idx as i64;
    let mut best_dist = f64::MAX;
    for i in 0..len {
        let p = axis_percent(i, len);
        if p >= low - 0.001 && p <= high + 0.001 {
            let d = (p - orig_pct).abs();
            if d < best_dist { best_dist = d; best = i as i64; }
        }
    }
    best
}

pub(crate) fn growth_axis_indices(conn: &Connection, cid: &str, axes: &Value, rel_raw: &str, train_raw: &str, heart_raw: &str) -> (i64, i64, i64, i64) {
    let rel = axis_current_index(axes, "relation", rel_raw);
    let train = axis_current_index(axes, "training", train_raw);
    let rel_len = axis_stage_names(axes, "relation").len();
    let train_len = axis_stage_names(axes, "training").len();
    let base_pct = axis_percent(rel as usize, rel_len).min(axis_percent(train as usize, train_len));
    let low = (base_pct - 20.0).max(0.0);
    let high = (base_pct + 20.0).min(100.0);
    let heart_len = axis_stage_names(axes, "heart").len();
    let heart_raw_idx = axis_current_index(axes, "heart", heart_raw) as usize;
    let heart = clamp_index_to_window(heart_raw_idx, heart_len, low, high);
    let guide_len = axis_stage_names(axes, "guide").len();
    let guide_key = format!("adult_guide_index:{cid}");
    let guide_stored: usize = conn.query_row("SELECT value FROM app_settings WHERE key = ?", params![guide_key], |r| r.get::<_, String>(0)).optional().ok().flatten()
        .and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
    let guide = clamp_index_to_window(guide_stored, guide_len, low, high);
    (rel, train, heart, guide)
}

pub(crate) fn axis_current_index(axes: &Value, axis: &str, raw: &str) -> i64 {
    let names = axis_stage_names(axes, axis);
    if names.is_empty() { return 0; }
    if let Some(idx) = names.iter().position(|n| n == raw) { return idx as i64; }
    let legacy = match axis { "training" => legacy_training_index(raw), "heart" => legacy_heart_index(raw), _ => legacy_relation_index(raw) };
    legacy.min(names.len().saturating_sub(1)) as i64
}

pub(crate) fn axis_prompt_info(conn: &Connection, cid: &str, axis: &str, raw: &str) -> Option<(String, String, String)> {
    let axes = load_growth_axes(conn, cid);
    let a = axes.get(axis)?;
    if a.get("custom").and_then(Value::as_bool) != Some(true) { return None; }
    let name = a.get("name").and_then(Value::as_str)?.to_string();
    let stages = a.get("stages")?.as_array()?;
    let idx = axis_current_index(&axes, axis, raw) as usize;
    let st = stages.get(idx)?;
    Some((name, st.get("name").and_then(Value::as_str).unwrap_or("").to_string(), st.get("desc").and_then(Value::as_str).unwrap_or("").to_string()))
}

pub async fn get_growth_axes(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        Ok(json!({"axes": load_growth_axes(&conn, &cid)}))
    }).await?;
    Ok(Json(value))
}

pub async fn set_growth_axes(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let axes_in = body.get("axes").unwrap_or(&body);
    let training = axes_in.get("training").and_then(parse_custom_axis).ok_or_else(|| ApiError::validation("默契轴名称或阶段无效"))?;
    let heart = axes_in.get("heart").and_then(parse_custom_axis).ok_or_else(|| ApiError::validation("心防轴名称或阶段无效"))?;
    let relation = axes_in.get("relation").and_then(parse_custom_axis).ok_or_else(|| ApiError::validation("感情轴名称或阶段无效"))?;
    if relation.get("stages").and_then(Value::as_array).map(|a| a.len()) != Some(5) { return Err(ApiError::validation("感情阶段固定为 5 个阶段")); }
    let guide = axes_in.get("guide").and_then(parse_custom_axis).ok_or_else(|| ApiError::validation("攻略进度名称或阶段无效"))?;
    let new_axes = json!({"training": training, "heart": heart, "relation": relation, "guide": guide});
    let value = db_task(&state, move |mut conn| {
        require_char(&conn, &cid)?;
        let (age, nsfw_enabled): (Option<i64>, i64) = conn.query_row("SELECT age, nsfw_enabled FROM characters WHERE id=?", params![cid], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let tx = conn.transaction()?;
        let (train_raw, heart_raw): (String, String) = tx.query_row("SELECT training_stage, COALESCE(heart_defense_stage,'戒备') FROM characters WHERE id=?", params![cid], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let old_axes = load_growth_axes(&tx, &cid);
        let heart_idx = axis_current_index(&old_axes, "heart", &heart_raw) as usize;
        let _ = train_raw;
        let new_heart_names = axis_stage_names(&new_axes, "heart");
        let new_heart = new_heart_names.get(heart_idx.min(new_heart_names.len().saturating_sub(1))).cloned().unwrap_or_else(|| "戒备".to_string());
        tx.execute("UPDATE characters SET heart_defense_stage=?, updated_at=? WHERE id=?", params![new_heart, now_utc(), cid])?;
        let key = format!("growth_axes:{cid}");
        let value = serde_json::to_string(&new_axes).unwrap_or_else(|_| "{}".into());
        tx.execute("INSERT INTO app_settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![key, value])?;
        tx.commit()?;
        Ok(json!({"axes": new_axes}))
    }).await?;
    Ok(Json(value))
}

pub(crate) fn prompt_axes_block(conn: &Connection, cid: &str, relation_raw: &str, training_raw: &str, heart_raw: &str, nsfw_active: bool) -> String {
    let axes = load_growth_axes(conn, cid);
    let (rel_idx, train_idx, heart_idx, guide_idx) = growth_axis_indices(conn, cid, &axes, relation_raw, training_raw, heart_raw);
    let line = |axis: &str, idx: i64| -> Option<String> {
        let a = axes.get(axis)?;
        let name = a.get("name").and_then(Value::as_str).unwrap_or(axis);
        let stages = a.get("stages").and_then(Value::as_array)?;
        let st = stages.get(idx as usize)?;
        let sn = st.get("name").and_then(Value::as_str).unwrap_or("");
        let d: String = st.get("desc").and_then(Value::as_str).unwrap_or("").trim().chars().take(80).collect();
        let tail = if d.is_empty() { String::new() } else { format!("（{d}）") };
        Some(format!("当前{name}：{sn}{tail}"))
    };
    let mut lines = Vec::new();
    lines.push(format!("当前成长模式：{}", if nsfw_active { "成人模式" } else { "普通模式" }));
    if let Some(v) = line("relation", rel_idx) { lines.push(v); }
    if let Some(v) = line("training", train_idx) { lines.push(v); }
    if nsfw_active {
        if let Some(v) = line("guide", guide_idx) { lines.push(v); }
        lines.push("关系约束：感情阶段与相处模式为共用基础；攻略进度与基础参考档最多相差一档，不要跨档表演；心门不在成人模式生效。".to_string());
    } else {
        if let Some(v) = line("heart", heart_idx) { lines.push(v); }
        lines.push("关系约束：感情阶段与相处模式为共用基础；心门与基础参考档最多相差一档，不要跨档表演；攻略进度不在普通模式生效。".to_string());
    }
    lines.join("\n")
}


pub(crate) async fn update_adult_growth_after_turn(state: &AppState, cid: &str, chat_id: &str, turn_id: &str) {
    let (guide_names, current_idx, rel_raw, train_raw, heart_raw, text) = {
        let db = state.db_path.clone(); let cid1 = cid.to_string(); let chat1 = chat_id.to_string(); let turn1 = turn_id.to_string();
        match tokio::task::spawn_blocking(move || -> Option<(Vec<String>, usize, String, String, String, String)> {
            let conn = open_conn(&db).ok()?;
            // 仅小剧场 + 有效成人开关 + 破甲非 off 才允许成人成长抽取；普通聊天/破甲关直接 return。
            if !crate::prompt::adult_prompt_active(&conn, Some(&chat1), &cid1) { return None; }
            let (rel_raw, train_raw, heart_raw): (String, String, String) = conn.query_row("SELECT relation_stage, training_stage, COALESCE(heart_defense_stage,'戒备') FROM characters WHERE id=?", params![cid1], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).ok()?;
            let axes = load_growth_axes(&conn, &cid1);
            let (_, _, _, gi) = growth_axis_indices(&conn, &cid1, &axes, &rel_raw, &train_raw, &heart_raw);
            let names = axis_stage_names(&axes, "guide");
            let mut text = String::new();
            if let Ok(mut stmt) = conn.prepare("SELECT role, content FROM messages WHERE chat_id=? AND turn_id=? ORDER BY created_at ASC, id ASC") {
                if let Ok(rows) = stmt.query_map(params![chat1, turn1], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) {
                    for (role, content) in rows.flatten() { text.push_str(if role == "user" { "用户：" } else { "角色：" }); text.push_str(&content); text.push('\n'); if text.chars().count() > 1500 { break; } }
                }
            }
            Some((names, gi.max(0) as usize, rel_raw, train_raw, heart_raw, text.chars().take(1500).collect::<String>()))
        }).await.ok().flatten() { Some(v) => v, None => return }
    };
    if text.trim().is_empty() || guide_names.is_empty() { return; }
    let system = "你是成人剧情成长抽取器，只输出 JSON。根据最近一轮成人亲密互动判断攻略进度是否应该前进一步；普通聊天或无明显变化不要推进。JSON 格式：advance 为布尔值 true 或 false，reason 为不超过40字的原因。当前攻略阶段列表：".to_string() + &guide_names.join(" → ");
    let user = format!("当前攻略阶段：{}；最近互动：\n{}", guide_names.get(current_idx).cloned().unwrap_or_default(), text);
    let timeout = env::var("GUIDE_EXTRACT_TIMEOUT_S").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(8.0).max(1.0);
    let timeout_cap = std::time::Duration::from_secs_f64(timeout);
    let Ok((body, _channel)) = crate::chat::chat_completion_failover("extractor", Some(timeout_cap), |ch| {
        let mut payload = json!({"model": ch.default_model, "messages": [{"role":"system","content":&system},{"role":"user","content":&user}], "stream": false, "temperature": 0.1, "thinking": {"type":"disabled"}});
        if ch.max_tokens_field == "max_completion_tokens" { payload["max_completion_tokens"] = json!(200); } else { payload["max_tokens"] = json!(200); }
        payload
    }).await else { return; };
    let content = body.get("choices").and_then(|c| c.get(0)).and_then(|c| c.get("message")).and_then(|m| m.get("content")).and_then(crate::chat::message_content).unwrap_or_default();
    let (a,b) = match (content.find('{'), content.rfind('}')) { (Some(a), Some(b)) if b > a => (a,b), _ => return };
    let parsed: Value = serde_json::from_str(&content[a..=b]).unwrap_or_else(|_| json!({}));
    if !parsed.get("advance").and_then(Value::as_bool).unwrap_or(false) { return; }
    let db = state.db_path.clone(); let cid2 = cid.to_string();
    tokio::task::spawn_blocking(move || -> Option<()> {
        let mut conn = open_conn(&db).ok()?; let tx = conn.transaction().ok()?;
        let axes = load_growth_axes(&tx, &cid2);
        let names = axis_stage_names(&axes, "guide"); if names.is_empty() { return None; }
        let (rel_raw, train_raw, heart_raw): (String, String, String) = tx.query_row("SELECT relation_stage, training_stage, COALESCE(heart_defense_stage,'戒备') FROM characters WHERE id=?", params![cid2], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).ok()?;
        let (ri, ti, _, gi) = growth_axis_indices(&tx, &cid2, &axes, &rel_raw, &train_raw, &heart_raw);
        let next = (gi as usize + 1).min(names.len().saturating_sub(1));
        if next == gi as usize { return None; }
        let guide_pct = axis_percent(next, names.len());
        let mut rel_idx = ri as usize; let mut train_idx = ti as usize;
        let rel_names = axis_stage_names(&axes, "relation"); let train_names = axis_stage_names(&axes, "training");
        let mut base = axis_percent(rel_idx, rel_names.len()).min(axis_percent(train_idx, train_names.len()));
        while guide_pct > base + 20.0 && (rel_idx + 1 < rel_names.len() || train_idx + 1 < train_names.len()) {
            if rel_idx + 1 < rel_names.len() { rel_idx += 1; }
            if train_idx + 1 < train_names.len() { train_idx += 1; }
            base = axis_percent(rel_idx, rel_names.len()).min(axis_percent(train_idx, train_names.len()));
        }
        if guide_pct > base + 20.001 { return None; }
        let rel_canon = ["初识","熟悉","亲近","信任","依赖"]; let train_canon = ["未服","试探","松动","依从","习惯","自发"];
        let new_rel = rel_canon[rel_idx.min(4)]; let new_train = train_canon[train_idx.min(5)];
        tx.execute("UPDATE characters SET relation_stage=?, training_stage=?, updated_at=? WHERE id=?", params![new_rel, new_train, now_utc(), cid2]).ok()?;
        let key = format!("adult_guide_index:{cid2}");
        tx.execute("INSERT INTO app_settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![key, next.to_string()]).ok()?;
        tx.commit().ok()?; Some(())
    }).await.ok().flatten();
}

pub(crate) fn display_training_stage(raw: &str) -> String {
    match raw { "未服" | "陌生" | "生疏" => "生疏", "试探" => "试探", "松动" | "磨合" => "磨合", "依从" | "合拍" => "合拍", "习惯" => "习惯", "自发" | "自如" => "自如", other => other }.to_string()
}

pub async fn set_heart_defense(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let stage = body.get("stage").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if stage.is_empty() || stage.chars().count() > 20 { return Err(ApiError::validation("invalid heart defense stage")); }
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let axes = load_growth_axes(&conn, &cid);
        let names = axis_stage_names(&axes, "heart");
        let legacy = ["戒备","试探","松动","放下","交心","紧闭着","留着缝","试着打开","暂不设防","坦然敞开"];
        if !names.iter().any(|n| n == &stage) && !legacy.contains(&stage.as_str()) { return Err(ApiError::validation("invalid heart defense stage")); }
        let (train_raw, heart_old): (String, String) = conn.query_row("SELECT training_stage, COALESCE(heart_defense_stage,'戒备') FROM characters WHERE id=?", params![cid], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let rel_raw: String = conn.query_row("SELECT relation_stage FROM characters WHERE id=?", params![cid], |r| r.get(0))?;
        let (ri, ti, _, _) = growth_axis_indices(&conn, &cid, &axes, &rel_raw, &train_raw, &heart_old);
        let rl = axis_stage_names(&axes, "relation").len(); let tl = axis_stage_names(&axes, "training").len();
        let base = axis_percent(ri as usize, rl).min(axis_percent(ti as usize, tl));
        let hi = axis_stage_names(&axes, "heart");
        let want_idx = hi.iter().position(|n| n == &stage).unwrap_or_else(|| legacy_heart_index(&stage).min(hi.len().saturating_sub(1)));
        let pct = axis_percent(want_idx, hi.len());
        if pct < base - 20.001 || pct > base + 20.001 { return Err(ApiError::validation("心门阶段与感情/相处模式相差超过一档，请先推进基础关系")); }
        conn.execute("UPDATE characters SET heart_defense_stage=?, updated_at=? WHERE id=?", params![stage, now_utc(), cid])?;
        growth_view(&conn, &cid)
    }).await?;
    Ok(Json(value))
}

pub async fn set_guide_progress(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let stage = body.get("stage").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if stage.is_empty() { return Err(ApiError::validation("请选择攻略阶段")); }
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let (age, nsfw_enabled): (Option<i64>, i64) = conn.query_row("SELECT age, nsfw_enabled FROM characters WHERE id=?", params![cid], |r| Ok((r.get(0)?, r.get(1)?)))?;
        if !crate::prompt::effective_nsfw(&conn, nsfw_enabled != 0, age) { return Err(ApiError::new(StatusCode::CONFLICT, "nsfw_required", "深度内容开启后才能设置攻略进度")); }
        let axes = load_growth_axes(&conn, &cid);
        let guide_names = axis_stage_names(&axes, "guide");
        let want_idx = guide_names.iter().position(|n| n == &stage).ok_or_else(|| ApiError::validation("invalid guide stage"))?;
        let (rel_raw, train_raw, heart_raw): (String, String, String) = conn.query_row("SELECT relation_stage, training_stage, COALESCE(heart_defense_stage,'戒备') FROM characters WHERE id=?", params![cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        let (ri, ti, _, _) = growth_axis_indices(&conn, &cid, &axes, &rel_raw, &train_raw, &heart_raw);
        let rl = axis_stage_names(&axes, "relation").len(); let tl = axis_stage_names(&axes, "training").len();
        let base = axis_percent(ri as usize, rl).min(axis_percent(ti as usize, tl));
        let pct = axis_percent(want_idx, guide_names.len());
        if pct < base - 20.001 || pct > base + 20.001 { return Err(ApiError::validation("攻略进度与感情/相处模式相差超过一档，请先推进基础关系")); }
        let key = format!("adult_guide_index:{cid}");
        conn.execute("INSERT INTO app_settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![key, want_idx.to_string()])?;
        growth_view(&conn, &cid)
    }).await?;
    Ok(Json(value))
}

pub async fn get_addresses(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let current: String = conn.query_row("SELECT relation_stage FROM characters WHERE id=?", params![cid], |r| r.get(0))?;
        let current = if STAGES.contains(&current.as_str()) { current } else { "初识".to_string() };
        let mut by_stage: HashMap<String, (String, Option<String>)> = HashMap::new();
        let mut stmt = conn.prepare("SELECT stage, term, updated_at FROM character_addresses WHERE character_id = ?")?;
        let rows = stmt.query_map(params![cid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?)))?;
        for (s, t, u) in rows.flatten() { by_stage.insert(s, (t, u)); }
        let mut effective = String::new();
        let mut items = Vec::new();
        for stage in STAGES {
            let term = by_stage.get(stage).map(|x| x.0.clone()).unwrap_or_default();
            if !term.trim().is_empty() { effective = term.trim().to_string(); }
            let updated = by_stage.get(stage).and_then(|x| x.1.clone());
            items.push(json!({"stage": stage, "term": term, "updated_at": updated}));
            if stage == current { break; }
        }
        Ok(json!({"items": items, "current_stage": current, "current_term": effective}))
    }).await?;
    Ok(Json(value))
}

pub async fn set_addresses(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let terms = body.get("terms").and_then(Value::as_array).cloned().ok_or_else(|| ApiError::validation("terms must be an array"))?;
    let cid_db = cid.clone();
    let value = db_task(&state, move |mut conn| {
        require_char(&conn, &cid_db)?;
        let tx = conn.transaction()?;
        for item in terms {
            let stage = item.get("stage").and_then(Value::as_str).unwrap_or("");
            if !STAGES.contains(&stage) { return Err(ApiError::validation("invalid relation stage")); }
            let term = item.get("term").and_then(Value::as_str).unwrap_or("").trim().to_string();
            if term.chars().count() > 30 { return Err(ApiError::validation("address term must be at most 30 characters")); }
            if term.is_empty() { tx.execute("DELETE FROM character_addresses WHERE character_id=? AND stage=?", params![cid_db, stage])?; }
            else { tx.execute("INSERT INTO character_addresses(character_id,stage,term,updated_at) VALUES(?,?,?,?) ON CONFLICT(character_id,stage) DO UPDATE SET term=excluded.term, updated_at=excluded.updated_at", params![cid_db, stage, term, now_utc()])?; }
        }
        tx.commit()?;
        drop(conn);
        Ok(())
    }).await?;
    let _ = value;
    get_addresses(State(state), headers, AxumPath(cid)).await
}

pub async fn set_relation(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, body: Result<Json<Value>, axum::extract::rejection::JsonRejection>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let body = body.map_err(|e| ApiError::validation(e.body_text()))?.0;
    let obj = body.as_object().ok_or_else(|| ApiError::validation("body must be an object"))?;
    if let Some(k) = obj.keys().find(|k| !matches!(k.as_str(), "stage" | "user_relation")) {
        return Err(ApiError::validation(format!("unknown field: {k}")));
    }
    // stage 可选：只传 user_relation 时仅修改标签，不读取也不写入 relation_stage/relation_score；
    // 传 stage 时保持原有校验与阶段推进逻辑，兼容旧调用。
    let stage: Option<String> = match obj.get("stage") {
        None => None,
        Some(v) => {
            let s = v.as_str().ok_or_else(|| ApiError::validation("stage must be a string"))?.to_string();
            if s.is_empty() || s.chars().count() > 16 { return Err(ApiError::validation("stage length must be 1..16")); }
            if !STAGES.contains(&s.as_str()) { return Err(ApiError::validation("invalid relation stage")); }
            Some(s)
        }
    };
    let user_relation: Option<String> = match obj.get("user_relation") {
        None => None,
        Some(v) => {
            let s = v.as_str().ok_or_else(|| ApiError::validation("user_relation must be a string"))?;
            if s.chars().count() > 80 { return Err(ApiError::validation("user_relation must be at most 80 characters")); }
            Some(s.trim().to_string())
        }
    };
    if stage.is_none() && user_relation.is_none() {
        return Err(ApiError::validation("stage or user_relation is required"));
    }
    let value = db_task(&state, move |mut conn| {
        require_char(&conn, &cid)?;
        let _persona_guard = crate::compat::PERSONA_WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        match stage {
            Some(stage) => {
                let old_stage: String = tx.query_row("SELECT relation_stage FROM characters WHERE id=?", params![cid], |r| r.get(0))?;
                let seed_json: String = tx.query_row("SELECT seed_json FROM characters WHERE id=?", params![cid], |r| r.get(0))?;
                let mut seed: Value = serde_json::from_str(&seed_json).unwrap_or_else(|_| json!({}));
                if !seed.is_object() { seed = json!({}); }
                if let Some(ur) = user_relation.as_deref() { seed["user_relation"] = json!(ur); }
                let now = now_utc();
                if old_stage != stage {
                    let floor = THRESHOLDS[STAGES.iter().position(|s| *s == stage).unwrap_or(0)];
                    tx.execute("UPDATE characters SET relation_stage=?, relation_score=?, seed_json=?, updated_at=? WHERE id=?",
                        params![stage, floor, serde_json::to_string(&seed).unwrap_or_else(|_| "{}".into()), now, cid])?;
                } else {
                    tx.execute("UPDATE characters SET seed_json=?, updated_at=? WHERE id=?",
                        params![serde_json::to_string(&seed).unwrap_or_else(|_| "{}".into()), now, cid])?;
                }
            }
            None => {
                // 只改标签路径：完全不查询/更新 relation_stage 与 relation_score。
                let seed_json: String = tx.query_row("SELECT seed_json FROM characters WHERE id=?", params![cid], |r| r.get(0))?;
                let mut seed: Value = serde_json::from_str(&seed_json).unwrap_or_else(|_| json!({}));
                if !seed.is_object() { seed = json!({}); }
                if let Some(ur) = user_relation.as_deref() { seed["user_relation"] = json!(ur); }
                tx.execute("UPDATE characters SET seed_json=?, updated_at=? WHERE id=?",
                    params![serde_json::to_string(&seed).unwrap_or_else(|_| "{}".into()), now_utc(), cid])?;
            }
        }
        let view = growth_view(&tx, &cid)?;
        tx.commit()?;
        Ok(view)
    }).await?;
    Ok(Json(value))
}

pub async fn advance_story_time(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let days = body.get("days").and_then(Value::as_f64).unwrap_or(0.0);
    if !(0.0..=3650.0).contains(&days) || days <= 0.0 { return Err(ApiError::validation("days must be in (0, 3650]")); }
    let value = db_task(&state, move |mut conn| {
        require_char(&conn, &cid)?;
        let tx = conn.transaction()?;
        tx.execute("UPDATE characters SET story_days = COALESCE(story_days,0)+?, updated_at=? WHERE id=?", params![days, now_utc(), cid])?;
        let _ = refresh_stages(&tx, &cid)?;
        let _ = advance_decay(&tx, &cid)?;
        tx.commit()?;
        growth_view(&conn, &cid)
    }).await?;
    Ok(Json(value))
}

fn eff_nsfw(conn: &Connection, nsfw_enabled: i64, age: Option<i64>) -> bool {
    crate::prompt::effective_nsfw(conn, nsfw_enabled != 0, age)
}

fn stage_index(stages: &[&str], thresholds: &[f64], score: f64) -> usize {
    let mut idx = 0usize;
    for (i, t) in thresholds.iter().enumerate() { if score >= *t { idx = i; } }
    idx.min(stages.len().saturating_sub(1))
}

pub(crate) fn refresh_stages(conn: &Connection, cid: &str) -> Result<(String, String), ApiError> {
    let (rel_score, train_score, old_rel, old_train, nsfw_enabled, age): (f64, f64, String, String, i64, Option<i64>) =
        conn.query_row("SELECT COALESCE(relation_score,0), COALESCE(training_score,0), relation_stage, training_stage, nsfw_enabled, age FROM characters WHERE id=?", params![cid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?;
    let rel_idx = stage_index(&STAGES, &THRESHOLDS, rel_score);
    let rel_stage = STAGES[rel_idx].to_string();
    let train_stages = ["未服", "试探", "松动", "依从", "习惯", "自发"];
    let train_thresholds = [0.0, 4.0, 10.0, 20.0, 32.0, 48.0];
    let cur_idx = train_stages.iter().position(|s| *s == old_train).unwrap_or(0);
    let train_stage = if eff_nsfw(conn, nsfw_enabled, age) {
        let new_idx = stage_index(&train_stages, &train_thresholds, train_score);
        let mut idx = if cur_idx == 5 { 5 } else if new_idx > cur_idx { (cur_idx + 1).min(new_idx) } else { new_idx };
        if cur_idx < 5 && idx == 5 && rel_score < 85.0 { idx = 4; }
        train_stages[idx].to_string()
    } else { old_train.clone() };
    if rel_stage != old_rel || train_stage != old_train {
        conn.execute("UPDATE characters SET relation_stage=?, training_stage=?, updated_at=? WHERE id=?", params![rel_stage, train_stage, now_utc(), cid])?;
    }
    Ok((rel_stage, train_stage))
}

fn exempt_memory(mtype: &str, status: &str, source_turns: &str) -> bool {
    if mtype == "self" || status == "locked" { return true; }
    if status == "observed" {
        if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(source_turns) {
            let set: HashSet<String> = arr.iter().filter_map(Value::as_str).map(str::to_string).collect();
            if set.len() >= 3 { return true; }
        }
    }
    false
}

/// 记忆强度的基准日衰减量。类型和重要度在此基础上浮动。
/// 取 0.018 时（满强度 1.0 降到「已淡忘」线 0.25，共 0.75）：普通重要度的经历约 42 天，看法约 60 天，
/// 情感共鸣约 74 天，重要度 0.9 的经历约 99 天。
const MEMORY_DECAY_BASE_RATE: f64 = 0.018;

/// 一条记忆每天的强度衰减量。豁免衰减的类型返回 0。
fn memory_decay_rate(mtype: &str, importance: f64, status: &str) -> f64 {
    let factor = match mtype { "self" => 0.0, "cognition" => 1.0, "experience" => 1.4, "resonance" => 0.8, _ => 1.0 };
    if factor <= 0.0 { return 0.0; }
    let mut rate = MEMORY_DECAY_BASE_RATE * factor * (1.2 - importance).max(0.2);
    if status == "inferred" { rate *= 2.0; }
    rate
}

pub(crate) fn advance_decay(conn: &Connection, cid: &str) -> Result<i64, ApiError> {
    let (story, active): (f64, f64) = conn.query_row("SELECT COALESCE(story_days,0), COALESCE(active_days,0) FROM characters WHERE id=?", params![cid], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let now = now_utc();
    let mut stmt = conn.prepare("SELECT id,type,status,importance,strength,archived_at,decay_story,decay_active,source_turns FROM memories WHERE character_id=? AND status<>'deprecated' AND forgotten_at IS NULL AND kind='memory'")?;
    let rows = stmt.query_map(params![cid], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?, r.get::<_,String>(2)?, r.get::<_,f64>(3)?, r.get::<_,f64>(4)?, r.get::<_,Option<String>>(5)?, r.get::<_,f64>(6)?, r.get::<_,f64>(7)?, r.get::<_,String>(8)?)))?.collect::<Result<Vec<_>,_>>()?;
    drop(stmt);
    let mut archived_now = 0i64;
    for (id, typ, status, importance, strength, archived_at, decay_story, decay_active, source_turns) in rows {
        let d_story = story - decay_story;
        let d_active = active - decay_active;
        if archived_at.is_some() || exempt_memory(&typ, &status, &source_turns) {
            conn.execute("UPDATE memories SET decay_story=?, decay_active=? WHERE id=?", params![story, active, id])?;
            continue;
        }
        // 淡忘以现实天数为主：先按实际活跃天数算，剧情时间不动时才退回剧情天数。
        let days = if d_active > 0.0 { d_active } else if d_story > 0.0 { d_story } else { 0.0 };
        if days <= 0.0 { continue; }
        let rate = memory_decay_rate(&typ, importance, &status);
        if rate <= 0.0 { continue; }
        let new_strength = (strength - rate * days).max(0.0);
        let archive = new_strength <= 0.25;
        conn.execute("UPDATE memories SET strength=?, decay_story=?, decay_active=?, archived_at=CASE WHEN ?=1 AND archived_at IS NULL THEN ? ELSE archived_at END, updated_at=? WHERE id=?",
            params![new_strength, story, active, if archive {1} else {0}, now, now, id])?;
        if archive { archived_now += 1; }
    }
    Ok(archived_now)
}

// ===== 第9项：旧人格淡出与复核 =====
// 只处理 status='inferred' 且 origin != 'seed' 的条目；locked/observed/seed 永不自动衰减/改写/降级。
// 最后证据起点口径：取该条目 evidence_ids 中「有效证据记忆」（存在、属于该角色、status<>'deprecated'）的
// created_at 最大值；没有有效证据时取该条目在历史 profile 中首次出现版本的 created_at（同一 field+有效 norm，
// 旧库 norm 兼容），仍找不到则取当前最新 profile.created_at。evidence 时间不随每次重写版本刷新，避免永不老化。

fn env_f64(name: &str, default: f64) -> f64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn rfc3339_ms(text: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(text).ok().map(|d| d.timestamp_millis())
}

/// 旧人格淡化配置（环境变量；测试可直接构造，不依赖进程环境）：
/// - `PERSONA_STALE_GRACE_DAYS`：最后证据后的宽限天数，默认 14；
/// - `PERSONA_STALE_STEP_DAYS`：达到 grace 后每满多少天再降一档，默认 7；
/// - `PERSONA_STALE_STEP`：每档下调的 confidence 步长，默认 0.05；
/// - `PERSONA_STALE_ARCHIVE_CONF`：降权后 confidence 低于该阈值则归档（status=deprecated），默认 0.25；
/// - `PERSONA_REVIEW_INTERVAL_S`：on_turn_done 调度层两次复核的最小间隔秒数，默认 86400（每角色每天最多一次）；
///   0 表示每次回合结束都尝试复核（核心函数仍按已应用步数幂等，不会重复扣分）。
///
/// 衰减步数口径：elapsed_days < grace → 0 步；达到 grace 即计第 1 步，之后每满 step_days 再 +1 步，
/// 即 steps = 1 + floor((elapsed_days - grace) / step_days)。confidence 减去 (新增步数 × step)，
/// 结果低于 archive_conf 时 status 置为 deprecated（条目仍保留在当前/历史 profile 中可查看与回滚）。
#[derive(Clone, Copy, Debug)]
pub(crate) struct PersonaStaleConfig {
    pub grace_days: f64,
    pub step_days: f64,
    pub step: f64,
    pub archive_conf: f64,
    pub review_interval_s: f64,
}

impl PersonaStaleConfig {
    pub(crate) fn from_env() -> Self {
        Self {
            grace_days: env_f64("PERSONA_STALE_GRACE_DAYS", 14.0).max(0.0),
            step_days: env_f64("PERSONA_STALE_STEP_DAYS", 7.0),
            step: env_f64("PERSONA_STALE_STEP", 0.05).max(0.0),
            archive_conf: env_f64("PERSONA_STALE_ARCHIVE_CONF", 0.25).clamp(0.0, 1.0),
            review_interval_s: env_f64("PERSONA_REVIEW_INTERVAL_S", 86400.0).max(0.0),
        }
    }
}

#[derive(Clone, Default, Debug, PartialEq)]
struct StaleItemState {
    /// 已应用的总衰减步数（从最后证据起点起算的累计步数，而不是增量）。
    steps: i64,
    /// 计算上述步数时依据的最后证据时间(ms)；变化即视为出现新证据/起点变化，已应用步数清零。
    evidence_ms: i64,
}

#[derive(Clone, Default, Debug, PartialEq)]
struct PersonaStaleState {
    reviewed_at_ms: Option<i64>,
    items: HashMap<String, StaleItemState>,
}

fn persona_stale_state_key(cid: &str) -> String { format!("persona_review_at:{cid}") }

/// 条目状态键用 field + 有效 norm（persona_items 每版本重插、id 不稳定；用有效 norm 兼容旧库写法）。
fn persona_item_state_key(field: &str, norm: &str) -> String { format!("{field}\u{1f}{norm}") }

fn load_persona_stale_state(conn: &Connection, cid: &str) -> PersonaStaleState {
    let mut state = PersonaStaleState::default();
    let raw: Option<String> = conn.query_row(
        "SELECT value FROM app_settings WHERE key=?", params![persona_stale_state_key(cid)], |r| r.get(0),
    ).optional().ok().flatten();
    let Some(raw) = raw else { return state; };
    let Ok(parsed) = serde_json::from_str::<Value>(&raw) else { return state; };
    state.reviewed_at_ms = parsed.get("reviewed_at_ms").and_then(Value::as_i64);
    if let Some(items) = parsed.get("items").and_then(Value::as_object) {
        for (key, value) in items {
            state.items.insert(key.clone(), StaleItemState {
                steps: value.get("steps").and_then(Value::as_i64).unwrap_or(0).max(0),
                evidence_ms: value.get("evidence_ms").and_then(Value::as_i64).unwrap_or(0),
            });
        }
    }
    state
}

fn save_persona_stale_state(conn: &Connection, cid: &str, state: &PersonaStaleState) -> Result<(), ApiError> {
    let mut items = serde_json::Map::new();
    for (key, value) in &state.items {
        items.insert(key.clone(), json!({"steps": value.steps.max(0), "evidence_ms": value.evidence_ms}));
    }
    let serialized = json!({"reviewed_at_ms": state.reviewed_at_ms, "items": Value::Object(items)});
    conn.execute(
        "INSERT INTO app_settings(key,value,updated_at) VALUES(?,?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at",
        params![persona_stale_state_key(cid), serialized.to_string(), now_utc()],
    )?;
    Ok(())
}

/// 最后证据时间(ms)：
/// - 条目 evidence_ids 对应、同角色、status<>'deprecated' 的记忆，取 max(created_at, updated_at)；
///   缺失记忆/非法时间忽略；
/// - 同角色、同 field、归一化值相等的 outcome='accepted' training_events 的最新 created_at
///   （manual/auto 均算，rejected/pending 不算）；
/// 以上均无有效时间时返回 fallback_ms。
fn note_latest_ms(latest: &mut Option<i64>, ms: Option<i64>) {
    if let Some(ms) = ms {
        *latest = Some(match *latest { Some(v) => v.max(ms), None => ms });
    }
}

fn persona_last_evidence_ms(
    conn: &Connection, cid: &str, field: &str, norm: &str, item: &Value, fallback_ms: i64,
) -> i64 {
    let ids: Vec<String> = item.get("evidence_ids").and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    let mut latest: Option<i64> = None;
    for id in ids {
        let times: Option<(String, String)> = conn.query_row(
            "SELECT created_at, updated_at FROM memories WHERE id=? AND character_id=? AND status<>'deprecated' AND forgotten_at IS NULL AND kind='memory'",
            params![id, cid], |r| Ok((r.get(0)?, r.get(1)?)),
        ).optional().ok().flatten();
        if let Some((created_at, updated_at)) = times {
            // 记忆 merge 只刷新 updated_at，因此两个时间都要计入，取较新者。
            note_latest_ms(&mut latest, rfc3339_ms(&created_at));
            note_latest_ms(&mut latest, rfc3339_ms(&updated_at));
        }
    }
    if let Ok(mut stmt) = conn.prepare(
        "SELECT target_value, created_at FROM training_events \
         WHERE character_id=? AND target_field=? AND outcome='accepted'"
    ) {
        if let Ok(rows) = stmt.query_map(params![cid, field], |r| {
            Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?))
        }) {
            for (target_value, created_at) in rows.flatten() {
                let Some(target_value) = target_value.as_deref() else { continue; };
                if crate::compat::persona_normalize(target_value) != norm { continue; }
                let Some(created_at) = created_at.as_deref() else { continue; };
                note_latest_ms(&mut latest, rfc3339_ms(created_at));
            }
        }
    }
    latest.unwrap_or(fallback_ms)
}

/// 条目在历史 profile 中首次出现（按版本升序、按有效 norm 匹配，兼容旧库 stored norm）的时间(ms)。
fn persona_item_first_seen_ms(conn: &Connection, cid: &str, field: &str, norm: &str, default_ms: i64) -> i64 {
    let mut stmt = match conn.prepare(
        "SELECT p.created_at, i.value, i.value_normalized FROM persona_items i JOIN persona_profiles p ON p.id=i.profile_id \
         WHERE i.character_id=? AND i.field=? ORDER BY p.version ASC, i.id ASC"
    ) { Ok(stmt) => stmt, Err(_) => return default_ms };
    let rows = match stmt.query_map(params![cid, field], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))) {
        Ok(rows) => rows, Err(_) => return default_ms,
    };
    for (created_at, value, stored_norm) in rows.flatten() {
        let probe = json!({"value": value, "value_normalized": stored_norm});
        if crate::compat::effective_persona_norm(&probe) == norm {
            if let Some(ms) = rfc3339_ms(&created_at) { return ms; }
        }
    }
    default_ms
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PersonaStaleOutcome {
    pub changed: bool,
    pub version: i64,
    pub decayed: usize,
    pub archived: usize,
    /// 未拿到 PERSONA_WRITE_LOCK（有其它人格写入在进行）而跳过本轮。
    pub skipped_locked: bool,
}

/// 可注入真实时间的旧人格复核：`now` 与 `cfg` 显式传入，测试不需要真实等待，也不 sleep。
/// 幂等：app_settings `persona_review_at:{cid}` 记录每条目「已应用总步数 + 当时最后证据时间」；
/// 同一时间重复调用 desired_steps 不变 → 新增步数为 0，不重复扣；长时间未运行则按 elapsed 总步数补扣。
/// 只有实际产生 confidence/status 变化才写新 profile 版本（PersonaWriteKind::StaleDecay，changes 记
/// stale_evidence / stale_expired 并带 evidence）；无变化不新建版本。写入包在 SAVEPOINT 内，
/// 失败只回滚本次复核，不影响调用方（回合收尾）已写入的内容。
pub(crate) fn review_persona_staleness_at(
    conn: &Connection, cid: &str, now: DateTime<Utc>, cfg: PersonaStaleConfig,
) -> Result<PersonaStaleOutcome, ApiError> {
    // 非阻塞获取写锁：避免在 chat finalize 已持有 SQLite 写事务时与「先拿锁再开事务」的路径形成锁顺序翻转。
    let _guard = match crate::compat::PERSONA_WRITE_LOCK.try_lock() {
        Ok(guard) => guard,
        Err(_) => return Ok(PersonaStaleOutcome { skipped_locked: true, ..Default::default() }),
    };
    let profile: Option<(String, i64, String)> = conn.query_row(
        "SELECT id, version, created_at FROM persona_profiles WHERE character_id=? ORDER BY version DESC LIMIT 1",
        params![cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    ).optional()?;
    let Some((_pid, version, profile_created_at)) = profile else {
        return Ok(PersonaStaleOutcome::default());
    };
    let now_ms = now.timestamp_millis();
    let profile_created_ms = rfc3339_ms(&profile_created_at).unwrap_or(now_ms);
    let (_latest_pid, _latest_version, items) = crate::compat::latest_persona_items(conn, cid)?;
    let old_state = load_persona_stale_state(conn, cid);
    let mut state = old_state.clone();
    let mut new_items = items.clone();
    let mut changed = false;
    let mut decayed = 0usize;
    let mut archived = 0usize;
    for item in new_items.iter_mut() {
        let status = item["status"].as_str().unwrap_or("");
        let origin = item["origin"].as_str().unwrap_or("");
        // 只处理 inferred 且非 seed；locked/observed/seed 永不自动衰减、改写或降级。
        if status != "inferred" || origin == "seed" { continue; }
        let field = item["field"].as_str().unwrap_or("").to_string();
        let norm = crate::compat::effective_persona_norm(item);
        if field.is_empty() || norm.is_empty() { continue; }
        let key = persona_item_state_key(&field, &norm);
        let fallback_ms = persona_item_first_seen_ms(conn, cid, &field, &norm, profile_created_ms);
        let evidence_ms = persona_last_evidence_ms(conn, cid, &field, &norm, item, fallback_ms);
        let prev = state.items.get(&key).cloned();
        // 最后证据时间变化（新证据或起点变化）→ 已应用步数清零，从新证据时间重新计 grace。
        let prev_steps = prev.as_ref().filter(|p| p.evidence_ms == evidence_ms).map(|p| p.steps.max(0)).unwrap_or(0);
        let elapsed_days = ((now_ms - evidence_ms).max(0) as f64) / 86_400_000.0;
        let desired_steps = if cfg.step_days > 0.0 && cfg.step > 0.0 && elapsed_days >= cfg.grace_days {
            1 + ((elapsed_days - cfg.grace_days) / cfg.step_days).floor() as i64
        } else { 0 };
        // 只增不减：同一证据时间下不退款；新证据时 prev_steps 已清零。
        let next_steps = prev_steps.max(desired_steps);
        let delta = next_steps - prev_steps;
        state.items.insert(key, StaleItemState { steps: next_steps, evidence_ms });
        if delta <= 0 { continue; }
        let old_conf = item["confidence"].as_f64().unwrap_or(0.5);
        let new_conf = ((old_conf - (delta as f64) * cfg.step).clamp(0.0, 1.0) * 1_000_000.0).round() / 1_000_000.0;
        if new_conf < old_conf - 1e-12 {
            item["confidence"] = json!(new_conf);
            changed = true;
            decayed += 1;
        }
        if new_conf < cfg.archive_conf && item["status"].as_str() == Some("inferred") {
            item["status"] = json!("deprecated");
            changed = true;
            archived += 1;
        }
    }
    state.reviewed_at_ms = Some(now_ms);
    let state_changed = state != old_state;
    let mut outcome = PersonaStaleOutcome { changed, version, decayed, archived, ..Default::default() };
    if changed || state_changed {
        conn.execute_batch("SAVEPOINT persona_stale_review")?;
        let write_result: Result<i64, ApiError> = (|| {
            let new_version = if changed {
                crate::compat::write_persona_profile_with_kind(conn, cid, &new_items, crate::compat::PersonaWriteKind::StaleDecay)?
            } else { version };
            if state_changed { save_persona_stale_state(conn, cid, &state)?; }
            Ok(new_version)
        })();
        match write_result {
            Ok(new_version) => {
                conn.execute_batch("RELEASE SAVEPOINT persona_stale_review")?;
                outcome.version = new_version;
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK TO SAVEPOINT persona_stale_review; RELEASE SAVEPOINT persona_stale_review");
                return Err(err);
            }
        }
    }
    Ok(outcome)
}

/// 回合收尾时按角色定期复核（与 memory decay 并列）：默认每角色每 24 小时最多一次；
/// 间隔内只读一次 app_settings 即跳过，不空写；写入路径内部 try_lock，拿不到锁直接跳过本轮。
pub(crate) fn maybe_review_persona_staleness(conn: &Connection, cid: &str) -> Result<(), ApiError> {
    let cfg = PersonaStaleConfig::from_env();
    let now = Utc::now();
    let now_ms = now.timestamp_millis();
    if cfg.review_interval_s > 0.0 {
        let raw: Option<String> = conn.query_row(
            "SELECT value FROM app_settings WHERE key=?", params![persona_stale_state_key(cid)], |r| r.get(0),
        ).optional().ok().flatten();
        let last = raw.as_deref().and_then(|s| serde_json::from_str::<Value>(s).ok())
            .and_then(|v| v.get("reviewed_at_ms").and_then(Value::as_i64));
        if let Some(last) = last {
            if now_ms.saturating_sub(last) < (cfg.review_interval_s * 1000.0).round() as i64 { return Ok(()); }
        }
    }
    let _ = review_persona_staleness_at(conn, cid, now, cfg)?;
    Ok(())
}

pub(crate) fn on_turn_done(conn: &Connection, cid: &str) -> Result<(), ApiError> {
    let (relation_score, active_days, last_date): (f64, f64, Option<String>) = conn.query_row("SELECT COALESCE(relation_score,0), COALESCE(active_days,0), last_active_date FROM characters WHERE id=?", params![cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    let today = crate::workers::bj_today();
    let new_active = if last_date.as_deref() == Some(today.as_str()) { active_days } else { active_days + 1.0 };
    let new_score = (relation_score + 0.5).min(100.0);
    conn.execute("UPDATE characters SET relation_score=?, active_days=?, last_active_date=?, updated_at=? WHERE id=?", params![new_score, new_active, today, now_utc(), cid])?;
    let _ = refresh_stages(conn, cid)?;
    let _ = advance_decay(conn, cid)?;
    // 第9项：旧人格淡出复核；失败只记警告，不阻断回合收尾事务。
    if let Err(err) = maybe_review_persona_staleness(conn, cid) {
        eprintln!("warning: persona stale review skipped ({}): {}", err.code, err.message);
    }
    Ok(())
}

fn goal_view(row: &rusqlite::Row<'_>) -> Result<Value, rusqlite::Error> {
    Ok(json!({"id": row.get::<_, String>("id")?, "character_id": row.get::<_, String>("character_id")?,
        "title": row.get::<_, String>("title")?, "detail": row.get::<_, String>("detail")?,
        "status": row.get::<_, String>("status")?, "progress": row.get::<_, i64>("progress")?,
        "created_at": row.get::<_, String>("created_at")?, "updated_at": row.get::<_, String>("updated_at")?}))
}

pub async fn list_goals(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let mut stmt = conn.prepare("SELECT * FROM growth_goals WHERE character_id = ? ORDER BY CASE status WHEN 'active' THEN 0 WHEN 'paused' THEN 1 ELSE 2 END, updated_at DESC, id DESC")?;
        let items = stmt.query_map(params![cid], goal_view)?.collect::<Result<Vec<_>, _>>()?;
        Ok(json!({"items": items}))
    }).await?;
    Ok(Json(value))
}
pub async fn create_goal(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let title = body.get("title").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if title.is_empty() || title.chars().count() > 120 { return Err(ApiError::validation("goal title must be 1..120 characters")); }
    let detail = body.get("detail").and_then(Value::as_str).unwrap_or("").trim().chars().take(2000).collect::<String>();
    let status = body.get("status").and_then(Value::as_str).unwrap_or("active").to_string();
    if !["active","paused","done"].contains(&status.as_str()) { return Err(ApiError::validation("invalid goal status")); }
    let progress = body.get("progress").and_then(Value::as_i64).unwrap_or(0);
    if !(0..=100).contains(&progress) { return Err(ApiError::validation("progress must be in [0, 100]")); }
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let id = new_id("ggl"); let now = now_utc();
        conn.execute("INSERT INTO growth_goals(id,character_id,title,detail,status,progress,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?)", params![id, cid, title, detail, status, progress, now, now])?;
        Ok(conn.query_row("SELECT * FROM growth_goals WHERE id=?", params![id], goal_view)?)
    }).await?;
    Ok(Json(value))
}
pub async fn update_goal(State(state): State<AppState>, headers: HeaderMap, AxumPath((cid, gid)): AxumPath<(String, String)>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let old = conn.query_row("SELECT * FROM growth_goals WHERE id=? AND character_id=?", params![gid, cid], goal_view).optional()?
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "goal_not_found", "Growth goal not found"))?;
        let title = body.get("title").and_then(Value::as_str).map(str::trim).unwrap_or(old["title"].as_str().unwrap_or("")).to_string();
        if title.is_empty() || title.chars().count() > 120 { return Err(ApiError::validation("goal title must be 1..120 characters")); }
        let detail = body.get("detail").and_then(Value::as_str).map(|s| s.trim().chars().take(2000).collect::<String>()).unwrap_or_else(|| old["detail"].as_str().unwrap_or("").to_string());
        let status = body.get("status").and_then(Value::as_str).unwrap_or(old["status"].as_str().unwrap_or("active")).to_string();
        if !["active","paused","done"].contains(&status.as_str()) { return Err(ApiError::validation("invalid goal status")); }
        let progress = body.get("progress").and_then(Value::as_i64).unwrap_or(old["progress"].as_i64().unwrap_or(0));
        if !(0..=100).contains(&progress) { return Err(ApiError::validation("progress must be in [0, 100]")); }
        conn.execute("UPDATE growth_goals SET title=?, detail=?, status=?, progress=?, updated_at=? WHERE id=? AND character_id=?", params![title, detail, status, progress, now_utc(), gid, cid])?;
        Ok(conn.query_row("SELECT * FROM growth_goals WHERE id=?", params![gid], goal_view)?)
    }).await?;
    Ok(Json(value))
}
pub async fn delete_goal(State(state): State<AppState>, headers: HeaderMap, AxumPath((cid, gid)): AxumPath<(String, String)>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let n = conn.execute("DELETE FROM growth_goals WHERE id=? AND character_id=?", params![gid, cid])?;
        if n == 0 { return Err(ApiError::new(StatusCode::NOT_FOUND, "goal_not_found", "Growth goal not found")); }
        Ok(json!({"deleted": true}))
    }).await?;
    Ok(Json(value))
}

fn event_view(row: &rusqlite::Row<'_>) -> Result<Value, rusqlite::Error> {
    Ok(json!({"id": row.get::<_, String>("id")?, "character_id": row.get::<_, String>("character_id")?,
        "title": row.get::<_, String>("title")?, "detail": row.get::<_, String>("detail")?,
        "kind": row.get::<_, String>("kind")?, "memory_id": row.get::<_, Option<String>>("memory_id")?,
        "created_at": row.get::<_, String>("created_at")?}))
}
pub async fn list_events(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Query(q): Query<HashMap<String, String>>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let limit = q.get("limit").and_then(|v| v.parse().ok()).filter(|v| (1..=200).contains(v)).unwrap_or(50);
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let mut stmt = conn.prepare("SELECT * FROM growth_events WHERE character_id=? ORDER BY created_at DESC, id DESC LIMIT ?")?;
        let items = stmt.query_map(params![cid, limit], event_view)?.collect::<Result<Vec<_>, _>>()?;
        Ok(json!({"items": items}))
    }).await?;
    Ok(Json(value))
}
pub async fn create_event(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let title = body.get("title").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if title.is_empty() || title.chars().count() > 120 { return Err(ApiError::validation("event title must be 1..120 characters")); }
    let detail = body.get("detail").and_then(Value::as_str).unwrap_or("").trim().chars().take(2000).collect::<String>();
    let kind = body.get("kind").and_then(Value::as_str).unwrap_or("milestone").to_string();
    if !["milestone","warmth","conflict","change","other"].contains(&kind.as_str()) { return Err(ApiError::validation("invalid event kind")); }
    let save_memory = body.get("save_memory").and_then(Value::as_bool).unwrap_or(true);
    let value = db_task(&state, move |mut conn| {
        require_char(&conn, &cid)?;
        let tx = conn.transaction()?;
        let mut memory_id: Option<String> = None;
        if save_memory {
            let mid = new_id("mem"); let now = now_utc();
            let content = format!("【成长事件】{title}{}", if detail.is_empty() { String::new() } else { format!("：{detail}") });
            let content: String = content.chars().take(4000).collect();
            let keywords = json!([title.chars().take(64).collect::<String>()]);
            tx.execute("INSERT INTO memories(id,character_id,type,content,keywords,aliases,evidence,confidence,status,importance,source_turns,perspective,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                params![mid, cid, "experience", content, keywords.to_string(), "[]", detail, 0.8, "inferred", 0.7, "[]", "fact", now, now])?;
            crate::data_api::append_memory_version(&tx, &mid)?;
            memory_id = Some(mid);
        }
        let id = new_id("gev"); let now = now_utc();
        tx.execute("INSERT INTO growth_events(id,character_id,title,detail,kind,memory_id,created_at) VALUES(?,?,?,?,?,?,?)", params![id, cid, title, detail, kind, memory_id, now])?;
        tx.commit()?;
        Ok(conn.query_row("SELECT * FROM growth_events WHERE id=?", params![id], event_view)?)
    }).await?;
    Ok(Json(value))
}

pub async fn get_unlocks(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let current: String = conn.query_row("SELECT relation_stage FROM characters WHERE id=?", params![cid], |r| r.get(0))?;
        let current = if STAGES.contains(&current.as_str()) { current } else { "初识".to_string() };
        let idx = STAGES.iter().position(|s| *s == current).unwrap_or(0);
        let stages: Vec<Value> = STAGES.iter().enumerate().map(|(n, stage)| {
            let items = UNLOCKS.iter().find(|(s, _)| s == stage).map(|(_, i)| i.to_vec()).unwrap_or_default();
            json!({"stage": stage, "unlocked": n <= idx, "current": n == idx, "items": items})
        }).collect();
        let next_stage = STAGES.get(idx + 1).map(|s| s.to_string());
        let next_items = next_stage.as_ref().and_then(|s| UNLOCKS.iter().find(|(n, _)| *n == s.as_str()).map(|(_, i)| i.to_vec())).unwrap_or_default();
        Ok(json!({"current_stage": current, "next_stage": next_stage, "next_items": next_items, "stages": stages}))
    }).await?;
    Ok(Json(value))
}

pub async fn weekly_report(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Query(q): Query<HashMap<String, String>>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let days = q.get("days").and_then(|v| v.parse::<i64>().ok()).unwrap_or(7);
    if !(1..=90).contains(&days) { return Err(ApiError::validation("days must be in [1, 90]")); }
    let value = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let (name, rel, train, nsfw, age): (String, String, String, i64, Option<i64>) = conn.query_row("SELECT name, relation_stage, training_stage, nsfw_enabled, age FROM characters WHERE id=?", params![cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
        let cutoff = (Utc::now() - Duration::days(days)).to_rfc3339_opts(SecondsFormat::Millis, true);
        let now = now_utc();
        let mut stmt = conn.prepare("SELECT * FROM growth_goals WHERE character_id = ?")?;
        let goals = stmt.query_map(params![cid], goal_view)?.collect::<Result<Vec<_>, _>>()?;
        let active: Vec<Value> = goals.iter().filter(|g| g["status"] == "active").cloned().collect();
        let avg = if active.is_empty() { 0.0 } else { active.iter().map(|g| g["progress"].as_f64().unwrap_or(0.0)).sum::<f64>() / active.len() as f64 };
        let events: Vec<Value> = {
            let mut s = conn.prepare("SELECT * FROM growth_events WHERE character_id=? AND created_at>=? ORDER BY created_at DESC, id DESC")?;
            let rows = s.query_map(params![cid, cutoff], event_view)?.collect::<Result<Vec<_>, _>>()?;
            rows
        };
        let new_mem: i64 = conn.query_row("SELECT COUNT(*) FROM memories WHERE character_id=? AND created_at>=? AND status<>'deprecated' AND forgotten_at IS NULL AND kind='memory'", params![cid, cutoff], |r| r.get(0))?;
        let new_sum: i64 = conn.query_row("SELECT COUNT(*) FROM chapter_summaries WHERE character_id=? AND created_at>=?", params![cid, cutoff], |r| r.get(0))?;
        let _nsfw_active = eff_nsfw(&conn, nsfw, age);
        let mut highlights = vec![format!("当前关系阶段：「{rel}」。")];
        highlights.push(format!("当前默契阶段：「{}」。", display_training_stage(&train)));
        highlights.push(format!("这段时间新增 {new_mem} 条记忆、{} 个成长事件、{new_sum} 条前情提要。", events.len()));
        if !goals.is_empty() { highlights.push(format!("目标板上还有 {} 个进行中的目标，平均进度 {:.1}%。", active.len(), avg)); }
        if let Some(e) = events.first() { highlights.push(format!("最近记录的成长事件：「{}」。", e["title"].as_str().unwrap_or(""))); }
        Ok(json!({"character_id": cid, "character_name": name, "days": days, "period_start": cutoff,
            "period_end": now, "relation_stage": rel, "training_stage": Some(train),
            "goal_counts": {"active": active.len(), "paused": goals.iter().filter(|g| g["status"]=="paused").count(), "done": goals.iter().filter(|g| g["status"]=="done").count(), "total": goals.len()},
            "average_active_goal_progress": avg, "new_memory_count": new_mem, "new_summary_count": new_sum,
            "event_count": events.len(), "events": events.iter().take(10).cloned().collect::<Vec<_>>(),
            "active_goals": active, "highlights": highlights}))
    }).await?;
    Ok(Json(value))
}

pub async fn set_anchor(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let field = body.get("field").and_then(Value::as_str).unwrap_or("").to_string();
    let value = body.get("value").and_then(Value::as_str).unwrap_or("").to_string();
    let locked = body.get("locked").and_then(Value::as_bool).unwrap_or(true);
    if field.is_empty() || value.is_empty() { return Err(ApiError::validation("field and value are required")); }
    let value_db = value.clone(); let field_db = field.clone();
    let v = db_task(&state, move |mut conn| {
        require_char(&conn, &cid)?;
        let _persona_guard = crate::compat::PERSONA_WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let (_pid, _ver, mut items) = crate::compat::latest_persona_items(&tx, &cid)?;
        // 按统一有效 norm 匹配/去重 anchors：旧库 stored norm 可能是旧算法结果，
        // 但 UI 原值仍作为 anchors 原样写入（保留 UI 原值路径）。
        let request_norm = crate::compat::persona_normalize(&value_db);
        // 同字段同有效 norm 的命中先全部收集：旧库里可能同时存在 seed 与等价非 seed 副本。
        // 命中中有 seed 时只对 seed 条目加锁/解锁，等价非 seed 副本忽略（写入时由 compat 去重）；
        // 仅当命中全部是非 seed 时才拒绝，完全无命中仍是 not_found。
        let hits: Vec<usize> = items.iter().enumerate()
            .filter(|(_, item)| item["field"].as_str() == Some(field_db.as_str()) && crate::compat::effective_persona_norm(item) == request_norm)
            .map(|(idx, _)| idx)
            .collect();
        if hits.is_empty() { return Err(ApiError::new(StatusCode::NOT_FOUND, "not_found", "Persona item not found")); }
        let seed_hits: Vec<usize> = hits.iter().copied()
            .filter(|&idx| items[idx]["origin"].as_str() == Some("seed"))
            .collect();
        if seed_hits.is_empty() { return Err(ApiError::validation("only seed items can be anchors")); }
        for idx in seed_hits {
            let item = &mut items[idx];
            if locked { item["status"] = json!("locked"); } else if item["status"].as_str() == Some("locked") { item["status"] = json!("observed"); }
        }
        let seed_json: String = tx.query_row("SELECT seed_json FROM characters WHERE id=?", params![cid], |r| r.get(0))?;
        let mut seed: Value = serde_json::from_str(&seed_json).unwrap_or_else(|_| json!({}));
        if !seed.is_object() { seed = json!({}); }
        let raw_anchors = as_array_strings(seed.get("anchors"));
        // 先按统一有效 norm 整理已有 anchors（保留先出现的原值），避免旧库等价写法重复。
        let mut anchors: Vec<String> = Vec::new();
        let mut seen_anchor_norms: HashSet<String> = HashSet::new();
        for a in raw_anchors {
            if seen_anchor_norms.insert(crate::compat::persona_normalize(&a)) { anchors.push(a); }
        }
        // 旧 anchors 中与本次输入 norm 等价的写法先去掉，并按 UI 原值路径写入本次输入。
        anchors.retain(|a| crate::compat::persona_normalize(a) != request_norm);
        if locked { anchors.push(value_db.clone()); }
        anchors.truncate(9);
        seed["anchors"] = json!(anchors);
        tx.execute("UPDATE characters SET seed_json=?, updated_at=? WHERE id=?", params![seed.to_string(), now_utc(), cid])?;
        let version = crate::compat::write_persona_profile(&tx, &cid, &items)?;
        tx.commit()?;
        Ok(json!({"version": version, "locked": locked, "anchors": anchors}))
    }).await?; Ok(Json(v))
}

fn as_array_strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

fn seed_items(seed: &Value, anchors: &[String]) -> Vec<Value> {
    let canonical = crate::character_api::seed_canonical_items(seed);
    crate::compat::dedupe_seed_items_with_anchors(&canonical, anchors).into_iter().map(|(field, value, norm, locked)| {
        json!({"field": field, "value": value, "value_normalized": norm, "status": if locked {"locked"} else {"observed"},
            "confidence": if locked {0.95} else {0.8}, "evidence_ids": [], "origin": "seed"})
    }).collect()
}

pub async fn reset_personality(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let v = db_task(&state, move |mut conn| {
        require_char(&conn, &cid)?;
        let _persona_guard = crate::compat::PERSONA_WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let seed_json: String = tx.query_row("SELECT seed_json FROM characters WHERE id=?", params![cid], |r| r.get(0))?;
        if seed_json.trim().is_empty() || seed_json.trim() == "{}" { return Err(ApiError::validation("character has no seed personality")); }
        let mut seed: Value = serde_json::from_str(&seed_json).unwrap_or_else(|_| json!({}));
        crate::character_api::ensure_seed_anchors(&mut seed);
        let anchors = as_array_strings(seed.get("anchors"));
        let items = seed_items(&seed, &anchors);
        tx.execute("UPDATE characters SET relation_score=0, training_score=0, relation_stage='初识', training_stage='未服', seed_json=?, updated_at=? WHERE id=?", params![seed.to_string(), now_utc(), cid])?;
        let version = crate::compat::write_persona_profile_with_kind(&tx, &cid, &items, crate::compat::PersonaWriteKind::Reset)?;
        tx.commit()?;
        let mut view = growth_view(&conn, &cid)?;
        view["version"] = json!(version); view["persona_reset"] = json!(true);
        Ok(view)
    }).await?; Ok(Json(v))
}

pub async fn branch_personality(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let v = db_task(&state, move |mut conn| {
        require_char(&conn, &cid)?;
        let _persona_guard = crate::compat::PERSONA_WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let (name, age, nsfw, seed_json, rel_stage, train_stage, rel_score, train_score, story_days, active_days, last_date, gender, post_history): (String,Option<i64>,i64,String,String,String,f64,f64,f64,f64,Option<String>,String,String) = tx.query_row("SELECT name,age,nsfw_enabled,seed_json,relation_stage,training_stage,relation_score,training_score,story_days,active_days,last_active_date,COALESCE(gender,'女'),COALESCE(post_history_instructions,'') FROM characters WHERE id=?", params![cid], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?,r.get(8)?,r.get(9)?,r.get(10)?,r.get(11)?,r.get(12)?)))?;
        let new_cid = new_id("chr"); let now = now_utc(); let new_name: String = format!("{name}·分支").chars().take(40).collect();
        let (_pid, _ver, items) = crate::compat::latest_persona_items(&tx, &cid)?;
        tx.execute("INSERT INTO characters(id,name,gender,created_at,updated_at,age,nsfw_enabled,seed_json,relation_stage,training_stage,relation_score,training_score,story_days,active_days,last_active_date,post_history_instructions) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            params![new_cid, new_name, gender, now, now, age, nsfw, seed_json, rel_stage, train_stage, rel_score, train_score, story_days, active_days, last_date, post_history])?;
        let version = if items.is_empty() { 0 } else { crate::compat::write_persona_profile(&tx, &new_cid, &items)? };
        tx.commit()?;
        Ok(json!({"character_id": new_cid, "name": new_name, "persona_version": version, "source_character_id": cid}))
    }).await?; Ok(Json(v))
}

fn training_event_view(r: &rusqlite::Row<'_>) -> Result<Value, rusqlite::Error> {
    Ok(json!({"id": r.get::<_,String>("id")?, "character_id": r.get::<_,String>("character_id")?, "source": r.get::<_,String>("source")?, "kind": r.get::<_,String>("kind")?, "target_field": r.get::<_,Option<String>>("target_field")?, "target_value": r.get::<_,Option<String>>("target_value")?, "target_item_id": r.get::<_,Option<String>>("target_item_id")?, "intensity": r.get::<_,f64>("intensity")?, "outcome": r.get::<_,String>("outcome")?, "reason": r.get::<_,Option<String>>("reason")?, "created_at": r.get::<_,String>("created_at")?, "decided_at": r.get::<_,Option<String>>("decided_at")?}))
}
pub async fn list_training_events(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Query(q): Query<HashMap<String,String>>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let limit = q.get("limit").and_then(|v| v.parse::<i64>().ok()).filter(|v| (1..=200).contains(v)).unwrap_or(50);
    let v = db_task(&state, move |conn| {
        require_char(&conn, &cid)?;
        let nsfw = growth_view(&conn, &cid)?["nsfw_active"].as_bool().unwrap_or(false);
        if !nsfw { return Ok(json!({"items": []})); }
        let mut stmt = conn.prepare("SELECT * FROM training_events WHERE character_id=? ORDER BY created_at DESC, id DESC LIMIT ?")?;
        let items = stmt.query_map(params![cid, limit], training_event_view)?.collect::<Result<Vec<_>,_>>()?;
        Ok(json!({"items": items}))
    }).await?; Ok(Json(v))
}
/// 训练事件应用入参：HTTP 手动入口与自动调教 worker 共用同一核心事务。
pub(crate) struct TrainingEventCore {
    pub(crate) field: String,
    pub(crate) value: String,
    pub(crate) evidence_memory_ids: Vec<String>,
    pub(crate) intensity: f64,
    pub(crate) source: String,
    pub(crate) kind: String,
    pub(crate) target_item_id: Option<String>,
    pub(crate) chat_id: Option<String>,
    /// 自动检测路径开启：同角色、同 kind、同 field、归一化值相同且证据集合完全相同的
    /// 既有 accepted auto 事件存在时不再落第二条；rejected 历史不参与去重。
    pub(crate) dedupe_auto_detect: bool,
}

/// 训练事件核心事务：沿用既有锁顺序（PERSONA_WRITE_LOCK -> IMMEDIATE 事务）、
/// 证据归属/非 deprecated 校验、locked 锚点保护、同值/旧库 norm 匹配、
/// persona 版本变更记录与训练分推进。
/// 手动 HTTP 入口将 dedupe_auto_detect 固定为 false（保持原语义）；
/// 自动检测传入 true，返回 Ok(None) 表示因重复事件跳过。
pub(crate) fn apply_training_event_core(
    conn: &mut Connection,
    cid: &str,
    input: &TrainingEventCore,
) -> Result<Option<Value>, ApiError> {
    let field = input.field.trim().to_string();
    let value = input.value.trim().to_string();
    let source = input.source.as_str();
    let kind: String = input.kind.chars().take(40).collect();
    if field.is_empty() || value.is_empty() || input.evidence_memory_ids.is_empty() {
        return Err(ApiError::validation("field, value and evidence_memory_ids are required"));
    }
    if !(0.0 < input.intensity && input.intensity <= 5.0) {
        return Err(ApiError::validation("intensity must be in (0, 5]"));
    }
    if !["auto", "manual"].contains(&source) {
        return Err(ApiError::validation("invalid source"));
    }
    let ev_ids = &input.evidence_memory_ids;
    // 规范化存储与比较：证据 id 去重并排序。
    let ev_set: BTreeSet<String> = ev_ids.iter().cloned().collect();
    let ev_ids_json = serde_json::to_string(&ev_set.iter().cloned().collect::<Vec<_>>())
        .unwrap_or_else(|_| "[]".to_string());
    let target_item_id = input.target_item_id.clone();
    let intensity = input.intensity;
    let request_norm = crate::compat::persona_normalize(&value);
    require_char(conn, cid)?;
    let _persona_guard = crate::compat::PERSONA_WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if input.dedupe_auto_detect && source == "auto" {
        // 只对同角色、同 kind 的 accepted auto 事件去重：字段+归一化值+证据集合全部相同才幂等跳过。
        // 不同证据（或不同归一化值）允许再次落事件；rejected 历史不参与去重；不跨角色。
        let mut stmt = tx.prepare(
            "SELECT target_value, evidence_memory_ids FROM training_events \
             WHERE character_id=? AND source='auto' AND kind=? AND outcome='accepted' AND target_field=?"
        )?;
        let rows = stmt.query_map(params![cid, kind, field], |r| {
            Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (existing_value, existing_ids_raw) = row?;
            let Some(existing_value) = existing_value else { continue; };
            if crate::compat::persona_normalize(&existing_value) != request_norm { continue; }
            let existing_ids: BTreeSet<String> = serde_json::from_str::<Value>(&existing_ids_raw).ok()
                .and_then(|v| v.as_array().cloned())
                .map(|a| a.into_iter().filter_map(|x| x.as_str().map(str::to_string)).collect::<BTreeSet<String>>())
                .unwrap_or_default();
            if existing_ids == ev_set { return Ok(None); }
        }
    }
    for mid in ev_ids {
        let row: Option<(String, Option<String>, String)> = tx.query_row(
            "SELECT status, forgotten_at, kind FROM memories WHERE id=? AND character_id=?", params![mid, cid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).optional()?;
        let Some((st, forgotten_at, kind)) = row else { return Err(ApiError::validation("evidence memory not found")); };
        if st == "deprecated" { return Err(ApiError::validation("evidence memory is deprecated")); }
        if kind != "memory" { return Err(ApiError::validation("提醒不能作为成长事件证据")); }
        if forgotten_at.is_some() { return Err(ApiError::validation("已遗忘的记忆不能作为成长事件证据")); }
    }
    let (rel_stage, train_stage, rel_score, train_score): (String, String, f64, f64) = tx.query_row("SELECT relation_stage,training_stage,COALESCE(relation_score,0),COALESCE(training_score,0) FROM characters WHERE id=?", params![cid], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
    let rel_stages = ["初识", "熟悉", "亲近", "信任", "依赖"];
    let train_stages = ["未服", "试探", "松动", "依从", "习惯", "自发"];
    let train_thresholds = [0.0, 4.0, 10.0, 20.0, 32.0, 48.0];
    let required_rel = [0usize, 1, 2, 2, 3, 3];
    let rel_idx = rel_stages.iter().position(|s| *s == rel_stage).unwrap_or(0);
    let cur_idx = train_stages.iter().position(|s| *s == train_stage).unwrap_or(0);
    let (_pid, _ver, mut items) = crate::compat::latest_persona_items(&tx, &cid)?;
    let mut outcome = "pending"; let mut reason: Option<String> = None;
    if let Some(tid) = &target_item_id {
        let found = items.iter().find(|i| i.get("id").and_then(Value::as_str) == Some(tid.as_str()));
        match found {
            None => {
                let old_exists: Option<i64> = tx.query_row("SELECT 1 FROM persona_items WHERE id=? AND character_id=?", params![tid, cid], |r| r.get(0)).optional()?;
                outcome = "rejected";
                reason = Some(if old_exists.is_some() { "target_stale" } else { "target_not_found" }.into());
            }
            Some(item) if item["field"].as_str() != Some(field.as_str()) || crate::compat::effective_persona_norm(item) != request_norm => { outcome = "rejected"; reason = Some("target_mismatch".into()); }
            Some(item) if item["status"].as_str() == Some("locked") => { outcome = "rejected"; reason = Some("anchor_locked".into()); }
            _ => {}
        }
    }
    let mut next_idx = cur_idx;
    if outcome == "pending" {
        let prospective = (train_score + intensity).min(100.0);
        next_idx = stage_index(&train_stages, &train_thresholds, prospective);
        if next_idx > cur_idx { next_idx = (cur_idx + 1).min(5); }
        if next_idx > cur_idx {
            if rel_idx < required_rel[next_idx] { outcome = "rejected"; reason = Some("relation_gate".into()); }
            else if next_idx == 5 && rel_score < 85.0 { outcome = "rejected"; reason = Some("relation_gate".into()); }
        }
    }
    let now = now_utc();
    let mut accepted = false;
    let mut profile_items_changed = false;
    if outcome == "pending" {
        // 同字段收集全部 locked：存在同值 locked 则走同值路径（不改条目、接受）；
        // 全部 locked 均为异值才拒绝 anchor_locked，且不触碰任何已有人格条目。
        let norm = crate::compat::persona_normalize(&value);
        let locked_values: Vec<String> = items.iter()
            .filter(|i| i["field"].as_str() == Some(field.as_str()) && i["status"].as_str() == Some("locked"))
            .map(crate::compat::effective_persona_norm)
            .collect();
        let blocked = !locked_values.is_empty() && !locked_values.iter().any(|v| v == &norm);
        if blocked { outcome = "rejected"; reason = Some("anchor_locked".into()); }
        else {
            // 已存在条目按有效 norm 匹配（旧库 "慎重"/"谨慎"、"Kind"/"kind" 等价命中），
            // 优先命中活跃条目（含 locked），避免存在同值活跃项时误改 deprecated 旧条目。
            let existing_idx = items.iter().position(|i| {
                i["field"].as_str() == Some(field.as_str())
                    && crate::compat::effective_persona_norm(i) == norm
                    && matches!(i["status"].as_str(), Some("inferred" | "observed" | "locked"))
            }).or_else(|| items.iter().position(|i| {
                i["field"].as_str() == Some(field.as_str()) && crate::compat::effective_persona_norm(i) == norm
            }));
            match existing_idx {
                // 仅活跃同值条目（inferred/observed/locked）保持原条目原状态不变。
                // 训练入口不是稳定门槛，不能把 inferred 强制升成 observed，也不追加证据或置信度。
                Some(idx) if matches!(items[idx]["status"].as_str(), Some("inferred" | "observed" | "locked")) => {}
                Some(idx) => {
                    // 同值旧条目已 deprecated（或非活跃异常状态）：在新版本中替换为本次训练证据的 inferred 候选。
                    // 替换而非追加，避免 UNIQUE(profile_id, field, value_normalized) 冲突；compat 写入器会记录状态/证据变化。
                    items[idx] = json!({"field": field, "value": value, "value_normalized": norm, "status": "inferred", "confidence": 0.8, "evidence_ids": ev_ids, "origin": "trained"});
                    profile_items_changed = true;
                }
                None => {
                    // 训练入口接受的新特征只能作为 inferred 候选，保留证据；稳定门槛由人格聚合独立判定。
                    items.push(json!({"field": field, "value": value, "value_normalized": norm, "status": "inferred", "confidence": 0.8, "evidence_ids": ev_ids, "origin": "trained"}));
                    profile_items_changed = true;
                }
            }
            outcome = "accepted"; accepted = true;
        }
    }
    let id = new_id("tev");
    if accepted {
        // 只有条目实际新增/变化时才写新 profile 版本（经 compat 写入器记录 changes）；
        // 同值命中不改写条目，但训练分数仍按原语义推进。
        if profile_items_changed {
            let _ = crate::compat::write_persona_profile(&tx, &cid, &items)?;
        }
        let new_score = (train_score + intensity).min(100.0);
        tx.execute("UPDATE characters SET training_score=?, updated_at=? WHERE id=?", params![new_score, now, cid])?;
    }
    let decided = if accepted || outcome == "rejected" { Some(now.clone()) } else { None };
    tx.execute("INSERT INTO training_events(id,character_id,chat_id,source,kind,target_field,target_value,target_item_id,evidence_memory_ids,intensity,outcome,reason,created_at,decided_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        params![id, cid, input.chat_id.as_deref(), source, kind, field, value, target_item_id, ev_ids_json, intensity, outcome, reason, now, decided])?;
    let stages = refresh_stages(&tx, &cid)?;
    tx.commit()?;
    let mut ev = conn.query_row("SELECT * FROM training_events WHERE id=?", params![id], training_event_view)?;
    if let Some(obj) = ev.as_object_mut() { obj.insert("relation_stage".into(), json!(stages.0)); obj.insert("training_stage".into(), json!(stages.1)); }
    Ok(Some(ev))
}

pub async fn create_training_event(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let field = body.get("field").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let value = body.get("value").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let ev_ids = as_array_strings(body.get("evidence_memory_ids"));
    let intensity = body.get("intensity").and_then(Value::as_f64).unwrap_or(1.0);
    if field.is_empty() || value.is_empty() || ev_ids.is_empty() { return Err(ApiError::validation("field, value and evidence_memory_ids are required")); }
    if !(0.0 < intensity && intensity <= 5.0) { return Err(ApiError::validation("intensity must be in (0, 5]")); }
    let source = body.get("source").and_then(Value::as_str).unwrap_or("manual").to_string();
    if !["auto","manual"].contains(&source.as_str()) { return Err(ApiError::validation("invalid source")); }
    let kind = body.get("kind").and_then(Value::as_str).unwrap_or("instruction").chars().take(40).collect::<String>();
    let target_item_id = match body.get("target_item_id") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Some(Value::String(_)) => return Err(ApiError::validation("target_item_id must not be empty")),
        Some(_) => return Err(ApiError::validation("target_item_id must be a string")),
    };
    let input = TrainingEventCore {
        field, value, evidence_memory_ids: ev_ids, intensity, source, kind, target_item_id,
        chat_id: None, dedupe_auto_detect: false,
    };
    let v = db_task(&state, move |mut conn| {
        apply_training_event_core(&mut conn, &cid, &input)?.ok_or_else(|| ApiError::internal())
    }).await?;
    Ok(Json(v))
}

// ===== 自动调教识别（memory_extract 完成后，按旧 Python detect.py / worker.py 语义移植）=====

const DETECT_SYSTEM_PROMPT: &str = r#"你是一个谨慎的“调教事件判定器”。读这段对话（回合原文）和本批记忆，判断用户是否在训练/调教角色，并且**角色自己的言行已经表现出真实的改变或接受**。
只输出 JSON：{"events":[{"field":"traits|values|fears|habits|speech_style|boundaries|relationships|goals|knowledge_limits","value":"简短中文（<=60字）","evidence_memory_ids":["mem_..."],"confidence":0.0-1.0,"intensity":0.5-3.0}]}
规则：
1. 只依据“角色的回应/行为”判定；用户单方面下命令、立规矩但没有角色接受的迹象 → 不输出。
2. 角色拒绝、敷衍、转移话题 → 不输出。
3. evidence_memory_ids 必须取自输入 memories 的 id，且至少 1 条；最多 3 个事件。
4. 没有真实调教事件就输出 {"events":[]}；不要解释，不要 Markdown。"#;

const DETECT_PERSONA_FIELDS: [&str; 9] = [
    "traits", "values", "fears", "habits", "speech_style",
    "boundaries", "relationships", "goals", "knowledge_limits",
];
const DETECT_MAX_EVENTS: usize = 3;

/// AUTO_TRAINING_ENABLED 默认 true（与旧 Python settings.auto_training_enabled 一致）。
fn auto_training_enabled_from(raw: Option<&str>) -> bool {
    match raw {
        None => true,
        Some(v) => matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"),
    }
}

fn auto_training_enabled() -> bool {
    let raw = env::var("AUTO_TRAINING_ENABLED").ok();
    auto_training_enabled_from(raw.as_deref())
}

/// 从 chat/completions 的响应体取 message.content；统一委托 `chat::message_content`
/// （支持字符串、content part 数组与 object.text；非文本 part 忽略，空内容返回 None）。
fn detect_message_content(body: &Value) -> Option<String> {
    body.get("choices")?.get(0)?.get("message")?.get("content").and_then(crate::chat::message_content)
}

/// 解析检测模型输出（旧 Python growth/detect.py parse_events 语义）：
/// - 支持 ```json 围栏、顶层数组或 {"events":[...]}；
/// - 仅取原始列表前 max_events（默认 3）项，非法项跳过；
/// - field 必须在人格字段枚举内，value 非空并截断到 200 字符；
/// - evidence_memory_ids 去重、只保留 allowed_memory_ids 内的 id，最多 8 个；
/// - confidence 默认 0.8（clamp 0..1），intensity 默认 1.0（clamp 0.5..3.0）。
/// 非法 JSON 或结构不符返回空列表，不抛错。
fn parse_detect_events(text: &str, allowed_memory_ids: &[String], max_events: usize) -> Vec<Value> {
    let mut raw = text.trim().to_string();
    if raw.starts_with("```") {
        raw = raw.trim_matches('`').to_string();
        let lower = raw.to_ascii_lowercase();
        if lower.starts_with("json") {
            raw = raw[4..].to_string();
        }
        raw = raw.trim().to_string();
    }
    let Ok(parsed) = serde_json::from_str::<Value>(&raw) else { return Vec::new(); };
    let raw_events: &[Value] = match &parsed {
        Value::Object(map) => match map.get("events") {
            Some(Value::Array(a)) => a.as_slice(),
            _ => return Vec::new(),
        },
        Value::Array(a) => a.as_slice(),
        _ => return Vec::new(),
    };
    let allowed: HashSet<&str> = allowed_memory_ids.iter().map(String::as_str).collect();
    let mut out: Vec<Value> = Vec::new();
    for item in raw_events.iter().take(max_events) {
        let Some(obj) = item.as_object() else { continue; };
        let field = match obj.get("field").and_then(Value::as_str) {
            Some(f) if DETECT_PERSONA_FIELDS.contains(&f) => f,
            _ => continue,
        };
        let value = match obj.get("value").and_then(Value::as_str).map(str::trim) {
            Some(v) if !v.is_empty() => v.chars().take(200).collect::<String>(),
            _ => continue,
        };
        let id_values = match obj.get("evidence_memory_ids").and_then(Value::as_array) {
            Some(a) if !a.is_empty() => a,
            _ => continue,
        };
        let mut clean_ids: Vec<String> = Vec::new();
        for raw_id in id_values {
            if let Some(id) = raw_id.as_str() {
                if allowed.contains(id) && !clean_ids.iter().any(|x| x == id) {
                    clean_ids.push(id.to_string());
                }
            }
        }
        if clean_ids.is_empty() { continue; }
        clean_ids.truncate(8);
        let confidence = obj.get("confidence").and_then(Value::as_f64)
            .map(|v| v.clamp(0.0, 1.0)).unwrap_or(0.8);
        let intensity = obj.get("intensity").and_then(Value::as_f64)
            .map(|v| v.clamp(0.5, 3.0)).unwrap_or(1.0);
        out.push(json!({
            "field": field, "value": value, "evidence_memory_ids": clean_ids,
            "confidence": confidence, "intensity": intensity
        }));
    }
    out
}

/// 触发条件与检测输入（同步 DB 读取；旧 Python worker._maybe_detect_training）：
/// 自动开关开启 + 角色存在且 seed_json 非空/非 "{}" + effective_nsfw 开启
/// + 本批 turn_ids 中（若查到 turn 行）至少一条 training_mode 为真
/// + memory_ids（accepted）非空且能查到该角色未 deprecated 的记忆。
/// 返回 (memories, dialogue)；memories 保留旧 Python 的 id/type/content/perspective 字段。
fn prepare_auto_training_detection(
    db_path: &Path,
    cid: &str,
    turn_ids: &[String],
    memory_ids: &[String],
    auto_enabled: bool,
) -> Option<(Vec<Value>, String)> {
    if !auto_enabled { return None; }
    let mut ids: Vec<String> = Vec::new();
    for raw in memory_ids {
        let id = raw.trim();
        if !id.is_empty() && !ids.iter().any(|x| x == id) { ids.push(id.to_string()); }
    }
    if ids.is_empty() { return None; }
    let conn = open_conn(db_path).ok()?;
    let (seed_json, nsfw_enabled, age): (String, i64, Option<i64>) = conn.query_row(
        "SELECT COALESCE(seed_json,''), COALESCE(nsfw_enabled,0), age FROM characters WHERE id=?",
        params![cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    ).optional().ok()??;
    let seed = seed_json.trim();
    if seed.is_empty() || seed == "{}" { return None; }
    if !crate::prompt::effective_nsfw(&conn, nsfw_enabled != 0, age) { return None; }
    if !turn_ids.is_empty() {
        let placeholders = vec!["?"; turn_ids.len()].join(",");
        let sql = format!("SELECT training_mode FROM turns WHERE character_id=? AND id IN ({placeholders})");
        let mut p: Vec<rusqlite::types::Value> = vec![rusqlite::types::Value::Text(cid.to_string())];
        p.extend(turn_ids.iter().cloned().map(rusqlite::types::Value::Text));
        let mut stmt = conn.prepare(&sql).ok()?;
        let modes: Vec<i64> = stmt.query_map(rusqlite::params_from_iter(p.iter()), |r| r.get::<_, i64>(0)).ok()?
            .filter_map(Result::ok).collect();
        // 旧语义：rows 为空（turn 不存在）时继续；查到 rows 但全部 training_mode=0 才跳过。
        if !modes.is_empty() && !modes.iter().any(|m| *m != 0) { return None; }
    }
    let placeholders = vec!["?"; ids.len()].join(",");
    let sql = format!("SELECT id,type,content,COALESCE(perspective,'fact') FROM memories WHERE character_id=? AND status<>'deprecated' AND forgotten_at IS NULL AND kind='memory' AND id IN ({placeholders}) ORDER BY id ASC");
    let memories: Vec<Value> = {
        let mut p: Vec<rusqlite::types::Value> = vec![rusqlite::types::Value::Text(cid.to_string())];
        p.extend(ids.iter().cloned().map(rusqlite::types::Value::Text));
        let mut stmt = conn.prepare(&sql).ok()?;
        let rows = stmt.query_map(rusqlite::params_from_iter(p.iter()), |r| {
            Ok(json!({
                "id": r.get::<_, String>(0)?,
                "type": r.get::<_, String>(1)?,
                "content": r.get::<_, String>(2)?,
                "perspective": r.get::<_, Option<String>>(3)?.unwrap_or_else(|| "fact".to_string()),
            }))
        }).ok()?;
        rows.filter_map(Result::ok).collect()
    };
    if memories.is_empty() { return None; }
    let mut by_turn: HashMap<String, String> = HashMap::new();
    if !turn_ids.is_empty() {
        let placeholders = vec!["?"; turn_ids.len()].join(",");
        let sql = format!("SELECT role, content, turn_id FROM messages WHERE character_id=? AND turn_id IN ({placeholders}) ORDER BY created_at ASC, id ASC");
        let mut p: Vec<rusqlite::types::Value> = vec![rusqlite::types::Value::Text(cid.to_string())];
        p.extend(turn_ids.iter().cloned().map(rusqlite::types::Value::Text));
        if let Ok(mut stmt) = conn.prepare(&sql) {
            if let Ok(rows) = stmt.query_map(rusqlite::params_from_iter(p.iter()), |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
            }) {
                for (role, content, tid) in rows.flatten() {
                    let entry = by_turn.entry(tid).or_default();
                    entry.push_str(&format!("{role}: {content}\n"));
                }
            }
        }
    }
    let mut dialogue = String::new();
    for tid in turn_ids {
        if let Some(text) = by_turn.get(tid) {
            if !dialogue.is_empty() { dialogue.push('\n'); }
            dialogue.push_str(&format!("[回合 {tid}] {text}"));
        }
    }
    Some((memories, dialogue))
}

/// 非流式调用 extractor provider 检测调教事件；任何配置/网络/状态码/响应解析失败
/// 都返回 None（静默，不影响已落库记忆）。
async fn fetch_detect_training_content(memories: &[Value], dialogue: &str) -> Option<String> {
    let memories_json: Vec<Value> = memories.iter().take(20).map(|m| json!({
        "id": m.get("id").cloned().unwrap_or(Value::Null),
        "type": m.get("type").cloned().unwrap_or(Value::Null),
        "content": m.get("content").cloned().unwrap_or(Value::Null),
        "perspective": m.get("perspective").and_then(Value::as_str).unwrap_or("fact"),
    })).collect();
    let dialogues: String = dialogue.chars().take(6000).collect();
    let payload_in = json!({"dialogues": dialogues, "memories": memories_json});
    let (body, _channel) = crate::chat::chat_completion_failover("extractor", None, |ch| {
        json!({
            "model": ch.default_model,
            "messages": [
                {"role": "system", "content": DETECT_SYSTEM_PROMPT},
                {"role": "user", "content": payload_in.to_string()}
            ],
            "temperature": 0,
            "stream": false
        })
    }).await.ok()?;
    detect_message_content(&body)
}

/// 应用检测到的事件（逐个走共用的训练事件核心事务，每事件独立提交并静默异常）。
/// 证据 id 再次按 allowed_ids（本批 accepted 记忆）过滤；source=auto、kind=detect；
/// dedupe_auto_detect=true 按归一化字段值与证据集合去重（同证据重复不重复计分，新证据可再次计分）；
/// locked 等拒绝由核心事务按原语义落 rejected 事件，且 rejected 历史不参与去重。
fn apply_detected_training_events(
    db_path: &Path,
    cid: &str,
    chat_id: Option<&str>,
    allowed_ids: &[String],
    events: &[Value],
) -> usize {
    let allowed: HashSet<&str> = allowed_ids.iter().map(String::as_str).collect();
    let mut inserted = 0usize;
    for event in events {
        let field = match event.get("field").and_then(Value::as_str).map(str::trim) {
            Some(f) if DETECT_PERSONA_FIELDS.contains(&f) => f.to_string(),
            _ => continue,
        };
        let value = match event.get("value").and_then(Value::as_str).map(str::trim) {
            Some(v) if !v.is_empty() && v.chars().count() <= 200 => v.to_string(),
            _ => continue,
        };
        let mut ids: Vec<String> = Vec::new();
        if let Some(arr) = event.get("evidence_memory_ids").and_then(Value::as_array) {
            for raw_id in arr {
                if let Some(id) = raw_id.as_str() {
                    if allowed.contains(id) && !ids.iter().any(|x| x == id) { ids.push(id.to_string()); }
                }
            }
        }
        ids.truncate(8);
        if ids.is_empty() { continue; }
        if let Some(conf) = event.get("confidence") {
            if !conf.is_null() {
                match conf.as_f64() {
                    Some(v) if v.is_finite() && (0.0..=1.0).contains(&v) => {}
                    _ => continue,
                }
            }
        }
        let intensity = match event.get("intensity") {
            None | Some(Value::Null) => 1.0,
            Some(v) => v.as_f64().filter(|x| x.is_finite()).map(|x| x.clamp(0.5, 3.0)).unwrap_or(1.0),
        };
        let input = TrainingEventCore {
            field, value, evidence_memory_ids: ids, intensity,
            source: "auto".to_string(), kind: "detect".to_string(),
            target_item_id: None, chat_id: chat_id.map(str::to_string),
            dedupe_auto_detect: true,
        };
        let Ok(mut conn) = open_conn(db_path) else { continue; };
        if let Ok(Some(_)) = apply_training_event_core(&mut conn, cid, &input) {
            inserted += 1;
        }
    }
    inserted
}

/// 解析模型输出并安全应用；非法 JSON 解析为空列表时直接返回 0（静默）。
fn apply_detect_response_text(
    db_path: &Path,
    cid: &str,
    chat_id: Option<&str>,
    allowed_ids: &[String],
    content: &str,
) -> usize {
    let events = parse_detect_events(content, allowed_ids, DETECT_MAX_EVENTS);
    if events.is_empty() { return 0; }
    apply_detected_training_events(db_path, cid, chat_id, allowed_ids, &events)
}

/// memory_extract 完成（记忆事务已提交、job 已标记 done）后的自动调教检测入口。
/// 仅在触发条件满足时调用一次 extractor；检测/解析/应用任意失败均静默。
pub(crate) async fn maybe_detect_training_after_extract(
    db_path: &Path,
    character_id: &str,
    chat_id: Option<&str>,
    payload: &Value,
) {
    if !auto_training_enabled() { return; }
    let turn_ids: Vec<String> = payload.get("turn_ids").and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    let memory_ids: Vec<String> = payload.get("memory_ids").and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    if memory_ids.is_empty() { return; }
    let Some((memories, dialogue)) = prepare_auto_training_detection(
        db_path, character_id, &turn_ids, &memory_ids, true,
    ) else { return; };
    let Some(content) = fetch_detect_training_content(&memories, &dialogue).await else { return; };
    let allowed_ids: Vec<String> = memories.iter().filter_map(|m| m.get("id").and_then(Value::as_str).map(str::to_string)).collect();
    let db = db_path.to_path_buf();
    let cid = character_id.to_string();
    let chat = chat_id.map(str::to_string);
    let _ = tokio::task::spawn_blocking(move || {
        apply_detect_response_text(&db, &cid, chat.as_deref(), &allowed_ids, &content);
    }).await;
}

/// 进程内自动调教检测并发上限：最多同时跑 2 个检测任务，拿不到许可就直接跳过本轮，不排队等待。
const TRAINING_DETECTION_MAX_CONCURRENCY: usize = 2;

fn training_detection_semaphore() -> &'static Arc<tokio::sync::Semaphore> {
    static SEMAPHORE: std::sync::OnceLock<Arc<tokio::sync::Semaphore>> = std::sync::OnceLock::new();
    SEMAPHORE.get_or_init(|| Arc::new(tokio::sync::Semaphore::new(TRAINING_DETECTION_MAX_CONCURRENCY)))
}

/// memory_extract 完成后在后台触发自动调教检测（不阻塞唯一抽取 worker）。
/// 信号量满时静默跳过；检测本身仍从 payload 读取 turn_ids/memory_ids；失败静默。
pub(crate) fn spawn_training_detection_after_extract(
    db_path: PathBuf,
    character_id: &str,
    chat_id: Option<&str>,
    payload: &Value,
) {
    if !auto_training_enabled() { return; }
    let Ok(permit) = Arc::clone(training_detection_semaphore()).try_acquire_owned() else { return; };
    let db_path = db_path.clone();
    let character_id = character_id.to_string();
    let chat_id = chat_id.map(str::to_string);
    let payload = payload.clone();
    let _ = tokio::spawn(async move {
        // 整个检测期间持有许可，结束后自动释放。
        let _permit = permit;
        maybe_detect_training_after_extract(&db_path, &character_id, chat_id.as_deref(), &payload).await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::{Path as AxumPath, Query, State};
    use axum::http::{HeaderMap, HeaderValue, StatusCode};
    use axum::Json;
    use rusqlite::{params, Connection};
    use serde_json::{json, Value};
    use std::path::PathBuf;
    use std::sync::Arc;

    struct TempDb { dir: PathBuf, path: PathBuf }
    impl TempDb {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("roleplay_growth_test_{}", crate::random_hex(8)));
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

    fn insert_char(conn: &Connection, id: &str, name: &str, age: Option<i64>, nsfw: bool, seed: &Value, relation: &str, training: &str) {
        conn.execute(
            "INSERT INTO characters(id,name,created_at,updated_at,age,nsfw_enabled,seed_json,relation_stage,training_stage,heart_defense_stage,relation_score,training_score,story_days,active_days) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            params![id, name, "2026-01-01T00:00:00.000Z", "2026-01-01T00:00:00.000Z", age, if nsfw { 1 } else { 0 }, seed.to_string(), relation, training, "戒备", 0.0, 0.0, 0.0, 0.0],
        ).unwrap();
    }

    fn set_setting(conn: &Connection, key: &str, value: &str) {
        conn.execute(
            "INSERT INTO app_settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        ).unwrap();
    }

    fn insert_memory(conn: &Connection, id: &str, cid: &str, typ: &str, content: &str, status: &str, importance: f64, strength: f64, source_turns: &str) {
        conn.execute(
            "INSERT INTO memories(id,character_id,type,content,keywords,aliases,evidence,confidence,status,importance,source_turns,strength,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            params![id, cid, typ, content, "[\"测试词\"]", "[]", "证据原话", 0.8, status, importance, source_turns, strength, "2026-01-01T00:00:00.000Z", "2026-01-01T00:00:00.000Z"],
        ).unwrap();
    }

    fn write_profile_items(conn: &mut Connection, cid: &str, items: &[Value]) -> i64 {
        let tx = conn.transaction().unwrap();
        let version = crate::compat::write_persona_profile(&tx, cid, items).unwrap();
        tx.commit().unwrap();
        version
    }

    /// 直接插入 v1 profile + 条目并指定 created_at（persona_profiles 为 append-only，不能 UPDATE）。
    fn insert_profile_items_at(conn: &Connection, cid: &str, items: &[Value], created_at: &str) {
        let pid = new_id("per");
        let pj = json!({"version": 1, "generated_at": created_at, "summary": "旧库测试"});
        conn.execute(
            "INSERT INTO persona_profiles(id,character_id,version,profile_json,created_at) VALUES(?,?,1,?,?)",
            params![pid, cid, pj.to_string(), created_at],
        ).unwrap();
        for item in items {
            let ev = item.get("evidence_ids").cloned().unwrap_or_else(|| json!([])).to_string();
            conn.execute(
                "INSERT INTO persona_items(id,character_id,profile_id,field,value,value_normalized,status,confidence,evidence_ids,created_at,origin) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
                params![
                    new_id("pet"), cid, pid, item["field"].as_str().unwrap_or(""), item["value"].as_str().unwrap_or(""),
                    item["value_normalized"].as_str().unwrap_or(""), item["status"].as_str().unwrap_or("inferred"),
                    item["confidence"].as_f64().unwrap_or(0.5), ev, created_at, item["origin"].as_str().unwrap_or("observed")
                ],
            ).unwrap();
        }
    }

    fn insert_training_event_at(
        conn: &Connection, id: &str, cid: &str, source: &str, kind: &str,
        field: &str, value: &str, evidence_json: &str, outcome: &str, created_at: &str,
    ) {
        let reason: Option<&str> = if outcome == "rejected" { Some("anchor_locked") } else { None };
        conn.execute(
            "INSERT INTO training_events(id,character_id,source,kind,target_field,target_value,evidence_memory_ids,intensity,outcome,reason,created_at,decided_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",
            params![id, cid, source, kind, field, value, evidence_json, 1.0, outcome, reason, created_at, created_at],
        ).unwrap();
    }

    fn insert_legacy_growth_profile(conn: &Connection, cid: &str, pid: &str, version: i64) {
        conn.execute(
            "INSERT INTO persona_profiles(id,character_id,version,profile_json,created_at) VALUES(?,?,?,?,?)",
            params![pid, cid, version, r#"{"version":1,"generated_at":"2026-01-01T00:00:00.000Z","summary":"旧库"}"#, "2026-01-01T00:00:00.000Z"],
        ).unwrap();
    }

    fn insert_legacy_growth_item(
        conn: &Connection, cid: &str, pid: &str, id: &str, field: &str, value: &str, norm: &str,
        status: &str, confidence: f64, evidence_ids: &str, origin: &str,
    ) {
        conn.execute(
            "INSERT INTO persona_items(id,character_id,profile_id,field,value,value_normalized,status,confidence,evidence_ids,created_at,origin) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
            params![id, cid, pid, field, value, norm, status, confidence, evidence_ids, "2026-01-01T00:00:00.000Z", origin],
        ).unwrap();
    }

    fn latest_profile_json(conn: &Connection, cid: &str) -> Value {
        let raw: String = conn.query_row(
            "SELECT profile_json FROM persona_profiles WHERE character_id=? ORDER BY version DESC LIMIT 1",
            params![cid], |r| r.get(0),
        ).unwrap();
        serde_json::from_str(&raw).unwrap()
    }

    #[test]
    fn pure_helpers_validate_axes_thresholds_and_exemptions() {
        let valid = json!({"name":"相处","stages":[{"name":"甲","desc":""},{"name":"乙"}]});
        let parsed = parse_custom_axis(&valid).unwrap();
        assert_eq!(parsed["name"].as_str(), Some("相处"));
        assert_eq!(parsed["custom"].as_bool(), Some(true));
        assert_eq!(parsed["stages"].as_array().unwrap().len(), 2);

        let empty_name = json!({"name":"  ","stages":[{"name":"甲"},{"name":"乙"}]});
        assert!(parse_custom_axis(&empty_name).is_none());
        let long_name = json!({"name":"长".repeat(21),"stages":[{"name":"甲"},{"name":"乙"}]});
        assert!(parse_custom_axis(&long_name).is_none());
        let one_stage = json!({"name":"相处","stages":[{"name":"甲"}]});
        assert!(parse_custom_axis(&one_stage).is_none());
        let stages: Vec<Value> = (0..9).map(|i| json!({"name": format!("阶段{i}")})).collect();
        let too_many = json!({"name":"相处","stages":stages});
        assert!(parse_custom_axis(&too_many).is_none());
        let empty_stage = json!({"name":"相处","stages":[{"name":""},{"name":"乙"}]});
        assert!(parse_custom_axis(&empty_stage).is_none());
        let long_desc = json!({"name":"相处","stages":[{"name":"甲","desc":"描".repeat(201)},{"name":"乙"}]});
        assert!(parse_custom_axis(&long_desc).is_none());

        assert_eq!(stage_index(&STAGES, &THRESHOLDS, 0.0), 0);
        assert_eq!(stage_index(&STAGES, &THRESHOLDS, 5.9), 0);
        assert_eq!(stage_index(&STAGES, &THRESHOLDS, 6.0), 1);
        assert_eq!(stage_index(&STAGES, &THRESHOLDS, 17.9), 1);
        assert_eq!(stage_index(&STAGES, &THRESHOLDS, 18.0), 2);
        assert_eq!(stage_index(&STAGES, &THRESHOLDS, 70.0), 4);
        assert_eq!(stage_index(&STAGES, &THRESHOLDS, 200.0), 4);
        assert_eq!(axis_percent(0, 5), 0.0);
        assert_eq!(axis_percent(4, 5), 100.0);
        assert_eq!(axis_percent(0, 1), 0.0);
        assert_eq!(clamp_index_to_window(4, 5, 0.0, 40.0), 1);
        assert_eq!(clamp_index_to_window(2, 5, 40.0, 60.0), 2);
        assert_eq!(clamp_index_to_window(9, 0, 0.0, 100.0), 0);

        let axes = default_growth_axes();
        assert_eq!(axis_current_index(&axes, "training", "磨合"), 2);
        assert_eq!(axis_current_index(&axes, "training", "自如"), 5);
        assert_eq!(axis_current_index(&axes, "heart", "交心"), 4);
        assert_eq!(axis_current_index(&axes, "relation", "信任"), 3);
        assert_eq!(axis_current_index(&axes, "relation", "未知阶段"), 0);
        assert_eq!(display_training_stage("未服"), "生疏");
        assert_eq!(display_training_stage("松动"), "磨合");
        assert_eq!(display_training_stage("依从"), "合拍");
        assert_eq!(display_training_stage("自发"), "自如");
        assert_eq!(display_training_stage("其他"), "其他");

        assert!(exempt_memory("self", "inferred", "[]"));
        assert!(exempt_memory("cognition", "locked", "[]"));
        assert!(exempt_memory("cognition", "observed", r#"["t1","t2","t3"]"#));
        assert!(!exempt_memory("cognition", "observed", r#"["t1","t1","t2"]"#));
        assert!(!exempt_memory("cognition", "inferred", r#"["t1","t2","t3"]"#));
    }

    #[test]
    fn stored_axes_are_sanitized_and_prompt_indices_are_clamped() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "甲", Some(25), true, &json!({"identity":"学生"}), "初识", "未服");
        let defaults = load_growth_axes(&conn, "c1");
        assert_eq!(defaults["training"]["name"].as_str(), Some("相处模式"));
        assert_eq!(defaults["relation"]["stages"].as_array().unwrap().len(), 5);
        assert_eq!(defaults["heart"]["custom"].as_bool(), Some(false));

        let stored = json!({
            "training": {"name":"相处","stages":[{"name":"甲","desc":"一"},{"name":"乙","desc":""},{"name":"丙","desc":""}]},
            "heart": {"name":"心门","stages":[{"name":"闭合"},{"name":"敞开"}]},
            "relation": {"name":"坏感情轴","stages":[{"name":"一"},{"name":"二"},{"name":"三"},{"name":"四"}]},
            "guide": {"name":"攻略","stages":[{"name":"初"},{"name":"中"},{"name":"终"}]}
        });
        set_setting(&conn, "growth_axes:c1", &stored.to_string());
        let axes = load_growth_axes(&conn, "c1");
        assert_eq!(axes["training"]["name"].as_str(), Some("相处"));
        assert_eq!(axes["training"]["custom"].as_bool(), Some(true));
        assert_eq!(axes["training"]["stages"].as_array().unwrap().len(), 3);
        assert_eq!(axes["heart"]["name"].as_str(), Some("心门"));
        assert_eq!(axes["heart"]["custom"].as_bool(), Some(true));
        assert_eq!(axes["heart"]["stages"].as_array().unwrap().len(), 2);
        assert_eq!(axes["relation"]["name"].as_str(), Some("感情阶段"));
        assert_eq!(axes["relation"]["custom"].as_bool(), Some(false));
        assert_eq!(axes["relation"]["stages"].as_array().unwrap().len(), 5);
        assert_eq!(axes["guide"]["name"].as_str(), Some("攻略"));
        assert_eq!(axes["guide"]["custom"].as_bool(), Some(true));

        set_setting(&conn, "adult_guide_index:c2", "4");
        let axes2 = load_growth_axes(&conn, "c2");
        let (ri, ti, hi, gi) = growth_axis_indices(&conn, "c2", &axes2, "熟悉", "试探", "交心");
        assert_eq!((ri, ti, hi, gi), (1, 1, 1, 2));

        let adult_block = prompt_axes_block(&conn, "c2", "熟悉", "试探", "交心", true);
        assert!(adult_block.contains("当前成长模式：成人模式"));
        assert!(adult_block.contains("当前攻略进度：心动"));
        assert!(!adult_block.contains("当前心门："));
        assert!(adult_block.contains("心门不在成人模式生效"));
        let normal_block = prompt_axes_block(&conn, "c2", "熟悉", "试探", "交心", false);
        assert!(normal_block.contains("当前成长模式：普通模式"));
        assert!(normal_block.contains("当前心门：留着缝"));
        assert!(!normal_block.contains("当前攻略进度："));
        assert!(normal_block.contains("攻略进度不在普通模式生效"));
    }

    #[test]
    fn growth_view_sanitizes_seed_and_respects_age_nsfw_gate() {
        let db = TempDb::new();
        let conn = db.conn();
        set_setting(&conn, "nsfw_global_enabled", "1");
        insert_char(&conn, "adult", "阿甲", Some(25), true, &json!({"identity":"学生","traits":["温柔"]}), "初识", "未服");
        let view = growth_view(&conn, "adult").unwrap();
        assert_eq!(view["nsfw_active"].as_bool(), Some(true));
        assert_eq!(view["adult_mode"].as_bool(), Some(true));
        assert_eq!(view["nsfw_locked"].as_bool(), Some(false));
        assert_eq!(view["can_self_grow"].as_bool(), Some(false));
        assert_eq!(view["seed"]["identity"].as_str(), Some("学生"));
        assert_eq!(view["seed"]["traits"].as_array().unwrap().len(), 1);
        assert_eq!(view["seed"]["speech_style"].as_str(), Some(""));
        assert!(view["seed"]["anchors"].as_array().unwrap().is_empty());
        assert_eq!(view["relation_stage"].as_str(), Some("初识"));
        assert_eq!(view["training_stage"].as_str(), Some("未服"));
        assert_eq!(view["heart_defense_stage"].as_str(), Some("戒备"));
        assert_eq!(view["relation_stage_index"].as_i64(), Some(0));
        assert_eq!(view["training_stage_index"].as_i64(), Some(0));

        insert_char(&conn, "minor", "小乙", Some(16), true, &json!({}), "信任", "习惯");
        let minor = growth_view(&conn, "minor").unwrap();
        assert_eq!(minor["nsfw_active"].as_bool(), Some(false));
        assert_eq!(minor["adult_mode"].as_bool(), Some(false));
        assert_eq!(minor["nsfw_locked"].as_bool(), Some(true));
        assert_eq!(minor["can_self_grow"].as_bool(), Some(true));
        assert_eq!(minor["relation_stage"].as_str(), Some("信任"));
        assert_eq!(minor["training_stage"].as_str(), Some("习惯"));

        insert_char(&conn, "weird", "丙", Some(30), false, &json!({}), "乱写", "陌生");
        let weird = growth_view(&conn, "weird").unwrap();
        assert_eq!(weird["relation_stage"].as_str(), Some("初识"));
        assert_eq!(weird["training_stage"].as_str(), Some("未服"));
        assert_eq!(weird["nsfw_active"].as_bool(), Some(false));
        assert_eq!(weird["nsfw_locked"].as_bool(), Some(false));

        insert_char(&conn, "unknown_age", "丁", None, false, &json!({}), "初识", "未服");
        let unknown_age = growth_view(&conn, "unknown_age").unwrap();
        assert_eq!(unknown_age["nsfw_locked"].as_bool(), Some(true), "未填年龄时 nsfw_locked 必须为 true");
        assert_eq!(unknown_age["nsfw_active"].as_bool(), Some(false));
        assert_eq!(unknown_age["adult_mode"].as_bool(), Some(false));
        assert_eq!(growth_view(&conn, "ghost").unwrap_err().status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn growth_handlers_validate_auth_addresses_relation_goals_and_report() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            insert_char(&conn, "c1", "阿甲", Some(25), false, &json!({"identity":"学生"}), "初识", "未服");
        }
        assert_eq!(get_unlocks(State(state.clone()), HeaderMap::new(), AxumPath("c1".into())).await.unwrap_err().status, StatusCode::UNAUTHORIZED);

        let bad_terms = set_addresses(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({"terms":"x"}))).await.unwrap_err();
        assert_eq!(bad_terms.status, StatusCode::UNPROCESSABLE_ENTITY);
        let Json(addrs) = set_addresses(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "terms": [{"stage":"初识","term":"先生"},{"stage":"熟悉","term":"阿明"}]
        }))).await.unwrap();
        assert_eq!(addrs["current_stage"].as_str(), Some("初识"));
        assert_eq!(addrs["current_term"].as_str(), Some("先生"));
        assert_eq!(addrs["items"].as_array().unwrap().len(), 1);
        let bad_stage = set_addresses(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "terms": [{"stage":"不存在","term":"x"}]
        }))).await.unwrap_err();
        assert_eq!(bad_stage.status, StatusCode::UNPROCESSABLE_ENTITY);
        let long_term = set_addresses(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "terms": [{"stage":"初识","term":"称".repeat(31)}]
        }))).await.unwrap_err();
        assert_eq!(long_term.status, StatusCode::UNPROCESSABLE_ENTITY);

        let unknown_field: Result<Json<Value>, axum::extract::rejection::JsonRejection> = Ok(Json(json!({"stage":"熟悉","extra":1})));
        assert_eq!(set_relation(State(state.clone()), headers.clone(), AxumPath("c1".into()), unknown_field).await.unwrap_err().status, StatusCode::UNPROCESSABLE_ENTITY);
        let bad_relation: Result<Json<Value>, axum::extract::rejection::JsonRejection> = Ok(Json(json!({"stage":"陌生"})));
        assert_eq!(set_relation(State(state.clone()), headers.clone(), AxumPath("c1".into()), bad_relation).await.unwrap_err().status, StatusCode::UNPROCESSABLE_ENTITY);
        let long_relation: Result<Json<Value>, axum::extract::rejection::JsonRejection> = Ok(Json(json!({"stage":"熟悉","user_relation":"关".repeat(81)})));
        assert_eq!(set_relation(State(state.clone()), headers.clone(), AxumPath("c1".into()), long_relation).await.unwrap_err().status, StatusCode::UNPROCESSABLE_ENTITY);
        let good_relation: Result<Json<Value>, axum::extract::rejection::JsonRejection> = Ok(Json(json!({"stage":"熟悉","user_relation":" 搭档 "})));
        let Json(relation_view) = set_relation(State(state.clone()), headers.clone(), AxumPath("c1".into()), good_relation).await.unwrap();
        assert_eq!(relation_view["relation_stage"].as_str(), Some("熟悉"));
        assert_eq!(relation_view["user_relation"].as_str(), Some("搭档"));
        {
            let conn = db.conn();
            let (score, seed_json): (f64, String) = conn.query_row("SELECT relation_score, seed_json FROM characters WHERE id='c1'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
            assert_eq!(score, 6.0);
            let seed: Value = serde_json::from_str(&seed_json).unwrap();
            assert_eq!(seed["user_relation"].as_str(), Some("搭档"));
        }
        let Json(addrs2) = get_addresses(State(state.clone()), headers.clone(), AxumPath("c1".into())).await.unwrap();
        assert_eq!(addrs2["items"].as_array().unwrap().len(), 2);
        assert_eq!(addrs2["current_term"].as_str(), Some("阿明"));

        let Json(unlocks) = get_unlocks(State(state.clone()), headers.clone(), AxumPath("c1".into())).await.unwrap();
        assert_eq!(unlocks["current_stage"].as_str(), Some("熟悉"));
        assert_eq!(unlocks["next_stage"].as_str(), Some("亲近"));
        assert_eq!(unlocks["stages"][0]["unlocked"].as_bool(), Some(true));
        assert_eq!(unlocks["stages"][1]["current"].as_bool(), Some(true));
        assert_eq!(unlocks["stages"][2]["unlocked"].as_bool(), Some(false));
        assert!(unlocks["next_items"].as_array().unwrap().iter().any(|v| v.as_str() == Some("主动邀约")));

        assert_eq!(create_goal(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({"title":" ","progress":0}))).await.unwrap_err().status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(create_goal(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({"title":"目标","status":"bad"}))).await.unwrap_err().status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(create_goal(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({"title":"目标","progress":101}))).await.unwrap_err().status, StatusCode::UNPROCESSABLE_ENTITY);
        let Json(goal1) = create_goal(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({"title":"主动目标","detail":"细节","status":"active","progress":20}))).await.unwrap();
        assert_eq!(goal1["status"].as_str(), Some("active"));
        let Json(goal2) = create_goal(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({"title":"暂停目标","status":"paused","progress":100}))).await.unwrap();
        assert_eq!(goal2["status"].as_str(), Some("paused"));
        let Json(goals) = list_goals(State(state.clone()), headers.clone(), AxumPath("c1".into())).await.unwrap();
        assert_eq!(goals["items"][0]["title"].as_str(), Some("主动目标"));
        assert_eq!(goals["items"][1]["title"].as_str(), Some("暂停目标"));

        assert_eq!(advance_story_time(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({"days":0}))).await.unwrap_err().status, StatusCode::UNPROCESSABLE_ENTITY);
        let Json(story) = advance_story_time(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({"days":2.5}))).await.unwrap();
        assert_eq!(story["story_days"].as_f64(), Some(2.5));

        assert_eq!(weekly_report(State(state.clone()), headers.clone(), AxumPath("c1".into()), Query(query(&[("days", "0")]))).await.unwrap_err().status, StatusCode::UNPROCESSABLE_ENTITY);
        let Json(report) = weekly_report(State(state.clone()), headers.clone(), AxumPath("c1".into()), Query(query(&[("days", "7")]))).await.unwrap();
        assert_eq!(report["goal_counts"]["active"].as_i64(), Some(1));
        assert_eq!(report["goal_counts"]["paused"].as_i64(), Some(1));
        assert_eq!(report["goal_counts"]["total"].as_i64(), Some(2));
        assert_eq!(report["average_active_goal_progress"].as_f64(), Some(20.0));
        assert!(report["highlights"].as_array().unwrap().iter().any(|h| h.as_str().map(|s| s.contains("当前关系阶段：「熟悉」")).unwrap_or(false)));
    }

    #[tokio::test]
    async fn set_relation_without_stage_only_updates_user_relation_and_preserves_legacy_stage() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            insert_char(
                &conn, "legacy", "旧角色", Some(25), false,
                &json!({"identity":"学生","user_relation":"旧标签"}), "乱写", "未服",
            );
            conn.execute(
                "UPDATE characters SET relation_score=?, updated_at=? WHERE id='legacy'",
                params![33.25f64, "2026-01-01T00:00:00.000Z"],
            ).unwrap();
        }
        let only_relation: Result<Json<Value>, axum::extract::rejection::JsonRejection> =
            Ok(Json(json!({"user_relation": "  新搭档  "})));
        let Json(view) = set_relation(
            State(state.clone()), headers.clone(), AxumPath("legacy".into()), only_relation,
        ).await.unwrap();
        assert_eq!(view["user_relation"].as_str(), Some("新搭档"));
        {
            let conn = db.conn();
            let (stage, score, seed_json): (String, f64, String) = conn.query_row(
                "SELECT relation_stage, relation_score, seed_json FROM characters WHERE id='legacy'",
                [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            ).unwrap();
            assert_eq!(stage, "乱写", "只改标签不得修正或改动旧关系阶段");
            assert_eq!(score, 33.25, "只改标签不得改动关系分数");
            let seed: Value = serde_json::from_str(&seed_json).unwrap();
            assert_eq!(seed["user_relation"].as_str(), Some("新搭档"));
            assert_eq!(seed["identity"].as_str(), Some("学生"));
        }

        let clear_relation: Result<Json<Value>, axum::extract::rejection::JsonRejection> =
            Ok(Json(json!({"user_relation": ""})));
        let Json(cleared) = set_relation(
            State(state.clone()), headers.clone(), AxumPath("legacy".into()), clear_relation,
        ).await.unwrap();
        assert_eq!(cleared["user_relation"].as_str(), Some(""));
        {
            let conn = db.conn();
            let (stage, score): (String, f64) = conn.query_row(
                "SELECT relation_stage, relation_score FROM characters WHERE id='legacy'",
                [], |r| Ok((r.get(0)?, r.get(1)?)),
            ).unwrap();
            assert_eq!(stage, "乱写");
            assert_eq!(score, 33.25);
        }

        let long_only: Result<Json<Value>, axum::extract::rejection::JsonRejection> =
            Ok(Json(json!({"user_relation": "关".repeat(81)})));
        assert_eq!(
            set_relation(State(state.clone()), headers.clone(), AxumPath("legacy".into()), long_only)
                .await.unwrap_err().status,
            StatusCode::UNPROCESSABLE_ENTITY,
        );

        // 旧路径：传入 stage 时仍校验并更新阶段/分数，可同时更新标签。
        {
            let conn = db.conn();
            insert_char(
                &conn, "legacy-stage", "旧角色2", Some(25), false,
                &json!({"identity":"学生","user_relation":"原标签"}), "初识", "未服",
            );
        }
        let with_stage: Result<Json<Value>, axum::extract::rejection::JsonRejection> =
            Ok(Json(json!({"stage": "熟悉", "user_relation": "搭档"})));
        let Json(staged) = set_relation(
            State(state.clone()), headers.clone(), AxumPath("legacy-stage".into()), with_stage,
        ).await.unwrap();
        assert_eq!(staged["relation_stage"].as_str(), Some("熟悉"));
        assert_eq!(staged["user_relation"].as_str(), Some("搭档"));
        {
            let conn = db.conn();
            let (stage, score, seed_json): (String, f64, String) = conn.query_row(
                "SELECT relation_stage, relation_score, seed_json FROM characters WHERE id='legacy-stage'",
                [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            ).unwrap();
            assert_eq!(stage, "熟悉");
            assert_eq!(score, 6.0);
            let seed: Value = serde_json::from_str(&seed_json).unwrap();
            assert_eq!(seed["user_relation"].as_str(), Some("搭档"));
        }
        let bad_stage: Result<Json<Value>, axum::extract::rejection::JsonRejection> =
            Ok(Json(json!({"stage":"陌生"})));
        assert_eq!(
            set_relation(State(state.clone()), headers.clone(), AxumPath("legacy".into()), bad_stage)
                .await.unwrap_err().status,
            StatusCode::UNPROCESSABLE_ENTITY,
        );
    }

    #[tokio::test]
    async fn growth_events_guide_heart_and_training_branches() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            insert_char(&conn, "c1", "阿甲", Some(25), true, &json!({"identity":"学生","traits":["温柔"]}), "初识", "未服");
        }
        { let conn = db.conn(); set_setting(&conn, "nsfw_global_enabled", "0"); }
        let no_nsfw = set_guide_progress(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({"stage":"留意"}))).await.unwrap_err();
        assert_eq!(no_nsfw.status, StatusCode::CONFLICT);
        assert_eq!(no_nsfw.code, "nsfw_required");
        { let conn = db.conn(); set_setting(&conn, "nsfw_global_enabled", "1"); }

        assert_eq!(set_guide_progress(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({"stage":"不存在"}))).await.unwrap_err().status, StatusCode::UNPROCESSABLE_ENTITY);
        let Json(guide) = set_guide_progress(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({"stage":"留意"}))).await.unwrap();
        assert_eq!(guide["guide_stage_index"].as_i64(), Some(1));
        assert_eq!(guide["nsfw_active"].as_bool(), Some(true));
        assert_eq!(set_guide_progress(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({"stage":"心动"}))).await.unwrap_err().status, StatusCode::UNPROCESSABLE_ENTITY);

        assert_eq!(set_heart_defense(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({"stage":"乱写"}))).await.unwrap_err().status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(set_heart_defense(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({"stage":"留着缝"}))).await.unwrap_err().status, StatusCode::UNPROCESSABLE_ENTITY);
        let Json(heart) = set_heart_defense(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({"stage":"戒备"}))).await.unwrap();
        assert_eq!(heart["heart_defense_stage"].as_str(), Some("戒备"));

        assert_eq!(create_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({"title":"事件","kind":"bad"}))).await.unwrap_err().status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(create_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({"title":" "}))).await.unwrap_err().status, StatusCode::UNPROCESSABLE_ENTITY);
        let Json(event) = create_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "title":"纪念日","detail":"一起看海","kind":"warmth","save_memory":true
        }))).await.unwrap();
        let memory_id = event["memory_id"].as_str().unwrap().to_string();
        {
            let conn = db.conn();
            let (content, keywords, status): (String, String, String) = conn.query_row("SELECT content, keywords, status FROM memories WHERE id=?", params![memory_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
            assert!(content.starts_with("【成长事件】纪念日：一起看海"));
            assert_eq!(keywords, "[\"纪念日\"]");
            assert_eq!(status, "inferred");
            let versions: i64 = conn.query_row("SELECT COUNT(*) FROM memory_versions WHERE memory_id=?", params![memory_id], |r| r.get(0)).unwrap();
            assert_eq!(versions, 1);
        }
        let Json(no_mem_event) = create_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "title":"小记","detail":"","kind":"other","save_memory":false
        }))).await.unwrap();
        assert!(no_mem_event["memory_id"].is_null());
        let Json(events) = list_events(State(state.clone()), headers.clone(), AxumPath("c1".into()), Query(query(&[("limit", "0")]))).await.unwrap();
        assert_eq!(events["items"].as_array().unwrap().len(), 2);

        {
            let conn = db.conn();
            insert_memory(&conn, "mem_ev", "c1", "cognition", "她记得一起看海", "inferred", 0.6, 1.0, "[\"t1\"]");
        }
        assert_eq!(create_training_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"勇敢","evidence_memory_ids":["mem_ev"],"intensity":0.0
        }))).await.unwrap_err().status, StatusCode::UNPROCESSABLE_ENTITY);
        let missing_ev = create_training_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"勇敢","evidence_memory_ids":["ghost-memory"],"intensity":1.0
        }))).await.unwrap_err();
        assert_eq!(missing_ev.status, StatusCode::UNPROCESSABLE_ENTITY);
        let Json(training) = create_training_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"勇敢","evidence_memory_ids":["mem_ev"],"intensity":1.0,"source":"manual"
        }))).await.unwrap();
        assert_eq!(training["outcome"].as_str(), Some("accepted"));
        assert_eq!(training["relation_stage"].as_str(), Some("初识"));
        assert_eq!(training["training_stage"].as_str(), Some("未服"));
        {
            let conn = db.conn();
            let score: f64 = conn.query_row("SELECT training_score FROM characters WHERE id='c1'", [], |r| r.get(0)).unwrap();
            assert_eq!(score, 1.0);
            let item_count: i64 = conn.query_row("SELECT COUNT(*) FROM persona_items WHERE character_id='c1' AND field='traits' AND value='勇敢'", [], |r| r.get(0)).unwrap();
            assert_eq!(item_count, 1);
            let (status, origin): (String, String) = conn.query_row(
                "SELECT status, origin FROM persona_items WHERE character_id='c1' AND field='traits' AND value='勇敢'",
                [], |r| Ok((r.get(0)?, r.get(1)?)),
            ).unwrap();
            assert_eq!(status, "inferred");
            assert_eq!(origin, "trained");
        }
        let Json(rejected) = create_training_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"勇敢","evidence_memory_ids":["mem_ev"],"intensity":1.0,"target_item_id":"ghost-item"
        }))).await.unwrap();
        assert_eq!(rejected["outcome"].as_str(), Some("rejected"));
        assert_eq!(rejected["reason"].as_str(), Some("target_not_found"));
    }

    #[tokio::test]
    async fn training_new_value_is_inferred_candidate_and_records_changes() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            insert_char(&conn, "c1", "阿甲", Some(25), true, &json!({"identity":"学生","traits":["温柔"]}), "初识", "未服");
            insert_memory(&conn, "mem_ev", "c1", "cognition", "她今天很勇敢", "observed", 0.7, 1.0, "[\"t1\",\"t1b\"]");
        }
        let Json(ev) = create_training_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"勇敢","evidence_memory_ids":["mem_ev"],"intensity":1.0,"source":"manual"
        }))).await.unwrap();
        assert_eq!(ev["outcome"].as_str(), Some("accepted"));
        let conn = db.conn();
        let (_pid, version, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(version, 1);
        let trained = items.iter().find(|i| i["field"].as_str() == Some("traits") && i["value"].as_str() == Some("勇敢"))
            .expect("trained item should exist");
        assert_eq!(trained["status"].as_str(), Some("inferred"));
        assert_eq!(trained["origin"].as_str(), Some("trained"));
        assert_eq!(trained["evidence_ids"], json!(["mem_ev"]));
        let pj = latest_profile_json(&conn, "c1");
        let changes = pj["changes"].as_array().unwrap();
        let added = changes.iter().find(|c| c["kind"].as_str() == Some("added")).expect("added change");
        assert_eq!(added["field"].as_str(), Some("traits"));
        assert_eq!(added["new_value"].as_str(), Some("勇敢"));
        assert_eq!(added["evidence_memory_ids"], json!(["mem_ev"]));
        let score: f64 = conn.query_row("SELECT training_score FROM characters WHERE id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(score, 1.0);
    }

    #[tokio::test]
    async fn training_same_value_keeps_status_and_locked_items_untouched() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let mut conn = db.conn();
            insert_char(&conn, "c1", "阿甲", Some(25), true, &json!({}), "初识", "未服");
            insert_memory(&conn, "m1", "c1", "cognition", "温柔证据", "observed", 0.7, 1.0, "[\"t1\",\"t1b\"]");
            insert_memory(&conn, "m2", "c1", "cognition", "锁定的证据", "locked", 0.7, 1.0, "[\"t2\"]");
            let items = vec![
                json!({"field":"traits","value":"温柔","value_normalized":"温柔","status":"inferred","confidence":0.6,"evidence_ids":["m1"],"origin":"observed"}),
                json!({"field":"habits","value":"喝茶","value_normalized":"喝茶","status":"locked","confidence":0.7,"evidence_ids":["m2"],"origin":"seed"}),
            ];
            write_profile_items(&mut conn, "c1", &items);
        }
        // 同值 inferred：训练接受不能把状态升为 observed，也不改置信度/证据。
        let Json(ev1) = create_training_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"温柔","evidence_memory_ids":["m1"],"intensity":1.0
        }))).await.unwrap();
        assert_eq!(ev1["outcome"].as_str(), Some("accepted"));
        // 同值 locked：不得改动 locked 条目。
        let Json(ev2) = create_training_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"habits","value":"喝茶","evidence_memory_ids":["m2"],"intensity":1.0
        }))).await.unwrap();
        assert_eq!(ev2["outcome"].as_str(), Some("accepted"));
        {
            let conn = db.conn();
            let (_pid, version, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
            assert_eq!(version, 1, "同值命中不改写条目，不应产生新 profile 版本");
            assert_eq!(items.len(), 2);
            let gentle = items.iter().find(|i| i["value"].as_str() == Some("温柔")).unwrap();
            assert_eq!(gentle["status"].as_str(), Some("inferred"));
            assert_eq!(gentle["confidence"].as_f64(), Some(0.6));
            assert_eq!(gentle["evidence_ids"], json!(["m1"]));
            let locked = items.iter().find(|i| i["value"].as_str() == Some("喝茶")).unwrap();
            assert_eq!(locked["status"].as_str(), Some("locked"));
            assert_eq!(locked["confidence"].as_f64(), Some(0.7));
            assert_eq!(locked["evidence_ids"], json!(["m2"]));
            let score: f64 = conn.query_row("SELECT training_score FROM characters WHERE id='c1'", [], |r| r.get(0)).unwrap();
            assert_eq!(score, 2.0, "同值训练仍按原语义推进训练分数");
        }
        // locked 异值：拒绝 anchor_locked，不新增条目也不改 locked。
        let Json(ev3) = create_training_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"habits","value":"咖啡","evidence_memory_ids":["m2"],"intensity":1.0
        }))).await.unwrap();
        assert_eq!(ev3["outcome"].as_str(), Some("rejected"));
        assert_eq!(ev3["reason"].as_str(), Some("anchor_locked"));
        let conn = db.conn();
        let (_pid, version, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(version, 1);
        assert_eq!(items.len(), 2);
        assert!(!items.iter().any(|i| i["value"].as_str() == Some("咖啡")));
        let locked = items.iter().find(|i| i["value"].as_str() == Some("喝茶")).unwrap();
        assert_eq!(locked["status"].as_str(), Some("locked"));
        assert_eq!(locked["confidence"].as_f64(), Some(0.7));
        assert_eq!(locked["evidence_ids"], json!(["m2"]));
        let score: f64 = conn.query_row("SELECT training_score FROM characters WHERE id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(score, 2.0, "拒绝的训练事件不推进训练分数");
    }

    #[tokio::test]
    async fn training_deprecated_same_value_reactivates_as_inferred_candidate() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let mut conn = db.conn();
            insert_char(&conn, "c1", "阿甲", Some(25), true, &json!({}), "初识", "未服");
            insert_memory(&conn, "m_old", "c1", "cognition", "旧证据", "observed", 0.7, 1.0, "[\"t_old\",\"t_old2\"]");
            insert_memory(&conn, "m_new", "c1", "cognition", "新训练证据", "observed", 0.7, 1.0, "[\"t_new\",\"t_new2\"]");
            let items = vec![
                json!({"field":"traits","value":"温柔","value_normalized":"温柔","status":"deprecated","confidence":0.5,"evidence_ids":["m_old"],"origin":"observed"}),
            ];
            write_profile_items(&mut conn, "c1", &items);
        }
        let Json(ev) = create_training_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"温柔","evidence_memory_ids":["m_new"],"intensity":1.0,"source":"manual"
        }))).await.unwrap();
        assert_eq!(ev["outcome"].as_str(), Some("accepted"));
        let conn = db.conn();
        let (_pid, version, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(version, 2, "deprecated 同值命中必须写入新 profile 版本");
        let matched: Vec<&Value> = items.iter()
            .filter(|i| i["field"].as_str() == Some("traits") && i["value_normalized"].as_str() == Some("温柔"))
            .collect();
        assert_eq!(matched.len(), 1, "同值条目不得重复，避免 UNIQUE(profile_id, field, value_normalized) 冲突");
        assert_eq!(matched[0]["status"].as_str(), Some("inferred"));
        assert_eq!(matched[0]["origin"].as_str(), Some("trained"));
        assert_eq!(matched[0]["evidence_ids"], json!(["m_new"]));
        let pj = latest_profile_json(&conn, "c1");
        let changes = pj["changes"].as_array().unwrap();
        assert!(!changes.iter().any(|c| c["kind"].as_str() == Some("superseded")), "deprecated 同值属于重新激活，不是新增值冲突替代");
        let reactivated = changes.iter()
            .find(|c| c["kind"].as_str() == Some("status_changed") && c["field"].as_str() == Some("traits"))
            .expect("status_changed change");
        assert_eq!(reactivated["old_value"].as_str(), Some("deprecated"));
        assert_eq!(reactivated["new_value"].as_str(), Some("inferred"));
        assert_eq!(reactivated["reason"].as_str(), Some("status_reactivated"));
        assert_eq!(reactivated["evidence_memory_ids"], json!(["m_new"]));
        assert_eq!(reactivated["source_turn_ids"], json!(["t_new", "t_new2"]));
        let old_status: String = conn.query_row(
            "SELECT i.status FROM persona_items i JOIN persona_profiles p ON p.id=i.profile_id WHERE p.character_id='c1' AND p.version=1 AND i.field='traits' AND i.value='温柔'",
            [], |r| r.get(0),
        ).unwrap();
        assert_eq!(old_status, "deprecated", "旧版本历史中的 deprecated 条目必须保留");
        let score: f64 = conn.query_row("SELECT training_score FROM characters WHERE id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(score, 1.0);
    }

    #[tokio::test]
    async fn training_relation_gate_rejects_without_score_or_item_changes() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            set_setting(&conn, "nsfw_global_enabled", "1");
            insert_char(&conn, "c1", "阿甲", Some(25), true, &json!({}), "初识", "习惯");
            conn.execute("UPDATE characters SET training_score=47, relation_score=0 WHERE id='c1'", []).unwrap();
            insert_memory(&conn, "m_ev", "c1", "cognition", "新的训练证据", "observed", 0.7, 1.0, "[\"t_ev\",\"t_ev2\"]");
        }
        {
            let mut conn = db.conn();
            write_profile_items(&mut conn, "c1", &[
                json!({"field":"traits","value":"冷静","value_normalized":"冷静","status":"observed","confidence":0.8,"evidence_ids":["m_ev"],"origin":"observed"}),
            ]);
        }
        // 初识 + 训练分 47 + 强度 2 会触发升至“自发”，但关系门槛不足，必须拒绝。
        let Json(ev) = create_training_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"勇敢","evidence_memory_ids":["m_ev"],"intensity":2.0
        }))).await.unwrap();
        assert_eq!(ev["outcome"].as_str(), Some("rejected"));
        assert_eq!(ev["reason"].as_str(), Some("relation_gate"));
        assert_eq!(ev["relation_stage"].as_str(), Some("初识"));
        assert_eq!(ev["training_stage"].as_str(), Some("习惯"));
        let conn = db.conn();
        let (_pid, version, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(version, 1, "relation_gate 拒绝不得写入新 profile");
        assert_eq!(items.len(), 1);
        assert!(!items.iter().any(|i| i["value"].as_str() == Some("勇敢")));
        let (train_score, train_stage, rel_score, rel_stage): (f64, String, f64, String) = conn.query_row(
            "SELECT training_score, training_stage, relation_score, relation_stage FROM characters WHERE id='c1'",
            [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        ).unwrap();
        assert_eq!(train_score, 47.0);
        assert_eq!(rel_score, 0.0);
        assert_eq!(train_stage, "习惯");
        assert_eq!(rel_stage, "初识");
    }

    #[tokio::test]
    async fn training_target_validation_rejects_mismatch_stale_and_locked() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            set_setting(&conn, "nsfw_global_enabled", "1");
            insert_char(&conn, "c1", "阿甲", Some(25), true, &json!({}), "初识", "未服");
            insert_memory(&conn, "m1", "c1", "cognition", "证据一", "observed", 0.7, 1.0, "[\"t1\",\"t1b\"]");
            insert_memory(&conn, "m2", "c1", "cognition", "证据二", "locked", 0.7, 1.0, "[\"t2\"]");
        }
        {
            let mut conn = db.conn();
            write_profile_items(&mut conn, "c1", &[
                json!({"field":"traits","value":"冷静","value_normalized":"冷静","status":"observed","confidence":0.8,"evidence_ids":["m1"],"origin":"observed"}),
                json!({"field":"habits","value":"喝茶","value_normalized":"喝茶","status":"locked","confidence":0.7,"evidence_ids":["m2"],"origin":"seed"}),
            ]);
        }
        let mismatch_target: String = {
            let conn = db.conn();
            let (_pid, _ver, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
            items.iter().find(|i| i["field"].as_str() == Some("traits") && i["value"].as_str() == Some("冷静"))
                .unwrap()["id"].as_str().unwrap().to_string()
        };
        // target_mismatch：目标条目存在，但 field/value 与本次请求不一致。
        let Json(mismatch) = create_training_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"冲动","evidence_memory_ids":["m1"],"intensity":1.0,"target_item_id": mismatch_target
        }))).await.unwrap();
        assert_eq!(mismatch["outcome"].as_str(), Some("rejected"));
        assert_eq!(mismatch["reason"].as_str(), Some("target_mismatch"));
        {
            let conn = db.conn();
            let (_pid, version, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
            assert_eq!(version, 1);
            assert_eq!(items.len(), 2);
            let score: f64 = conn.query_row("SELECT training_score FROM characters WHERE id='c1'", [], |r| r.get(0)).unwrap();
            assert_eq!(score, 0.0);
        }
        // target_stale：目标条目属于旧版本，当前版本已移除该条目。
        let stale_target = mismatch_target;
        {
            let mut conn = db.conn();
            write_profile_items(&mut conn, "c1", &[
                json!({"field":"habits","value":"喝茶","value_normalized":"喝茶","status":"locked","confidence":0.7,"evidence_ids":["m2"],"origin":"seed"}),
            ]);
        }
        let Json(stale) = create_training_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"冷静","evidence_memory_ids":["m1"],"intensity":1.0,"target_item_id": stale_target
        }))).await.unwrap();
        assert_eq!(stale["outcome"].as_str(), Some("rejected"));
        assert_eq!(stale["reason"].as_str(), Some("target_stale"));
        {
            let conn = db.conn();
            let (_pid, version, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
            assert_eq!(version, 2);
            assert_eq!(items.len(), 1);
            let score: f64 = conn.query_row("SELECT training_score FROM characters WHERE id='c1'", [], |r| r.get(0)).unwrap();
            assert_eq!(score, 0.0);
        }
        // target_item_id 指向当前 locked 条目：anchor_locked，不触碰 locked。
        let locked_target: String = {
            let conn = db.conn();
            let (_pid, _ver, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
            items.iter().find(|i| i["status"].as_str() == Some("locked") && i["value"].as_str() == Some("喝茶"))
                .unwrap()["id"].as_str().unwrap().to_string()
        };
        let Json(locked) = create_training_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"habits","value":"喝茶","evidence_memory_ids":["m2"],"intensity":1.0,"target_item_id": locked_target
        }))).await.unwrap();
        assert_eq!(locked["outcome"].as_str(), Some("rejected"));
        assert_eq!(locked["reason"].as_str(), Some("anchor_locked"));
        let conn = db.conn();
        let (_pid, version, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(version, 2);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["status"].as_str(), Some("locked"));
        assert_eq!(items[0]["confidence"].as_f64(), Some(0.7));
        assert_eq!(items[0]["evidence_ids"], json!(["m2"]));
        let score: f64 = conn.query_row("SELECT training_score FROM characters WHERE id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(score, 0.0);
    }

    #[tokio::test]
    async fn training_conflicting_value_never_creates_second_observed() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let mut conn = db.conn();
            insert_char(&conn, "c1", "阿甲", Some(25), true, &json!({}), "初识", "未服");
            insert_memory(&conn, "m_old", "c1", "cognition", "平时冷静", "observed", 0.7, 1.0, "[\"t1\",\"t1b\"]");
            insert_memory(&conn, "m_new", "c1", "cognition", "这次冲动", "observed", 0.7, 1.0, "[\"t2\",\"t2b\"]");
            let items = vec![
                json!({"field":"traits","value":"冷静","value_normalized":"冷静","status":"observed","confidence":0.9,"evidence_ids":["m_old","m_old2"],"origin":"observed"}),
            ];
            write_profile_items(&mut conn, "c1", &items);
        }
        let Json(ev) = create_training_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"冲动","evidence_memory_ids":["m_new"],"intensity":1.0
        }))).await.unwrap();
        assert_eq!(ev["outcome"].as_str(), Some("accepted"));
        // 同值重复训练保持 inferred 且不产生重复条目。
        let Json(ev_again) = create_training_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"冲动","evidence_memory_ids":["m_new"],"intensity":1.0
        }))).await.unwrap();
        assert_eq!(ev_again["outcome"].as_str(), Some("accepted"));
        let conn = db.conn();
        let (_pid, version, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(version, 2, "仅首次新增触发 profile 写入");
        let traits: Vec<&Value> = items.iter().filter(|i| i["field"].as_str() == Some("traits")).collect();
        assert_eq!(traits.len(), 2);
        assert_eq!(traits.iter().filter(|i| i["status"].as_str() == Some("observed")).count(), 1);
        let new_item = traits.iter().find(|i| i["value"].as_str() == Some("冲动")).unwrap();
        assert_eq!(new_item["status"].as_str(), Some("inferred"));
        assert_eq!(new_item["origin"].as_str(), Some("trained"));
        assert_eq!(new_item["evidence_ids"], json!(["m_new"]));
        let pj = latest_profile_json(&conn, "c1");
        let changes = pj["changes"].as_array().unwrap();
        let added = changes.iter().find(|c| c["kind"].as_str() == Some("added") && c["new_value"].as_str() == Some("冲动")).expect("added change");
        assert_eq!(added["field"].as_str(), Some("traits"));
    }

    #[test]
    fn refresh_stages_and_memory_decay_respect_stage_and_exemption_rules() {
        let db = TempDb::new();
        let conn = db.conn();
        set_setting(&conn, "nsfw_global_enabled", "1");
        insert_char(&conn, "c1", "甲", Some(25), true, &json!({}), "初识", "习惯");
        conn.execute("UPDATE characters SET relation_score=85, training_score=48 WHERE id='c1'", []).unwrap();
        let stages = refresh_stages(&conn, "c1").unwrap();
        assert_eq!(stages, ("依赖".to_string(), "自发".to_string()));
        let (rel, train): (String, String) = conn.query_row("SELECT relation_stage, training_stage FROM characters WHERE id='c1'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((rel.as_str(), train.as_str()), ("依赖", "自发"));

        insert_char(&conn, "c2", "乙", Some(25), false, &json!({}), "初识", "试探");
        conn.execute("UPDATE characters SET relation_score=20, training_score=100 WHERE id='c2'", []).unwrap();
        let stages2 = refresh_stages(&conn, "c2").unwrap();
        assert_eq!(stages2, ("亲近".to_string(), "试探".to_string()));

        insert_char(&conn, "c3", "丙", Some(25), true, &json!({}), "初识", "习惯");
        conn.execute("UPDATE characters SET relation_score=0, training_score=100 WHERE id='c3'", []).unwrap();
        let stages3 = refresh_stages(&conn, "c3").unwrap();
        assert_eq!(stages3, ("初识".to_string(), "习惯".to_string()));

        insert_char(&conn, "c4", "丁", Some(25), false, &json!({}), "初识", "未服");
        conn.execute("UPDATE characters SET story_days=200 WHERE id='c4'", []).unwrap();
        insert_memory(&conn, "m1", "c4", "experience", "会被衰减", "inferred", 0.5, 0.5, "[]");
        insert_memory(&conn, "m2", "c4", "experience", "锁定不衰减", "locked", 0.5, 0.5, "[]");
        insert_memory(&conn, "m3", "c4", "cognition", "三轮观察豁免", "observed", 0.5, 0.5, r#"["t1","t2","t3"]"#);
        assert_eq!(advance_decay(&conn, "c4").unwrap(), 1);
        let (s1, a1): (f64, Option<String>) = conn.query_row("SELECT strength, archived_at FROM memories WHERE id='m1'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(s1, 0.0);
        assert!(a1.is_some());
        let (s2, a2, d2): (f64, Option<String>, f64) = conn.query_row("SELECT strength, archived_at, decay_story FROM memories WHERE id='m2'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!(s2, 0.5);
        assert!(a2.is_none());
        assert_eq!(d2, 200.0);
        let (s3, a3): (f64, Option<String>) = conn.query_row("SELECT strength, archived_at FROM memories WHERE id='m3'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(s3, 0.5);
        assert!(a3.is_none());

        insert_char(&conn, "c5", "戊", Some(25), false, &json!({}), "初识", "未服");
        on_turn_done(&conn, "c5").unwrap();
        let (score1, active1, date1): (f64, f64, Option<String>) = conn.query_row("SELECT relation_score, active_days, last_active_date FROM characters WHERE id='c5'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!(score1, 0.5);
        assert_eq!(active1, 1.0);
        assert!(date1.is_some());
        on_turn_done(&conn, "c5").unwrap();
        let (score2, active2): (f64, f64) = conn.query_row("SELECT relation_score, active_days FROM characters WHERE id='c5'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(score2, 1.0);
        assert_eq!(active2, 1.0);
    }

    #[test]
    fn decay_uses_real_active_days_before_story_days() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c6", "己", Some(25), false, &json!({}), "初识", "未服");
        // 剧情推进了 200 天，但现实中只活跃了 2 天。
        conn.execute("UPDATE characters SET story_days=200, active_days=2 WHERE id='c6'", []).unwrap();
        insert_memory(&conn, "m6", "c6", "experience", "按现实天数衰减", "observed", 0.5, 0.8, r#"["t1","t2"]"#);
        assert_eq!(advance_decay(&conn, "c6").unwrap(), 0);
        let (s, a): (f64, Option<String>) = conn.query_row("SELECT strength, archived_at FROM memories WHERE id='m6'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        // 若误用剧情天数，强度会直接归零并归档；按现实天数只下降很小一截。
        assert!(s > 0.7, "strength={s}");
        assert!(a.is_none());
    }

    #[test]
    fn decay_speed_matches_the_agreed_schedule() {
        // 从满强度 1.0 衰减到「已淡忘」线 0.25 所需的天数。
        let days = |typ: &str, importance: f64| 0.75 / memory_decay_rate(typ, importance, "observed");
        let exp = days("experience", 0.5);
        assert!((38.0..=47.0).contains(&exp), "普通经历应约 6 周，实际 {exp}");
        let cog = days("cognition", 0.5);
        assert!((54.0..=66.0).contains(&cog), "看法应约 2 个月，实际 {cog}");
        let res = days("resonance", 0.5);
        assert!((68.0..=82.0).contains(&res), "情感共鸣应约 2 个半月，实际 {res}");
        let key = days("experience", 0.9);
        assert!((90.0..=110.0).contains(&key), "重要经历应约 3 个半月，实际 {key}");
        assert_eq!(memory_decay_rate("self", 0.5, "observed"), 0.0, "自我认知不衰减");
    }

    #[test]
    fn ordinary_memory_is_archived_after_about_six_active_days_of_decay() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c8", "辛", Some(25), false, &json!({}), "初识", "未服");
        // 初始强度为满（1.0）；importance 0.5 时每天约衰减 0.0176。
        insert_memory(&conn, "m8", "c8", "experience", "普通经历", "observed", 0.5, 1.0, r#"["t1","t2"]"#);
        // 活跃 40 天：仍在归档线之上。
        conn.execute("UPDATE characters SET active_days=40 WHERE id='c8'", []).unwrap();
        assert_eq!(advance_decay(&conn, "c8").unwrap(), 0);
        let (s, a): (f64, Option<String>) = conn.query_row("SELECT strength, archived_at FROM memories WHERE id='m8'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert!(s > 0.25, "strength={s}");
        assert!(a.is_none());
        // 再活跃 5 天（共 45 天）：已降到归档线以下，被标成「已淡忘」。
        conn.execute("UPDATE characters SET active_days=45 WHERE id='c8'", []).unwrap();
        assert_eq!(advance_decay(&conn, "c8").unwrap(), 1);
        let (s, a): (f64, Option<String>) = conn.query_row("SELECT strength, archived_at FROM memories WHERE id='m8'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert!(s <= 0.25, "strength={s}");
        assert!(a.is_some());
    }

    #[test]
    fn today_uses_beijing_date_not_utc() {
        let expected = (Utc::now() + chrono::Duration::hours(8)).date_naive().to_string();
        assert_eq!(crate::workers::bj_today(), expected);
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c7", "庚", Some(25), false, &json!({}), "初识", "未服");
        on_turn_done(&conn, "c7").unwrap();
        let date: Option<String> = conn.query_row("SELECT last_active_date FROM characters WHERE id='c7'", [], |r| r.get(0)).unwrap();
        assert_eq!(date.as_deref(), Some(expected.as_str()));
    }

    #[tokio::test]
    async fn anchors_only_accept_seed_items_and_rewrite_latest_profile() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            insert_char(&conn, "c1", "阿甲", Some(25), false, &json!({"identity":"学生","traits":["温柔","爱笑"],"anchors":[]}), "初识", "未服");
        }
        {
            let mut conn = db.conn();
            let tx = conn.transaction().unwrap();
            let items = vec![
                json!({"field":"traits","value":"温柔","value_normalized":"温柔","status":"observed","confidence":0.8,"evidence_ids":[],"origin":"seed"}),
                json!({"field":"habits","value":"喝茶","value_normalized":"喝茶","status":"observed","confidence":0.7,"evidence_ids":[],"origin":"observed"}),
            ];
            crate::compat::write_persona_profile(&tx, "c1", &items).unwrap();
            tx.commit().unwrap();
        }
        let Json(anchored) = set_anchor(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"温柔","locked":true
        }))).await.unwrap();
        assert_eq!(anchored["locked"].as_bool(), Some(true));
        assert_eq!(anchored["version"].as_i64(), Some(2));
        assert!(anchored["anchors"].as_array().unwrap().iter().any(|v| v.as_str() == Some("温柔")));
        {
            let conn = db.conn();
            let (_pid, version, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
            assert_eq!(version, 2);
            assert!(items.iter().any(|i| i["field"].as_str() == Some("traits") && i["value"].as_str() == Some("温柔") && i["status"].as_str() == Some("locked")));
            let seed_json: String = conn.query_row("SELECT seed_json FROM characters WHERE id='c1'", [], |r| r.get(0)).unwrap();
            let seed: Value = serde_json::from_str(&seed_json).unwrap();
            assert!(seed["anchors"].as_array().unwrap().iter().any(|v| v.as_str() == Some("温柔")));
        }
        let non_seed = set_anchor(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"habits","value":"喝茶","locked":true
        }))).await.unwrap_err();
        assert_eq!(non_seed.status, StatusCode::UNPROCESSABLE_ENTITY);
        let missing = set_anchor(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"不存在","locked":true
        }))).await.unwrap_err();
        assert_eq!(missing.status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn reset_personality_dedupes_seed_norms_and_records_reset_changes() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let mut conn = db.conn();
            insert_char(&conn, "c1", "阿甲", Some(25), false, &json!({
                "identity": "学生",
                "traits": ["Kind", "kind", "ＫＩＮＤ", "慎重", "谨慎", "爱  笑", "爱 笑"],
                "anchors": ["kind"]
            }), "初识", "未服");
            write_profile_items(&mut conn, "c1", &[
                json!({"field":"traits","value":"冷静","value_normalized":"冷静","status":"observed","confidence":0.8,"evidence_ids":[],"origin":"observed"}),
            ]);
        }
        let Json(view) = reset_personality(State(state.clone()), headers.clone(), AxumPath("c1".into())).await.unwrap();
        assert_eq!(view["persona_reset"].as_bool(), Some(true));
        assert_eq!(view["version"].as_i64(), Some(2));

        let conn = db.conn();
        let (_pid, version, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(version, 2);
        let traits: Vec<&Value> = items.iter().filter(|i| i["field"].as_str() == Some("traits")).collect();
        assert_eq!(traits.len(), 3, "Kind 碰撞组合并、慎重/谨慎同义词合并、多空格合并");
        let kind = traits.iter().find(|i| i["value_normalized"].as_str() == Some("kind")).expect("kind 组条目");
        assert_eq!(kind["value"].as_str(), Some("kind"));
        assert_eq!(kind["status"].as_str(), Some("locked"));
        let cautious = traits.iter().find(|i| i["value_normalized"].as_str() == Some("谨慎")).expect("同义词组条目");
        assert_eq!(cautious["value"].as_str(), Some("慎重"));
        let smile = traits.iter().find(|i| i["value_normalized"].as_str() == Some("爱 笑")).expect("空白折叠组条目");
        assert_eq!(smile["value"].as_str(), Some("爱  笑"));

        let pj = latest_profile_json(&conn, "c1");
        let changes = pj["changes"].as_array().unwrap();
        assert!(!changes.iter().any(|c| {
            c["kind"].as_str() == Some("superseded") || c["reason"].as_str() == Some("conflict_superseded_by_higher_score")
        }), "重置不得被误标为冲突替代");
        let removed = changes.iter().find(|c| c["kind"].as_str() == Some("deprecated") && c["old_value"].as_str() == Some("冷静"))
            .expect("reset removed change");
        assert_eq!(removed["reason"].as_str(), Some("reset_item_removed"));
        let added = changes.iter().find(|c| {
            c["kind"].as_str() == Some("added") && c["field"].as_str() == Some("traits") && c["new_value"].as_str() == Some("kind")
        }).expect("reset added change");
        assert_eq!(added["reason"].as_str(), Some("reset_item_added"));

        // 重置后旧版本历史仍保留。
        let profile_count: i64 = conn.query_row("SELECT COUNT(*) FROM persona_profiles WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(profile_count, 2);
        let old_value: String = conn.query_row(
            "SELECT i.value FROM persona_items i JOIN persona_profiles p ON p.id=i.profile_id WHERE p.character_id='c1' AND p.version=1",
            [], |r| r.get(0),
        ).unwrap();
        assert_eq!(old_value, "冷静");
    }

    #[tokio::test]
    async fn training_multiple_locked_items_allow_same_value_and_reject_only_all_different() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let mut conn = db.conn();
            insert_char(&conn, "c1", "阿甲", Some(25), true, &json!({}), "初识", "未服");
            insert_memory(&conn, "m1", "c1", "cognition", "温柔证据", "observed", 0.7, 1.0, "[\"t1\",\"t1b\"]");
            insert_memory(&conn, "m2", "c1", "cognition", "锁定证据", "locked", 0.7, 1.0, "[\"t2\"]");
            let items = vec![
                json!({"field":"traits","value":"Kind","value_normalized":"kind","status":"locked","confidence":0.7,"evidence_ids":["m2"],"origin":"seed"}),
                json!({"field":"traits","value":"宽容","value_normalized":"宽容","status":"locked","confidence":0.6,"evidence_ids":["m1"],"origin":"seed"}),
            ];
            write_profile_items(&mut conn, "c1", &items);
        }
        // 同字段多个 locked 中存在同值 locked（按统一 norm 命中全角大写写法）：走同值路径接受，不改任何条目。
        let Json(same) = create_training_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"  ＫＩＮＤ  ","evidence_memory_ids":["m1"],"intensity":1.0
        }))).await.unwrap();
        assert_eq!(same["outcome"].as_str(), Some("accepted"));
        {
            let conn = db.conn();
            let (_pid, version, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
            assert_eq!(version, 1, "同值命中不改写条目，不应产生新 profile 版本");
            assert_eq!(items.len(), 2);
            let kind = items.iter().find(|i| i["value_normalized"].as_str() == Some("kind")).unwrap();
            assert_eq!(kind["status"].as_str(), Some("locked"));
            assert_eq!(kind["confidence"].as_f64(), Some(0.7));
            assert_eq!(kind["evidence_ids"], json!(["m2"]));
            let tolerant = items.iter().find(|i| i["value_normalized"].as_str() == Some("宽容")).unwrap();
            assert_eq!(tolerant["status"].as_str(), Some("locked"));
            assert_eq!(tolerant["confidence"].as_f64(), Some(0.6));
            let score: f64 = conn.query_row("SELECT training_score FROM characters WHERE id='c1'", [], |r| r.get(0)).unwrap();
            assert_eq!(score, 1.0);
        }
        // 全部 locked 均为异值：anchor_locked，不新增条目，不推进训练分。
        let Json(diff) = create_training_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"勇敢","evidence_memory_ids":["m1"],"intensity":1.0
        }))).await.unwrap();
        assert_eq!(diff["outcome"].as_str(), Some("rejected"));
        assert_eq!(diff["reason"].as_str(), Some("anchor_locked"));
        let conn = db.conn();
        let (_pid, version, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(version, 1);
        assert_eq!(items.len(), 2);
        assert!(!items.iter().any(|i| i["value"].as_str() == Some("勇敢")));
        let score: f64 = conn.query_row("SELECT training_score FROM characters WHERE id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(score, 1.0);
    }

    #[tokio::test]
    async fn training_normalized_equivalents_match_target_and_existing_item() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let target_id: String;
        {
            let mut conn = db.conn();
            insert_char(&conn, "c1", "阿甲", Some(25), true, &json!({}), "初识", "未服");
            insert_memory(&conn, "m1", "c1", "cognition", "证据", "observed", 0.7, 1.0, "[\"t1\",\"t1b\"]");
            write_profile_items(&mut conn, "c1", &[
                json!({"field":"traits","value":"Kind","value_normalized":"kind","status":"observed","confidence":0.8,"evidence_ids":["m1"],"origin":"observed"}),
                json!({"field":"traits","value":"慎重","value_normalized":"谨慎","status":"observed","confidence":0.8,"evidence_ids":["m1"],"origin":"observed"}),
            ]);
            let (_pid, _ver, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
            target_id = items.iter().find(|i| i["value_normalized"].as_str() == Some("kind")).unwrap()["id"].as_str().unwrap().to_string();
        }
        let Json(matched) = create_training_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"  ＫＩＮＤ  ","evidence_memory_ids":["m1"],"intensity":1.0,"target_item_id": target_id
        }))).await.unwrap();
        assert_eq!(matched["outcome"].as_str(), Some("accepted"), "target 校验按统一 norm 命中，不应 target_mismatch");
        let Json(synonym) = create_training_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"慎重","evidence_memory_ids":["m1"],"intensity":1.0
        }))).await.unwrap();
        assert_eq!(synonym["outcome"].as_str(), Some("accepted"), "已有条目按同义词最终 norm 命中");
        let conn = db.conn();
        let (_pid, version, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(version, 1, "同值命中不改写条目、不产生新版本");
        assert_eq!(items.len(), 2);
        let score: f64 = conn.query_row("SELECT training_score FROM characters WHERE id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(score, 2.0);
    }

    #[tokio::test]
    async fn legacy_stored_norm_training_matches_target_locked_and_reactivates_deprecated() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let target_kind: String;
        {
            let conn = db.conn();
            insert_char(&conn, "c1", "阿甲", Some(25), true, &json!({}), "初识", "未服");
            // observed 记忆满足触发器：>=2 个不同 source_turns、confidence >= 0.8。
            insert_memory(&conn, "m1", "c1", "cognition", "旧库证据一", "observed", 0.7, 1.0, "[\"t1\",\"t1b\"]");
            insert_memory(&conn, "m2", "c1", "cognition", "锁定证据", "locked", 0.7, 1.0, "[\"t2\"]");
            insert_legacy_growth_profile(&conn, "c1", "per_legacy_growth", 1);
            // 模拟旧版写入：value_normalized 只有旧写法（无 NFKC/大小写/同义词统一）。
            insert_legacy_growth_item(&conn, "c1", "per_legacy_growth", "pet_target_kind", "traits", "Kind", "Kind", "observed", 0.8, "[\"m1\"]", "observed");
            insert_legacy_growth_item(&conn, "c1", "per_legacy_growth", "pet_locked_cautious", "values", "慎重", "慎重", "locked", 0.7, "[\"m2\"]", "seed");
            insert_legacy_growth_item(&conn, "c1", "per_legacy_growth", "pet_deprecated_cautious", "habits", "慎重", "慎重", "deprecated", 0.5, "[\"m1\"]", "observed");
        }
        {
            let conn = db.conn();
            let (_pid, _ver, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
            target_kind = items.iter().find(|i| i["field"].as_str() == Some("traits") && i["value"].as_str() == Some("Kind")).unwrap()["id"].as_str().unwrap().to_string();
        }

        // target 校验：旧库 stored "Kind" 与请求 "  ＫＩＮＤ  " 有效 norm 相同，不得 target_mismatch。
        let Json(matched) = create_training_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"  ＫＩＮＤ  ","evidence_memory_ids":["m1"],"intensity":1.0,"target_item_id": target_kind
        }))).await.unwrap();
        assert_eq!(matched["outcome"].as_str(), Some("accepted"), "旧库等价写法 target 校验应按有效 norm 命中");

        // locked 同值：旧库 locked "慎重" 与新值 "谨慎" 有效 norm 相同，放行且不改 locked。
        let Json(locked_same) = create_training_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"values","value":"谨慎","evidence_memory_ids":["m2"],"intensity":1.0
        }))).await.unwrap();
        assert_eq!(locked_same["outcome"].as_str(), Some("accepted"), "旧库等价写法应命中同值 locked 并放行");

        // 全部 locked 均为异值：仍拒绝 anchor_locked。
        let Json(locked_diff) = create_training_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"values","value":"勇敢","evidence_memory_ids":["m2"],"intensity":1.0
        }))).await.unwrap();
        assert_eq!(locked_diff["outcome"].as_str(), Some("rejected"));
        assert_eq!(locked_diff["reason"].as_str(), Some("anchor_locked"));

        // deprecated 重激活：旧库 stored "慎重" 与新 norm "谨慎" 不同，原地替换为新值/新 norm 并写入新版本。
        let Json(reactivated) = create_training_event(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"habits","value":"谨慎","evidence_memory_ids":["m1"],"intensity":1.0
        }))).await.unwrap();
        assert_eq!(reactivated["outcome"].as_str(), Some("accepted"));

        let conn = db.conn();
        let (_pid, version, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(version, 2, "同值活跃/locked 命中不写版本；deprecated 重激活写新版本");
        assert_eq!(items.len(), 3, "不得生成重复条目，也不得因 UNIQUE 冲突失败");

        let kind = items.iter().find(|i| i["field"].as_str() == Some("traits")).unwrap();
        assert_eq!(kind["value"].as_str(), Some("Kind"));
        assert_eq!(crate::compat::effective_persona_norm(kind), "kind");
        assert_eq!(kind["status"].as_str(), Some("observed"));

        let locked = items.iter().find(|i| i["field"].as_str() == Some("values")).unwrap();
        assert_eq!(locked["status"].as_str(), Some("locked"));
        assert_eq!(locked["value"].as_str(), Some("慎重"));
        assert_eq!(locked["value_normalized"].as_str(), Some("慎重"), "locked stored norm 只读，保持旧库原样");
        assert_eq!(locked["confidence"].as_f64(), Some(0.7));
        assert_eq!(locked["evidence_ids"], json!(["m2"]));

        let habits: Vec<&Value> = items.iter().filter(|i| i["field"].as_str() == Some("habits")).collect();
        assert_eq!(habits.len(), 1, "deprecated 同值重激活应原地替换，不产生重复");
        assert_eq!(habits[0]["value"].as_str(), Some("谨慎"));
        assert_eq!(habits[0]["value_normalized"].as_str(), Some("谨慎"), "重激活条目写入新 norm");
        assert_eq!(habits[0]["status"].as_str(), Some("inferred"));
        assert_eq!(habits[0]["origin"].as_str(), Some("trained"));
        assert_eq!(habits[0]["evidence_ids"], json!(["m1"]));

        let pj = latest_profile_json(&conn, "c1");
        let changes = pj["changes"].as_array().unwrap();
        assert!(!changes.iter().any(|c| c["kind"].as_str() == Some("superseded")), "同值重激活不得误标冲突替代");
        assert!(!changes.iter().any(|c| c["reason"].as_str() == Some("conflict_superseded_by_higher_score")));
        assert!(!changes.iter().any(|c| c["kind"].as_str() == Some("added") && c["field"].as_str() == Some("habits")), "同值重激活不得显示为新增");
        let reactivated_change = changes.iter()
            .find(|c| c["kind"].as_str() == Some("status_changed") && c["field"].as_str() == Some("habits"))
            .expect("status_changed for deprecated reactivation");
        assert_eq!(reactivated_change["old_value"].as_str(), Some("deprecated"));
        assert_eq!(reactivated_change["new_value"].as_str(), Some("inferred"));
        assert_eq!(reactivated_change["reason"].as_str(), Some("status_reactivated"));
        assert_eq!(reactivated_change["evidence_memory_ids"], json!(["m1"]));

        // 旧版本历史保留。
        let old_status: String = conn.query_row(
            "SELECT i.status FROM persona_items i JOIN persona_profiles p ON p.id=i.profile_id WHERE p.character_id='c1' AND p.version=1 AND i.field='habits' AND i.value='慎重'",
            [], |r| r.get(0),
        ).unwrap();
        assert_eq!(old_status, "deprecated");
        let old_count: i64 = conn.query_row("SELECT COUNT(*) FROM persona_items WHERE profile_id='per_legacy_growth'", [], |r| r.get(0)).unwrap();
        assert_eq!(old_count, 3);
    }

    #[tokio::test]
    async fn legacy_stored_norm_set_anchor_matches_and_dedupes_with_ui_value() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            insert_char(&conn, "c1", "阿甲", Some(25), false,
                &json!({"identity":"学生","traits":["慎重","Kind"],"anchors":["慎重"]}), "初识", "未服");
            insert_legacy_growth_profile(&conn, "c1", "per_legacy_anchor", 1);
            insert_legacy_growth_item(&conn, "c1", "per_legacy_anchor", "pet_seed_cautious", "traits", "慎重", "慎重", "observed", 0.8, "[]", "seed");
            insert_legacy_growth_item(&conn, "c1", "per_legacy_anchor", "pet_seed_kind", "traits", "Kind", "Kind", "observed", 0.8, "[]", "seed");
        }

        // 旧库 stored "慎重" 与新输入 "谨慎" 有效 norm 相同：按有效 norm 匹配并锁住，anchors 去重。
        let Json(anchored) = set_anchor(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"谨慎","locked":true
        }))).await.unwrap();
        assert_eq!(anchored["version"].as_i64(), Some(2));
        assert_eq!(anchored["anchors"], json!(["谨慎"]), "旧 anchors 中的 慎重 与 UI 输入 谨慎 norm 等价，去重后保留 UI 原值");
        {
            let conn = db.conn();
            let (_pid, version, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
            assert_eq!(version, 2);
            assert_eq!(items.len(), 2, "不得产生重复条目");
            let cautious = items.iter().find(|i| crate::compat::effective_persona_norm(i) == "谨慎").unwrap();
            assert_eq!(cautious["status"].as_str(), Some("locked"));
            assert_eq!(cautious["value"].as_str(), Some("慎重"));
            assert_eq!(cautious["value_normalized"].as_str(), Some("慎重"), "locked stored norm 保持旧库原样");
            let kind = items.iter().find(|i| crate::compat::effective_persona_norm(i) == "kind").unwrap();
            assert_eq!(kind["value_normalized"].as_str(), Some("kind"), "非 locked 旧行写入时规范化为有效 norm");
            let pj = latest_profile_json(&conn, "c1");
            let changes = pj["changes"].as_array().unwrap();
            assert!(!changes.iter().any(|c| matches!(c["kind"].as_str(), Some("added" | "deprecated" | "superseded"))));
            assert!(!changes.iter().any(|c| c["reason"].as_str() == Some("conflict_superseded_by_higher_score")));
        }

        // 旧库 stored "Kind" 与新输入 "ＫＩＮＤ" 有效 norm 相同：按有效 norm 匹配，保留 UI 原值进 anchors。
        let Json(kind_anchored) = set_anchor(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"ＫＩＮＤ","locked":true
        }))).await.unwrap();
        assert_eq!(kind_anchored["version"].as_i64(), Some(3));
        assert_eq!(kind_anchored["anchors"], json!(["谨慎", "ＫＩＮＤ"]));
        {
            let conn = db.conn();
            let (_pid, _v, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
            let kind = items.iter().find(|i| crate::compat::effective_persona_norm(i) == "kind").unwrap();
            assert_eq!(kind["status"].as_str(), Some("locked"));
            assert_eq!(kind["value"].as_str(), Some("Kind"));
            assert_eq!(items.len(), 2);
        }

        // 再次用 "kind" 设置锚点：anchors 中 norm 等价的旧写法被替换，不重复。
        let Json(kind_again) = set_anchor(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"kind","locked":true
        }))).await.unwrap();
        assert_eq!(kind_again["version"].as_i64(), Some(4));
        assert_eq!(kind_again["anchors"], json!(["谨慎", "kind"]), "保留最后一次 UI 原值，且同 norm 不重复");
        {
            let conn = db.conn();
            let (_pid, _v, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
            assert_eq!(items.len(), 2, "解锁/重锁路径不得重复或触发 UNIQUE 冲突");
            assert_eq!(items.iter().filter(|i| crate::compat::effective_persona_norm(i) == "谨慎").count(), 1);
            assert_eq!(items.iter().filter(|i| crate::compat::effective_persona_norm(i) == "kind").count(), 1);
            let pj = latest_profile_json(&conn, "c1");
            let changes = pj["changes"].as_array().unwrap();
            assert!(!changes.iter().any(|c| matches!(c["kind"].as_str(), Some("added" | "deprecated" | "superseded"))));
            assert!(!changes.iter().any(|c| c["reason"].as_str() == Some("conflict_superseded_by_higher_score")));
        }

        // 解锁：原 locked 旧行变为非 locked 后，写入时 stored norm 规范化为有效 norm，UNIQUE 安全。
        let Json(unlocked) = set_anchor(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"谨慎","locked":false
        }))).await.unwrap();
        assert_eq!(unlocked["version"].as_i64(), Some(5));
        assert_eq!(unlocked["anchors"], json!(["kind"]));
        let conn = db.conn();
        let (_pid, _v, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(items.len(), 2, "解锁后仍无重复条目");
        let cautious = items.iter().find(|i| crate::compat::effective_persona_norm(i) == "谨慎").unwrap();
        assert_eq!(cautious["status"].as_str(), Some("observed"));
        assert_eq!(cautious["value"].as_str(), Some("慎重"));
        assert_eq!(cautious["value_normalized"].as_str(), Some("谨慎"), "非 locked 后 stored norm 迁移为有效 norm");
        let kind = items.iter().find(|i| crate::compat::effective_persona_norm(i) == "kind").unwrap();
        assert_eq!(kind["status"].as_str(), Some("locked"));
        assert_eq!(kind["value_normalized"].as_str(), Some("kind"));
        let pj = latest_profile_json(&conn, "c1");
        let changes = pj["changes"].as_array().unwrap();
        assert!(!changes.iter().any(|c| matches!(c["kind"].as_str(), Some("added" | "deprecated" | "superseded"))));
        assert!(!changes.iter().any(|c| c["reason"].as_str() == Some("conflict_superseded_by_higher_score")));
    }

    #[tokio::test]
    async fn mixed_seed_and_non_seed_equivalent_anchor_items_lock_unlock_seed_and_dedupe() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            // 先插入角色与 legacy profile，满足 memories.character_id -> characters(id) 外键。
            insert_char(&conn, "c1", "阿甲", Some(25), false,
                &json!({"identity":"学生","traits":["慎重"],"anchors":["慎重"]}), "初识", "未服");
            insert_legacy_growth_profile(&conn, "c1", "per_mixed_lock", 1);
            // observed 记忆夹具满足触发器：>=2 个不同 source_turns、confidence >= 0.8。
            insert_memory(&conn, "m_obs1", "c1", "cognition", "她一向谨慎", "observed", 0.7, 1.0, r#"["t1","t1b"]"#);
            // 旧库同字段同组并存：seed/locked「慎重」+ 非 seed/observed「谨慎」（有效 norm 等价）。
            insert_legacy_growth_item(&conn, "c1", "per_mixed_lock", "pet_lock_seed", "traits", "慎重", "慎重", "locked", 0.95, r#"["m_obs1"]"#, "seed");
            insert_legacy_growth_item(&conn, "c1", "per_mixed_lock", "pet_lock_obs", "traits", "谨慎", "谨慎", "observed", 0.8, r#"["m_obs1"]"#, "observed");

            insert_char(&conn, "c2", "阿乙", Some(25), false,
                &json!({"identity":"学生","traits":["慎重"],"anchors":["慎重"]}), "初识", "未服");
            insert_legacy_growth_profile(&conn, "c2", "per_mixed_unlock", 1);
            insert_memory(&conn, "m_obs2", "c2", "cognition", "她一向谨慎", "observed", 0.7, 1.0, r#"["t2","t2b"]"#);
            insert_legacy_growth_item(&conn, "c2", "per_mixed_unlock", "pet_unlock_seed", "traits", "慎重", "慎重", "locked", 0.95, r#"["m_obs2"]"#, "seed");
            insert_legacy_growth_item(&conn, "c2", "per_mixed_unlock", "pet_unlock_obs", "traits", "谨慎", "谨慎", "observed", 0.8, r#"["m_obs2"]"#, "observed");
        }

        // 加锁路径：按 UI 原值 "谨慎" 命中同组 seed/non-seed，不得因等价非 seed 副本报 400。
        let Json(anchored) = set_anchor(State(state.clone()), headers.clone(), AxumPath("c1".into()), Json(json!({
            "field":"traits","value":"谨慎","locked":true
        }))).await.unwrap();
        assert_eq!(anchored["locked"].as_bool(), Some(true));
        assert_eq!(anchored["version"].as_i64(), Some(2));
        assert_eq!(anchored["anchors"], json!(["谨慎"]), "旧 anchors 等价写法去重后写入本次 UI 原值");
        {
            let conn = db.conn();
            let (_pid, version, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
            assert_eq!(version, 2);
            assert_eq!(items.len(), 1, "等价非 seed 副本写入时被去重");
            let cautious = items.iter().find(|i| crate::compat::effective_persona_norm(i) == "谨慎").unwrap();
            assert_eq!(cautious["status"].as_str(), Some("locked"));
            assert_eq!(cautious["origin"].as_str(), Some("seed"));
            assert_eq!(cautious["value"].as_str(), Some("慎重"));
            assert_eq!(cautious["value_normalized"].as_str(), Some("慎重"), "locked stored norm 保持旧库原样");
            let pj = latest_profile_json(&conn, "c1");
            let changes = pj["changes"].as_array().unwrap();
            assert!(!changes.iter().any(|c| matches!(c["kind"].as_str(), Some("added" | "deprecated" | "superseded"))));
            assert!(!changes.iter().any(|c| c["reason"].as_str() == Some("conflict_superseded_by_higher_score")));
        }

        // 解锁路径：同组命中只解锁 seed 条目，等价非 seed 副本被忽略并在写入时去重。
        let Json(unlocked) = set_anchor(State(state.clone()), headers.clone(), AxumPath("c2".into()), Json(json!({
            "field":"traits","value":"谨慎","locked":false
        }))).await.unwrap();
        assert_eq!(unlocked["locked"].as_bool(), Some(false));
        assert_eq!(unlocked["version"].as_i64(), Some(2));
        assert_eq!(unlocked["anchors"], json!([]), "解锁移除了 norm 等价的旧 anchor");
        {
            let conn = db.conn();
            let (_pid, version, items) = crate::compat::latest_persona_items(&conn, "c2").unwrap();
            assert_eq!(version, 2);
            assert_eq!(items.len(), 1, "等价非 seed 副本写入时被去重");
            let cautious = items.iter().find(|i| crate::compat::effective_persona_norm(i) == "谨慎").unwrap();
            assert_eq!(cautious["status"].as_str(), Some("observed"), "seed 锚点解锁为 observed");
            assert_eq!(cautious["origin"].as_str(), Some("seed"));
            assert_eq!(cautious["value"].as_str(), Some("慎重"));
            assert_eq!(cautious["value_normalized"].as_str(), Some("谨慎"), "解锁后非 locked 行写入时规范化为有效 norm");
            assert_eq!(cautious["confidence"].as_f64(), Some(0.95), "保留 seed 条目而非等价非 seed 副本");
            let pj = latest_profile_json(&conn, "c2");
            let changes = pj["changes"].as_array().unwrap();
            assert!(!changes.iter().any(|c| matches!(c["kind"].as_str(), Some("added" | "deprecated" | "superseded"))));
            assert!(!changes.iter().any(|c| c["reason"].as_str() == Some("conflict_superseded_by_higher_score")));
        }
    }

    // ===== 第9项：旧人格淡出与复核 =====

    fn stale_cfg() -> PersonaStaleConfig {
        PersonaStaleConfig { grace_days: 14.0, step_days: 7.0, step: 0.05, archive_conf: 0.25, review_interval_s: 86400.0 }
    }

    fn insert_evidence_memory_at(conn: &Connection, id: &str, cid: &str, status: &str, created_at: &str) {
        // 触发器禁止新记忆直接 insert 为 deprecated；先按 inferred 插入，再立即归档。
        let insert_status = if status == "deprecated" { "inferred" } else { status };
        conn.execute(
            "INSERT INTO memories(id,character_id,type,content,keywords,aliases,evidence,confidence,status,importance,source_turns,strength,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            params![id, cid, "cognition", format!("证据内容-{id}"), r#"["依据","记忆"]"#, "[]", "原话",
                if status == "observed" { 0.85 } else { 0.7 }, insert_status, 0.5, r#"["t_a","t_b"]"#, 1.0, created_at, created_at],
        ).unwrap();
        if status == "deprecated" {
            conn.execute(
                "UPDATE memories SET status='deprecated' WHERE id=? AND character_id=?",
                params![id, cid],
            ).unwrap();
        }
    }

    fn utc_of(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn stale_review_decays_inferred_items_by_elapsed_steps_and_archives_low_confidence() {
        let db = TempDb::new();
        let mut conn = db.conn();
        insert_char(&conn, "c1", "甲", Some(25), false, &json!({}), "初识", "未服");
        // 有效证据记忆 created_at = 2026-02-01；评审时间 2026-03-01 → elapsed 28 天。
        insert_evidence_memory_at(&conn, "m_old", "c1", "inferred", "2026-02-01T00:00:00.000Z");
        let now = utc_of("2026-03-01T00:00:00.000Z");
        let items = vec![
            json!({"field":"traits","value":"温柔","value_normalized":"温柔","status":"inferred","confidence":0.5,"evidence_ids":["m_old"],"origin":"observed"}),
            json!({"field":"values","value":"犹豫","value_normalized":"犹豫","status":"inferred","confidence":0.3,"evidence_ids":["m_old"],"origin":"observed"}),
        ];
        write_profile_items(&mut conn, "c1", &items);
        // grace=14, step_days=7：elapsed 28 天 → desired = 1 + floor((28-14)/7) = 3 步；每步 0.05。
        let out = review_persona_staleness_at(&conn, "c1", now, stale_cfg()).unwrap();
        assert!(out.changed);
        assert_eq!(out.version, 2);
        assert_eq!(out.decayed, 2);
        assert_eq!(out.archived, 1);
        let (_pid, ver, after) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(ver, 2);
        let gentle = after.iter().find(|i| i["field"] == json!("traits")).unwrap();
        assert_eq!(gentle["confidence"].as_f64(), Some(0.35));
        assert_eq!(gentle["status"].as_str(), Some("inferred"));
        assert_eq!(gentle["evidence_ids"], json!(["m_old"]));
        let hesitant = after.iter().find(|i| i["field"] == json!("values")).unwrap();
        assert_eq!(hesitant["confidence"].as_f64(), Some(0.15));
        assert_eq!(hesitant["status"].as_str(), Some("deprecated"), "低于 archive_conf 0.25 归档为 deprecated");
        // 归档条目仍在当前版本（人格页读取不过滤 deprecated）与历史版本中，可查看/回滚。
        let current_deprecated: i64 = conn.query_row("SELECT COUNT(*) FROM persona_items WHERE character_id='c1' AND status='deprecated'", [], |r| r.get(0)).unwrap();
        assert_eq!(current_deprecated, 1);
        let v1_has_hesitant: i64 = conn.query_row(
            "SELECT COUNT(*) FROM persona_items i JOIN persona_profiles p ON p.id=i.profile_id WHERE p.character_id='c1' AND p.version=1 AND i.value='犹豫' AND i.status='inferred'",
            [], |r| r.get(0),
        ).unwrap();
        assert_eq!(v1_has_hesitant, 1, "旧版本保留原 inferred 状态供回滚");
        // changes 记录 reason=stale_evidence / stale_expired，并带 evidence_memory_ids / source_turn_ids。
        let pj = latest_profile_json(&conn, "c1");
        let changes = pj["changes"].as_array().unwrap();
        let stale_updated = changes.iter().find(|c| c["field"] == json!("traits") && c["reason"] == json!("stale_evidence"))
            .expect("应记录 stale_evidence 变更");
        assert_eq!(stale_updated["kind"], json!("updated"));
        assert_eq!(stale_updated["evidence_memory_ids"], json!(["m_old"]));
        assert_eq!(stale_updated["source_turn_ids"], json!(["t_a", "t_b"]));
        let stale_archived = changes.iter().find(|c| c["field"] == json!("values") && c["reason"] == json!("stale_expired"))
            .expect("应记录 stale_expired 变更");
        assert_eq!(stale_archived["kind"], json!("deprecated"));
        assert_eq!(stale_archived["evidence_memory_ids"], json!(["m_old"]));
        assert_eq!(stale_archived["source_turn_ids"], json!(["t_a", "t_b"]));
        // 同一时间重复调用：desired 不变 → 不重复扣、不新建 profile 版本。
        let out2 = review_persona_staleness_at(&conn, "c1", now, stale_cfg()).unwrap();
        assert!(!out2.changed);
        assert_eq!(out2.version, 2);
        assert_eq!(out2.decayed, 0);
        assert_eq!(out2.archived, 0);
        let profile_count: i64 = conn.query_row("SELECT COUNT(*) FROM persona_profiles WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(profile_count, 2, "无变化不新建 profile 版本");
        let (_pid, ver2, after2) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(ver2, 2);
        assert_eq!(after2.iter().find(|i| i["field"] == json!("traits")).unwrap()["confidence"].as_f64(), Some(0.35));
        // 长时间未运行后按 elapsed 总步数补扣：+14 天 → elapsed 42 天 → desired = 1 + floor(28/7) = 5 步；
        // 已应用 3 步 → 新增 2 步 → 0.35 - 0.10 = 0.25（不低于 archive_conf 0.25，仍 inferred）。
        let later = now + Duration::days(14);
        let out3 = review_persona_staleness_at(&conn, "c1", later, stale_cfg()).unwrap();
        assert!(out3.changed);
        assert_eq!(out3.version, 3);
        assert_eq!(out3.decayed, 1, "已 deprecated 的 values 不再参与；traits 补扣 2 步");
        assert_eq!(out3.archived, 0);
        let (_pid, ver3, after3) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(ver3, 3);
        let gentle3 = after3.iter().find(|i| i["field"] == json!("traits")).unwrap();
        assert_eq!(gentle3["confidence"].as_f64(), Some(0.25));
        assert_eq!(gentle3["status"].as_str(), Some("inferred"), "等于 archive_conf 不归档（低于才归档）");
        // 再 7 天 → desired 6 步 → 0.25 - 0.05 = 0.20 < 0.25 → archived。
        let out4 = review_persona_staleness_at(&conn, "c1", later + Duration::days(7), stale_cfg()).unwrap();
        assert!(out4.changed);
        assert_eq!(out4.archived, 1);
        let (_pid, _ver4, after4) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
        let gentle4 = after4.iter().find(|i| i["field"] == json!("traits")).unwrap();
        assert_eq!(gentle4["confidence"].as_f64(), Some(0.20));
        assert_eq!(gentle4["status"].as_str(), Some("deprecated"));
    }

    #[test]
    fn stale_review_protects_locked_observed_seed_and_resets_on_new_evidence() {
        let db = TempDb::new();
        let mut conn = db.conn();
        insert_char(&conn, "c1", "甲", Some(25), false, &json!({}), "初识", "未服");
        insert_evidence_memory_at(&conn, "m_old", "c1", "inferred", "2026-02-01T00:00:00.000Z");
        insert_evidence_memory_at(&conn, "m_new", "c1", "inferred", "2026-02-28T00:00:00.000Z");
        let now = utc_of("2026-03-01T00:00:00.000Z");
        let items = vec![
            json!({"field":"traits","value":"锁定项","value_normalized":"锁定项","status":"locked","confidence":0.3,"evidence_ids":["m_old"],"origin":"observed"}),
            json!({"field":"habits","value":"稳定习惯","value_normalized":"稳定习惯","status":"observed","confidence":0.8,"evidence_ids":["m_old"],"origin":"observed"}),
            json!({"field":"traits","value":"种子项","value_normalized":"种子项","status":"inferred","confidence":0.5,"evidence_ids":["m_old"],"origin":"seed"}),
            json!({"field":"values","value":"旧价值","value_normalized":"旧价值","status":"inferred","confidence":0.7,"evidence_ids":["m_old"],"origin":"observed"}),
        ];
        write_profile_items(&mut conn, "c1", &items);
        let out = review_persona_staleness_at(&conn, "c1", now, stale_cfg()).unwrap();
        assert!(out.changed);
        assert_eq!(out.version, 2);
        assert_eq!(out.decayed, 1, "只降权 inferred 且非 seed 的 values");
        let (_pid, _ver, after) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
        let locked = after.iter().find(|i| i["value"] == json!("锁定项")).unwrap();
        assert_eq!(locked["status"].as_str(), Some("locked"));
        assert_eq!(locked["confidence"].as_f64(), Some(0.3), "locked 永不自动衰减");
        let observed = after.iter().find(|i| i["value"] == json!("稳定习惯")).unwrap();
        assert_eq!(observed["status"].as_str(), Some("observed"));
        assert_eq!(observed["confidence"].as_f64(), Some(0.8), "observed 永不自动衰减");
        let seed = after.iter().find(|i| i["value"] == json!("种子项")).unwrap();
        assert_eq!(seed["status"].as_str(), Some("inferred"));
        assert_eq!(seed["confidence"].as_f64(), Some(0.5), "seed 永不自动衰减/降级");
        let old_val = after.iter().find(|i| i["value"] == json!("旧价值")).unwrap();
        assert_eq!(old_val["confidence"].as_f64(), Some(0.55), "0.7 - 3*0.05 = 0.55");
        assert_eq!(old_val["status"].as_str(), Some("inferred"));
        // 同 now 重复调用不重复扣、不新建版本。
        let out_again = review_persona_staleness_at(&conn, "c1", now, stale_cfg()).unwrap();
        assert!(!out_again.changed);
        assert_eq!(out_again.version, 2);

        // 新证据后不降：为 values 追加 m_new（now 前一天）；最后证据时间前移后重新计 grace。
        let mut refreshed = after.clone();
        for item in refreshed.iter_mut() {
            if item["value"] == json!("旧价值") { item["evidence_ids"] = json!(["m_old", "m_new"]); }
        }
        let v3 = write_profile_items(&mut conn, "c1", &refreshed);
        assert_eq!(v3, 3);
        let out_new = review_persona_staleness_at(&conn, "c1", now, stale_cfg()).unwrap();
        assert!(!out_new.changed, "有新证据后不继续衰减");
        assert_eq!(out_new.version, 3);
        let (_pid, ver, after_new) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(ver, 3);
        assert_eq!(after_new.iter().find(|i| i["value"] == json!("旧价值")).unwrap()["confidence"].as_f64(), Some(0.55));
        // 新证据也变旧（m_new 之后 28 天）后重新按 elapsed 步数补扣：3 步 → 0.55 - 0.15 = 0.40。
        let now_later = utc_of("2026-03-28T00:00:00.000Z");
        let out_later = review_persona_staleness_at(&conn, "c1", now_later, stale_cfg()).unwrap();
        assert!(out_later.changed);
        assert_eq!(out_later.version, 4);
        let (_pid, _ver, after_later) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(after_later.iter().find(|i| i["value"] == json!("旧价值")).unwrap()["confidence"].as_f64(), Some(0.4));
        // 其它受保护条目始终不变。
        assert_eq!(after_later.iter().find(|i| i["value"] == json!("锁定项")).unwrap()["confidence"].as_f64(), Some(0.3));
        assert_eq!(after_later.iter().find(|i| i["value"] == json!("种子项")).unwrap()["confidence"].as_f64(), Some(0.5));
        assert_eq!(after_later.iter().find(|i| i["value"] == json!("稳定习惯")).unwrap()["confidence"].as_f64(), Some(0.8));
    }

    #[test]
    fn stale_review_without_valid_evidence_uses_first_seen_profile_time_and_is_idempotent() {
        let db = TempDb::new();
        let mut conn = db.conn();
        insert_char(&conn, "c1", "甲", Some(25), false, &json!({}), "初识", "未服");
        let items = vec![
            json!({"field":"traits","value":"无证据项","value_normalized":"无证据项","status":"inferred","confidence":0.6,"evidence_ids":["m_missing"],"origin":"observed"}),
        ];
        write_profile_items(&mut conn, "c1", &items);
        let created_at: String = conn.query_row(
            "SELECT created_at FROM persona_profiles WHERE character_id='c1' AND version=1", [], |r| r.get(0)
        ).unwrap();
        let created = utc_of(&created_at);
        // 宽限期内（+10 天 < 14 天）不降。
        let out_early = review_persona_staleness_at(&conn, "c1", created + Duration::days(10), stale_cfg()).unwrap();
        assert!(!out_early.changed);
        assert_eq!(out_early.version, 1);
        // 无有效证据 → 起点取首次出现 profile 的 created_at；达到 grace（+14 天）计第 1 步 → 0.6 - 0.05 = 0.55。
        let out1 = review_persona_staleness_at(&conn, "c1", created + Duration::days(14), stale_cfg()).unwrap();
        assert!(out1.changed);
        assert_eq!(out1.version, 2);
        let (_pid, _ver, after1) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(after1.iter().find(|i| i["value"] == json!("无证据项")).unwrap()["confidence"].as_f64(), Some(0.55));
        // 写新版本后同一时间重复调用不重复扣、不新建版本。
        let out2 = review_persona_staleness_at(&conn, "c1", created + Duration::days(14), stale_cfg()).unwrap();
        assert!(!out2.changed);
        assert_eq!(out2.version, 2);
        // 再过 7 天（+21 天）：desired = 2 步 → 再降 0.05 → 0.50。
        // 若起点被新版本 created_at 刷新则不会降，故这里同时验证首次出现时间起点稳定。
        let out3 = review_persona_staleness_at(&conn, "c1", created + Duration::days(21), stale_cfg()).unwrap();
        assert!(out3.changed);
        assert_eq!(out3.version, 3);
        let (_pid, _ver, after3) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(after3.iter().find(|i| i["value"] == json!("无证据项")).unwrap()["confidence"].as_f64(), Some(0.50));
    }

    #[test]
    fn stale_review_counts_memory_updated_at_as_latest_evidence() {
        let db = TempDb::new();
        let mut conn = db.conn();
        insert_char(&conn, "c1", "甲", Some(25), false, &json!({}), "初识", "未服");
        // created_at 很旧，但记忆 merge 只刷新 updated_at；应按较新者计入，不衰减。
        insert_evidence_memory_at(&conn, "m_old", "c1", "observed", "2026-02-01T00:00:00.000Z");
        conn.execute("UPDATE memories SET updated_at='2026-02-28T00:00:00.000Z' WHERE id='m_old'", []).unwrap();
        let now = utc_of("2026-03-01T00:00:00.000Z");
        let items = vec![
            json!({"field":"traits","value":"温柔","value_normalized":"温柔","status":"inferred","confidence":0.5,"evidence_ids":["m_old"],"origin":"observed"}),
        ];
        write_profile_items(&mut conn, "c1", &items);
        let out = review_persona_staleness_at(&conn, "c1", now, stale_cfg()).unwrap();
        assert!(!out.changed, "created_at 旧但 updated_at 新，不应衰减");
        assert_eq!(out.version, 1);
        let (_pid, _ver, after) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(after[0]["confidence"].as_f64(), Some(0.5));
    }

    #[test]
    fn stale_review_counts_accepted_training_events_by_normalized_value() {
        let db = TempDb::new();
        let mut conn = db.conn();
        insert_char(&conn, "c1", "甲", Some(25), false, &json!({}), "初识", "未服");
        insert_evidence_memory_at(&conn, "m_old", "c1", "inferred", "2026-02-01T00:00:00.000Z");
        let now = utc_of("2026-03-01T00:00:00.000Z");
        let items = vec![
            json!({"field":"values","value":"勇敢","value_normalized":"勇敢","status":"inferred","confidence":0.5,"evidence_ids":["m_old"],"origin":"observed"}),
            json!({"field":"habits","value":"喝茶","value_normalized":"喝茶","status":"inferred","confidence":0.5,"evidence_ids":["m_old"],"origin":"observed"}),
        ];
        write_profile_items(&mut conn, "c1", &items);
        // accepted 的手动/自动训练事件都算证据；target_value 用归一化口径匹配（前后空白不影响）。
        insert_training_event_at(&conn, "tev_manual", "c1", "manual", "instruction", "values", "  勇敢  ", "[\"m_old\"]", "accepted", "2026-02-28T00:00:00.000Z");
        insert_training_event_at(&conn, "tev_auto", "c1", "auto", "detect", "habits", "喝茶", "[\"m_old\"]", "accepted", "2026-02-27T00:00:00.000Z");
        let out = review_persona_staleness_at(&conn, "c1", now, stale_cfg()).unwrap();
        assert!(!out.changed, "同角色同字段同归一化值的 accepted 训练事件应刷新最后证据时间");
        assert_eq!(out.version, 1);
    }

    #[test]
    fn stale_review_decays_with_only_deprecated_missing_evidence_and_old_training_event() {
        let db = TempDb::new();
        let mut conn = db.conn();
        insert_char(&conn, "c1", "甲", Some(25), false, &json!({}), "初识", "未服");
        // deprecated 记忆即使时间很新也不算有效证据；缺失记忆同样忽略。
        insert_evidence_memory_at(&conn, "m_dep", "c1", "deprecated", "2026-02-28T00:00:00.000Z");
        // 旧训练事件不刷新到宽限期内，仍按旧时间衰减。
        insert_training_event_at(&conn, "tev_old", "c1", "manual", "instruction", "values", "勇敢", "[\"m_dep\"]", "accepted", "2026-01-15T00:00:00.000Z");
        let items = vec![
            json!({"field":"values","value":"勇敢","value_normalized":"勇敢","status":"inferred","confidence":0.5,"evidence_ids":["m_dep","m_missing"],"origin":"observed"}),
        ];
        insert_profile_items_at(&conn, "c1", &items, "2026-01-10T00:00:00.000Z");
        let now = utc_of("2026-03-01T00:00:00.000Z");
        let out = review_persona_staleness_at(&conn, "c1", now, stale_cfg()).unwrap();
        assert!(out.changed, "只有 deprecated/缺失证据与旧训练事件时仍应衰减");
        assert_eq!(out.version, 2);
        let (_pid, _ver, after) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
        assert!(after[0]["confidence"].as_f64().unwrap() < 0.5);
    }

    #[test]
    fn stale_review_ignores_rejected_training_events_and_mismatches() {
        let db = TempDb::new();
        let mut conn = db.conn();
        insert_char(&conn, "c1", "甲", Some(25), false, &json!({}), "初识", "未服");
        insert_char(&conn, "c9", "乙", Some(25), false, &json!({}), "初识", "未服");
        insert_evidence_memory_at(&conn, "m_old", "c1", "inferred", "2026-02-01T00:00:00.000Z");
        let now = utc_of("2026-03-01T00:00:00.000Z");
        let items = vec![
            json!({"field":"values","value":"勇敢","value_normalized":"勇敢","status":"inferred","confidence":0.5,"evidence_ids":["m_old"],"origin":"observed"}),
        ];
        write_profile_items(&mut conn, "c1", &items);
        // 同字段同值的 rejected 事件不算新证据。
        insert_training_event_at(&conn, "tev_rej", "c1", "auto", "detect", "values", "勇敢", "[\"m_old\"]", "rejected", "2026-02-28T00:00:00.000Z");
        // accepted 但归一化值不同不匹配。
        insert_training_event_at(&conn, "tev_other", "c1", "manual", "instruction", "values", "犹豫", "[\"m_old\"]", "accepted", "2026-02-28T00:00:00.000Z");
        // 同字段同值但跨角色的 accepted 事件不匹配。
        insert_training_event_at(&conn, "tev_other_char", "c9", "manual", "instruction", "values", "勇敢", "[\"m_old\"]", "accepted", "2026-02-28T00:00:00.000Z");
        let out = review_persona_staleness_at(&conn, "c1", now, stale_cfg()).unwrap();
        assert!(out.changed, "rejected/不同归一化值/跨角色的训练事件都不应算新证据");
        assert_eq!(out.version, 2);
        assert_eq!(out.decayed, 1);
        let (_pid, _ver, after) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(after[0]["confidence"].as_f64(), Some(0.35), "2026-02-01 到 2026-03-01 共 28 天 → 3 步 → 0.5-0.15");
    }

    // ===== B-2：自动调教识别 =====

    fn setup_auto_training_db() -> TempDb {
        let db = TempDb::new();
        let conn = db.conn();
        set_setting(&conn, "nsfw_global_enabled", "1");
        insert_char(&conn, "c1", "阿甲", Some(25), true, &json!({"identity":"学生","traits":["温柔"]}), "初识", "未服");
        insert_char(&conn, "c9", "阿乙", Some(25), true, &json!({"identity":"学生"}), "初识", "未服");
        conn.execute("INSERT INTO chats(id,character_id,title) VALUES('chat1','c1','测试会话')", []).unwrap();
        conn.execute("INSERT INTO turns(id,character_id,chat_id,seq,status,training_mode) VALUES('t1','c1','chat1',1,'done',1)", []).unwrap();
        conn.execute("INSERT INTO turns(id,character_id,chat_id,seq,status,training_mode) VALUES('t2','c1','chat1',2,'done',0)", []).unwrap();
        conn.execute("INSERT INTO messages(id,chat_id,character_id,role,content,turn_id) VALUES('msg1','chat1','c1','user','请叫我主人','t1')", []).unwrap();
        conn.execute("INSERT INTO messages(id,chat_id,character_id,role,content,turn_id) VALUES('msg2','chat1','c1','assistant','好的，主人','t1')", []).unwrap();
        insert_memory(&conn, "m1", "c1", "cognition", "她接受了称呼", "inferred", 0.6, 1.0, "[\"t1\"]");
        insert_memory(&conn, "m2", "c1", "cognition", "她相信会变好", "inferred", 0.6, 1.0, "[\"t2\"]");
        conn.execute("UPDATE memories SET perspective='belief' WHERE id='m2'", []).unwrap();
        insert_memory(&conn, "m_other", "c9", "cognition", "别的角色记忆", "inferred", 0.6, 1.0, "[]");
        insert_memory(&conn, "m_dep", "c1", "cognition", "已废弃记忆", "inferred", 0.6, 1.0, "[]");
        conn.execute("UPDATE memories SET status='deprecated' WHERE id='m_dep'", []).unwrap();
        db
    }

    #[test]
    fn auto_training_enabled_defaults_true() {
        assert!(auto_training_enabled_from(None), "AUTO_TRAINING_ENABLED 缺省必须为 true");
        for v in ["1", "true", "TRUE", "yes", "on", " on "] {
            assert!(auto_training_enabled_from(Some(v)), "应识别为开启: {v}");
        }
        for v in ["0", "false", "no", "off", ""] {
            assert!(!auto_training_enabled_from(Some(v)), "应识别为关闭: {v}");
        }
    }

    #[test]
    fn parse_detect_events_handles_valid_invalid_fenced_defaults_and_limit() {
        let allowed: Vec<String> = ["m1", "m2", "m3"].iter().map(|s| s.to_string()).collect();
        let body = json!({"events": [
            // 合法项：value 去空白、证据过滤+去重、数值 clamp、最多 8 个证据 id。
            {"field":"traits","value":"  勇敢  ","evidence_memory_ids":["m2","ghost","m2","m1"],"confidence":1.5,"intensity":0.1},
            {"field":"bad_field","value":"x","evidence_memory_ids":["m1"]},
            {"field":"values","value":"   ","evidence_memory_ids":["m1"]},
            {"field":"habits","value":"喝茶","evidence_memory_ids":["ghost"]}
        ]});
        let parsed = parse_detect_events(&body.to_string(), &allowed, DETECT_MAX_EVENTS);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0]["field"], json!("traits"));
        assert_eq!(parsed[0]["value"], json!("勇敢"));
        assert_eq!(parsed[0]["evidence_memory_ids"], json!(["m2", "m1"]));
        assert_eq!(parsed[0]["confidence"].as_f64(), Some(1.0));
        assert_eq!(parsed[0]["intensity"].as_f64(), Some(0.5));

        // fenced JSON（含 ```json 与无语言标识两种）都能解析。
        let one_event = json!({"events":[{"field":"traits","value":"冷静","evidence_memory_ids":["m1"]}]}).to_string();
        assert_eq!(parse_detect_events(&format!("```json\n{one_event}\n```"), &allowed, 3).len(), 1);
        assert_eq!(parse_detect_events(&format!("```\n{one_event}\n```"), &allowed, 3).len(), 1);
        // 旧 parse_events 也接受顶层事件数组。
        let top_array = json!([{"field":"values","value":"守约","evidence_memory_ids":["m1"]}]).to_string();
        assert_eq!(parse_detect_events(&top_array, &allowed, 3).len(), 1);
        // 非法 JSON / 结构不符静默返回空。
        assert!(parse_detect_events("not json", &allowed, 3).is_empty());
        assert!(parse_detect_events(r#"{"events":{}}"#, &allowed, 3).is_empty());
        assert!(parse_detect_events(r#"{"items":[]}"#, &allowed, 3).is_empty());

        // 缺省/布尔/越界 confidence 与 intensity：与旧 Python 默认和 clamp 一致。
        let defaults = r#"{"events":[
            {"field":"goals","value":"学画画","evidence_memory_ids":["m1"]},
            {"field":"goals","value":"晨跑","evidence_memory_ids":["m1"],"confidence":true,"intensity":false},
            {"field":"goals","value":"读书","evidence_memory_ids":["m1"],"confidence":-2,"intensity":99}
        ]}"#;
        let parsed_defaults = parse_detect_events(defaults, &allowed, 3);
        assert_eq!(parsed_defaults.len(), 3);
        assert_eq!(parsed_defaults[0]["confidence"].as_f64(), Some(0.8));
        assert_eq!(parsed_defaults[0]["intensity"].as_f64(), Some(1.0));
        assert_eq!(parsed_defaults[1]["confidence"].as_f64(), Some(0.8));
        assert_eq!(parsed_defaults[1]["intensity"].as_f64(), Some(1.0));
        assert_eq!(parsed_defaults[2]["confidence"].as_f64(), Some(0.0));
        assert_eq!(parsed_defaults[2]["intensity"].as_f64(), Some(3.0));

        // 最多取原始列表前 3 项（不是取前 3 个有效项）。
        let many = json!({"events": (0..4).map(|i| json!({
            "field":"goals","value":format!("目标{i}"),"evidence_memory_ids":["m1"]
        })).collect::<Vec<_>>()});
        let limited = parse_detect_events(&many.to_string(), &allowed, DETECT_MAX_EVENTS);
        assert_eq!(limited.len(), 3);
        let values: Vec<&str> = limited.iter().filter_map(|e| e["value"].as_str()).collect();
        assert_eq!(values, vec!["目标0", "目标1", "目标2"]);

        // evidence id 最多保留前 8 个且 value 截断到 200 字符。
        let many_ids: Vec<String> = (0..12).map(|i| format!("id{i}")).collect();
        let allowed_many: Vec<String> = many_ids.clone();
        let long_value = "长".repeat(230);
        let capped = json!({"events":[{
            "field":"traits","value":long_value,"evidence_memory_ids":many_ids
        }]});
        let parsed_capped = parse_detect_events(&capped.to_string(), &allowed_many, 3);
        assert_eq!(parsed_capped.len(), 1);
        assert_eq!(parsed_capped[0]["evidence_memory_ids"].as_array().unwrap().len(), 8);
        assert_eq!(parsed_capped[0]["value"].as_str().unwrap().chars().count(), 200);
    }

    #[test]
    fn prepare_auto_training_detection_enforces_trigger_conditions() {
        let db = setup_auto_training_db();
        let conn = db.conn();
        let t1 = vec!["t1".to_string()];
        let both_turns = vec!["t1".to_string(), "t2".to_string()];
        let mems = vec!["m1".to_string(), "m2".to_string(), "m_other".to_string(), "m_dep".to_string(), "ghost".to_string()];

        let (memories, dialogue) = prepare_auto_training_detection(&db.path, "c1", &t1, &mems, true)
            .expect("seed、NSFW、training_mode 与 accepted 记忆都满足时应触发");
        let ids: Vec<&str> = memories.iter().filter_map(|m| m["id"].as_str()).collect();
        assert_eq!(ids, vec!["m1", "m2"], "只保留该角色未 deprecated 的记忆");
        assert_eq!(memories[1]["perspective"], json!("belief"));
        assert!(dialogue.contains("[回合 t1]"));
        assert!(dialogue.contains("user: 请叫我主人"));
        assert!(dialogue.contains("assistant: 好的，主人"));

        // 开关关闭。
        assert!(prepare_auto_training_detection(&db.path, "c1", &t1, &mems, false).is_none());
        // memory_ids（accepted）为空。
        assert!(prepare_auto_training_detection(&db.path, "c1", &t1, &[], true).is_none());
        // 角色 seed 为空或 "{}"。
        conn.execute("UPDATE characters SET seed_json='{}' WHERE id='c1'", []).unwrap();
        assert!(prepare_auto_training_detection(&db.path, "c1", &t1, &mems, true).is_none());
        conn.execute("UPDATE characters SET seed_json=? WHERE id='c1'", params![json!({"identity":"学生"}).to_string()]).unwrap();
        // 全局 NSFW 关闭。
        set_setting(&conn, "nsfw_global_enabled", "0");
        assert!(prepare_auto_training_detection(&db.path, "c1", &t1, &mems, true).is_none());
        set_setting(&conn, "nsfw_global_enabled", "1");
        // 角色 NSFW 关闭。
        conn.execute("UPDATE characters SET nsfw_enabled=0 WHERE id='c1'", []).unwrap();
        assert!(prepare_auto_training_detection(&db.path, "c1", &t1, &mems, true).is_none());
        conn.execute("UPDATE characters SET nsfw_enabled=1 WHERE id='c1'", []).unwrap();
        // 未成年保护。
        conn.execute("UPDATE characters SET age=17 WHERE id='c1'", []).unwrap();
        assert!(prepare_auto_training_detection(&db.path, "c1", &t1, &mems, true).is_none());
        conn.execute("UPDATE characters SET age=25 WHERE id='c1'", []).unwrap();

        // 相关 turn 的 training_mode：一条为 1 即可触发；全部为 0 则不触发。
        conn.execute("UPDATE turns SET training_mode=0 WHERE id='t2'", []).unwrap();
        assert!(prepare_auto_training_detection(&db.path, "c1", &both_turns, &mems, true).is_some());
        conn.execute("UPDATE turns SET training_mode=0 WHERE character_id='c1'", []).unwrap();
        assert!(prepare_auto_training_detection(&db.path, "c1", &both_turns, &mems, true).is_none());
        // 旧语义：turn_ids 在 turns 表里查不到行时不因 training_mode 阻断。
        let missing_turn = vec!["t_missing".to_string()];
        assert!(prepare_auto_training_detection(&db.path, "c1", &missing_turn, &mems, true).is_some());
    }

    #[test]
    fn auto_detected_events_apply_reject_locked_and_dedupe_silently() {
        let db = setup_auto_training_db();
        {
            let mut conn = db.conn();
            write_profile_items(&mut conn, "c1", &[
                json!({"field":"habits","value":"喝茶","value_normalized":"喝茶","status":"locked","confidence":0.7,"evidence_ids":["m2"],"origin":"seed"}),
            ]);
        }
        let allowed: Vec<String> = vec!["m1".to_string(), "m2".to_string()];
        let normal = json!({"field":"traits","value":"勇敢","evidence_memory_ids":["m1"],"confidence":0.8,"intensity":1.5});

        // 正常事件：source=auto / kind=detect / chat_id 记录 / 走既有训练事务与 persona 版本写入。
        let inserted = apply_detected_training_events(&db.path, "c1", Some("chat1"), &allowed, std::slice::from_ref(&normal));
        assert_eq!(inserted, 1);
        {
            let conn = db.conn();
            let (source, kind, outcome, chat_id, target_field, target_value, intensity): (String, String, String, Option<String>, Option<String>, Option<String>, f64) = conn.query_row(
                "SELECT source,kind,outcome,chat_id,target_field,target_value,intensity FROM training_events WHERE character_id='c1'",
                [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
            ).unwrap();
            assert_eq!(source, "auto");
            assert_eq!(kind, "detect");
            assert_eq!(outcome, "accepted");
            assert_eq!(chat_id.as_deref(), Some("chat1"));
            assert_eq!(target_field.as_deref(), Some("traits"));
            assert_eq!(target_value.as_deref(), Some("勇敢"));
            assert_eq!(intensity, 1.5);
            let score: f64 = conn.query_row("SELECT training_score FROM characters WHERE id='c1'", [], |r| r.get(0)).unwrap();
            assert_eq!(score, 1.5);
            let (_pid, version, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
            assert_eq!(version, 2);
            let trained = items.iter().find(|i| i["field"].as_str() == Some("traits") && i["value"].as_str() == Some("勇敢")).expect("trained item");
            assert_eq!(trained["status"], json!("inferred"));
            assert_eq!(trained["origin"], json!("trained"));
            assert_eq!(trained["evidence_ids"], json!(["m1"]));
            let locked = items.iter().find(|i| i["value"].as_str() == Some("喝茶")).expect("locked item");
            assert_eq!(locked["status"], json!("locked"));
            assert_eq!(locked["confidence"].as_f64(), Some(0.7));
            assert_eq!(locked["evidence_ids"], json!(["m2"]));
        }
        // 重复应用同一事件：被去重跳过，不新增事件、不重复计分、不写新版本。
        let repeat = apply_detected_training_events(&db.path, "c1", Some("chat1"), &allowed, std::slice::from_ref(&normal));
        assert_eq!(repeat, 0);
        {
            let conn = db.conn();
            let count: i64 = conn.query_row("SELECT COUNT(*) FROM training_events WHERE character_id='c1' AND target_field='traits' AND target_value='勇敢'", [], |r| r.get(0)).unwrap();
            assert_eq!(count, 1);
            let score: f64 = conn.query_row("SELECT training_score FROM characters WHERE id='c1'", [], |r| r.get(0)).unwrap();
            assert_eq!(score, 1.5);
            let (_pid, version, _items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
            assert_eq!(version, 2);
        }

        // locked 锚点冲突：事件仍落 rejected 记录，但不改 locked、不写新版本、不推进训练分。
        let locked_event = json!({"field":"habits","value":"咖啡","evidence_memory_ids":["m2"],"confidence":0.8,"intensity":1.0});
        let locked_inserted = apply_detected_training_events(&db.path, "c1", Some("chat1"), &allowed, std::slice::from_ref(&locked_event));
        assert_eq!(locked_inserted, 1, "rejected 事件也应有审计记录");
        {
            let conn = db.conn();
            let (outcome, reason, source, kind): (String, Option<String>, String, String) = conn.query_row(
                "SELECT outcome,reason,source,kind FROM training_events WHERE character_id='c1' AND target_field='habits' AND target_value='咖啡'",
                [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            ).unwrap();
            assert_eq!(outcome, "rejected");
            assert_eq!(reason.as_deref(), Some("anchor_locked"));
            assert_eq!(source, "auto");
            assert_eq!(kind, "detect");
            let score: f64 = conn.query_row("SELECT training_score FROM characters WHERE id='c1'", [], |r| r.get(0)).unwrap();
            assert_eq!(score, 1.5);
            let (_pid, version, items) = crate::compat::latest_persona_items(&conn, "c1").unwrap();
            assert_eq!(version, 2);
            let locked = items.iter().find(|i| i["value"].as_str() == Some("喝茶")).expect("locked item");
            assert_eq!(locked["status"], json!("locked"));
            assert_eq!(locked["confidence"].as_f64(), Some(0.7));
            assert_eq!(locked["evidence_ids"], json!(["m2"]));
            assert!(!items.iter().any(|i| i["value"].as_str() == Some("咖啡")));
        }
        // rejected 历史不参与去重：重复投递同一 locked 拒绝事件会重新尝试并再落一条 rejected 审计。
        let locked_repeat = apply_detected_training_events(&db.path, "c1", Some("chat1"), &allowed, std::slice::from_ref(&locked_event));
        assert_eq!(locked_repeat, 1);
        {
            let conn = db.conn();
            let rejected_count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM training_events WHERE character_id='c1' AND target_field='habits' AND target_value='咖啡' AND outcome='rejected'",
                [], |r| r.get(0),
            ).unwrap();
            assert_eq!(rejected_count, 2, "rejected 历史不去重，每次重试都留审计记录");
        }

        // 证据过滤：不在允许集合内的记忆 id 会被过滤；全部非法则跳过且不落事件。
        let out_of_scope = json!({"field":"goals","value":"学画画","evidence_memory_ids":["m2"],"confidence":0.8,"intensity":1.0});
        assert_eq!(apply_detected_training_events(&db.path, "c1", Some("chat1"), &["m1".to_string()], std::slice::from_ref(&out_of_scope)), 0);
        // 非法 confidence 直接拒绝应用（不落事件）。
        let bad_conf = json!({"field":"values","value":"诚实","evidence_memory_ids":["m1"],"confidence":1.5,"intensity":1.0});
        assert_eq!(apply_detected_training_events(&db.path, "c1", Some("chat1"), &allowed, std::slice::from_ref(&bad_conf)), 0);

        // 模型返回非法 JSON / fenced 破损：静默返回 0，已落库记忆不受影响。
        let conn = db.conn();
        let memory_before: i64 = conn.query_row("SELECT COUNT(*) FROM memories WHERE character_id='c1' AND status<>'deprecated'", [], |r| r.get(0)).unwrap();
        let events_before: i64 = conn.query_row("SELECT COUNT(*) FROM training_events WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(apply_detect_response_text(&db.path, "c1", Some("chat1"), &allowed, "这不是 JSON"), 0);
        assert_eq!(apply_detect_response_text(&db.path, "c1", Some("chat1"), &allowed, "```json\n{\"events\":[broken\n```"), 0);
        let memory_after: i64 = conn.query_row("SELECT COUNT(*) FROM memories WHERE character_id='c1' AND status<>'deprecated'", [], |r| r.get(0)).unwrap();
        let events_after: i64 = conn.query_row("SELECT COUNT(*) FROM training_events WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(memory_after, memory_before);
        assert_eq!(events_after, events_before);
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM training_events WHERE character_id='c1' AND target_field='goals'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM training_events WHERE character_id='c1' AND target_field='values'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);

        // 响应体 message.content 解析：字符串、content part 数组拼接、非法结构静默 None。
        assert_eq!(detect_message_content(&json!({"choices":[{"message":{"content":"ok"}}]})).as_deref(), Some("ok"));
        assert_eq!(detect_message_content(&json!({"choices":[{"message":{"content":[{"type":"text","text":"a"},"b"]}}]})).as_deref(), Some("ab"));
        assert!(detect_message_content(&json!({"choices":[]})).is_none());
        assert!(detect_message_content(&json!({"choices":[{"message":{"content":123}}]})).is_none());
        // 统一 message_content 后：object.text 支持、非文本 part 忽略、空内容返回 None。
        assert_eq!(detect_message_content(&json!({"choices":[{"message":{"content":{"text":"对象正文"}}}]})).as_deref(), Some("对象正文"));
        assert_eq!(detect_message_content(&json!({"choices":[{"message":{"content":[{"type":"text","text":"a"},{"type":"image_url","image_url":{}},{"type":"text","text":"b"}]}}]})).as_deref(), Some("ab"));
        assert!(detect_message_content(&json!({"choices":[{"message":{"content":[{"type":"image_url","image_url":{}}]}}]})).is_none());
        assert!(detect_message_content(&json!({"choices":[{"message":{"content":""}}]})).is_none());
    }

    #[test]
    fn auto_training_dedupe_matches_normalized_value_and_evidence_set() {
        let db = setup_auto_training_db();
        let allowed: Vec<String> = vec!["m1".to_string(), "m2".to_string()];
        let first = json!({"field":"traits","value":"勇敢","evidence_memory_ids":["m1"],"confidence":0.8,"intensity":1.0});
        assert_eq!(apply_detected_training_events(&db.path, "c1", Some("chat1"), &allowed, std::slice::from_ref(&first)), 1);
        // 同 field/value、不同证据集合：允许再次落事件并推进训练分。
        let second = json!({"field":"traits","value":"勇敢","evidence_memory_ids":["m2","m1"],"confidence":0.8,"intensity":1.0});
        assert_eq!(apply_detected_training_events(&db.path, "c1", Some("chat1"), &allowed, std::slice::from_ref(&second)), 1);
        // 归一化值相同 + 证据集合相同（顺序/重复无关）：幂等跳过。
        let repeat_second = json!({"field":"traits","value":"  勇敢  ","evidence_memory_ids":["m1","m2","m1"],"confidence":0.8,"intensity":1.0});
        assert_eq!(apply_detected_training_events(&db.path, "c1", Some("chat1"), &allowed, std::slice::from_ref(&repeat_second)), 0);
        // 不同 field 或不同归一化值：允许再次落事件。
        let other_field = json!({"field":"values","value":"冷静","evidence_memory_ids":["m2","m1"],"confidence":0.8,"intensity":0.5});
        assert_eq!(apply_detected_training_events(&db.path, "c1", Some("chat1"), &allowed, std::slice::from_ref(&other_field)), 1);
        let other_norm = json!({"field":"traits","value":"冷静","evidence_memory_ids":["m2","m1"],"confidence":0.8,"intensity":0.5});
        assert_eq!(apply_detected_training_events(&db.path, "c1", Some("chat1"), &allowed, std::slice::from_ref(&other_norm)), 1);
        let conn = db.conn();
        let score: f64 = conn.query_row("SELECT training_score FROM characters WHERE id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(score, 3.0, "四条 accepted 事件强度 1+1+0.5+0.5 = 3.0");
        let accepted_count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM training_events WHERE character_id='c1' AND source='auto' AND outcome='accepted'",
            [], |r| r.get(0),
        ).unwrap();
        assert_eq!(accepted_count, 4);
        // 入库规范化为排序去重后的 JSON 数组。
        let mut stmt = conn.prepare(
            "SELECT evidence_memory_ids FROM training_events WHERE character_id='c1' AND target_field='traits' AND target_value='勇敢' ORDER BY rowid ASC"
        ).unwrap();
        let stored: Vec<Value> = stmt.query_map([], |r| {
            let raw: String = r.get(0)?;
            Ok(serde_json::from_str::<Value>(&raw).unwrap_or(Value::Null))
        }).unwrap().map(|r| r.unwrap()).collect();
        assert_eq!(stored, vec![json!(["m1"]), json!(["m1", "m2"])]);
    }

    #[test]
    fn auto_training_dedupe_does_not_match_legacy_empty_evidence() {
        let db = setup_auto_training_db();
        insert_training_event_at(
            &db.conn(), "tev_legacy", "c1", "auto", "detect", "goals", "学画画", "[]", "accepted",
            "2026-01-01T00:00:00.000Z",
        );
        let allowed: Vec<String> = vec!["m1".to_string(), "m2".to_string()];
        let event = json!({"field":"goals","value":"学画画","evidence_memory_ids":["m1"],"confidence":0.8,"intensity":1.0});
        assert_eq!(
            apply_detected_training_events(&db.path, "c1", Some("chat1"), &allowed, std::slice::from_ref(&event)),
            1,
            "旧数据 evidence_memory_ids='[]' 不得当作本次非空证据的重复事件"
        );
        let conn = db.conn();
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM training_events WHERE character_id='c1' AND source='auto' AND outcome='accepted' AND target_field='goals' AND target_value='学画画'",
            [], |r| r.get(0),
        ).unwrap();
        assert_eq!(count, 2);
        let stored: String = conn.query_row(
            "SELECT evidence_memory_ids FROM training_events WHERE id<>'tev_legacy' AND character_id='c1' AND target_field='goals'",
            [], |r| r.get(0),
        ).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&stored).unwrap(), json!(["m1"]));
        let score: f64 = conn.query_row("SELECT training_score FROM characters WHERE id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(score, 1.0);
    }

    #[test]
    fn auto_training_ignores_rejected_history_for_dedupe() {
        let db = setup_auto_training_db();
        // 已有的 rejected 历史（同角色、同 auto/detect、同字段值、同证据集合）不参与去重。
        insert_training_event_at(
            &db.conn(), "tev_rejected", "c1", "auto", "detect", "values", "诚实", "[\"m1\"]", "rejected",
            "2026-01-01T00:00:00.000Z",
        );
        let allowed: Vec<String> = vec!["m1".to_string(), "m2".to_string()];
        let same_evidence = json!({"field":"values","value":"诚实","evidence_memory_ids":["m1"],"confidence":0.8,"intensity":1.0});
        assert_eq!(
            apply_detected_training_events(&db.path, "c1", Some("chat1"), &allowed, std::slice::from_ref(&same_evidence)),
            1,
            "同证据重试此前 rejected 的事件应重新尝试并可被接受"
        );
        // 已成为 accepted 后，同证据再投才幂等跳过。
        assert_eq!(
            apply_detected_training_events(&db.path, "c1", Some("chat1"), &allowed, std::slice::from_ref(&same_evidence)),
            0
        );
        // 不同证据同样允许再次落 accepted 事件并推进训练分。
        let other_evidence = json!({"field":"values","value":"诚实","evidence_memory_ids":["m2"],"confidence":0.8,"intensity":1.0});
        assert_eq!(
            apply_detected_training_events(&db.path, "c1", Some("chat1"), &allowed, std::slice::from_ref(&other_evidence)),
            1
        );
        let conn = db.conn();
        let score: f64 = conn.query_row("SELECT training_score FROM characters WHERE id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(score, 2.0);
        let (accepted, rejected): (i64, i64) = conn.query_row(
            "SELECT COALESCE(SUM(outcome='accepted'),0), COALESCE(SUM(outcome='rejected'),0) FROM training_events WHERE character_id='c1' AND target_field='values' AND target_value='诚实'",
            [], |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!((accepted, rejected), (2, 1));
    }

    #[test]
    fn training_detection_semaphore_caps_inflight_tasks_without_waiting() {
        let sem = training_detection_semaphore();
        assert_eq!(sem.available_permits(), TRAINING_DETECTION_MAX_CONCURRENCY, "初始应有两个许可");
        let first = Arc::clone(sem).try_acquire_owned().expect("第一个检测许可");
        let second = Arc::clone(sem).try_acquire_owned().expect("第二个检测许可");
        assert!(Arc::clone(sem).try_acquire_owned().is_err(), "许可用尽后应直接失败跳过，不排队");
        drop(first);
        drop(second);
        let again = Arc::clone(sem).try_acquire_owned();
        assert!(again.is_ok(), "检测结束释放许可后可再次获取");
    }

    #[tokio::test]
    async fn branch_personality_inherits_source_gender_for_female_male_and_other() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let seed = json!({"identity": "学生", "traits": ["冷静"]});
        {
            let conn = db.conn();
            insert_char(&conn, "src_female", "女源", Some(24), false, &seed, "初识", "未服");
            insert_char(&conn, "src_male", "男源", Some(24), false, &seed, "初识", "未服");
            insert_char(&conn, "src_other", "其他源", Some(24), false, &seed, "初识", "未服");
            conn.execute("UPDATE characters SET gender='男' WHERE id='src_male'", []).unwrap();
            conn.execute("UPDATE characters SET gender='其他' WHERE id='src_other'", []).unwrap();
        }
        for (source_id, expected) in [("src_female", "女"), ("src_male", "男"), ("src_other", "其他")] {
            let Json(branch) = branch_personality(State(state.clone()), headers.clone(), AxumPath(source_id.to_string())).await.unwrap();
            let new_id = branch["character_id"].as_str().unwrap().to_string();
            let stored: String = db.conn().query_row("SELECT gender FROM characters WHERE id=?", params![new_id], |r| r.get(0)).unwrap();
            assert_eq!(stored, expected, "分支角色应继承源角色 gender");
            let source_gender: String = db.conn().query_row("SELECT gender FROM characters WHERE id=?", params![source_id], |r| r.get(0)).unwrap();
            assert_eq!(source_gender, expected, "源角色 gender 不应被分支流程改变");
        }
    }

    #[test]
    fn detect_system_prompt_uses_neutral_role_wording_and_keeps_json_contract() {
        assert!(!DETECT_SYSTEM_PROMPT.contains("她"), "检测系统提示词不应把角色固定写成她");
        assert!(DETECT_SYSTEM_PROMPT.contains("角色自己的言行"));
        assert!(DETECT_SYSTEM_PROMPT.contains("只依据“角色的回应/行为”判定"));
        assert!(DETECT_SYSTEM_PROMPT.contains("角色拒绝、敷衍、转移话题"));
        assert!(DETECT_SYSTEM_PROMPT.contains("{\"events\":[{\"field\":\"traits|values|fears|habits|speech_style|boundaries|relationships|goals|knowledge_limits\""));
        assert!(DETECT_SYSTEM_PROMPT.contains("\"evidence_memory_ids\""));
        assert!(DETECT_SYSTEM_PROMPT.contains("\"confidence\""));
        assert!(DETECT_SYSTEM_PROMPT.contains("\"intensity\""));
        assert!(DETECT_SYSTEM_PROMPT.contains("{\"events\":[]}"));
    }

    #[tokio::test]
    async fn branch_personality_copies_post_history_instructions() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            insert_char(&conn, "c1", "阿甲", Some(25), true, &json!({"identity":"学生","traits":["温柔"],"anchors":["温柔"]}), "初识", "未服");
            conn.execute("UPDATE characters SET post_history_instructions=? WHERE id='c1'", params!["【PHI分支】原文保留  "]).unwrap();
        }
        let Json(v) = branch_personality(State(state.clone()), headers, AxumPath("c1".into())).await.unwrap();
        let new_cid = v["character_id"].as_str().unwrap().to_string();
        let copied: String = db.conn().query_row("SELECT post_history_instructions FROM characters WHERE id=?", params![new_cid], |r| r.get(0)).unwrap();
        assert_eq!(copied, "【PHI分支】原文保留  ", "人格分支的新角色应复制 PHI 原文（含首尾空白）");
    }

}
