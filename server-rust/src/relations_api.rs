//! Independent character-to-character relationships, append-only history and prompt context.

use super::*;
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::{SecondsFormat, Utc};
use serde_json::{json, Value};
use std::time::Duration;

fn now_utc() -> String { Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true) }
fn new_id() -> String { format!("rel_{}", random_hex(8)) }
fn clamp_score(v: f64) -> f64 { v.clamp(0.0, 100.0) }

fn relation_json(r: &rusqlite::Row<'_>) -> Result<Value, rusqlite::Error> {
    Ok(json!({
        "id": r.get::<_,String>(0)?, "character_id": r.get::<_,String>(1)?,
        "target_character_id": r.get::<_,String>(2)?, "target_name": r.get::<_,String>(3)?,
        "relation_type": r.get::<_,String>(4)?, "familiarity": r.get::<_,f64>(5)?,
        "trust": r.get::<_,f64>(6)?, "closeness": r.get::<_,f64>(7)?, "tension": r.get::<_,f64>(8)?,
        "summary": r.get::<_,String>(9)?, "last_event_at": r.get::<_,Option<String>>(10)?,
        "last_source_message_id": r.get::<_,Option<String>>(11)?, "updated_at": r.get::<_,String>(12)?
    }))
}

pub async fn list_relations(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let v = db_task(&state, move |conn| {
        require_character_exists(&conn, &cid)?;
        let mut st = conn.prepare("SELECT id,character_id,target_character_id,target_name,relation_type,familiarity,trust,closeness,tension,summary,last_event_at,last_source_message_id,updated_at FROM character_relations WHERE character_id=? ORDER BY closeness DESC, updated_at DESC")?;
        let items: Vec<Value> = st.query_map(params![cid], relation_json)?.collect::<Result<Vec<_>,_>>()?;
        let mut es = conn.prepare("SELECT id,target_character_id,target_name,kind,relation_type,familiarity,trust,closeness,tension,summary,source_message_id,created_at FROM character_relation_events WHERE character_id=? ORDER BY created_at DESC, id DESC LIMIT 200")?;
        let events: Vec<Value> = es.query_map(params![cid], |r| Ok(json!({
            "id": r.get::<_,String>(0)?, "target_character_id": r.get::<_,String>(1)?, "target_name": r.get::<_,String>(2)?,
            "kind": r.get::<_,String>(3)?, "relation_type": r.get::<_,String>(4)?, "familiarity": r.get::<_,Option<f64>>(5)?,
            "trust": r.get::<_,Option<f64>>(6)?, "closeness": r.get::<_,Option<f64>>(7)?, "tension": r.get::<_,Option<f64>>(8)?,
            "summary": r.get::<_,String>(9)?, "source_message_id": r.get::<_,Option<String>>(10)?, "created_at": r.get::<_,String>(11)?
        })))?.collect::<Result<Vec<_>,_>>()?;
        Ok(json!({"character_id": cid, "items": items, "events": events}))
    }).await?;
    Ok(Json(v))
}

pub async fn upsert_relation(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let target_id = body.get("target_character_id").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let target_name_in = body.get("target_name").and_then(Value::as_str).unwrap_or("").trim().chars().take(40).collect::<String>();
    if target_id.is_empty() || target_id == cid { return Err(ApiError::validation("target_character_id is required and must differ")); }
    let relation_type = body.get("relation_type").and_then(Value::as_str).unwrap_or("认识").trim().chars().take(40).collect::<String>();
    let summary = body.get("summary").and_then(Value::as_str).unwrap_or("").trim().chars().take(500).collect::<String>();
    let fam = clamp_score(body.get("familiarity").and_then(Value::as_f64).unwrap_or(0.0));
    let trust = clamp_score(body.get("trust").and_then(Value::as_f64).unwrap_or(0.0));
    let close = clamp_score(body.get("closeness").and_then(Value::as_f64).unwrap_or(0.0));
    let tension = clamp_score(body.get("tension").and_then(Value::as_f64).unwrap_or(0.0));
    let value = db_task(&state, move |mut conn| {
        require_character_exists(&conn, &cid)?;
        let target_name: Option<String> = conn.query_row("SELECT name FROM characters WHERE id=?", params![target_id], |r| r.get(0)).optional()?;
        let target_name = target_name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| if target_name_in.is_empty() { "对方".to_string() } else { target_name_in.clone() });
        let now = now_utc();
        let tx = conn.transaction()?;
        tx.execute("INSERT INTO character_relations(id,character_id,target_character_id,target_name,relation_type,familiarity,trust,closeness,tension,summary,last_event_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?) \
                    ON CONFLICT(character_id,target_character_id) DO UPDATE SET target_name=excluded.target_name,relation_type=excluded.relation_type,familiarity=excluded.familiarity,trust=excluded.trust,closeness=excluded.closeness,tension=excluded.tension,summary=excluded.summary,last_event_at=excluded.last_event_at,updated_at=excluded.updated_at",
            params![new_id(), cid, target_id, target_name, relation_type, fam, trust, close, tension, summary, now, now])?;
        tx.execute("INSERT INTO character_relation_events(id,character_id,target_character_id,target_name,kind,relation_type,familiarity,trust,closeness,tension,summary,source_message_id,created_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)",
            params![format!("re_{}", random_hex(8)), cid, target_id, target_name, "manual", relation_type, fam, trust, close, tension, summary, Option::<String>::None, now])?;
        tx.commit()?;
        let rel = conn.query_row("SELECT id,character_id,target_character_id,target_name,relation_type,familiarity,trust,closeness,tension,summary,last_event_at,last_source_message_id,updated_at FROM character_relations WHERE character_id=? AND target_character_id=?", params![cid,target_id], relation_json)?;
        Ok(json!({"relation": rel}))
    }).await?;
    Ok(Json(value))
}

pub async fn delete_relation(State(state): State<AppState>, headers: HeaderMap, AxumPath((cid, rid)): AxumPath<(String,String)>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let v = db_task(&state, move |conn| {
        require_character_exists(&conn, &cid)?;
        let target: Option<String> = conn.query_row("SELECT target_character_id FROM character_relations WHERE id=? AND character_id=?", params![rid,cid], |r| r.get(0)).optional()?;
        if let Some(t) = target {
            conn.execute("DELETE FROM character_relations WHERE id=? AND character_id=?", params![rid,cid])?;
            let _ = conn.execute("INSERT INTO character_relation_events(id,character_id,target_character_id,target_name,kind,relation_type,familiarity,trust,closeness,tension,summary,created_at) VALUES(?,?,?,?,'cleared','',NULL,NULL,NULL,NULL,'已清除关系记录',?)",
                params![format!("re_{}", random_hex(8)), cid, t, "", now_utc()]);
        }
        Ok(json!({"deleted": true}))
    }).await?;
    Ok(Json(v))
}

pub(crate) fn prompt_relations_text(conn: &Connection, cid: &str, member_ids: Option<&[String]>) -> String {
    let mut stmt = match conn.prepare("SELECT target_character_id,target_name,relation_type,familiarity,trust,closeness,tension,summary FROM character_relations WHERE character_id=? ORDER BY closeness DESC LIMIT 8") { Ok(s) => s, Err(_) => return String::new() };
    let rows = stmt.query_map(params![cid], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?, r.get::<_,String>(2)?, r.get::<_,f64>(3)?, r.get::<_,f64>(4)?, r.get::<_,f64>(5)?, r.get::<_,f64>(6)?, r.get::<_,String>(7)?))).ok();
    let Some(rows) = rows else { return String::new(); };
    let mut lines = Vec::new();
    for (tid, name, rtype, fam, trust, close, tension, summary) in rows.flatten() {
        if let Some(ids) = member_ids { if !ids.contains(&tid) { continue; } }
        let mut detail = format!("{}（{}）：熟悉{:.0} 信任{:.0} 亲近{:.0} 紧张{:.0}", name, rtype, fam, trust, close, tension);
        if !summary.trim().is_empty() { detail.push_str(&format!("；{}", summary.trim())); }
        lines.push(detail);
    }
    if lines.is_empty() { String::new() } else { format!("你对他们各自的关系和态度（你自己的视角，可能不完整；仅作背景，不要每轮复述）：{}", lines.join("；")) }
}

fn upsert_extracted(conn: &Connection, cid: &str, target_id: &str, target_name: &str, rtype: &str, fam: f64, trust: f64, close: f64, tension: f64, summary: &str, source_msg: Option<&str>) -> Result<(), String> {
    let now = now_utc();
    conn.execute("INSERT INTO character_relations(id,character_id,target_character_id,target_name,relation_type,familiarity,trust,closeness,tension,summary,last_event_at,last_source_message_id,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?) \
        ON CONFLICT(character_id,target_character_id) DO UPDATE SET target_name=excluded.target_name,relation_type=excluded.relation_type,familiarity=excluded.familiarity,trust=excluded.trust,closeness=excluded.closeness,tension=excluded.tension,summary=excluded.summary,last_event_at=excluded.last_event_at,last_source_message_id=excluded.last_source_message_id,updated_at=excluded.updated_at",
        params![new_id(), cid, target_id, target_name, rtype, clamp_score(fam), clamp_score(trust), clamp_score(close), clamp_score(tension), summary, now, source_msg, now]).map_err(|e| e.to_string())?;
    conn.execute("INSERT INTO character_relation_events(id,character_id,target_character_id,target_name,kind,relation_type,familiarity,trust,closeness,tension,summary,source_message_id,created_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)",
        params![format!("re_{}", random_hex(8)), cid, target_id, target_name, "auto", rtype, clamp_score(fam), clamp_score(trust), clamp_score(close), clamp_score(tension), summary, source_msg, now]).map_err(|e| e.to_string())?;
    Ok(())
}

async fn extract_relations(state: &AppState, cid: &str, targets: Vec<(String,String)>, text: &str, source_msg: Option<&str>) -> Result<(), String> {
    if targets.is_empty() || text.trim().is_empty() { return Ok(()); }
    let mention = targets.iter().any(|(_, n)| text.contains(n));
    if !mention { return Ok(()); }
    let names = targets.iter().map(|(_, n)| n.clone()).collect::<Vec<_>>().join("、");
    let system = "你是角色关系抽取器，只输出 JSON。根据对话，只抽取角色与他人之间明确发生或明确表现出的关系/态度变化。格式：{\"relations\":[{\"target\":\"对方名字\",\"relation_type\":\"关系类型\",\"familiarity\":0-100,\"trust\":0-100,\"closeness\":0-100,\"tension\":0-100,\"summary\":\"简短主观变化\"}]}。没有明确变化输出 {\"relations\":[]}。可抽取的目标名字只能来自：".to_string() + &names;
    let user = format!("对话：\n{}", text.chars().take(3500).collect::<String>());
    let timeout = env::var("RELATION_EXTRACT_TIMEOUT_S").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(8.0).max(1.0);
    let timeout_cap = Duration::from_secs_f64(timeout);
    let Ok((body, _channel)) = crate::chat::chat_completion_failover("extractor", Some(timeout_cap), |ch| {
        let mut payload = json!({"model": ch.default_model, "messages": [{"role":"system","content":&system},{"role":"user","content":&user}], "stream": false, "temperature": 0.1, "thinking": {"type":"disabled"}});
        if ch.max_tokens_field == "max_completion_tokens" { payload["max_completion_tokens"] = json!(600); } else { payload["max_tokens"] = json!(600); }
        payload
    }).await else { return Ok(()); };
    let content = body.get("choices").and_then(|c| c.get(0)).and_then(|c| c.get("message")).and_then(|m| m.get("content")).and_then(Value::as_str).unwrap_or("");
    let start = content.find('{'); let end = content.rfind('}');
    let Some((a,b)) = start.zip(end) else { return Ok(()); };
    if b <= a { return Ok(()); }
    let parsed: Value = serde_json::from_str(&content[a..=b]).unwrap_or_else(|_| json!({}));
    let arr = parsed.get("relations").and_then(Value::as_array).cloned().unwrap_or_default();
    let db_path = state.db_path.clone(); let cid2 = cid.to_string(); let src = source_msg.map(str::to_string);
    tokio::task::spawn_blocking(move || {
        let conn = open_conn(&db_path).ok()?;
        for rel in arr {
            let name = rel.get("target").and_then(Value::as_str).unwrap_or("").trim();
            let name_trim = name.trim();
            let Some((tid, tname)) = targets.iter().find(|(_,n)| n.trim() == name_trim) else { continue; };
            let rtype = rel.get("relation_type").and_then(Value::as_str).unwrap_or("认识").chars().take(40).collect::<String>();
            let summary = rel.get("summary").and_then(Value::as_str).unwrap_or("").chars().take(300).collect::<String>();
            let _ = upsert_extracted(&conn, &cid2, tid, tname, &rtype,
                rel.get("familiarity").and_then(Value::as_f64).unwrap_or(0.0),
                rel.get("trust").and_then(Value::as_f64).unwrap_or(0.0),
                rel.get("closeness").and_then(Value::as_f64).unwrap_or(0.0),
                rel.get("tension").and_then(Value::as_f64).unwrap_or(0.0),
                &summary, src.as_deref());
        }
        Some(())
    }).await.ok();
    Ok(())
}

pub(crate) async fn update_relations_after_turn(state: &AppState, cid: &str, chat_id: &str, turn_id: &str, assistant_message_id: &str) {
    let targets: Vec<(String,String)> = {
        let Ok(conn) = open_conn(&state.db_path) else { return; };
        let Ok(mut st) = conn.prepare("SELECT id,name FROM characters WHERE id<>? AND COALESCE(deleting_at,'')=''") else { return; };
        st.query_map(params![cid], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?))).ok().map(|it| it.flatten().collect()).unwrap_or_default()
    };
    if targets.is_empty() { return; }
    let text = {
        let Ok(conn) = open_conn(&state.db_path) else { return; };
        let Ok(mut st) = conn.prepare("SELECT role,content FROM messages WHERE chat_id=? AND turn_id=? ORDER BY created_at,id") else { return; };
        let Ok(rows) = st.query_map(params![chat_id,turn_id], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?))) else { return; };
        rows.flatten().map(|(role,c)| format!("{}：{}", if role=="user" {"用户"} else {"角色"}, c)).collect::<Vec<_>>().join("\n")
    };
    if let Err(err) = extract_relations(state, cid, targets, &text, Some(assistant_message_id)).await { eprintln!("relation extract error: {err}"); }
}

pub(crate) async fn update_relations_after_group(state: &AppState, gid: &str, responder_id: &str, reply: &str, transcript: &str) {
    let targets: Vec<(String,String)> = {
        let Ok(conn) = open_conn(&state.db_path) else { return; };
        let Ok(mut st) = conn.prepare("SELECT c.id,c.name FROM chat_group_members m JOIN characters c ON c.id=m.character_id WHERE m.group_id=? AND c.id<>?") else { return; };
        st.query_map(params![gid,responder_id], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?))).ok().map(|it| it.flatten().collect()).unwrap_or_default()
    };
    let text = format!("{}\n回复：{}", transcript, reply);
    let _ = extract_relations(state, responder_id, targets, &text, None).await;
}
