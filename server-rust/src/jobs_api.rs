//! Job listing/detail endpoints.

use super::*;
use std::collections::HashMap;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use rusqlite::types::Value as SqlValue;
use rusqlite::params_from_iter;
use serde_json::{json, Value};

fn job_row(row: &rusqlite::Row<'_>) -> Result<Value, rusqlite::Error> {
    let payload: String = row.get("payload_json")?;
    Ok(json!({
        "id": row.get::<_, String>("id")?,
        "character_id": row.get::<_, String>("character_id")?,
        "chat_id": row.get::<_, Option<String>>("chat_id")?,
        "type": row.get::<_, String>("type")?,
        "status": row.get::<_, String>("status")?,
        "attempts": row.get::<_, i64>("attempts")?,
        "available_at": row.get::<_, String>("available_at")?,
        "claimed_at": row.get::<_, Option<String>>("claimed_at")?,
        "finished_at": row.get::<_, Option<String>>("finished_at")?,
        "last_error": row.get::<_, Option<String>>("last_error")?,
        "payload": serde_json::from_str::<Value>(&payload).unwrap_or_else(|_| json!({})),
        "created_at": row.get::<_, String>("created_at")?
    }))
}

pub async fn list_jobs(State(state): State<AppState>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let limit = q.get("limit").and_then(|v| v.parse::<i64>().ok()).filter(|v| (1..=200).contains(v)).unwrap_or(50);
    let cid = q.get("character_id").cloned();
    let status = q.get("status").cloned();
    let value = db_task(&state, move |conn| {
        let mut sql = String::from("SELECT * FROM jobs WHERE 1=1");
        let mut p: Vec<SqlValue> = Vec::new();
        if let Some(c) = cid { sql.push_str(" AND character_id = ?"); p.push(SqlValue::Text(c)); }
        if let Some(s) = status { if !["queued","running","done","failed"].contains(&s.as_str()) { return Err(ApiError::validation("invalid status filter")); } sql.push_str(" AND status = ?"); p.push(SqlValue::Text(s)); }
        sql.push_str(" ORDER BY created_at DESC, id DESC LIMIT ?"); p.push(SqlValue::Integer(limit));
        let mut stmt = conn.prepare(&sql)?;
        let items = stmt.query_map(params_from_iter(p.iter()), job_row)?.collect::<Result<Vec<_>, _>>()?;
        Ok(json!({"items": items, "next_cursor": null}))
    }).await?;
    Ok(Json(value))
}

pub async fn get_job(State(state): State<AppState>, headers: HeaderMap, AxumPath(job_id): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let value = db_task(&state, move |conn| {
        let job = conn.query_row("SELECT * FROM jobs WHERE id=?", params![job_id], job_row).optional()?
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "job_not_found", "Job not found"))?;
        Ok(job)
    }).await?;
    Ok(Json(value))
}
