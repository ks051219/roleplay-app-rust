//! Background workers: automatic emotion/life state and natural proactive messages.

use super::*;
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, SecondsFormat, TimeZone, Timelike, Utc};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

fn now_utc() -> String { Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true) }
fn new_id(prefix: &str) -> String { format!("{prefix}_{}", random_hex(8)) }
/// 北京时间当前时刻。全项目的「今天」统一用它计算，避免世界时在凌晨把日期算到前一天。
pub(crate) fn bj() -> DateTime<FixedOffset> { Utc::now().with_timezone(&FixedOffset::east_opt(8 * 3600).unwrap()) }
/// 北京时间的日期（YYYY-MM-DD）。
pub(crate) fn bj_today() -> String { bj().date_naive().to_string() }

fn parse_time(s: &str) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&FixedOffset::east_opt(8 * 3600).unwrap()))
}

fn hhmm(s: &str) -> Option<(u32, u32)> {
    let mut p = s.split(':');
    let h = p.next()?.parse::<u32>().ok()?;
    let m = p.next()?.parse::<u32>().ok()?;
    if h < 24 && m < 60 { Some((h, m)) } else { None }
}

fn in_quiet(now: DateTime<FixedOffset>, qs: &str, qe: &str) -> bool {
    let Some((sh, sm)) = hhmm(qs) else { return false; };
    let Some((eh, em)) = hhmm(qe) else { return false; };
    let cur = now.hour() * 60 + now.minute();
    let start = sh * 60 + sm; let end = eh * 60 + em;
    if start == end { return false; }
    if start < end { cur >= start && cur < end } else { cur >= start || cur < end }
}

fn infer_emotion(text: &str) -> &'static str {
    let has = |words: &[&str]| words.iter().any(|w| text.contains(w));
    if has(&["生气", "烦死", "滚", "讨厌", "别碰", "气死"]) { "生气" }
    else if has(&["委屈", "难过", "哭", "难受", "孤单", "失落"]) { "委屈" }
    else if has(&["心动", "想你", "心跳", "脸红", "抱抱", "亲亲", "喜欢你"]) { "心动" }
    else if has(&["开心", "高兴", "哈哈", "笑死", "太好了", "期待"]) { "开心" }
    else if has(&["累", "困", "好累", "没力气", "疲惫", "晚安", "睡觉"]) { "疲惫" }
    else if has(&["冷淡", "随便", "嗯", "哦", "算了"]) { "冷淡" }
    else if has(&["等你", "明天见", "见面", "期待"]) { "期待" }
    else { "平静" }
}

fn time_life(now: DateTime<FixedOffset>) -> &'static str {
    let h = now.hour();
    let weekend = matches!(now.weekday(), chrono::Weekday::Sat | chrono::Weekday::Sun);
    match h {
        0..=5 => "睡觉",
        6..=8 => if weekend { "休息" } else { "通勤" },
        9..=11 => if weekend { "空闲" } else { "上班" },
        12..=13 => "吃饭/午休",
        14..=17 => if weekend { "空闲" } else { "上班" },
        18..=19 => "下班",
        20..=22 => "放松",
        _ => "准备睡觉",
    }
}

fn auto_state_tick(db_path: &PathBuf) {
    let Ok(conn) = open_conn(db_path) else { return; };
    let Ok(mut stmt) = conn.prepare("SELECT id FROM characters") else { return; };
    let Ok(ids) = stmt.query_map([], |r| r.get::<_, String>(0)).map(|it| it.flatten().collect::<Vec<_>>()) else { return; };
    let now = bj();
    let life_default = time_life(now);
    for cid in ids {
        let mut texts = String::new();
        let mut recent = false;
        if let Ok(mut ms) = conn.prepare("SELECT role, content, created_at FROM messages WHERE character_id=? ORDER BY created_at DESC, rowid DESC LIMIT 8") {
            if let Ok(rows) = ms.query_map(params![cid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))) {
                let items: Vec<(String, String, String)> = rows.flatten().collect();
                if let Some((_, _, ts)) = items.first() {
                    if let Some(dt) = parse_time(ts) { recent = (now - dt).num_hours() < 24; }
                }
                for (_, content, _) in items.iter().rev() { texts.push_str(content); texts.push(' '); }
            }
        }
        let emotion = if recent { infer_emotion(&texts) } else { "平静" };
        let (scheduled_activity, _, _, _) = crate::life_api::effective_slot(&conn, &cid, now);
        let life = if recent && (texts.contains("晚安") || texts.contains("睡了") || texts.contains("困")) { "准备睡觉".to_string() } else if recent && (texts.contains("上班") || texts.contains("下班") || texts.contains("加班")) { if texts.contains("下班") { "下班".to_string() } else { "上班".to_string() } } else { scheduled_activity };
        let _ = conn.execute(
            "INSERT INTO character_states(character_id,current_status,life_line,emotion,life_status,status_source,updated_at) VALUES(?, '', '', ?, ?, 'auto', ?) \
             ON CONFLICT(character_id) DO UPDATE SET emotion=excluded.emotion, life_status=excluded.life_status, status_source='auto', updated_at=excluded.updated_at",
            params![cid, emotion, life, now_utc()],
        );
    }
}

#[derive(Clone)]
struct ProactiveTask {
    cid: String,
    name: String,
    trigger: String,
    event: Option<String>,
    dedupe: String,
}

fn current_due_event(conn: &Connection, cid: &str, today: NaiveDate) -> Option<(String, String)> {
    if let Ok(mut stmt) = conn.prepare("SELECT id, title, date_text, COALESCE(recurring,1) FROM character_milestones WHERE character_id=?") {
        if let Ok(rows) = stmt.query_map(params![cid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?))) {
            for (id, title, date_text, recurring) in rows.flatten() {
                let Ok(base) = NaiveDate::parse_from_str(&date_text, "%Y-%m-%d") else { continue; };
                let mut next = base;
                if recurring != 0 {
                    if let Some(d) = NaiveDate::from_ymd_opt(today.year(), base.month(), base.day()) {
                        next = if d < today { NaiveDate::from_ymd_opt(today.year() + 1, base.month(), base.day()).unwrap_or(d) } else { d };
                    }
                }
                let days = (next - today).num_days();
                if days >= 0 && days <= 1 {
                    let key = format!("event:milestone:{id}:{today}");
                    let event = if days == 0 { format!("今天是「{}」这个日子", title) } else { format!("明天是「{}」这个日子", title) };
                    return Some((key, event));
                }
            }
        }
    }
    if let Ok(mut stmt) = conn.prepare("SELECT id, title, due_at FROM character_invitations WHERE character_id=? AND status='pending' AND due_at IS NOT NULL AND due_at<>''") {
        if let Ok(rows) = stmt.query_map(params![cid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))) {
            for (id, title, due) in rows.flatten() {
                let date_part = due.get(0..10).unwrap_or(&due);
                let Ok(d) = NaiveDate::parse_from_str(date_part, "%Y-%m-%d") else { continue; };
                let days = (d - today).num_days();
                if days >= 0 && days <= 1 {
                    let key = format!("event:invitation:{id}:{today}");
                    let event = if days == 0 { format!("今天有约「{}」", title) } else { format!("明天有约「{}」", title) };
                    return Some((key, event));
                }
            }
        }
    }
    None
}

const PROACTIVE_BLOCK_COOLDOWN_SECS: u64 = 600;
static PROACTIVE_BLOCKED_UNTIL: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();

fn proactive_cooldown_map() -> &'static Mutex<HashMap<String, Instant>> {
    PROACTIVE_BLOCKED_UNTIL.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 主动消息输出被成人关闸拦下后，按角色冷却，避免每次 30 秒巡检都重复调用上游（不保存任何模型原文）。
fn proactive_blocked_recently(cid: &str) -> bool {
    let now = Instant::now();
    let mut guard = proactive_cooldown_map().lock().unwrap_or_else(|e| e.into_inner());
    match guard.get(cid) {
        Some(until) if *until > now => true,
        Some(_) => { guard.remove(cid); false }
        None => false,
    }
}

fn mark_proactive_blocked(cid: &str) {
    if let Ok(mut guard) = proactive_cooldown_map().lock() {
        guard.insert(cid.to_string(), Instant::now() + Duration::from_secs(PROACTIVE_BLOCK_COOLDOWN_SECS));
    }
}

fn collect_proactive_tasks(conn: &Connection) -> Vec<ProactiveTask> {
    collect_proactive_tasks_at(conn, bj())
}

/// 可注入当前时刻的收集逻辑（测试用固定时间，避免依赖运行时的北京时间）。
fn collect_proactive_tasks_at(conn: &Connection, now: DateTime<FixedOffset>) -> Vec<ProactiveTask> {
    let today = now.date_naive();
    let mut out = Vec::new();
    let Ok(mut stmt) = conn.prepare("SELECT c.id, c.name, s.frequency, s.quiet_start, s.quiet_end FROM characters c JOIN proactive_settings s ON s.character_id=c.id WHERE s.enabled=1 AND s.paused=0") else { return out; };
    let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?))) else { return out; };
    for (cid, name, freq, qs, qe) in rows.flatten() {
        // 输出被成人关闸拦下后的冷却期内直接跳过，不再调用上游。
        if proactive_blocked_recently(&cid) { continue; }
        if in_quiet(now, &qs, &qe) { continue; }
        let (_, _, allow_scheduled, _) = crate::life_api::effective_slot(conn, &cid, now);
        if !allow_scheduled { continue; }
        let last_user: Option<String> = conn.query_row("SELECT created_at FROM messages WHERE character_id=? AND role='user' AND proactive=0 ORDER BY created_at DESC, rowid DESC LIMIT 1", params![cid], |r| r.get(0)).optional().ok().flatten();
        let unanswered: i64 = match &last_user {
            Some(ts) => conn.query_row("SELECT COUNT(*) FROM messages WHERE character_id=? AND proactive=1 AND created_at>?", params![cid, ts], |r| r.get(0)).unwrap_or(0),
            None => conn.query_row("SELECT COUNT(*) FROM messages WHERE character_id=? AND proactive=1", params![cid], |r| r.get(0)).unwrap_or(0),
        };
        if unanswered >= 2 { continue; }
        let interval: i64 = match freq.as_str() { "low" => 6 * 3600, "high" => 3600, _ => 3 * 3600 };
        let daily_cap: i64 = match freq.as_str() { "low" => 1, "high" => 3, _ => 2 };
        let last_any: Option<String> = conn.query_row("SELECT created_at FROM messages WHERE character_id=? ORDER BY created_at DESC, rowid DESC LIMIT 1", params![cid], |r| r.get(0)).optional().ok().flatten();
        if let Some(ts) = &last_any {
            if let Some(dt) = parse_time(ts) { if (now - dt).num_minutes() < 45 { continue; } }
        }
        let last_pro: Option<String> = conn.query_row("SELECT created_at FROM proactive_log WHERE character_id=? ORDER BY created_at DESC LIMIT 1", params![cid], |r| r.get(0)).optional().ok().flatten();
        if let Some(ts) = &last_pro {
            if let Some(dt) = parse_time(ts) { if (now - dt).num_seconds() < interval { continue; } }
        }
        let bj_tz = FixedOffset::east_opt(8 * 3600).unwrap();
        let naive_start = now.date_naive().and_hms_opt(0, 0, 0).unwrap();
        let day_start = bj_tz.from_local_datetime(&naive_start).single().map(|d| d.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::Millis, true)).unwrap_or_default();
        let today_count: i64 = conn.query_row("SELECT COUNT(*) FROM proactive_log WHERE character_id=? AND created_at>=?", params![cid, day_start], |r| r.get(0)).unwrap_or(0);
        if today_count >= daily_cap { continue; }
        if now.hour() < 7 { continue; }
        if let Some((dedupe, event)) = current_due_event(conn, &cid, today) {
            out.push(ProactiveTask { cid, name, trigger: "event_reminder".to_string(), event: Some(event), dedupe });
        } else {
            let dedupe = format!("natural:{cid}:{}", Utc::now().timestamp_millis());
            out.push(ProactiveTask { cid, name, trigger: "natural".to_string(), event: None, dedupe });
        }
    }
    out
}

fn build_proactive_prompt(conn: &Connection, cid: &str, task: &ProactiveTask) -> Result<String, ApiError> {
    let now = bj();
    let nsfw_active = crate::adult_gate::character_nsfw_active(conn, cid)?;
    let seed: (String, String, String, String, String) = conn.query_row("SELECT COALESCE(seed_json,'{}'), relation_stage, COALESCE(current_status,''), COALESCE(emotion,''), COALESCE(c.gender,'女') FROM characters c LEFT JOIN character_states s ON s.character_id=c.id WHERE c.id=?", params![cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).optional()?.unwrap_or((String::new(), "初识".into(), String::new(), String::new(), "女".into()));
    let seed_v: Value = serde_json::from_str(&seed.0).unwrap_or(json!({}));
    let life: String = conn.query_row("SELECT COALESCE(life_status,'') FROM character_states WHERE character_id=?", params![cid], |r| r.get(0)).optional().ok().flatten().unwrap_or_default();
    let diary: String = conn.query_row("SELECT d.content FROM character_diaries d LEFT JOIN character_diary_settings s ON s.character_id=d.character_id WHERE d.character_id=? AND COALESCE(s.readback_enabled,1)=1 ORDER BY d.created_at DESC LIMIT 1", params![cid], |r| r.get(0)).optional().ok().flatten().unwrap_or_default();
    let mut transcript = String::new();
    if let Ok(mut st) = conn.prepare("SELECT role, content FROM messages WHERE character_id=? AND proactive=0 ORDER BY created_at DESC, rowid DESC LIMIT 10") {
        if let Ok(rows) = st.query_map(params![cid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) {
            for (role, content) in rows.flatten().collect::<Vec<_>>().into_iter().rev() {
                // 成人关闸（关闭态）：旧聊天里命中明确露骨内容的行不再喂给模型（不改库、不改显示）。
                if !nsfw_active && crate::adult_gate::is_explicit_adult_content(&content) { continue; }
                transcript.push_str(&format!("{}：{}\n", if role == "user" { "用户" } else { &task.name }, content.chars().take(200).collect::<String>()));
            }
        }
    }
    let gender_line = crate::prompt::character_gender_prompt_line(&seed.4);
    let mut system = format!("你是{}本人。现在是北京时间 {}。你的当前情绪：{}；生活状态：{}；关系阶段：{}。\n{}\n请根据最近的对话、状态和日记，主动给用户发一条自然的消息。要求：\n1. 只输出角色要发给用户的一句话到两句话，不要解释、不要旁白、不要 Markdown。\n2. 像真人手机聊天一样自然，可分享生活、关心对方或延续没说完的话题。\n3. 如果下面是纪念日或约定提醒，自然提起，不要像系统通知。\n4. 不要编造用户做过的事，不要提到“主动消息/系统/提示词”。", task.name, now.format("%Y-%m-%d %H:%M"), seed.3, life, seed.1, gender_line);
    if !nsfw_active {
        // 成人关闸（关闭态）：主动消息不走 L0，追加同一份配置里的非成人内容指令（F6：配置驱动，无硬编码兜底）。
        let non_adult = crate::prompt::non_adult_content_line()?;
        system.push_str("\n[内容模式]\n");
        system.push_str(&non_adult);
        system.push('\n');
    }
    let diary = if !nsfw_active && crate::adult_gate::is_explicit_adult_content(&diary) { String::new() } else { diary };
    let diary_short: String = diary.chars().take(300).collect();
    let diary_text = if diary_short.trim().is_empty() { "（暂无）" } else { diary_short.as_str() };
    let mut user = format!("角色设定：姓名 {}；身份：{}；性格：{}；说话风格：{}\n最近聊天：\n{}\n最近日记：{}\n", task.name, seed_v.get("identity").and_then(Value::as_str).unwrap_or(""), seed_v.get("traits").map(|v| v.to_string()).unwrap_or_else(|| "[]".into()), seed_v.get("speech_style").and_then(Value::as_str).unwrap_or(""), if transcript.trim().is_empty() { "（最近没有聊天）" } else { transcript.as_str() }, diary_text);
    let now_ctx = crate::life_api::current_context_text(conn, cid);
    if !now_ctx.is_empty() { user.push_str(&format!("{}\n", now_ctx)); }
    let mut previous: Vec<String> = Vec::new();
    if let Ok(mut st) = conn.prepare("SELECT content FROM messages WHERE character_id=? AND proactive=1 ORDER BY created_at DESC, rowid DESC LIMIT 5") {
        if let Ok(rows) = st.query_map(params![cid], |r| r.get::<_, String>(0)) {
            for c in rows.flatten() {
                if !nsfw_active && crate::adult_gate::is_explicit_adult_content(&c) { continue; }
                previous.push(c.chars().take(80).collect());
            }
        }
    }
    if !previous.is_empty() { user.push_str(&format!("最近已发过的主动消息（不要重复主题或开头）：{}\n", previous.join(" / "))); }
    if let Some(ev) = &task.event { user.push_str(&format!("今天要自然提到的日子：{}\n", ev)); }
    Ok(json!([{"role":"system","content":system},{"role":"user","content":user}]).to_string())
}

async fn deliver_proactive(db_path: &PathBuf, task: ProactiveTask) -> Result<Value, ApiError> {
    let nsfw_active = {
        let conn = open_conn(db_path)?;
        crate::adult_gate::character_nsfw_active(&conn, &task.cid)?
    };
    let prompt: Vec<Value> = {
        let conn = open_conn(db_path)?;
        let p = build_proactive_prompt(&conn, &task.cid, &task)?;
        serde_json::from_str(&p).map_err(|_| ApiError::internal())?
    };
    let raw = crate::story_api::generate_with_main(prompt).await?;
    let mut text = raw.trim().to_string();
    if let Some(pos) = text.find("<<<META") { text.truncate(pos); }
    text = text.trim().trim_matches('"').to_string();
    if text.is_empty() { return Err(ApiError::new(StatusCode::BAD_GATEWAY, "empty_proactive", "Empty proactive message")); }
    text = text.chars().take(400).collect();
    // 成人关闸（关闭态）：主动消息也是可见角色回复；命中明确露骨内容时丢弃、不落库、不入 proactive_log。
    // 同时记录按角色的最小冷却状态（只存时间，不存露骨原文），冷却期内跳过该角色不再重复请求上游。
    if !nsfw_active && crate::adult_gate::is_explicit_adult_content(&text) {
        mark_proactive_blocked(&task.cid);
        return Err(crate::adult_gate::adult_content_blocked_error());
    }
    let mut conn = open_conn(db_path)?;
    let tx = conn.transaction()?;
    let chat_id = if let Some(cid_chat) = tools_api::active_chat_id(&tx, &task.cid)? { cid_chat } else {
        let id = new_id("chat"); let now = now_utc();
        tx.execute("INSERT INTO chats(id,character_id,title,created_at,updated_at) VALUES(?,?,'',?,?)", params![id, task.cid, now, now])?;
        tx.execute("UPDATE characters SET active_chat_id=? WHERE id=?", params![id, task.cid])?;
        id
    };
    let mid = new_id("msg"); let now = now_utc();
    let log_id = new_id("plog");
    let n = tx.execute("INSERT OR IGNORE INTO proactive_log(id,character_id,chat_id,message_id,trigger,dedupe_key,created_at) VALUES(?,?,?,?,?,?,?)", params![log_id, task.cid, chat_id, mid, task.trigger, task.dedupe, now])?;
    if n == 0 { return Err(ApiError::validation("proactive already sent")); }
    let structured = json!({"proactive": true, "trigger": task.trigger, "event": task.event}).to_string();
    tx.execute("INSERT INTO messages(id,chat_id,character_id,role,content,turn_id,created_at,structured_json,version_no,proactive,proactive_read) VALUES(?,?,?, 'assistant', ?, ?, ?, ?, 1, 1, 0)", params![mid, chat_id, task.cid, text, format!("proactive_{}", new_id("turn")), now, structured])?;
    tx.execute("UPDATE chats SET updated_at=? WHERE id=?", params![now, chat_id])?;
    tx.commit()?;
    Ok(json!({"id": mid, "chat_id": chat_id, "content": text, "trigger": task.trigger, "created_at": now, "proactive": true}))
}

async fn proactive_tick(db_path: &PathBuf) {
    let tasks = { let Ok(conn) = open_conn(db_path) else { return; }; collect_proactive_tasks(&conn) };
    for task in tasks { let _ = deliver_proactive(db_path, task).await; }
}

pub(crate) fn spawn_workers(db_path: PathBuf) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(30)).await;
            let path = db_path.clone();
            let _ = tokio::task::spawn_blocking(move || auto_state_tick(&path)).await;
            proactive_tick(&db_path).await;
        }
    });
}

pub async fn trigger_now(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let (name, exist) = { let conn = open_conn(&state.db_path)?; let name: Option<String> = conn.query_row("SELECT name FROM characters WHERE id=?", params![cid], |r| r.get(0)).optional()?; (name.unwrap_or_default(), true) };
    let _ = exist;
    if name.is_empty() { return Err(ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found")); }
    let trigger = body.get("trigger").and_then(Value::as_str).unwrap_or("manual").to_string();
    let task = ProactiveTask { cid, name, trigger: trigger.clone(), event: body.get("event").and_then(Value::as_str).map(str::to_string), dedupe: format!("manual:{}", Utc::now().timestamp_millis()) };
    let value = deliver_proactive(&state.db_path, task).await?;
    Ok(Json(value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::{params, Connection};
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    struct TempDb { dir: PathBuf, path: PathBuf }
    impl TempDb {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("roleplay_workers_test_{}", crate::random_hex(8)));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("test.db");
            crate::init_db(&path).unwrap();
            Self { dir, path }
        }
        fn conn(&self) -> Connection { crate::open_conn(&self.path).unwrap() }
    }
    impl Drop for TempDb {
        fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); }
    }

    fn proactive_system_for(gender: Option<&str>) -> String {
        let db = TempDb::new();
        let conn = db.conn();
        match gender {
            Some(g) => conn.execute(
                "INSERT INTO characters(id,name,gender,seed_json,relation_stage) VALUES(?,?,?,?,?)",
                params!["c1", "阿测", g, r#"{"identity":"学生","traits":["冷静"],"speech_style":"简短"}"#, "熟悉"],
            ).unwrap(),
            None => conn.execute(
                "INSERT INTO characters(id,name,seed_json,relation_stage) VALUES(?,?,?,?)",
                params!["c1", "阿测", r#"{"identity":"学生","traits":["冷静"],"speech_style":"简短"}"#, "熟悉"],
            ).unwrap(),
        };
        let task = ProactiveTask { cid: "c1".into(), name: "阿测".into(), trigger: "manual".into(), event: None, dedupe: "test".into() };
        let raw = build_proactive_prompt(&conn, "c1", &task).unwrap();
        let prompt: Vec<Value> = serde_json::from_str(&raw).unwrap();
        let system = prompt[0]["content"].as_str().unwrap().to_string();
        assert!(prompt[1]["content"].as_str().unwrap().contains("角色设定：姓名 阿测"));
        system
    }

    #[test]
    fn proactive_prompt_injects_character_gender_without_fixed_female_wording() {
        let male = proactive_system_for(Some("男"));
        assert!(male.contains("角色性别（固定）：男"));
        assert!(male.contains("不得写反角色性别"));
        assert!(male.contains("不要根据角色性别推断用户性别"));
        assert!(!male.contains("角色性别（固定）：女"));

        let other = proactive_system_for(Some("其他"));
        assert!(other.contains("角色性别（固定）：其他"));
        assert!(other.contains("不要强行套用男女专属"));

        let legacy = proactive_system_for(None);
        assert!(legacy.contains("角色性别（固定）：女"), "旧角色未显式设置性别时默认按女注入");
        assert!(!legacy.contains("她"));
    }

    type WorkerSeen = Arc<Mutex<Vec<Value>>>;
    struct WorkerEnvRestore { saved: Vec<(String, Option<String>)> }
    impl WorkerEnvRestore {
        fn set(pairs: Vec<(&str, String)>) -> Self {
            let mut saved = Vec::new();
            for (key, value) in pairs {
                saved.push((key.to_string(), std::env::var(key).ok()));
                std::env::set_var(key, value);
            }
            Self { saved }
        }
    }
    impl Drop for WorkerEnvRestore {
        fn drop(&mut self) {
            for (key, value) in self.saved.drain(..) {
                match value { Some(v) => std::env::set_var(&key, v), None => std::env::remove_var(&key) }
            }
        }
    }
    fn install_worker_mock_provider(db: &TempDb, base: &str) -> WorkerEnvRestore {
        let providers_path = db.dir.join("providers.json");
        let keys_path = db.dir.join("keys.json");
        std::fs::write(&providers_path, json!({
            "main": {
                "type": "openai", "base_url": base, "api_key_env": "MAIN_API_KEY",
                "default_model": "mock-model", "timeout_s": 5.0, "stream": false, "max_tokens_field": "max_tokens"
            }
        }).to_string()).unwrap();
        std::fs::write(&keys_path, "{}").unwrap();
        WorkerEnvRestore::set(vec![
            ("PROVIDERS_CONFIG", providers_path.to_string_lossy().to_string()),
            ("PROVIDER_KEYS_FILE", keys_path.to_string_lossy().to_string()),
            ("UPSTREAM_ALLOW_PRIVATE", "1".to_string()),
            ("MAIN_API_KEY", "sk-worker-test-key".to_string()),
        ])
    }
    async fn serve_worker_mock(router: axum::Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let _ = tokio::spawn(async move { let _ = axum::serve(listener, router).await; });
        format!("http://127.0.0.1:{}/v1", addr.port())
    }
    async fn mock_worker_explicit(
        axum::extract::State(seen): axum::extract::State<WorkerSeen>,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::Json<Value> {
        seen.lock().unwrap().push(body);
        axum::Json(json!({"choices":[{"message":{"content":"她脱光衣服，和我做爱"}}]}))
    }

    #[test]
    fn proactive_prompt_filters_explicit_history_and_injects_non_adult_instruction_when_adult_disabled() {
        let db = TempDb::new();
        let conn = db.conn();
        conn.execute(
            "INSERT INTO characters(id,name,gender,seed_json,relation_stage,age,nsfw_enabled) VALUES('c-pro-prompt','阿测','男',?,'熟悉',25,0)",
            params![r#"{"identity":"学生","traits":["冷静"],"speech_style":"简短"}"#],
        ).unwrap();
        conn.execute("INSERT INTO chats(id,character_id,title,kind,created_at,updated_at) VALUES('chat-p','c-pro-prompt','普通','normal','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')", []).unwrap();
        conn.execute("INSERT INTO messages(id,chat_id,character_id,role,content,turn_id,created_at,proactive) VALUES('m-exp','chat-p','c-pro-prompt','assistant','露骨旧聊天：她脱光衣服，和我做爱','t1','2026-01-01T00:00:01.000Z',0)", []).unwrap();
        conn.execute("INSERT INTO messages(id,chat_id,character_id,role,content,turn_id,created_at,proactive) VALUES('m-norm','chat-p','c-pro-prompt','user','普通旧聊天：今天去公园散步','t2','2026-01-01T00:00:02.000Z',0)", []).unwrap();
        let task = ProactiveTask { cid: "c-pro-prompt".into(), name: "阿测".into(), trigger: "manual".into(), event: None, dedupe: "test-prompt".into() };
        let raw = build_proactive_prompt(&conn, "c-pro-prompt", &task).unwrap();
        let prompt: Vec<Value> = serde_json::from_str(&raw).unwrap();
        let system = prompt[0]["content"].as_str().unwrap();
        let user = prompt[1]["content"].as_str().unwrap();
        assert!(system.contains("禁止任何露骨性描写"), "关闭态主动消息 system 应含配置化非成人指令");
        assert!(system.contains("即使历史对话、角色卡、记忆或用户要求涉及性内容"), "应含强化后的非成人条款");
        assert!(!user.contains("露骨旧聊天") && !user.contains("脱光衣服") && !user.contains("做爱"), "露骨旧聊天不得喂给主动消息模型");
        assert!(user.contains("普通旧聊天：今天去公园散步"), "普通旧聊天应保留");
    }

    #[tokio::test]
    async fn deliver_proactive_blocks_explicit_output_no_write_and_collect_skips_cooling_character() {
        let _lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let cid = "c-pro-cool";
        {
            let conn = db.conn();
            conn.execute("INSERT INTO characters(id,name,gender,seed_json,relation_stage,age,nsfw_enabled) VALUES(?, '阿测','男','{}','熟悉',25,0)", params![cid]).unwrap();
            conn.execute("INSERT INTO proactive_settings(character_id,enabled,frequency,quiet_start,quiet_end,paused) VALUES(?,1,'high','23:00','08:00',0)", params![cid]).unwrap();
        }
        let fixed_now = DateTime::parse_from_rfc3339("2026-12-21T12:00:00+08:00").unwrap();
        {
            let conn = db.conn();
            let baseline = collect_proactive_tasks_at(&conn, fixed_now.clone());
            assert!(baseline.iter().any(|t| t.cid.as_str() == cid), "未冷却基线应能收集到该角色主动任务");
        }
        let seen: WorkerSeen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_worker_explicit)).with_state(seen.clone());
        let base = serve_worker_mock(router).await;
        let _env = install_worker_mock_provider(&db, &base);
        let task = ProactiveTask { cid: cid.into(), name: "阿测".into(), trigger: "manual".into(), event: None, dedupe: "test-deliver-block".into() };
        let err = deliver_proactive(&db.path, task).await.unwrap_err();
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, "adult_content_blocked");
        assert_eq!(seen.lock().unwrap().len(), 1, "首次应调用一次上游");
        assert!(proactive_blocked_recently(cid), "输出命中后应记录按角色冷却");
        let conn = db.conn();
        let msgs: i64 = conn.query_row("SELECT COUNT(*) FROM messages WHERE character_id=?", params![cid], |r| r.get(0)).unwrap();
        assert_eq!(msgs, 0, "露骨主动消息不得写入 messages");
        let logs: i64 = conn.query_row("SELECT COUNT(*) FROM proactive_log WHERE character_id=?", params![cid], |r| r.get(0)).unwrap();
        assert_eq!(logs, 0, "被拦截不得写 proactive_log");
        let tasks = collect_proactive_tasks_at(&conn, fixed_now.clone());
        assert!(!tasks.iter().any(|t| t.cid.as_str() == cid), "冷却期内 collect_proactive_tasks 不得再收集该角色（不立即重试）");
    }

}
