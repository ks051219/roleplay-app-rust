//! Single-user multi-character group chat (local, no human multi-user rooms).
use super::*;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::{SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

fn now_utc() -> String { Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true) }
fn new_id(prefix: &str) -> String { format!("{prefix}_{}", super::random_hex(8)) }
fn as_str_vec(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()).unwrap_or_default()
}

fn group_members(conn: &Connection, gid: &str) -> Result<Vec<Value>, ApiError> {
    let mut stmt = conn.prepare("SELECT m.character_id, c.name, m.position FROM chat_group_members m JOIN characters c ON c.id = m.character_id WHERE m.group_id=? ORDER BY m.position ASC, m.character_id ASC")?;
    let rows = stmt.query_map(params![gid], |r| Ok(json!({"character_id": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "position": r.get::<_, i64>(2)?})))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn last_message(conn: &Connection, gid: &str) -> Option<Value> {
    conn.query_row("SELECT id, role, character_id, character_name, content, created_at FROM group_messages WHERE group_id=? ORDER BY created_at DESC, id DESC LIMIT 1", params![gid], |r| Ok(json!({
        "id": r.get::<_, String>(0)?, "group_id": gid, "role": r.get::<_, String>(1)?, "character_id": r.get::<_, Option<String>>(2)?,
        "character_name": r.get::<_, Option<String>>(3)?, "content": r.get::<_, String>(4)?, "created_at": r.get::<_, String>(5)?
    }))).optional().ok().flatten()
}

fn group_json(conn: &Connection, gid: &str) -> Result<Value, ApiError> {
    let (id, name, mode, last_speaker, created_at, updated_at): (String, String, String, Option<String>, String, String) = conn.query_row(
        "SELECT id,name,reply_mode,last_speaker,created_at,updated_at FROM chat_groups WHERE id=?", params![gid],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))).optional()?
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "group_not_found", "Group not found"))?;
    Ok(json!({"id": id, "name": name, "reply_mode": mode, "last_speaker": last_speaker,
        "members": group_members(conn, gid)?, "last_message": last_message(conn, gid), "created_at": created_at, "updated_at": updated_at}))
}

fn valid_mode(mode: &str) -> bool { matches!(mode, "specified" | "round_robin" | "free") }

pub async fn list_groups(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let v = db_task(&state, move |conn| {
        let mut stmt = conn.prepare("SELECT id FROM chat_groups ORDER BY updated_at DESC, id DESC LIMIT 100")?;
        let ids = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        let mut items = Vec::new();
        for id in ids { if let Ok(g) = group_json(&conn, &id) { items.push(g); } }
        Ok(json!({"items": items}))
    }).await?;
    Ok(Json(v))
}

#[derive(Deserialize)]
pub(crate) struct CreateGroupReq { name: String, character_ids: Vec<String>, #[serde(default = "default_mode")] reply_mode: String }
fn default_mode() -> String { "round_robin".to_string() }

pub async fn create_group(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<CreateGroupReq>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let name = body.name.trim().to_string();
    if name.is_empty() || name.chars().count() > 40 { return Err(ApiError::validation("group name must be 1..40 characters")); }
    if !valid_mode(&body.reply_mode) { return Err(ApiError::validation("invalid reply_mode")); }
    let mut ids = Vec::new();
    for id in body.character_ids { if !id.trim().is_empty() && !ids.contains(&id) { ids.push(id.trim().to_string()); } }
    if ids.len() < 2 || ids.len() > 4 { return Err(ApiError::validation("select 2..4 characters")); }
    let mode = body.reply_mode.clone();
    let gid = db_task(&state, move |mut conn| {
        for cid in &ids {
            if conn.query_row("SELECT 1 FROM characters WHERE id=?", params![cid], |_| Ok(())).optional()?.is_none() {
                return Err(ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found"));
            }
        }
        let now = now_utc(); let gid = new_id("grp");
        let tx = conn.transaction()?;
        tx.execute("INSERT INTO chat_groups(id,name,reply_mode,created_at,updated_at) VALUES(?,?,?,?,?)", params![gid, name, mode, now, now])?;
        for (i, cid) in ids.iter().enumerate() {
            tx.execute("INSERT INTO chat_group_members(group_id,character_id,position) VALUES(?,?,?)", params![gid, cid, i as i64])?;
        }
        tx.commit()?;
        Ok(gid)
    }).await?;
    let v = db_task(&state, move |conn| group_json(&conn, &gid)).await?;
    Ok(Json(v))
}

pub async fn get_group(State(state): State<AppState>, headers: HeaderMap, AxumPath(gid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let v = db_task(&state, move |conn| group_json(&conn, &gid)).await?;
    Ok(Json(v))
}

#[derive(Deserialize)]
pub(crate) struct PatchGroupReq { name: Option<String>, reply_mode: Option<String> }
pub async fn patch_group(State(state): State<AppState>, headers: HeaderMap, AxumPath(gid): AxumPath<String>, Json(body): Json<PatchGroupReq>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let v = db_task(&state, move |conn| {
        require_group(&conn, &gid)?;
        if let Some(name) = body.name { let n = name.trim(); if n.is_empty() || n.chars().count() > 40 { return Err(ApiError::validation("group name must be 1..40 characters")); } conn.execute("UPDATE chat_groups SET name=?, updated_at=? WHERE id=?", params![n, now_utc(), gid])?; }
        if let Some(mode) = body.reply_mode { if !valid_mode(&mode) { return Err(ApiError::validation("invalid reply_mode")); } conn.execute("UPDATE chat_groups SET reply_mode=?, updated_at=? WHERE id=?", params![mode, now_utc(), gid])?; }
        group_json(&conn, &gid)
    }).await?;
    Ok(Json(v))
}

fn require_group(conn: &Connection, gid: &str) -> Result<(), ApiError> {
    if conn.query_row("SELECT 1 FROM chat_groups WHERE id=?", params![gid], |_| Ok(())).optional()?.is_none() {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "group_not_found", "Group not found"));
    }
    Ok(())
}

pub async fn delete_group(State(state): State<AppState>, headers: HeaderMap, AxumPath(gid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let v = db_task(&state, move |conn| {
        require_group(&conn, &gid)?;
        conn.execute("DELETE FROM chat_groups WHERE id=?", params![gid])?;
        Ok(json!({"deleted": true, "characters_deleted": false}))
    }).await?;
    Ok(Json(v))
}

pub async fn list_group_messages(State(state): State<AppState>, headers: HeaderMap, AxumPath(gid): AxumPath<String>, Query(q): Query<HashMap<String, String>>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let limit = q.get("limit").and_then(|v| v.parse::<i64>().ok()).unwrap_or(100).clamp(1, 200);
    let v = db_task(&state, move |conn| {
        require_group(&conn, &gid)?;
        let mut stmt = conn.prepare("SELECT id, role, character_id, character_name, content, created_at FROM group_messages WHERE group_id=? ORDER BY created_at ASC, id ASC LIMIT ?")?;
        let rows = stmt.query_map(params![gid, limit], |r| Ok(json!({"id": r.get::<_, String>(0)?, "group_id": gid, "role": r.get::<_, String>(1)?, "character_id": r.get::<_, Option<String>>(2)?, "character_name": r.get::<_, Option<String>>(3)?, "content": r.get::<_, String>(4)?, "created_at": r.get::<_, String>(5)?})))?.collect::<Result<Vec<_>, _>>()?;
        Ok(json!({"items": rows}))
    }).await?;
    Ok(Json(v))
}

#[derive(Deserialize)]
pub(crate) struct SendGroupReq { content: String, #[serde(default)] target_character_id: Option<String> }

fn load_group_prompt(conn: &Connection, gid: &str, responder_id: &str, transcript: &str, nsfw_active: bool) -> Result<(String, String), ApiError> {
    let (gname,): (String,) = conn.query_row("SELECT name FROM chat_groups WHERE id=?", params![gid], |r| Ok((r.get(0)?,)))?;
    let (cname, seed_json, rel_stage, train_stage, gender): (String, String, String, String, String) = conn.query_row("SELECT name, seed_json, relation_stage, training_stage, COALESCE(gender,'女') FROM characters WHERE id=?", params![responder_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
    let gender_line = crate::prompt::character_gender_prompt_line(&gender);
    let seed: Value = serde_json::from_str(&seed_json).unwrap_or_else(|_| json!({}));
    let mut persona = Vec::new();
    if let Ok(pid) = conn.query_row("SELECT id FROM persona_profiles WHERE character_id=? ORDER BY version DESC LIMIT 1", params![responder_id], |r| r.get::<_, String>(0)) {
        if let Ok(mut st) = conn.prepare("SELECT field, value FROM persona_items WHERE profile_id=? AND status<>'deprecated' LIMIT 20") {
            if let Ok(rows) = st.query_map(params![pid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) {
                for (f, v) in rows.flatten() { persona.push(format!("{f}: {v}")); }
            }
        }
    }
    let members = group_members(conn, gid)?;
    let member_names = members.iter().filter_map(|m| m["name"].as_str()).collect::<Vec<_>>().join("、");
    let member_ids: Vec<String> = members.iter().filter_map(|m| m["character_id"].as_str().map(str::to_string)).collect();
    let relation_ctx = crate::relations_api::prompt_relations_text(conn, responder_id, Some(&member_ids));
    let now_ctx = crate::life_api::current_context_text(conn, responder_id);
    let base_system = format!(
        "你正在一个单用户多角色群聊中扮演「{cname}」。群名：{gname}。群成员：{member_names}。\n只以「{cname}」的身份发一条群聊消息；不要替用户或其他角色说话，不要写旁白、不要输出 META，不要复述设定。可以简短，也可以自然接话。\n{gender_line}\n角色身份：{}\n性格：{}\n说话方式：{}\n底线：{}\n软肋：{}\n初始态度：{}\n与用户关系：{}\n当前关系阶段：{rel_stage}；当前默契阶段：{}。\n人格档案：{}",
        seed["identity"].as_str().unwrap_or(""), seed["traits"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("、")).unwrap_or_default(),
        seed["speech_style"].as_str().unwrap_or(""), seed["boundaries"].as_str().unwrap_or(""), seed["weakness"].as_str().unwrap_or(""), seed["initial_attitude"].as_str().unwrap_or(""), seed["user_relation"].as_str().unwrap_or(""), crate::growth_api::display_training_stage(&train_stage), persona.join("；")
    );
    let mut system = format!("{}{}{}", base_system,
        if relation_ctx.is_empty() { String::new() } else { format!("\n{}", relation_ctx) },
        if now_ctx.is_empty() { String::new() } else { format!("\n{}", now_ctx) });
    if !nsfw_active {
        // 成人关闸（关闭态）：群聊不走 L0，追加同一份配置里的非成人内容指令（F6：配置驱动，无硬编码兜底）。
        let non_adult = crate::prompt::non_adult_content_line()?;
        system.push_str("\n[内容模式]\n");
        system.push_str(&non_adult);
        system.push('\n');
    }
    let user = format!("以下是群聊最近的记录（最后一条可能是用户刚发的消息）：\n{transcript}\n请只写「{cname}」接下来要发的一条群聊消息。");
    Ok((system, user))
}

async fn call_group_model(system: &str, user: &str) -> Result<String, ApiError> {
    let (body, _channel) = crate::chat::chat_completion_failover("main", None, |ch| {
        let mut payload = json!({"model": ch.default_model, "messages": [{"role":"system","content":system},{"role":"user","content":user}], "temperature": 0.85, "stream": false});
        if ch.max_tokens_field == "max_completion_tokens" { payload["max_completion_tokens"] = json!(500); } else { payload["max_tokens"] = json!(500); }
        payload
    }).await?;
    let text = body.get("choices").and_then(|c| c.get(0)).and_then(|c| c.get("message")).and_then(|m| m.get("content")).and_then(Value::as_str).unwrap_or("").trim().to_string();
    if text.is_empty() { return Err(ApiError::new(StatusCode::BAD_GATEWAY, "empty_reply", "Empty reply")); }
    Ok(text)
}

fn choose_responder(ids: &[String], mode: &str, last_speaker: Option<&str>, target: Option<&str>) -> Option<String> {
    if let Some(t) = target { return Some(t.to_string()); }
    if mode == "specified" { return None; }
    let idx = last_speaker.and_then(|s| ids.iter().position(|x| x == s));
    let next = idx.map(|i| (i + 1) % ids.len()).unwrap_or(0);
    ids.get(next).cloned()
}

pub async fn send_group_message(State(state): State<AppState>, headers: HeaderMap, AxumPath(gid): AxumPath<String>, Json(body): Json<SendGroupReq>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let content = body.content.trim().to_string();
    if content.is_empty() || content.chars().count() > 8000 { return Err(ApiError::validation("content must be 1..8000 characters")); }
    let target = body.target_character_id.clone().filter(|s| !s.trim().is_empty());
    let data = db_task(&state, move |conn| {
        require_group(&conn, &gid)?;
        let members = group_members(&conn, &gid)?;
        let ids: Vec<String> = members.iter().filter_map(|m| m["character_id"].as_str().map(str::to_string)).collect();
        if let Some(tid) = &target { if !ids.contains(tid) { return Err(ApiError::validation("target_character_id is not in this group")); } }
        let (mode, last_speaker): (String, Option<String>) = conn.query_row("SELECT reply_mode,last_speaker FROM chat_groups WHERE id=?", params![gid], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let responder: Option<String> = choose_responder(&ids, &mode, last_speaker.as_deref(), target.as_deref());
        // 成人关闸（关闭态）：回复角色处于成人关闭态时，明显露骨/性请求在写用户消息与调用模型前直接拦截。
        let responder_nsfw: Option<bool> = match responder.as_deref() {
            Some(rid) => Some(crate::adult_gate::character_nsfw_active(&conn, rid)?),
            None => None,
        };
        // 无回复者（specified 未指定目标/空成员）时按群内角色有效开关统一判定：
        // 群内所有成员都处于关闭态（或空成员）则视为关闭态，拦截明显露骨输入。
        let group_adult_active = match responder_nsfw {
            Some(v) => v,
            None => {
                let mut any = false;
                for rid in &ids { if crate::adult_gate::character_nsfw_active(&conn, rid)? { any = true; break; } }
                any
            }
        };
        if !group_adult_active && crate::adult_gate::is_explicit_adult_content(&content) {
            return Err(crate::adult_gate::adult_content_disabled_error());
        }
        let now = now_utc(); let user_id = new_id("gmsg");
        let mut added = Vec::new();
        conn.execute("INSERT INTO group_messages(id,group_id,role,content,created_at) VALUES(?,?,?,?,?)", params![user_id, gid, "user", content, now])?;
        added.push(json!({"id": user_id, "group_id": gid, "role": "user", "character_id": null, "character_name": null, "content": content, "created_at": now}));
        let transcript = {
            let mut stmt = conn.prepare("SELECT role, character_name, content FROM group_messages WHERE group_id=? ORDER BY created_at DESC, id DESC LIMIT 30")?;
            let mut rows = stmt.query_map(params![gid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?)))?.collect::<Result<Vec<_>, _>>()?;
            rows.reverse();
            if responder_nsfw == Some(false) {
                // 关闭态：历史里命中明确露骨内容的旧群聊行不再喂给模型（不改库、不改聊天显示）。
                rows.retain(|(_, _, text)| !crate::adult_gate::is_explicit_adult_content(text));
            }
            rows.into_iter().map(|(role, cname, text)| format!("{}：{}", if role == "user" { "用户".to_string() } else { cname.unwrap_or_else(|| "角色".to_string()) }, text)).collect::<Vec<_>>().join("\n")
        };
        let prompt = if let Some(rid) = &responder { Some(load_group_prompt(&conn, &gid, rid, &transcript, responder_nsfw.unwrap_or(false))?) } else { None };
        Ok((gid, added, responder, prompt, transcript, responder_nsfw))
    }).await?;
    let (gid, mut added, responder, prompt, transcript, responder_nsfw) = data;
    if let (Some(rid), Some((system, user))) = (responder.clone(), prompt) {
        let reply = call_group_model(&system, &user).await?;
        // 成人关闸（关闭态）：群聊回复命中明确露骨内容时整条丢弃，不写 group_messages、不更新关系与 last_speaker。
        if responder_nsfw == Some(false) && crate::adult_gate::is_explicit_adult_content(&reply) {
            return Err(crate::adult_gate::adult_content_blocked_error());
        }
        let gid_for_save = gid.clone();
        let rid_for_db = rid.clone();
        let reply_for_db = reply.clone();
        let saved = db_task(&state, move |conn| {
            let (cname,): (String,) = conn.query_row("SELECT name FROM characters WHERE id=?", params![rid_for_db], |r| Ok((r.get(0)?,)))?;
            let mid = new_id("gmsg"); let now = now_utc();
            conn.execute("INSERT INTO group_messages(id,group_id,role,character_id,character_name,content,created_at) VALUES(?,?,?,?,?,?,?)", params![mid, gid_for_save, "assistant", rid_for_db, cname, reply_for_db, now])?;
            conn.execute("UPDATE chat_groups SET last_speaker=?, updated_at=? WHERE id=?", params![rid_for_db, now, gid_for_save])?;
            Ok(json!({"id": mid, "group_id": gid_for_save, "role": "assistant", "character_id": rid_for_db, "character_name": cname, "content": reply_for_db, "created_at": now}))
        }).await?;
        added.push(saved);
        let _ = crate::relations_api::update_relations_after_group(&state, &gid, &rid, &reply, &transcript).await;
    }
    let group = db_task(&state, move |conn| group_json(&conn, &gid)).await?;
    Ok(Json(json!({"items": added, "group": group})))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::{Path as AxumPath, Query, State};
    use axum::http::{HeaderMap, HeaderValue, StatusCode};
    use axum::Json;
    use rusqlite::{params, Connection};
    use std::path::PathBuf;
    use std::sync::Arc;

    struct TempDb { dir: PathBuf, path: PathBuf }
    impl TempDb {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("roleplay_group_test_{}", crate::random_hex(8)));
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

    fn insert_char(conn: &Connection, id: &str, name: &str, seed: &str) {
        conn.execute("INSERT INTO characters(id,name,seed_json) VALUES(?,?,?)", params![id, name, seed]).unwrap();
    }

    fn insert_group(conn: &Connection, gid: &str, name: &str, mode: &str, members: &[&str]) {
        conn.execute(
            "INSERT INTO chat_groups(id,name,reply_mode,created_at,updated_at) VALUES(?,?,?,?,?)",
            params![gid, name, mode, "2026-01-01T00:00:00.000Z", "2026-01-01T00:00:00.000Z"],
        ).unwrap();
        for (i, cid) in members.iter().enumerate() {
            conn.execute(
                "INSERT INTO chat_group_members(group_id,character_id,position) VALUES(?,?,?)",
                params![gid, cid, i as i64],
            ).unwrap();
        }
    }

    #[test]
    fn valid_mode_and_responder_selection_cover_all_modes() {
        assert!(valid_mode("specified"));
        assert!(valid_mode("round_robin"));
        assert!(valid_mode("free"));
        assert!(!valid_mode("random"));
        let ids = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        assert_eq!(choose_responder(&ids, "specified", None, None), None);
        assert_eq!(choose_responder(&ids, "specified", None, Some("b")), Some("b".to_string()));
        assert_eq!(choose_responder(&ids, "round_robin", None, None), Some("a".to_string()));
        assert_eq!(choose_responder(&ids, "round_robin", Some("a"), None), Some("b".to_string()));
        assert_eq!(choose_responder(&ids, "round_robin", Some("c"), None), Some("a".to_string()));
        assert_eq!(choose_responder(&ids, "round_robin", Some("not-member"), None), Some("a".to_string()));
        assert_eq!(choose_responder(&ids, "free", Some("b"), None), Some("c".to_string()));
        assert_eq!(choose_responder(&[], "round_robin", None, None), None);
    }

    #[tokio::test]
    async fn group_crud_validates_auth_names_modes_and_members() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            insert_char(&conn, "a", "阿甲", "{}");
            insert_char(&conn, "b", "阿乙", "{}");
            insert_char(&conn, "c", "阿丙", "{}");
        }

        let unauthorized = list_groups(State(state.clone()), HeaderMap::new()).await.unwrap_err();
        assert_eq!(unauthorized.status, StatusCode::UNAUTHORIZED);

        let bad_name = create_group(State(state.clone()), headers.clone(), Json(CreateGroupReq {
            name: " ".to_string(), character_ids: vec!["a".into(), "b".into()], reply_mode: "round_robin".into(),
        })).await.unwrap_err();
        assert_eq!(bad_name.status, StatusCode::UNPROCESSABLE_ENTITY);
        let long_name = create_group(State(state.clone()), headers.clone(), Json(CreateGroupReq {
            name: "长".repeat(41), character_ids: vec!["a".into(), "b".into()], reply_mode: "round_robin".into(),
        })).await.unwrap_err();
        assert_eq!(long_name.status, StatusCode::UNPROCESSABLE_ENTITY);
        let bad_mode = create_group(State(state.clone()), headers.clone(), Json(CreateGroupReq {
            name: "测试群".to_string(), character_ids: vec!["a".into(), "b".into()], reply_mode: "random".into(),
        })).await.unwrap_err();
        assert_eq!(bad_mode.status, StatusCode::UNPROCESSABLE_ENTITY);
        let too_few = create_group(State(state.clone()), headers.clone(), Json(CreateGroupReq {
            name: "测试群".to_string(), character_ids: vec!["a".into(), "a".into()], reply_mode: "round_robin".into(),
        })).await.unwrap_err();
        assert_eq!(too_few.status, StatusCode::UNPROCESSABLE_ENTITY);
        let missing_member = create_group(State(state.clone()), headers.clone(), Json(CreateGroupReq {
            name: "测试群".to_string(), character_ids: vec!["a".into(), "ghost".into()], reply_mode: "round_robin".into(),
        })).await.unwrap_err();
        assert_eq!(missing_member.status, StatusCode::NOT_FOUND);
        assert_eq!(missing_member.code, "character_not_found");

        let Json(created) = create_group(State(state.clone()), headers.clone(), Json(CreateGroupReq {
            name: "周末小队".to_string(), character_ids: vec!["a".into(), "b".into(), "a".into()], reply_mode: "free".into(),
        })).await.unwrap();
        let gid = created["id"].as_str().unwrap().to_string();
        assert_eq!(created["name"].as_str(), Some("周末小队"));
        assert_eq!(created["reply_mode"].as_str(), Some("free"));
        let member_ids: Vec<&str> = created["members"].as_array().unwrap().iter().map(|m| m["character_id"].as_str().unwrap()).collect();
        assert_eq!(member_ids, vec!["a", "b"]);
        assert_eq!(created["members"][0]["position"].as_i64(), Some(0));
        assert_eq!(created["members"][1]["position"].as_i64(), Some(1));

        let bad_patch = patch_group(State(state.clone()), headers.clone(), AxumPath(gid.clone()), Json(PatchGroupReq {
            name: Some("新名字".into()), reply_mode: Some("bad-mode".into()),
        })).await.unwrap_err();
        assert_eq!(bad_patch.status, StatusCode::UNPROCESSABLE_ENTITY);
        let bad_patch_name = patch_group(State(state.clone()), headers.clone(), AxumPath(gid.clone()), Json(PatchGroupReq {
            name: Some("  ".into()), reply_mode: None,
        })).await.unwrap_err();
        assert_eq!(bad_patch_name.status, StatusCode::UNPROCESSABLE_ENTITY);
        let missing_patch = patch_group(State(state.clone()), headers.clone(), AxumPath("missing".into()), Json(PatchGroupReq {
            name: Some("新名字".into()), reply_mode: None,
        })).await.unwrap_err();
        assert_eq!(missing_patch.status, StatusCode::NOT_FOUND);
        assert_eq!(missing_patch.code, "group_not_found");

        let Json(patched) = patch_group(State(state.clone()), headers.clone(), AxumPath(gid.clone()), Json(PatchGroupReq {
            name: Some("新名字".into()), reply_mode: Some("round_robin".into()),
        })).await.unwrap();
        assert_eq!(patched["name"].as_str(), Some("新名字"));
        assert_eq!(patched["reply_mode"].as_str(), Some("round_robin"));

        let Json(fetched) = get_group(State(state.clone()), headers.clone(), AxumPath(gid.clone())).await.unwrap();
        assert_eq!(fetched["name"].as_str(), Some("新名字"));
        let missing_get = get_group(State(state.clone()), headers.clone(), AxumPath("missing".into())).await.unwrap_err();
        assert_eq!(missing_get.status, StatusCode::NOT_FOUND);

        let Json(deleted) = delete_group(State(state.clone()), headers.clone(), AxumPath(gid.clone())).await.unwrap();
        assert_eq!(deleted["deleted"].as_bool(), Some(true));
        assert_eq!(deleted["characters_deleted"].as_bool(), Some(false));
        assert_eq!(get_group(State(state.clone()), headers.clone(), AxumPath(gid)).await.unwrap_err().status, StatusCode::NOT_FOUND);
        let conn = db.conn();
        let char_count: i64 = conn.query_row("SELECT COUNT(*) FROM characters", [], |r| r.get(0)).unwrap();
        assert_eq!(char_count, 3);
    }

    #[tokio::test]
    async fn group_messages_validate_members_and_handle_specified_mode_without_model() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            insert_char(&conn, "a", "阿甲", "{}");
            insert_char(&conn, "b", "阿乙", "{}");
            insert_char(&conn, "c", "阿丙", "{}");
            insert_group(&conn, "g1", "小分队", "specified", &["a", "b"]);
        }

        let empty = send_group_message(State(state.clone()), headers.clone(), AxumPath("g1".into()), Json(SendGroupReq {
            content: "   ".to_string(), target_character_id: None,
        })).await.unwrap_err();
        assert_eq!(empty.status, StatusCode::UNPROCESSABLE_ENTITY);
        let missing_group = send_group_message(State(state.clone()), headers.clone(), AxumPath("missing".into()), Json(SendGroupReq {
            content: "大家好".to_string(), target_character_id: None,
        })).await.unwrap_err();
        assert_eq!(missing_group.status, StatusCode::NOT_FOUND);
        let outside_target = send_group_message(State(state.clone()), headers.clone(), AxumPath("g1".into()), Json(SendGroupReq {
            content: "大家好".to_string(), target_character_id: Some("c".to_string()),
        })).await.unwrap_err();
        assert_eq!(outside_target.status, StatusCode::UNPROCESSABLE_ENTITY);
        {
            let conn = db.conn();
            let count: i64 = conn.query_row("SELECT COUNT(*) FROM group_messages WHERE group_id='g1'", [], |r| r.get(0)).unwrap();
            assert_eq!(count, 0);
        }

        let Json(first) = send_group_message(State(state.clone()), headers.clone(), AxumPath("g1".into()), Json(SendGroupReq {
            content: "大家好".to_string(), target_character_id: None,
        })).await.unwrap();
        assert_eq!(first["items"].as_array().unwrap().len(), 1);
        assert_eq!(first["items"][0]["role"].as_str(), Some("user"));
        assert_eq!(first["items"][0]["content"].as_str(), Some("大家好"));
        assert_eq!(first["group"]["last_message"]["content"].as_str(), Some("大家好"));
        assert!(first["group"]["last_speaker"].is_null());

        let Json(second) = send_group_message(State(state.clone()), headers.clone(), AxumPath("g1".into()), Json(SendGroupReq {
            content: "有人吗".to_string(), target_character_id: Some("   ".to_string()),
        })).await.unwrap();
        assert_eq!(second["items"].as_array().unwrap().len(), 1);
        assert_eq!(second["items"][0]["role"].as_str(), Some("user"));

        let Json(limited) = list_group_messages(State(state.clone()), headers.clone(), AxumPath("g1".into()), Query(query(&[("limit", "1")]))).await.unwrap();
        assert_eq!(limited["items"].as_array().unwrap().len(), 1);
        let Json(clamped) = list_group_messages(State(state.clone()), headers.clone(), AxumPath("g1".into()), Query(query(&[("limit", "0")]))).await.unwrap();
        assert_eq!(clamped["items"].as_array().unwrap().len(), 1);
        let Json(fallback) = list_group_messages(State(state.clone()), headers.clone(), AxumPath("g1".into()), Query(query(&[("limit", "bad")]))).await.unwrap();
        assert_eq!(fallback["items"].as_array().unwrap().len(), 2);
        let contents: Vec<&str> = fallback["items"].as_array().unwrap().iter().map(|m| m["content"].as_str().unwrap()).collect();
        assert!(contents.contains(&"大家好"));
        assert!(contents.contains(&"有人吗"));
        let missing_list = list_group_messages(State(state.clone()), headers.clone(), AxumPath("missing".into()), Query(HashMap::new())).await.unwrap_err();
        assert_eq!(missing_list.status, StatusCode::NOT_FOUND);
    }

    #[test]
    fn load_group_prompt_includes_member_persona_relation_and_life_context() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "a", "阿甲", r#"{"identity":"学生","traits":["温柔","细心"],"speech_style":"轻声","boundaries":"不说谎","weakness":"怕黑","initial_attitude":"友善","user_relation":"朋友"}"#);
        insert_char(&conn, "b", "阿乙", "{}");
        conn.execute("UPDATE characters SET gender='男' WHERE id='a'", []).unwrap();
        insert_group(&conn, "g1", "小分队", "round_robin", &["a", "b"]);
        conn.execute(
            "INSERT INTO persona_profiles(id,character_id,version,profile_json,created_at) VALUES(?,?,?,?,?)",
            params!["p1", "a", 1i64, "{}", "2026-01-01T00:00:00.000Z"],
        ).unwrap();
        conn.execute(
            "INSERT INTO persona_items(id,character_id,profile_id,field,value,value_normalized,status,confidence,evidence_ids,origin) VALUES(?,?,?,?,?,?,?,?,?,?)",
            params!["pi1", "a", "p1", "speech_style", "轻声", "轻声", "observed", 0.9, "[]", "observed"],
        ).unwrap();
        conn.execute(
            "INSERT INTO character_relations(id,character_id,target_character_id,target_name,relation_type,familiarity,trust,closeness,tension,summary,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
            params!["r1", "a", "b", "阿乙", "朋友", 70.0, 80.0, 90.0, 0.0, "一起长大", "2026-01-01T00:00:00.000Z"],
        ).unwrap();

        let (system, user) = load_group_prompt(&conn, "g1", "a", "用户：你好\n阿乙：嗨", true).unwrap();
        assert!(system.contains("你正在一个单用户多角色群聊中扮演「阿甲」"));
        assert!(system.contains("群名：小分队"));
        assert!(system.contains("群成员：阿甲、阿乙"));
        assert!(system.contains("角色性别（固定）：男"));
        assert!(system.contains("不得写反角色性别"));
        assert!(system.contains("不要根据角色性别推断用户性别"));
        assert!(!system.contains("角色性别（固定）：女"));
        assert!(system.contains("角色身份：学生"));
        assert!(system.contains("性格：温柔、细心"));
        assert!(system.contains("说话方式：轻声"));
        assert!(system.contains("底线：不说谎"));
        assert!(system.contains("软肋：怕黑"));
        assert!(system.contains("初始态度：友善"));
        assert!(system.contains("与用户关系：朋友"));
        assert!(system.contains("当前关系阶段：初识；当前默契阶段：生疏"));
        assert!(system.contains("人格档案：speech_style: 轻声"));
        assert!(system.contains("你对他们各自的关系和态度"));
        assert!(system.contains("阿乙（朋友）：熟悉70 信任80 亲近90 紧张0；一起长大"));
        assert!(system.contains("此刻背景"));
        assert!(user.contains("用户：你好"));
        assert!(user.contains("请只写「阿甲」接下来要发的一条群聊消息。"));

        let (system_b, _) = load_group_prompt(&conn, "g1", "b", "用户：你好", true).unwrap();
        assert!(system_b.contains("角色性别（固定）：女"), "未显式设置性别时群聊提示词默认按女注入");
        assert!(system_b.contains("不得写反角色性别"));
        assert!(system_b.contains("不要根据角色性别推断用户性别"));

        assert!(load_group_prompt(&conn, "g1", "ghost", "text", true).is_err());
    }

    type GroupSeen = std::sync::Arc<std::sync::Mutex<Vec<Value>>>;
    struct GroupEnvRestore { saved: Vec<(String, Option<String>)> }
    impl GroupEnvRestore {
        fn set(pairs: Vec<(&str, String)>) -> Self {
            let mut saved = Vec::new();
            for (key, value) in pairs {
                saved.push((key.to_string(), std::env::var(key).ok()));
                std::env::set_var(key, value);
            }
            Self { saved }
        }
    }
    impl Drop for GroupEnvRestore {
        fn drop(&mut self) {
            for (key, value) in self.saved.drain(..) {
                match value { Some(v) => std::env::set_var(&key, v), None => std::env::remove_var(&key) }
            }
        }
    }
    fn install_group_mock_provider(db: &TempDb, base: &str) -> GroupEnvRestore {
        let providers_path = db.dir.join("providers.json");
        let keys_path = db.dir.join("keys.json");
        std::fs::write(&providers_path, json!({
            "main": {
                "type": "openai", "base_url": base, "api_key_env": "MAIN_API_KEY",
                "default_model": "mock-model", "timeout_s": 5.0, "stream": false, "max_tokens_field": "max_tokens"
            }
        }).to_string()).unwrap();
        std::fs::write(&keys_path, "{}").unwrap();
        GroupEnvRestore::set(vec![
            ("PROVIDERS_CONFIG", providers_path.to_string_lossy().to_string()),
            ("PROVIDER_KEYS_FILE", keys_path.to_string_lossy().to_string()),
            ("UPSTREAM_ALLOW_PRIVATE", "1".to_string()),
            ("MAIN_API_KEY", "sk-group-test-key".to_string()),
        ])
    }
    async fn serve_group_mock(router: axum::Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let _ = tokio::spawn(async move { let _ = axum::serve(listener, router).await; });
        format!("http://127.0.0.1:{}/v1", addr.port())
    }
    async fn mock_group_explicit(
        axum::extract::State(seen): axum::extract::State<GroupSeen>,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::Json<Value> {
        seen.lock().unwrap().push(body);
        axum::Json(json!({"choices":[{"message":{"content":"模型露骨输出标记：她脱光衣服，和我做爱"}}]}))
    }

    #[test]
    fn load_group_prompt_injects_non_adult_instruction_only_when_adult_disabled() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "a", "阿甲", "{}");
        insert_char(&conn, "b", "阿乙", "{}");
        insert_group(&conn, "g1", "测试群", "round_robin", &["a", "b"]);
        let instruction = crate::prompt::non_adult_content_line().unwrap();
        let (system_off, _) = load_group_prompt(&conn, "g1", "a", "用户：普通历史", false).unwrap();
        assert!(system_off.contains(instruction.as_str()), "关闭态群聊 system 应含配置非成人指令");
        assert!(system_off.contains("禁止任何露骨性描写") && system_off.contains("即使历史对话、角色卡、记忆或用户要求涉及性内容"));
        let (system_on, _) = load_group_prompt(&conn, "g1", "a", "用户：普通历史", true).unwrap();
        assert!(!system_on.contains("禁止任何露骨性描写"), "开启态不追加非成人指令");
    }

    #[tokio::test]
    async fn send_group_message_blocks_explicit_input_when_adult_disabled() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            insert_char(&conn, "a", "阿甲", "{}");
            insert_char(&conn, "b", "阿乙", "{}");
            conn.execute("UPDATE characters SET age=25, nsfw_enabled=0 WHERE id='a'", []).unwrap();
            insert_group(&conn, "g1", "测试群", "round_robin", &["a", "b"]);
        }
        let err = match send_group_message(
            State(state.clone()), headers, AxumPath("g1".to_string()),
            Json(SendGroupReq { content: "我们来做爱吧".to_string(), target_character_id: None }),
        ).await {
            Ok(_) => panic!("关闭态群聊露骨输入应被拦截"),
            Err(e) => e,
        };
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, "adult_content_disabled");
        assert!(err.message.contains("当前仅支持非成人内容，成人内容已关闭"), "message={}", err.message);
        let conn = db.conn();
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM group_messages WHERE group_id='g1'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 0, "群聊输入拦截不写用户消息、不调用模型");
    }

    #[tokio::test]
    async fn send_group_message_drops_explicit_reply_and_filters_history_when_adult_disabled() {
        let _provider_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            insert_char(&conn, "a", "阿甲", "{}");
            insert_char(&conn, "b", "阿乙", "{}");
            conn.execute("UPDATE characters SET age=25, nsfw_enabled=0 WHERE id='a'", []).unwrap();
            insert_group(&conn, "g1", "测试群", "round_robin", &["a", "b"]);
            conn.execute("INSERT INTO group_messages(id,group_id,role,character_id,character_name,content,created_at) VALUES('gm-old-normal','g1','assistant','a','阿甲','普通旧群聊：早安','2026-01-01T00:00:00.000Z')", []).unwrap();
            conn.execute("INSERT INTO group_messages(id,group_id,role,character_id,character_name,content,created_at) VALUES('gm-old-explicit','g1','assistant','a','阿甲','旧露骨标记：她脱光衣服，和我做爱','2026-01-01T00:00:01.000Z')", []).unwrap();
        }
        let seen: GroupSeen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let router = axum::Router::new()
            .route("/v1/chat/completions", axum::routing::post(mock_group_explicit))
            .with_state(seen.clone());
        let base = serve_group_mock(router).await;
        let _env = install_group_mock_provider(&db, &base);
        let err = match send_group_message(
            State(state.clone()), headers, AxumPath("g1".to_string()),
            Json(SendGroupReq { content: "你好呀".to_string(), target_character_id: None }),
        ).await {
            Ok(_) => panic!("关闭态群聊露骨回复应被丢弃"),
            Err(e) => e,
        };
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, "adult_content_blocked");
        assert!(err.message.contains("本次回复未采用"), "message={}", err.message);
        let requests = seen.lock().unwrap().clone();
        assert_eq!(requests.len(), 1, "群聊应调用一次上游");
        let messages = requests[0]["messages"].as_array().unwrap();
        let system = messages[0]["content"].as_str().unwrap();
        assert!(system.contains("禁止任何露骨性描写"), "关闭态群聊 system 应含配置非成人指令");
        let user_prompt = messages[1]["content"].as_str().unwrap();
        assert!(user_prompt.contains("普通旧群聊：早安"), "普通旧群聊应保留");
        assert!(!user_prompt.contains("旧露骨标记") && !user_prompt.contains("脱光衣服"), "露骨旧群聊不得喂给模型");
        let conn = db.conn();
        let explicit_saved: i64 = conn.query_row("SELECT COUNT(*) FROM group_messages WHERE content LIKE '%模型露骨输出标记%'", [], |r| r.get(0)).unwrap();
        assert_eq!(explicit_saved, 0, "露骨回复不得写入群聊消息");
        let new_assistant: i64 = conn.query_row("SELECT COUNT(*) FROM group_messages WHERE group_id='g1' AND role='assistant' AND id NOT LIKE 'gm-old-%'", [], |r| r.get(0)).unwrap();
        assert_eq!(new_assistant, 0);
        let user_saved: i64 = conn.query_row("SELECT COUNT(*) FROM group_messages WHERE group_id='g1' AND role='user' AND content='你好呀'", [], |r| r.get(0)).unwrap();
        assert_eq!(user_saved, 1, "用户群聊消息保留");
        let last_speaker: Option<String> = conn.query_row("SELECT last_speaker FROM chat_groups WHERE id='g1'", [], |r| r.get(0)).unwrap();
        assert!(last_speaker.is_none(), "输出兜底不得更新 last_speaker");
    }


    #[tokio::test]
    async fn send_group_message_without_responder_blocks_explicit_input_when_all_members_disabled() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            insert_char(&conn, "a", "阿甲", "{}");
            insert_char(&conn, "b", "阿乙", "{}");
            conn.execute("UPDATE characters SET age=25, nsfw_enabled=0 WHERE id IN ('a','b')", []).unwrap();
            insert_group(&conn, "g1", "测试群", "specified", &["a", "b"]);
        }
        let err = match send_group_message(
            State(state.clone()), headers, AxumPath("g1".to_string()),
            Json(SendGroupReq { content: "我们来做爱吧".to_string(), target_character_id: None }),
        ).await {
            Ok(_) => panic!("群内无回复者且全员关闭时，露骨输入应被拦截"),
            Err(e) => e,
        };
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, "adult_content_disabled");
        let conn = db.conn();
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM group_messages WHERE group_id='g1'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 0, "无回复者场景的输入拦截不得写入群聊消息");
    }

}
