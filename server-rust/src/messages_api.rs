//! Append-only message versions and non-streaming regeneration.

use super::*;
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::{SecondsFormat, Utc};
use serde_json::{json, Value};
use crate::chat::parse_reply_meta_with_name;

fn now_utc() -> String { Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true) }
fn new_id(prefix: &str) -> String { format!("{prefix}_{}", random_hex(8)) }

/// A1/空 version_group：把 NULL 与空串统一视为“尚无版本组”，用消息自身 id 作组键；
/// 与 chat::PROMPT_HISTORY_FILTER_SQL、state_api 重算的 COALESCE(NULLIF(version_group,''), id) 保持一致。
fn version_group_key(group: Option<&str>, fallback_id: &str) -> String {
    match group {
        Some(g) if !g.is_empty() => g.to_string(),
        _ => fallback_id.to_string(),
    }
}

/// A1/A2：重新生成时所带历史消息的查询（与主对话/舞台共用 chat::PROMPT_HISTORY_FILTER_SQL）：
/// 同一版本组只取最新一版；失败/取消回合的半截回复排除；对该回复重新生成的新版本照常保留。
pub(crate) fn regenerate_history_rows(
    conn: &Connection,
    chat_id: &str,
    character_id: &str,
    user_id: &str,
    user_created_at: &str,
) -> Result<Vec<(String, String)>, ApiError> {
    let sql = format!(
        "SELECT m.role, m.content, m.created_at FROM messages m \
         WHERE m.chat_id = ? AND m.character_id = ? AND m.role IN ('user','assistant') \
           AND (m.created_at < ? OR (m.created_at = ? AND m.id < ?)) \
           AND {} ORDER BY m.created_at ASC, m.id ASC",
        crate::chat::PROMPT_HISTORY_FILTER_SQL
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(
        params![chat_id, character_id, user_created_at, user_created_at, user_id],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)),
    )?.collect::<Result<Vec<_>, _>>()?;
    Ok(rows.into_iter().filter_map(|(role, text, created_at)| {
        let (clean, _) = clean_message_content(text, None);
        if clean.trim().is_empty() { None } else { Some((role, crate::prompt::format_history_message(&created_at, &clean))) }
    }).collect())
}

fn require_message(conn: &Connection, cid: &str, mid: &str) -> Result<(String,String,String,Option<String>,Option<String>,Option<String>), ApiError> {
    conn.query_row("SELECT chat_id, role, turn_id, created_at, version_group, structured_json FROM messages WHERE id=? AND character_id=?", params![mid, cid],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
        .optional()?.ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "not_found", "Message not found"))
}

fn append_version(conn: &Connection, cid: &str, target_id: &str, content: &str, role: &str, structured_json: Option<String>) -> Result<Value, ApiError> {
    let (chat_id, _role, turn_id, _created, group_opt, _struct) = require_message(conn, cid, target_id)?;
    // A1/空 version_group：NULL 与空串都视为“尚无版本组”，由目标消息自身 id 作为组键。
    let group = version_group_key(group_opt.as_deref(), target_id);
    let next: i64 = conn.query_row("SELECT COALESCE(MAX(version_no),1)+1 FROM messages WHERE chat_id=? AND (id=? OR version_group=?)", params![chat_id, group, group], |r| r.get(0))?;
    let id = new_id("msg");
    conn.execute("INSERT INTO messages(id,chat_id,character_id,role,content,turn_id,created_at,supersedes,version_group,version_no,structured_json,proactive,proactive_read) VALUES(?,?,?,?,?,?,?,?,?,?,?,0,1)",
        params![id, chat_id, cid, role, content, turn_id, now_utc(), target_id, group, next, structured_json])?;
    Ok(conn.query_row("SELECT * FROM messages WHERE id=?", params![id], |r| message_json(r, None))?)
}

pub async fn add_version(State(state): State<AppState>, headers: HeaderMap, AxumPath((cid, mid)): AxumPath<(String,String)>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let content = body.get("content").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if content.is_empty() || content.chars().count() > 8000 { return Err(ApiError::validation("content must be 1..8000 characters")); }
    let v = db_task(&state, move |conn| {
        require_character_exists(&conn, &cid)?;
        let (cid2, role, _, _, _, structured) = require_message(&conn, &cid, &mid)?;
        // A1/D1：编辑另存新版本时去掉“出戏失败”标记，由用户主动保存的新版本按正常最新版参与提示词。
        let kept = if role == "assistant" {
            structured.map(|raw| match serde_json::from_str::<Value>(&raw) {
                Ok(mut value) => {
                    if let Some(obj) = value.as_object_mut() { obj.remove("reply_failed"); }
                    value.to_string()
                }
                Err(_) => raw,
            })
        } else { None };
        let _ = cid2;
        let out = append_version(&conn, &cid, &mid, &content, &role, kept)?;
        if let Some(new_id) = out.get("id").and_then(Value::as_str) {
            let chat_id: Option<String> = conn.query_row("SELECT chat_id FROM messages WHERE id=?", params![new_id], |r| r.get(0)).optional()?;
            if let Some(chat_id) = chat_id { let _ = crate::state_api::recompute_state_for_chat(&conn, &cid, &chat_id); }
        }
        Ok(out)
    }).await?;
    Ok(Json(v))
}

pub async fn list_versions(State(state): State<AppState>, headers: HeaderMap, AxumPath((cid, mid)): AxumPath<(String,String)>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let v = db_task(&state, move |conn| {
        require_character_exists(&conn, &cid)?;
        let (chat_id, _, _, _, group_opt, _) = require_message(&conn, &cid, &mid)?;
        // A1/空 version_group：NULL 与空串都视为“尚无版本组”，由消息自身 id 作为组键。
        let group = version_group_key(group_opt.as_deref(), &mid);
        let mut stmt = conn.prepare("SELECT * FROM messages WHERE chat_id=? AND (id=? OR version_group=?) ORDER BY version_no ASC, created_at ASC, id ASC")?;
        let items = stmt.query_map(params![chat_id, group, group], |r| message_json(r, None))?.collect::<Result<Vec<_>,_>>()?;
        Ok(json!({"group": group, "items": items}))
    }).await?;
    Ok(Json(v))
}

pub async fn regenerate(State(state): State<AppState>, headers: HeaderMap, AxumPath((cid, mid)): AxumPath<(String,String)>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let gen = body.get("generation").cloned().unwrap_or_else(|| json!({}));
    // A10：存在但不是 JSON 整数的 generation 字段直接返回 422，不回退默认值。
    let pb = crate::chat::generation_integer_field(Some(&gen), "prompt_budget_tokens", "上下文预算")?
        .unwrap_or_else(|| env::var("PROMPT_BUDGET_TOKENS").ok().and_then(|v| v.parse().ok()).unwrap_or(8000));
    let mm = crate::chat::generation_integer_field(Some(&gen), "max_tokens", "回复长度")?
        .unwrap_or_else(|| env::var("MAIN_LLM_MAX_TOKENS").ok().and_then(|v| v.parse().ok()).unwrap_or(800));
    let (mm, pb) = crate::chat::normalize_generation_budget(mm, pb)?;
    let (chat_id, turn_id, user_text, history, mode, options_enabled, hook_mode, effective_max, regen_input_budget, word_gate_active, character_name) = db_task(&state, {
        let cid = cid.clone(); let mid = mid.clone();
        move |conn| {
            require_character_exists(&conn, &cid)?;
            let character_name: String = conn.query_row("SELECT name FROM characters WHERE id=?", params![cid], |r| r.get(0))?;
            let (chat_id, role, _turn, created, _group, structured) = require_message(&conn, &cid, &mid)?;
            if role != "assistant" { return Err(ApiError::validation("only assistant messages can be regenerated")); }
            let chat_kind: String = conn.query_row("SELECT kind FROM chats WHERE id=?", params![chat_id], |r| r.get(0)).unwrap_or_default();
            let user_row: Option<(String,String,String)> = conn.query_row("SELECT id, content, created_at FROM messages WHERE chat_id=? AND character_id=? AND role='user' AND created_at<=? ORDER BY created_at DESC, id DESC LIMIT 1", params![chat_id, cid, created], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
            let Some((uid, utext, ucreated)) = user_row else { return Err(ApiError::validation("no preceding user message")); };
            let history = regenerate_history_rows(&conn, &chat_id, &cid, &uid, &ucreated)?;
            let old: Value = structured.as_deref().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_else(|| json!({}));
            let mode = old.get("mode").and_then(Value::as_str).unwrap_or("chat").to_string();
            if !matches!(mode.as_str(), "chat" | "story" | "intimate" | "afterglow") {
                return Err(ApiError::validation("invalid mode"));
            }
            let options_enabled = old.get("options_enabled").and_then(Value::as_bool).unwrap_or(false);
            let hook_mode = old.get("hook_mode").and_then(Value::as_str).unwrap_or(if mode == "chat" { "off" } else { "auto" }).to_string();
            // A：普通聊天重新生成同样不允许露骨输入；小剧场无论成人开/关都不做离线词表硬闸。
            if chat_kind != "theater" && crate::adult_gate::is_explicit_adult_content(&utext) {
                return Err(crate::adult_gate::adult_content_disabled_error());
            }
            let (messages, effective_max, effective_prompt_budget) = crate::prompt::build_messages_with_effective_budget_detail(&conn, &cid, Some(&chat_id), &utext, &history, &mode, options_enabled, &hook_mode, Some(pb), Some(mm), &[])?;
            let input_budget = (effective_prompt_budget - effective_max).max(0);
            Ok((chat_id, _turn, utext, messages, mode, options_enabled, hook_mode, effective_max, input_budget, chat_kind != "theater", character_name))
        }
    }).await?;
    let max_tokens = effective_max;
    let temperature = gen.get("temperature").and_then(Value::as_f64)
        .unwrap_or_else(|| env::var("MAIN_LLM_TEMPERATURE").ok().and_then(|v| v.parse().ok()).unwrap_or(0.8));
    let (body_json, _channel) = crate::chat::chat_completion_with_phi_fallback("main", None, &history, Some(regen_input_budget), |ch, msgs| {
        let mut payload = json!({"model": ch.default_model, "messages": crate::prompt::strip_internal_message_markers(msgs), "stream": false, "temperature": temperature});
        if ch.max_tokens_field == "max_completion_tokens" {
            payload["max_completion_tokens"] = json!(max_tokens);
        } else {
            payload["max_tokens"] = json!(max_tokens);
        }
        for key in ["top_p", "frequency_penalty", "presence_penalty"] {
            if let Some(v) = gen.get(key).and_then(Value::as_f64) { payload[key] = json!(v); }
        }
        payload
    }).await?;
    let content = body_json.get("choices").and_then(|c| c.get(0)).and_then(|c| c.get("message")).and_then(|m| m.get("content"));
    let text = content.and_then(Value::as_str).map(str::to_string).or_else(|| content.and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|p| p.get("text").and_then(Value::as_str)).collect::<String>())).unwrap_or_default();
    // A：普通聊天重新生成的模型输出命中明确露骨内容时整条丢弃：不追加版本、不写 messages，
    // 回合标 failed + adult_content_blocked，不触发状态更新；小剧场不做离线词表硬闸。
    if word_gate_active && crate::adult_gate::is_explicit_adult_content(&text) {
        let turn_for_fail = turn_id.clone();
        db_task(&state, move |conn| -> Result<(), ApiError> {
            conn.execute(
                "UPDATE turns SET status='failed', error_code=?, completed_at=? WHERE id=?",
                params![crate::adult_gate::ADULT_BLOCKED_CODE, now_utc(), turn_for_fail],
            )?;
            Ok(())
        }).await?;
        return Err(crate::adult_gate::adult_content_blocked_error());
    }
    // C：上游 finish_reason=length 表示回复达到长度上限，不把半句当正常新版本写入；
    // 必须先于空正文判断，空正文 + length 也返回 response_truncated。
    let finish_reason = body_json.get("choices").and_then(|c| c.get(0)).and_then(|c| c.get("finish_reason")).and_then(Value::as_str);
    if finish_reason == Some("length") {
        let turn_for_fail = turn_id.clone();
        db_task(&state, move |conn| -> Result<(), ApiError> {
            conn.execute(
                "UPDATE turns SET status='failed', error_code='response_truncated', completed_at=? WHERE id=?",
                params![now_utc(), turn_for_fail],
            )?;
            Ok(())
        }).await?;
        return Err(ApiError::new(StatusCode::BAD_GATEWAY, "response_truncated", "回复达到长度上限，内容未写完，请重新生成或调大最大回复长度"));
    }
    if text.trim().is_empty() { return Err(ApiError::new(StatusCode::BAD_GATEWAY, "upstream_bad_response", "Upstream response content is empty")); }
    let (visible, mut structured) = parse_reply_meta_with_name(&text, &mode, options_enabled, &hook_mode, &character_name);
    let visible = if visible.trim().is_empty() { text.clone() } else { visible };
    let visible = crate::chat::strip_assistant_name_prefixes(&visible, &character_name);
    if visible.trim().is_empty() {
        // 仅角色名前缀（如“蒋娜：/娜娜：”）清洗后为空：走 failed upstream_bad_response，不追加空版本。
        let turn_for_fail = turn_id.clone();
        db_task(&state, move |conn| -> Result<(), ApiError> {
            conn.execute(
                "UPDATE turns SET status='failed', error_code='upstream_bad_response', completed_at=? WHERE id=?",
                params![now_utc(), turn_for_fail],
            )?;
            Ok(())
        }).await?;
        return Err(ApiError::new(StatusCode::BAD_GATEWAY, "upstream_bad_response", "Upstream response content is empty"));
    }
    let out_of_character = crate::chat::is_out_of_character_reply(&visible);
    if out_of_character { crate::chat::mark_out_of_character_reply(&mut structured); }
    let structured_json = if structured.as_object().map(|m| !m.is_empty()).unwrap_or(false) { Some(structured.to_string()) } else { None };
    let cid_for_state = cid.clone();
    let chat_for_state = chat_id.clone();
    let turn_for_state = turn_id.clone();
    let turn_for_db = turn_id.clone();
    let chat_for_db = chat_id.clone();
    let cid_for_db = cid.clone();
    let mid_for_db = mid.clone();
    let v = db_task(&state, move |mut conn| {
        let _ = user_text;
        let tx = conn.transaction()?;
        let out = append_version(&tx, &cid_for_db, &mid_for_db, &visible, "assistant", structured_json)?;
        if let Some(new_id) = out.get("id").and_then(Value::as_str) {
            let new_id = new_id.to_string();
            let now = now_utc();
            if out_of_character {
                // D1：出戏的新版本仍保留可查看，但本轮标失败并把 assistant_message_id 指向该失败版本，
                // 历史过滤因此排除它，且不触发出戏后的状态/成长更新。
                tx.execute(
                    "UPDATE turns SET status='failed', assistant_message_id=?, error_code='out_of_character', completed_at=? WHERE id=?",
                    params![new_id, now, turn_for_db],
                )?;
            } else {
                // D1：重新生成得到正常新版本时，同一事务内把回合恢复为完成；
                // 同时清掉被取代版本（含失败版本）留下的状态变更并重算状态快照，保证只反映最新版本。
                tx.execute(
                    "UPDATE turns SET status='done', assistant_message_id=?, error_code=NULL, completed_at=? WHERE id=?",
                    params![new_id, now, turn_for_db],
                )?;
                let group_key: String = tx.query_row(
                    "SELECT COALESCE(NULLIF(version_group, ''), id) FROM messages WHERE id=?",
                    params![new_id], |r| r.get(0),
                )?;
                tx.execute(
                    "DELETE FROM state_changes WHERE chat_id=? AND assistant_message_id IN ( \
                       SELECT m.id FROM messages m WHERE m.chat_id=? AND m.character_id=? AND m.role='assistant' \
                         AND COALESCE(NULLIF(m.version_group, ''), m.id) = ? AND m.id <> ?)",
                    params![chat_for_db, chat_for_db, cid_for_db, group_key, new_id],
                )?;
                crate::state_api::recompute_state_for_chat(&tx, &cid_for_db, &chat_for_db)
                    .map_err(|_| ApiError::internal())?;
            }
        }
        tx.commit()?;
        Ok(out)
    }).await?;
    let mut v = v;
    if out_of_character {
        if let Some(obj) = v.as_object_mut() {
            obj.insert("out_of_character".to_string(), json!(true));
            obj.insert("message".to_string(), json!("回复偏离角色，可长按重新生成"));
        }
    } else if let Some(new_id) = v.get("id").and_then(Value::as_str) {
        let _ = crate::state_api::update_state_after_turn(&state, &cid_for_state, &chat_for_state, &turn_for_state, new_id).await;
    }
    Ok(Json(v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    type Seen = Arc<Mutex<Vec<Value>>>;
    const TEST_KEY_ENV: &str = "ROLEPLAY_MESSAGES_TEST_KEY";

    struct TempDb { dir: PathBuf, path: PathBuf }
    impl TempDb {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("roleplay_messages_test_{}", random_hex(8)));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("test.db");
            crate::init_db(&path).unwrap();
            Self { dir, path }
        }
        fn conn(&self) -> Connection { crate::open_conn(&self.path).unwrap() }
        fn state(&self) -> AppState {
            AppState {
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

    fn auth_headers(state: &AppState) -> HeaderMap {
        let conn = crate::open_conn(&state.db_path).unwrap();
        let pv = crate::effective_password_pv(&conn, &state.cfg);
        let (token, _) = crate::sign_token(&state.cfg, &pv);
        let mut headers = HeaderMap::new();
        headers.insert("authorization", HeaderValue::from_str(&format!("Bearer {token}")).unwrap());
        headers
    }

    struct EnvRestore { saved: Vec<(String, Option<String>)> }
    impl EnvRestore {
        fn set(pairs: Vec<(&str, String)>) -> Self {
            let mut saved = Vec::new();
            for (key, value) in pairs {
                saved.push((key.to_string(), std::env::var(key).ok()));
                std::env::set_var(key, value);
            }
            Self { saved }
        }
    }
    impl Drop for EnvRestore {
        fn drop(&mut self) {
            for (key, value) in self.saved.drain(..) {
                match value {
                    Some(v) => std::env::set_var(&key, v),
                    None => std::env::remove_var(&key),
                }
            }
        }
    }

    /// 把 main 通道指向本地 mock 服务；调用方需先持有 chat::PROVIDER_ENV_LOCK。
    fn install_mock_provider(db: &TempDb, base_url: &str) -> EnvRestore {
        let providers_path = db.dir.join("providers.json");
        let keys_path = db.dir.join("keys.json");
        std::fs::write(&providers_path, json!({
            "main": {
                "type": "openai",
                "base_url": base_url,
                "api_key_env": TEST_KEY_ENV,
                "default_model": "mock-model",
                "timeout_s": 5.0,
                "stream": false,
                "max_tokens_field": "max_tokens"
            }
        }).to_string()).unwrap();
        std::fs::write(&keys_path, "{}").unwrap();
        EnvRestore::set(vec![
            ("PROVIDERS_CONFIG", providers_path.to_string_lossy().to_string()),
            ("PROVIDER_KEYS_FILE", keys_path.to_string_lossy().to_string()),
            ("UPSTREAM_ALLOW_PRIVATE", "1".to_string()),
            (TEST_KEY_ENV, "sk-test-messages-key".to_string()),
        ])
    }

    async fn serve_router(router: axum::Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let _ = tokio::spawn(async move { let _ = axum::serve(listener, router).await; });
        format!("http://127.0.0.1:{}/v1", addr.port())
    }

    async fn mock_chat_ok(State(seen): State<Seen>, Json(body): Json<Value>) -> Json<Value> {
        seen.lock().unwrap().push(body);
        Json(json!({"choices": [{"message": {"content": "重新生成后的正常回复"}}]}))
    }

    async fn mock_chat_ooc(State(seen): State<Seen>, Json(body): Json<Value>) -> Json<Value> {
        seen.lock().unwrap().push(body);
        Json(json!({"choices": [{"message": {"content": "对不起，我是 AI，不能继续"}}]}))
    }

    async fn mock_chat_explicit(State(seen): State<Seen>, Json(body): Json<Value>) -> Json<Value> {
        seen.lock().unwrap().push(body);
        Json(json!({"choices": [{"message": {"content": "她脱光衣服，和我做爱"}}]}))
    }

    async fn mock_chat_length(State(seen): State<Seen>, Json(body): Json<Value>) -> Json<Value> {
        seen.lock().unwrap().push(body);
        Json(json!({"choices": [{"message": {"content": "被截断的半句"}, "finish_reason": "length"}]}))
    }

    async fn mock_chat_empty_length(State(seen): State<Seen>, Json(body): Json<Value>) -> Json<Value> {
        seen.lock().unwrap().push(body);
        Json(json!({"choices": [{"message": {"content": ""}, "finish_reason": "length"}]}))
    }

    async fn mock_chat_named_prefix(State(seen): State<Seen>, Json(body): Json<Value>) -> Json<Value> {
        seen.lock().unwrap().push(body);
        Json(json!({"choices": [{"message": {"content": "蒋娜：第一句\n娜娜：第二句\n她说：保留"}}]}))
    }

    async fn mock_chat_prefix_only(State(seen): State<Seen>, Json(body): Json<Value>) -> Json<Value> {
        seen.lock().unwrap().push(body);
        Json(json!({"choices": [{"message": {"content": "蒋娜：\n娜娜："}}]}))
    }

    fn insert_character_chat(conn: &Connection) {
        conn.execute(
            "INSERT INTO characters(id,name,seed_json,age,nsfw_enabled,created_at,updated_at) VALUES('c1','测试角色','{}',25,0,'2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')",
            [],
        ).unwrap();
        conn.execute(
            "INSERT INTO chats(id,character_id,title,kind,created_at,updated_at) VALUES('chat-1','c1','普通聊天','normal','2026-01-01T00:00:00.000Z','2030-01-01T00:00:00.000Z')",
            [],
        ).unwrap();
        conn.execute("UPDATE characters SET active_chat_id='chat-1' WHERE id='c1'", []).unwrap();
    }

    fn insert_turn(conn: &Connection, id: &str, seq: i64, status: &str, error_code: Option<&str>, assistant_message_id: Option<&str>) {
        conn.execute(
            "INSERT INTO turns(id,character_id,chat_id,seq,status,error_code,assistant_message_id,completed_at) VALUES(?,?,?,?,?,?,?,?)",
            params![id, "c1", "chat-1", seq, status, error_code, assistant_message_id, "2026-01-01T00:00:02.000Z"],
        ).unwrap();
    }

    fn insert_message(
        conn: &Connection, id: &str, role: &str, content: &str, turn_id: &str,
        created_at: &str, version_group: Option<&str>, version_no: i64, structured_json: Option<&str>,
    ) {
        conn.execute(
            "INSERT INTO messages(id,chat_id,character_id,role,content,turn_id,created_at,version_group,version_no,structured_json) \
             VALUES(?,?,?,?,?,?,?,?,?,?)",
            params![id, "chat-1", "c1", role, content, turn_id, created_at, version_group, version_no, structured_json],
        ).unwrap();
    }

    fn state_mood_values(conn: &Connection) -> Vec<String> {
        let mut stmt = conn.prepare("SELECT value_json FROM state_values WHERE chat_id='chat-1' AND name='mood'").unwrap();
        let rows = stmt.query_map([], |r| r.get::<_, String>(0)).unwrap();
        rows.map(|r| r.unwrap()).collect()
    }

    #[tokio::test]
    async fn append_version_and_list_versions_treat_blank_version_group_as_unversioned() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let conn = db.conn();
        insert_character_chat(&conn);
        insert_turn(&conn, "t-bg", 1, "done", None, Some("msg-old"));
        insert_message(&conn, "u-bg", "user", "用户消息BG", "t-bg", "2026-01-01T00:00:00.000Z", None, 1, None);
        // 旧数据：空字符串 version_group（历史遗留的一些客户端写法）。
        insert_message(&conn, "msg-old", "assistant", "空组旧版本回复", "t-bg", "2026-01-01T00:00:01.000Z", Some(""), 1, None);

        let new_row = append_version(&conn, "c1", "msg-old", "空组新版本回复", "assistant", None).unwrap();
        let new_id = new_row["id"].as_str().unwrap().to_string();
        assert_eq!(new_row["version_group"].as_str(), Some("msg-old"), "空串应归并为目标消息 id");
        assert_eq!(new_row["version_no"].as_i64(), Some(2));

        // NULL version_group 的旧消息同样归并为自身 id。
        insert_turn(&conn, "t-null", 2, "done", None, Some("msg-null"));
        insert_message(&conn, "u-null", "user", "用户消息NULL", "t-null", "2026-01-01T00:01:00.000Z", None, 1, None);
        insert_message(&conn, "msg-null", "assistant", "空NULL旧版回复", "t-null", "2026-01-01T00:01:01.000Z", None, 1, None);
        let null_row = append_version(&conn, "c1", "msg-null", "空NULL新版回复", "assistant", None).unwrap();
        assert_eq!(null_row["version_group"].as_str(), Some("msg-null"));
        assert_eq!(null_row["version_no"].as_i64(), Some(2));

        let Json(versions_old) = list_versions(State(state.clone()), headers.clone(), AxumPath(("c1".to_string(), "msg-old".to_string()))).await.unwrap();
        assert_eq!(versions_old["group"].as_str(), Some("msg-old"));
        assert_eq!(versions_old["items"].as_array().unwrap().len(), 2, "空 version_group 的旧消息与新版本应同组");
        let Json(versions_new) = list_versions(State(state.clone()), headers.clone(), AxumPath(("c1".to_string(), new_id.clone()))).await.unwrap();
        assert_eq!(versions_new["group"].as_str(), Some("msg-old"));
        assert_eq!(versions_new["items"].as_array().unwrap().len(), 2);

        let history = regenerate_history_rows(&conn, "chat-1", "c1", "zzz", "2999-01-01T00:00:00.000Z").unwrap();
        let text = history.iter().map(|(_, c)| c.as_str()).collect::<Vec<_>>().join("\n");
        assert!(text.contains("空组新版本回复"), "新版应进入历史");
        assert!(!text.contains("空组旧版本回复"), "空 version_group 旧版不得与新版本一起发给模型");
        assert!(text.contains("空NULL新版回复"));
        assert!(!text.contains("空NULL旧版回复"));
    }

    const OOC_OLD_STRUCTURED: &str = r#"{"reply_failed":"out_of_character","mode":"chat","options_enabled":false,"hook_mode":"off"}"#;

    fn insert_failed_ooc_fixture(conn: &Connection) {
        insert_character_chat(conn);
        conn.execute(
            "INSERT INTO state_defs(id,character_id,chat_id,name,label,kind,options_json,initial_json,allow_remove,enabled,sort_order,created_at,updated_at) \
             VALUES('sd-mood','c1',NULL,'mood','心情','string','[]','\"平静\"',0,1,0,'2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')",
            [],
        ).unwrap();
        insert_turn(conn, "t-1", 1, "failed", Some("out_of_character"), Some("a-old"));
        insert_message(conn, "u-1", "user", "用户消息D1", "t-1", "2026-01-01T00:00:00.000Z", None, 1, None);
        insert_message(conn, "a-old", "assistant", "对不起，我是 AI，不能继续", "t-1", "2026-01-01T00:00:01.000Z", Some(""), 1, Some(OOC_OLD_STRUCTURED));
        conn.execute(
            "INSERT INTO state_changes(id,character_id,chat_id,turn_id,assistant_message_id,version_group,version_no,op,name,payload_json,created_at) \
             VALUES('sc-old','c1','chat-1','t-1','a-old',NULL,1,'set','mood','{\"value\":\"失败版本状态\"}','2026-01-01T00:00:03.000Z')",
            [],
        ).unwrap();
        conn.execute(
            "INSERT INTO state_values(chat_id,name,value_json,updated_turn_id,updated_at) VALUES('chat-1','mood','\"失败版本状态\"','t-1','2026-01-01T00:00:03.000Z')",
            [],
        ).unwrap();
    }

    #[tokio::test]
    async fn regenerate_after_out_of_character_failure_restores_turn_state_and_history() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        {
            let conn = db.conn();
            insert_failed_ooc_fixture(&conn);
        }
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_chat_ok)).with_state(seen.clone());
        let base = serve_router(router).await;
        let _env = install_mock_provider(&db, &base);
        let state = db.state();
        let headers = auth_headers(&state);

        let Json(v) = regenerate(
            State(state.clone()), headers.clone(), AxumPath(("c1".to_string(), "a-old".to_string())),
            Json(json!({"generation": {"max_tokens": 8192, "prompt_budget_tokens": 4000}})),
        ).await.unwrap();
        let new_id = v["id"].as_str().unwrap().to_string();
        assert_ne!(new_id, "a-old");
        assert_eq!(v["content"].as_str(), Some("重新生成后的正常回复"));
        assert_eq!(v["version_no"].as_i64(), Some(2));
        assert_eq!(v["version_group"].as_str(), Some("a-old"));

        // C：上游 payload 使用用户请求的 max_tokens，不再被提示词阶段缩短。
        let seen_payload = seen.lock().unwrap()[0].clone();
        let sent_max = seen_payload["max_tokens"].as_i64().expect("upstream payload max_tokens");
        assert_eq!(sent_max, 8192, "上游 max_tokens 不应被静默缩短");

        let conn = db.conn();
        let (status, error_code, assistant_id, completed_at): (String, Option<String>, Option<String>, Option<String>) = conn.query_row(
            "SELECT status, error_code, assistant_message_id, completed_at FROM turns WHERE id='t-1'",
            [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        ).unwrap();
        assert_eq!(status, "done", "正常新版本必须把回合恢复为完成");
        assert_eq!(error_code, None, "必须清空失败错误码");
        assert_eq!(assistant_id.as_deref(), Some(new_id.as_str()));
        assert!(completed_at.is_some());

        let old_count: i64 = conn.query_row("SELECT COUNT(*) FROM messages WHERE id='a-old' AND content='对不起，我是 AI，不能继续'", [], |r| r.get(0)).unwrap();
        assert_eq!(old_count, 1, "旧失败版本仍可查看");
        let residual_changes: i64 = conn.query_row("SELECT COUNT(*) FROM state_changes WHERE assistant_message_id='a-old'", [], |r| r.get(0)).unwrap();
        assert_eq!(residual_changes, 0, "被取代的失败版本状态变更不得残留");
        assert!(state_mood_values(&conn).is_empty(), "状态值应由最新版本重算，不保留失败版本影响");
        let snapshot = crate::state_api::snapshot_for(&conn, "c1", Some("chat-1")).unwrap();
        assert_eq!(snapshot["items"][0]["value"], json!("平静"), "快照应回到最新版本（无有效变更时取初始值）");

        let history = regenerate_history_rows(&conn, "chat-1", "c1", "zzz", "2999-01-01T00:00:00.000Z").unwrap();
        let text = history.iter().map(|(_, c)| c.as_str()).collect::<Vec<_>>().join("\n");
        assert!(text.contains("] 用户消息D1"), "重新生成历史应带消息时间前缀");
        assert!(text.contains("] 重新生成后的正常回复"));
        assert!(text.contains("用户消息D1"));
        assert!(text.contains("重新生成后的正常回复"), "正常新版本应进入后续历史");
        assert!(!text.contains("对不起，我是 AI，不能继续"), "失败版本不得进入后续历史");

        let Json(versions) = list_versions(State(state.clone()), headers.clone(), AxumPath(("c1".to_string(), "a-old".to_string()))).await.unwrap();
        let items = versions["items"].as_array().unwrap();
        assert_eq!(items.len(), 2, "失败旧版与正常新版都应保留在版本列表");
        assert_eq!(items.last().unwrap()["id"].as_str(), Some(new_id.as_str()));
    }

    #[tokio::test]
    async fn regenerate_out_of_character_reply_marks_turn_failed_and_excluded_from_history() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        {
            let conn = db.conn();
            insert_character_chat(&conn);
            insert_turn(&conn, "t-ooc", 1, "done", None, Some("a-ok"));
            insert_message(&conn, "u-ooc", "user", "用户消息OOC重生成", "t-ooc", "2026-01-01T00:00:00.000Z", None, 1, None);
            insert_message(&conn, "a-ok", "assistant", "旧的正常版本回复", "t-ooc", "2026-01-01T00:00:01.000Z", None, 1, Some(r#"{"mode":"chat","options_enabled":false,"hook_mode":"off"}"#));
        }
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_chat_ooc)).with_state(seen.clone());
        let base = serve_router(router).await;
        let _env = install_mock_provider(&db, &base);
        let state = db.state();
        let headers = auth_headers(&state);

        let Json(v) = regenerate(
            State(state.clone()), headers.clone(), AxumPath(("c1".to_string(), "a-ok".to_string())),
            Json(json!({"generation": {"max_tokens": 800, "prompt_budget_tokens": 8000}})),
        ).await.unwrap();
        assert_eq!(v["out_of_character"].as_bool(), Some(true));
        let new_id = v["id"].as_str().unwrap().to_string();
        let conn = db.conn();
        let (status, error_code, assistant_id): (String, Option<String>, Option<String>) = conn.query_row(
            "SELECT status, error_code, assistant_message_id FROM turns WHERE id='t-ooc'",
            [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).unwrap();
        assert_eq!(status, "failed");
        assert_eq!(error_code.as_deref(), Some("out_of_character"));
        assert_eq!(assistant_id.as_deref(), Some(new_id.as_str()));
        let (stored, structured): (String, Option<String>) = conn.query_row(
            "SELECT content, structured_json FROM messages WHERE id=?", params![new_id], |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(stored, "对不起，我是 AI，不能继续", "出戏原文仍保留可查看");
        assert!(structured.unwrap_or_default().contains("out_of_character"));

        let history = regenerate_history_rows(&conn, "chat-1", "c1", "zzz", "2999-01-01T00:00:00.000Z").unwrap();
        let text = history.iter().map(|(_, c)| c.as_str()).collect::<Vec<_>>().join("\n");
        assert!(text.contains("用户消息OOC重生成"));
        assert!(!text.contains("对不起，我是 AI，不能继续"), "出戏新版本不得进入历史");
        assert!(!text.contains("旧的正常版本回复"), "被出戏新版本取代的旧版也不进入历史");
    }

    #[tokio::test]
    async fn regenerate_normal_chat_injects_non_adult_prompt_and_keeps_normal_input() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        {
            let conn = db.conn();
            insert_character_chat(&conn);
            insert_turn(&conn, "t-exp-input", 1, "done", None, Some("a-exp-input"));
            insert_message(&conn, "u-exp-input", "user", "今天吃什么", "t-exp-input", "2026-01-01T00:00:00.000Z", None, 1, None);
            insert_message(&conn, "a-exp-input", "assistant", "旧的正常回复", "t-exp-input", "2026-01-01T00:00:01.000Z", None, 1, Some(r#"{"mode":"chat","options_enabled":false,"hook_mode":"off"}"#));
        }
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_chat_ok)).with_state(seen.clone());
        let base = serve_router(router).await;
        let _env = install_mock_provider(&db, &base);
        let state = db.state();
        let headers = auth_headers(&state);
        let Json(v) = regenerate(
            State(state.clone()), headers, AxumPath(("c1".to_string(), "a-exp-input".to_string())),
            Json(json!({"generation": {"max_tokens": 800, "prompt_budget_tokens": 8000}})),
        ).await.unwrap();
        assert_eq!(v["content"].as_str(), Some("重新生成后的正常回复"));
        let payloads = seen.lock().unwrap().clone();
        assert_eq!(payloads.len(), 1);
        let msgs = payloads[0]["messages"].as_array().unwrap();
        let all: String = msgs.iter().filter_map(|m| m["content"].as_str()).collect::<Vec<_>>().join("\n");
        assert!(all.contains("今天吃什么"));
        let system_full: String = msgs.iter().filter(|m| m["role"].as_str() == Some("system"))
            .filter_map(|m| m["content"].as_str()).collect::<Vec<_>>().join("\n");
        let system = system_full.as_str();
        let non_adult = crate::prompt::non_adult_content_line().unwrap();
        assert!(system.contains(non_adult.as_str()), "普通聊天重新生成应恢复注入 non_adult_line");
        assert!(system.contains("[内容模式]") && !system.contains("内容模式：成人向（18+）"));
        assert!(!all.contains("【创作授权】") && !all.contains("亲密程度：") && !all.contains("物化："));
    }

    #[tokio::test]
    async fn regenerate_blocks_explicit_input_for_normal_chat() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        {
            let conn = db.conn();
            insert_character_chat(&conn);
            insert_turn(&conn, "t-exp-input", 1, "done", None, Some("a-exp-input"));
            insert_message(&conn, "u-exp-input", "user", "过来，给我口", "t-exp-input", "2026-01-01T00:00:00.000Z", None, 1, None);
            insert_message(&conn, "a-exp-input", "assistant", "旧的正常回复", "t-exp-input", "2026-01-01T00:00:01.000Z", None, 1, Some(r#"{"mode":"chat","options_enabled":false,"hook_mode":"off"}"#));
        }
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_chat_ok)).with_state(seen.clone());
        let base = serve_router(router).await;
        let _env = install_mock_provider(&db, &base);
        let state = db.state();
        let headers = auth_headers(&state);
        let err = regenerate(
            State(state.clone()), headers, AxumPath(("c1".to_string(), "a-exp-input".to_string())),
            Json(json!({"generation": {"max_tokens": 800, "prompt_budget_tokens": 8000}})),
        ).await.err().expect("普通聊天重新生成显式输入必须被拦截");
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, crate::adult_gate::ADULT_DISABLED_CODE);
        assert!(seen.lock().unwrap().is_empty(), "拦截前不得调用上游");
        let count: i64 = db.conn().query_row("SELECT COUNT(*) FROM messages WHERE chat_id='chat-1'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 2, "不得追加版本");
    }

    #[tokio::test]
    async fn regenerate_blocks_explicit_reply_for_normal_chat() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        {
            let conn = db.conn();
            insert_character_chat(&conn);
            insert_turn(&conn, "t-exp-out", 1, "done", None, Some("a-exp-ok"));
            insert_message(&conn, "u-exp-out", "user", "普通用户消息", "t-exp-out", "2026-01-01T00:00:00.000Z", None, 1, None);
            insert_message(&conn, "a-exp-ok", "assistant", "旧的正常回复", "t-exp-out", "2026-01-01T00:00:01.000Z", None, 1, Some(r#"{"mode":"chat","options_enabled":false,"hook_mode":"off"}"#));
        }
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_chat_explicit)).with_state(seen.clone());
        let base = serve_router(router).await;
        let _env = install_mock_provider(&db, &base);
        let state = db.state();
        let headers = auth_headers(&state);
        let err = regenerate(
            State(state.clone()), headers, AxumPath(("c1".to_string(), "a-exp-ok".to_string())),
            Json(json!({"generation": {"max_tokens": 800, "prompt_budget_tokens": 8000}})),
        ).await.err().expect("普通聊天露骨回复不得作为正常新版本写入");
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, crate::adult_gate::ADULT_BLOCKED_CODE);
        assert_eq!(seen.lock().unwrap().len(), 1);
        let conn = db.conn();
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM messages WHERE chat_id='chat-1'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 2, "不得追加露骨新版本");
        let (status, error_code): (String, Option<String>) = conn.query_row("SELECT status, error_code FROM turns WHERE id='t-exp-out'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(status, "failed");
        assert_eq!(error_code.as_deref(), Some(crate::adult_gate::ADULT_BLOCKED_CODE));
    }

    #[tokio::test]
    async fn regenerate_response_truncated_marks_failed_without_new_version() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        {
            let conn = db.conn();
            insert_character_chat(&conn);
            insert_turn(&conn, "t-len", 1, "done", None, Some("a-len"));
            insert_message(&conn, "u-len", "user", "普通用户消息", "t-len", "2026-01-01T00:00:00.000Z", None, 1, None);
            insert_message(&conn, "a-len", "assistant", "旧的正常回复", "t-len", "2026-01-01T00:00:01.000Z", None, 1, Some(r#"{"mode":"chat","options_enabled":false,"hook_mode":"off"}"#));
        }
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_chat_length)).with_state(seen.clone());
        let base = serve_router(router).await;
        let _env = install_mock_provider(&db, &base);
        let state = db.state();
        let headers = auth_headers(&state);
        let err = regenerate(
            State(state.clone()), headers, AxumPath(("c1".to_string(), "a-len".to_string())),
            Json(json!({"generation": {"max_tokens": 800, "prompt_budget_tokens": 8000}})),
        ).await.err().expect("finish_reason=length 不得当作正常新版本");
        assert_eq!(err.code, "response_truncated");
        assert!(err.message.contains("回复达到长度上限，内容未写完"));
        let conn = db.conn();
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM messages WHERE chat_id='chat-1'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 2, "截断的半句不得追加为正常版本");
        let (status, error_code): (String, Option<String>) = conn.query_row("SELECT status, error_code FROM turns WHERE id='t-len'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(status, "failed");
        assert_eq!(error_code.as_deref(), Some("response_truncated"));
    }

    fn assert_generation_invalid(err: ApiError) {
        assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(err.code, "generation_budget_invalid");
        assert!(err.message.contains("整数") || err.message.contains("JSON 对象"), "message={}", err.message);
    }

    #[tokio::test]
    async fn regenerate_empty_content_with_finish_reason_length_marks_response_truncated() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        {
            let conn = db.conn();
            insert_character_chat(&conn);
            insert_turn(&conn, "t-empty-len", 1, "done", None, Some("a-empty-len"));
            insert_message(&conn, "u-empty-len", "user", "普通用户消息", "t-empty-len", "2026-01-01T00:00:00.000Z", None, 1, None);
            insert_message(&conn, "a-empty-len", "assistant", "旧的正常回复", "t-empty-len", "2026-01-01T00:00:01.000Z", None, 1, Some(r#"{"mode":"chat","options_enabled":false,"hook_mode":"off"}"#));
        }
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_chat_empty_length)).with_state(seen.clone());
        let base = serve_router(router).await;
        let _env = install_mock_provider(&db, &base);
        let state = db.state();
        let headers = auth_headers(&state);
        let err = regenerate(
            State(state.clone()), headers, AxumPath(("c1".to_string(), "a-empty-len".to_string())),
            Json(json!({"generation": {"max_tokens": 800, "prompt_budget_tokens": 8000}})),
        ).await.err().expect("空 content + finish_reason=length 必须返回 response_truncated");
        assert_eq!(err.code, "response_truncated");
        assert!(err.message.contains("回复达到长度上限，内容未写完"));
        let conn = db.conn();
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM messages WHERE chat_id='chat-1'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 2, "空正文截断不得追加新版本");
        let (status, error_code): (String, Option<String>) = conn.query_row("SELECT status, error_code FROM turns WHERE id='t-empty-len'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(status, "failed");
        assert_eq!(error_code.as_deref(), Some("response_truncated"));
    }

    #[tokio::test]
    async fn regenerate_strips_character_name_prefixes_in_non_stream_reply() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        {
            let conn = db.conn();
            insert_character_chat(&conn);
            conn.execute("UPDATE characters SET name='蒋娜' WHERE id='c1'", []).unwrap();
            insert_turn(&conn, "t-prefix", 1, "done", None, Some("a-prefix-old"));
            insert_message(&conn, "u-prefix", "user", "普通用户消息", "t-prefix", "2026-01-01T00:00:00.000Z", None, 1, None);
            insert_message(&conn, "a-prefix-old", "assistant", "旧的正常回复", "t-prefix", "2026-01-01T00:00:01.000Z", None, 1, Some(r#"{"mode":"chat","options_enabled":false,"hook_mode":"off"}"#));
        }
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_chat_named_prefix)).with_state(seen.clone());
        let base = serve_router(router).await;
        let _env = install_mock_provider(&db, &base);
        let state = db.state();
        let headers = auth_headers(&state);
        let Json(v) = regenerate(
            State(state.clone()), headers, AxumPath(("c1".to_string(), "a-prefix-old".to_string())),
            Json(json!({"generation": {"max_tokens": 800, "prompt_budget_tokens": 8000}})),
        ).await.unwrap();
        assert_eq!(v["content"].as_str(), Some("第一句\n第二句\n她说：保留"));
        let stored: String = db.conn().query_row("SELECT content FROM messages WHERE id=?", params![v["id"].as_str().unwrap()], |r| r.get(0)).unwrap();
        assert_eq!(stored, "第一句\n第二句\n她说：保留");
    }

    #[tokio::test]
    async fn regenerate_prefix_only_reply_marks_failed_without_new_version() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        {
            let conn = db.conn();
            insert_character_chat(&conn);
            conn.execute("UPDATE characters SET name='蒋娜' WHERE id='c1'", []).unwrap();
            insert_turn(&conn, "t-prefix-only", 1, "done", None, Some("a-prefix-only-old"));
            insert_message(&conn, "u-prefix-only", "user", "普通用户消息", "t-prefix-only", "2026-01-01T00:00:00.000Z", None, 1, None);
            insert_message(&conn, "a-prefix-only-old", "assistant", "旧的正常回复", "t-prefix-only", "2026-01-01T00:00:01.000Z", None, 1, Some(r#"{"mode":"chat","options_enabled":false,"hook_mode":"off"}"#));
        }
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_chat_prefix_only)).with_state(seen.clone());
        let base = serve_router(router).await;
        let _env = install_mock_provider(&db, &base);
        let state = db.state();
        let headers = auth_headers(&state);
        let err = regenerate(
            State(state.clone()), headers, AxumPath(("c1".to_string(), "a-prefix-only-old".to_string())),
            Json(json!({"generation": {"max_tokens": 800, "prompt_budget_tokens": 8000}})),
        ).await.err().expect("清洗后为空必须失败，不能追加空版本");
        assert_eq!(err.code, "upstream_bad_response");
        let conn = db.conn();
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM messages WHERE chat_id='chat-1'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 2, "仅角色名前缀不得追加空版本");
        let (status, error_code): (String, Option<String>) = conn.query_row("SELECT status, error_code FROM turns WHERE id='t-prefix-only'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(status, "failed");
        assert_eq!(error_code.as_deref(), Some("upstream_bad_response"));
    }

    #[tokio::test]
    async fn regenerate_rejects_non_integer_generation_values() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        let huge: Value = serde_json::from_str(r#"{"max_tokens":99999999999999999999}"#).unwrap();
        let bad_bodies = vec![
            json!({"generation": {"max_tokens": "800"}}),
            json!({"generation": {"max_tokens": 800.5}}),
            json!({"generation": huge}),
            json!({"generation": {"max_tokens": null}}),
            json!({"generation": {"prompt_budget_tokens": "8000"}}),
            json!({"generation": {"prompt_budget_tokens": 8000.0}}),
            json!({"generation": {"prompt_budget_tokens": 1e30}}),
            json!({"generation": "bad"}),
        ];
        for body in bad_bodies {
            let err = regenerate(
                State(state.clone()), headers.clone(), AxumPath(("c1".to_string(), "m1".to_string())), Json(body),
            ).await.unwrap_err();
            assert_generation_invalid(err);
        }
    }


    async fn mock_chat_reject_tail_system_then_ok(State(seen): State<Seen>, Json(body): Json<Value>) -> axum::response::Response {
        seen.lock().unwrap().push(body.clone());
        let msgs = body.get("messages").and_then(Value::as_array).cloned().unwrap_or_default();
        if msgs.iter().skip(1).any(|m| m.get("role").and_then(Value::as_str) == Some("system")) {
            return axum::response::Response::builder().status(StatusCode::BAD_REQUEST)
                .header("content-type", "application/json")
                .body(axum::body::Body::from("{\"error\":{\"message\":\"messages with role system are not allowed except first\"}}")).unwrap();
        }
        axum::response::Response::builder().status(StatusCode::OK)
            .header("content-type", "application/json")
            .body(axum::body::Body::from(json!({"choices":[{"message":{"content":"重新生成回退成功"}}]}).to_string())).unwrap()
    }

    #[tokio::test]
    async fn regenerate_injects_phi_and_retries_when_tail_system_rejected() {
        let _env_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        {
            let conn = db.conn();
            insert_character_chat(&conn);
            conn.execute("UPDATE chats SET kind='theater', theater_status='active' WHERE id='chat-1'", []).unwrap();
            conn.execute("UPDATE characters SET age=25, nsfw_enabled=1, post_history_instructions='【PHI重生成】最靠后规则' WHERE id='c1'", []).unwrap();
            conn.execute("INSERT OR REPLACE INTO app_settings(key,value,updated_at) VALUES('nsfw_global_enabled','1','2026-01-01T00:00:00.000Z')", []).unwrap();
            insert_turn(&conn, "t-phi", 1, "done", None, Some("a-phi-old"));
            insert_message(&conn, "u-phi", "user", "普通用户消息", "t-phi", "2026-01-01T00:00:00.000Z", None, 1, None);
            insert_message(&conn, "a-phi-old", "assistant", "旧的正常回复", "t-phi", "2026-01-01T00:00:01.000Z", None, 1, Some(r#"{"mode":"chat","options_enabled":false,"hook_mode":"off"}"#));
        }
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_chat_reject_tail_system_then_ok)).with_state(seen.clone());
        let base = serve_router(router).await;
        let _env = install_mock_provider(&db, &base);
        let state = db.state();
        let headers = auth_headers(&state);
        let Json(v) = regenerate(
            State(state.clone()), headers, AxumPath(("c1".to_string(), "a-phi-old".to_string())),
            Json(json!({"generation": {"max_tokens": 800, "prompt_budget_tokens": 8000}})),
        ).await.unwrap();
        assert_eq!(v["content"].as_str(), Some("重新生成回退成功"));
        let payloads = seen.lock().unwrap().clone();
        assert_eq!(payloads.len(), 2, "重新生成应末尾 system 被拒绝后回退一次");
        let first = payloads[0]["messages"].as_array().unwrap();
        assert_eq!(first.last().unwrap()["role"].as_str(), Some("system"));
        assert!(first.last().unwrap()["content"].as_str().unwrap().starts_with(crate::prompt::POST_HISTORY_PREFIX));
        assert!(first.last().unwrap()["content"].as_str().unwrap().contains("【PHI重生成】"));
        let second = payloads[1]["messages"].as_array().unwrap();
        let last = second.last().unwrap();
        assert_eq!(last["role"].as_str(), Some("user"));
        assert!(last["content"].as_str().unwrap().contains("【PHI重生成】"));
        assert_eq!(last["content"].as_str().unwrap().matches("【PHI重生成】").count(), 1);
    }


    #[tokio::test]
    async fn regenerate_rejects_unknown_mode_before_upstream() {
        let _lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        {
            let conn = db.conn();
            insert_character_chat(&conn);
            insert_turn(&conn, "t-unknown-mode", 1, "done", None, Some("a-unknown-mode"));
            insert_message(&conn, "u-unknown-mode", "user", "普通用户消息", "t-unknown-mode", "2026-01-01T00:00:00.000Z", None, 1, None);
            insert_message(&conn, "a-unknown-mode", "assistant", "旧回复", "t-unknown-mode", "2026-01-01T00:00:01.000Z", None, 1, Some(r#"{"mode":"pageant_mode_future","options_enabled":false,"hook_mode":"off"}"#));
        }
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_chat_ok)).with_state(seen.clone());
        let base = serve_router(router).await;
        let _env = install_mock_provider(&db, &base);
        let state = db.state();
        let headers = auth_headers(&state);
        let resp = regenerate(
            State(state.clone()), headers, AxumPath(("c1".to_string(), "a-unknown-mode".to_string())),
            Json(json!({"generation": {"max_tokens": 800, "prompt_budget_tokens": 8000}})),
        ).await;
        let err = match resp { Ok(_) => panic!("未知 mode 重新生成必须 422 拒绝，不得进入上游/落成 afterglow"), Err(e) => e };
        assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(err.code, "validation_error");
        assert_eq!(err.message, "invalid mode");
        assert!(seen.lock().unwrap().is_empty(), "未知 mode 被拒绝前不得调用上游模型");
    }

}
