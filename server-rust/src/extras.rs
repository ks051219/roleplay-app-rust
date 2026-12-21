//! Album, conflicts and invitations CRUD.

use super::*;
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::{SecondsFormat, Utc};
use serde_json::{json, Value};

fn now_utc() -> String { Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true) }
fn new_id(prefix: &str) -> String { format!("{prefix}_{}", random_hex(8)) }

fn album_view(r: &rusqlite::Row<'_>) -> Result<Value, rusqlite::Error> {
    Ok(json!({"id": r.get::<_,String>("id")?, "character_id": r.get::<_,String>("character_id")?, "title": r.get::<_,String>("title")?, "content": r.get::<_,String>("content")?, "source_message_id": r.get::<_,Option<String>>("source_message_id")?, "created_at": r.get::<_,String>("created_at")?}))
}
fn conflict_view(r: &rusqlite::Row<'_>) -> Result<Value, rusqlite::Error> {
    Ok(json!({"id": r.get::<_,String>("id")?, "character_id": r.get::<_,String>("character_id")?, "title": r.get::<_,String>("title")?, "detail": r.get::<_,String>("detail")?, "status": r.get::<_,String>("status")?, "resolution": r.get::<_,String>("resolution")?, "created_at": r.get::<_,String>("created_at")?, "resolved_at": r.get::<_,Option<String>>("resolved_at")?, "updated_at": r.get::<_,String>("updated_at")?}))
}
fn invitation_view(r: &rusqlite::Row<'_>) -> Result<Value, rusqlite::Error> {
    Ok(json!({"id": r.get::<_,String>("id")?, "character_id": r.get::<_,String>("character_id")?, "title": r.get::<_,String>("title")?, "detail": r.get::<_,String>("detail")?, "kind": r.get::<_,String>("kind")?, "due_at": r.get::<_,Option<String>>("due_at")?, "status": r.get::<_,String>("status")?, "created_at": r.get::<_,String>("created_at")?, "updated_at": r.get::<_,String>("updated_at")?}))
}

pub async fn list_album(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let v = db_task(&state, move |conn| {
        require_character_exists(&conn, &cid)?;
        let mut stmt = conn.prepare("SELECT * FROM character_album WHERE character_id=? ORDER BY created_at DESC, id DESC")?;
        let items = stmt.query_map(params![cid], album_view)?.collect::<Result<Vec<_>,_>>()?;
        Ok(json!({"items": items}))
    }).await?; Ok(Json(v))
}
pub async fn create_album(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let content = body.get("content").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if content.is_empty() || content.chars().count() > 4000 { return Err(ApiError::validation("album content must be 1..4000 characters")); }
    let title = body.get("title").and_then(Value::as_str).unwrap_or("名场面").trim().chars().take(80).collect::<String>();
    let title = if title.is_empty() { "名场面".to_string() } else { title };
    let src = body.get("source_message_id").and_then(Value::as_str).map(str::to_string);
    let v = db_task(&state, move |conn| {
        require_character_exists(&conn, &cid)?;
        let id = new_id("alb"); let now = now_utc();
        conn.execute("INSERT INTO character_album(id,character_id,title,content,source_message_id,created_at) VALUES(?,?,?,?,?,?)", params![id, cid, title, content, src, now])?;
        Ok(conn.query_row("SELECT * FROM character_album WHERE id=?", params![id], album_view)?)
    }).await?; Ok(Json(v))
}
pub async fn delete_album(State(state): State<AppState>, headers: HeaderMap, AxumPath((cid, aid)): AxumPath<(String,String)>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let v = db_task(&state, move |conn| {
        require_character_exists(&conn, &cid)?;
        let n = conn.execute("DELETE FROM character_album WHERE id=? AND character_id=?", params![aid, cid])?;
        if n == 0 { return Err(ApiError::new(StatusCode::NOT_FOUND, "album_entry_not_found", "Album entry not found")); }
        Ok(json!({"deleted": true}))
    }).await?; Ok(Json(v))
}

pub async fn list_conflicts(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let v = db_task(&state, move |conn| {
        require_character_exists(&conn, &cid)?;
        let mut stmt = conn.prepare("SELECT * FROM character_conflicts WHERE character_id=? ORDER BY CASE status WHEN 'open' THEN 0 ELSE 1 END, created_at DESC, id DESC")?;
        let items = stmt.query_map(params![cid], conflict_view)?.collect::<Result<Vec<_>,_>>()?;
        Ok(json!({"items": items}))
    }).await?; Ok(Json(v))
}
pub async fn create_conflict(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let title = body.get("title").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if title.is_empty() || title.chars().count() > 120 { return Err(ApiError::validation("conflict title must be 1..120 characters")); }
    let detail = body.get("detail").and_then(Value::as_str).unwrap_or("").trim().chars().take(2000).collect::<String>();
    let v = db_task(&state, move |mut conn| {
        require_character_exists(&conn, &cid)?;
        let id = new_id("cfc"); let now = now_utc();
        conn.execute("INSERT INTO character_conflicts(id,character_id,title,detail,status,resolution,created_at,updated_at) VALUES(?,?,?,?, 'open','',?,?)", params![id, cid, title, detail, now, now])?;
        Ok(conn.query_row("SELECT * FROM character_conflicts WHERE id=?", params![id], conflict_view)?)
    }).await?; Ok(Json(v))
}
pub async fn update_conflict(State(state): State<AppState>, headers: HeaderMap, AxumPath((cid, cfid)): AxumPath<(String,String)>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let v = db_task(&state, move |conn| {
        require_character_exists(&conn, &cid)?;
        let old = conn.query_row("SELECT * FROM character_conflicts WHERE id=? AND character_id=?", params![cfid, cid], conflict_view).optional()?.ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "conflict_not_found", "Conflict not found"))?;
        let title = body.get("title").and_then(Value::as_str).unwrap_or(old["title"].as_str().unwrap_or("")).to_string();
        if title.is_empty() || title.chars().count() > 120 { return Err(ApiError::validation("conflict title must be 1..120 characters")); }
        let detail = body.get("detail").and_then(Value::as_str).map(|s| s.chars().take(2000).collect::<String>()).unwrap_or_else(|| old["detail"].as_str().unwrap_or("").to_string());
        let status = body.get("status").and_then(Value::as_str).unwrap_or(old["status"].as_str().unwrap_or("open")).to_string();
        if !["open","resolved"].contains(&status.as_str()) { return Err(ApiError::validation("invalid conflict status")); }
        let resolution = body.get("resolution").and_then(Value::as_str).map(|s| s.chars().take(1000).collect::<String>()).unwrap_or_else(|| old["resolution"].as_str().unwrap_or("").to_string());
        let now = now_utc(); let resolved_at = if status == "resolved" { Some(now.clone()) } else { None };
        conn.execute("UPDATE character_conflicts SET title=?,detail=?,status=?,resolution=?,resolved_at=?,updated_at=? WHERE id=? AND character_id=?", params![title, detail, status, resolution, resolved_at, now, cfid, cid])?;
        Ok(conn.query_row("SELECT * FROM character_conflicts WHERE id=?", params![cfid], conflict_view)?)
    }).await?; Ok(Json(v))
}
pub async fn delete_conflict(State(state): State<AppState>, headers: HeaderMap, AxumPath((cid, cfid)): AxumPath<(String,String)>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let v = db_task(&state, move |conn| { require_character_exists(&conn, &cid)?; let n = conn.execute("DELETE FROM character_conflicts WHERE id=? AND character_id=?", params![cfid, cid])?; if n == 0 { return Err(ApiError::new(StatusCode::NOT_FOUND, "conflict_not_found", "Conflict not found")); } Ok(json!({"deleted": true})) }).await?; Ok(Json(v))
}

pub async fn list_invitations(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let v = db_task(&state, move |conn| {
        require_character_exists(&conn, &cid)?;
        let mut stmt = conn.prepare("SELECT * FROM character_invitations WHERE character_id=? ORDER BY CASE status WHEN 'pending' THEN 0 WHEN 'done' THEN 1 ELSE 2 END, COALESCE(due_at,'9999') ASC, created_at DESC, id DESC")?;
        let items = stmt.query_map(params![cid], invitation_view)?.collect::<Result<Vec<_>,_>>()?;
        Ok(json!({"items": items}))
    }).await?; Ok(Json(v))
}
pub async fn create_invitation(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let title = body.get("title").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if title.is_empty() || title.chars().count() > 120 { return Err(ApiError::validation("invitation title must be 1..120 characters")); }
    let detail = body.get("detail").and_then(Value::as_str).unwrap_or("").trim().chars().take(2000).collect::<String>();
    let kind = body.get("kind").and_then(Value::as_str).unwrap_or("invite").to_string();
    if !["invite","event"].contains(&kind.as_str()) { return Err(ApiError::validation("invalid invitation kind")); }
    let due_at = body.get("due_at").and_then(Value::as_str).map(|s| s.trim().chars().take(40).collect::<String>()).filter(|s| !s.is_empty());
    let v = db_task(&state, move |conn| {
        require_character_exists(&conn, &cid)?;
        let id = new_id("inv"); let now = now_utc();
        conn.execute("INSERT INTO character_invitations(id,character_id,title,detail,kind,due_at,status,created_at,updated_at) VALUES(?,?,?,?,?,?, 'pending', ?, ?)", params![id, cid, title, detail, kind, due_at, now, now])?;
        Ok(conn.query_row("SELECT * FROM character_invitations WHERE id=?", params![id], invitation_view)?)
    }).await?; Ok(Json(v))
}
pub async fn update_invitation(State(state): State<AppState>, headers: HeaderMap, AxumPath((cid, iid)): AxumPath<(String,String)>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let v = db_task(&state, move |conn| {
        require_character_exists(&conn, &cid)?;
        let old = conn.query_row("SELECT * FROM character_invitations WHERE id=? AND character_id=?", params![iid, cid], invitation_view).optional()?.ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "invitation_not_found", "Invitation not found"))?;
        let title = body.get("title").and_then(Value::as_str).unwrap_or(old["title"].as_str().unwrap_or("")).to_string();
        if title.is_empty() || title.chars().count() > 120 { return Err(ApiError::validation("invitation title must be 1..120 characters")); }
        let detail = body.get("detail").and_then(Value::as_str).map(|s| s.chars().take(2000).collect::<String>()).unwrap_or_else(|| old["detail"].as_str().unwrap_or("").to_string());
        let kind = body.get("kind").and_then(Value::as_str).unwrap_or(old["kind"].as_str().unwrap_or("invite")).to_string();
        if !["invite","event"].contains(&kind.as_str()) { return Err(ApiError::validation("invalid invitation kind")); }
        let status = body.get("status").and_then(Value::as_str).unwrap_or(old["status"].as_str().unwrap_or("pending")).to_string();
        if !["pending","done","cancelled"].contains(&status.as_str()) { return Err(ApiError::validation("invalid invitation status")); }
        let due_at = if body.get("due_at").is_some() { body.get("due_at").and_then(Value::as_str).map(str::to_string) } else { old["due_at"].as_str().map(str::to_string) };
        conn.execute("UPDATE character_invitations SET title=?,detail=?,kind=?,due_at=?,status=?,updated_at=? WHERE id=? AND character_id=?", params![title, detail, kind, due_at, status, now_utc(), iid, cid])?;
        Ok(conn.query_row("SELECT * FROM character_invitations WHERE id=?", params![iid], invitation_view)?)
    }).await?; Ok(Json(v))
}
pub async fn delete_invitation(State(state): State<AppState>, headers: HeaderMap, AxumPath((cid, iid)): AxumPath<(String,String)>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let v = db_task(&state, move |conn| { require_character_exists(&conn, &cid)?; let n = conn.execute("DELETE FROM character_invitations WHERE id=? AND character_id=?", params![iid, cid])?; if n == 0 { return Err(ApiError::new(StatusCode::NOT_FOUND, "invitation_not_found", "Invitation not found")); } Ok(json!({"deleted": true})) }).await?; Ok(Json(v))
}
