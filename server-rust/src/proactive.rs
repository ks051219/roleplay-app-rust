//! Proactive message settings and unread state.

use super::*;
use axum::extract::{Path as AxumPath, State};
use axum::http::HeaderMap;
use axum::Json;
use chrono::{SecondsFormat, Utc};
use serde_json::{json, Value};

fn now_utc() -> String { Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true) }

fn unread_count(conn: &Connection, cid: &str) -> i64 {
    let last_read: String = conn.query_row("SELECT last_read_at FROM proactive_read_state WHERE character_id=?", params![cid], |r| r.get(0)).optional().ok().flatten().unwrap_or_default();
    conn.query_row("SELECT COUNT(*) FROM messages WHERE character_id=? AND proactive=1 AND created_at > ?", params![cid, last_read], |r| r.get(0)).unwrap_or(0)
}

fn settings_json(conn: &Connection, cid: &str) -> Result<Value, ApiError> {
    require_character_exists(conn, cid)?;
    let row = conn.query_row("SELECT enabled,frequency,quiet_start,quiet_end,paused FROM proactive_settings WHERE character_id=?", params![cid], |r| Ok((r.get::<_,i64>(0)?, r.get::<_,String>(1)?, r.get::<_,String>(2)?, r.get::<_,String>(3)?, r.get::<_,i64>(4)?))).optional()?;
    let (enabled, frequency, quiet_start, quiet_end, paused) = match row { Some((e,f,qs,qe,p)) => (e!=0,f,qs,qe,p!=0), None => (false,"normal".to_string(),"23:00".to_string(),"08:00".to_string(),false) };
    Ok(json!({"character_id": cid, "enabled": enabled, "frequency": frequency, "quiet_start": quiet_start, "quiet_end": quiet_end, "paused": paused, "unread": unread_count(conn, cid)}))
}

pub async fn get_settings(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| settings_json(&conn, &cid)).await?;
    Ok(Json(value))
}

fn valid_hhmm(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 5 && b[2] == b':' && b[0].is_ascii_digit() && b[1].is_ascii_digit() && b[3].is_ascii_digit() && b[4].is_ascii_digit()
        && ((b[0]-b'0')*10 + (b[1]-b'0')) < 24 && ((b[3]-b'0')*10 + (b[4]-b'0')) < 60
}

pub async fn patch_settings(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let obj = body.as_object().cloned().ok_or_else(|| ApiError::validation("invalid proactive settings"))?;
    let value = db_task(&state, move |mut conn| {
        require_character_exists(&conn, &cid)?;
        let current = settings_json(&conn, &cid)?;
        let enabled = obj.get("enabled").and_then(Value::as_bool).unwrap_or(current["enabled"].as_bool().unwrap_or(false));
        let frequency = obj.get("frequency").and_then(Value::as_str).unwrap_or(current["frequency"].as_str().unwrap_or("normal")).to_string();
        if !["low","normal","high"].contains(&frequency.as_str()) { return Err(ApiError::validation("Invalid proactive frequency")); }
        let quiet_start = obj.get("quiet_start").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| current["quiet_start"].as_str().unwrap_or("23:00").to_string());
        let quiet_end = obj.get("quiet_end").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| current["quiet_end"].as_str().unwrap_or("08:00").to_string());
        if !valid_hhmm(&quiet_start) || !valid_hhmm(&quiet_end) { return Err(ApiError::validation("quiet time must be HH:MM")); }
        let paused = obj.get("paused").and_then(Value::as_bool).unwrap_or(current["paused"].as_bool().unwrap_or(false));
        let tx = conn.transaction()?;
        tx.execute("INSERT INTO proactive_settings(character_id,enabled,frequency,quiet_start,quiet_end,paused,updated_at) VALUES(?,?,?,?,?,?,?) ON CONFLICT(character_id) DO UPDATE SET enabled=excluded.enabled, frequency=excluded.frequency, quiet_start=excluded.quiet_start, quiet_end=excluded.quiet_end, paused=excluded.paused, updated_at=excluded.updated_at",
            params![cid, if enabled {1} else {0}, frequency, quiet_start, quiet_end, if paused {1} else {0}, now_utc()])?;
        tx.commit()?;
        settings_json(&conn, &cid)
    }).await?;
    Ok(Json(value))
}

pub async fn mark_read(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        require_character_exists(&conn, &cid)?;
        let n = unread_count(&conn, &cid);
        conn.execute("INSERT INTO proactive_read_state(character_id,last_read_at) VALUES(?,?) ON CONFLICT(character_id) DO UPDATE SET last_read_at=excluded.last_read_at", params![cid, now_utc()])?;
        Ok(json!({"marked": n}))
    }).await?;
    Ok(Json(value))
}

pub async fn all_unread(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        let mut stmt = conn.prepare("SELECT id FROM characters")?;
        let ids = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        let mut items = Vec::new();
        for cid in ids { let n = unread_count(&conn, &cid); if n > 0 { items.push(json!({"character_id": cid, "unread": n})); } }
        Ok(json!({"items": items}))
    }).await?;
    Ok(Json(value))
}
