//! Per-character life schedule, overrides and unified current-state snapshot.

use super::*;
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::{DateTime, Datelike, FixedOffset, NaiveTime, SecondsFormat, TimeZone, Timelike, Utc};
use serde_json::{json, Value};

fn now_utc() -> String { Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true) }
fn bj() -> DateTime<FixedOffset> { Utc::now().with_timezone(&FixedOffset::east_opt(8 * 3600).unwrap()) }
fn valid_hhmm(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 5 && b[2] == b':' && b[0].is_ascii_digit() && b[1].is_ascii_digit() && b[3].is_ascii_digit() && b[4].is_ascii_digit()
        && ((b[0]-b'0')*10 + (b[1]-b'0')) < 24 && ((b[3]-b'0')*10 + (b[4]-b'0')) < 60
}
fn minutes(hhmm: &str) -> i64 {
    let mut p = hhmm.split(':');
    let h: i64 = p.next().and_then(|x| x.parse().ok()).unwrap_or(0);
    let m: i64 = p.next().and_then(|x| x.parse().ok()).unwrap_or(0);
    h * 60 + m
}
fn parse_ts(s: &str) -> Option<DateTime<Utc>> { DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&Utc)) }

fn default_slot(now: DateTime<FixedOffset>) -> (String, String, bool) {
    let h = now.hour();
    let weekend = matches!(now.weekday(), chrono::Weekday::Sat | chrono::Weekday::Sun);
    match h {
        0..=5 => ("睡觉".to_string(), "sleeping".to_string(), false),
        6..=8 => if weekend { ("休息".into(), "free".into(), true) } else { ("通勤".into(), "busy".into(), false) },
        9..=11 => if weekend { ("空闲".into(), "free".into(), true) } else { ("上班".into(), "busy".into(), false) },
        12..=13 => ("吃饭/午休".into(), "free".into(), true),
        14..=17 => if weekend { ("空闲".into(), "free".into(), true) } else { ("上班".into(), "busy".into(), false) },
        18..=19 => ("下班".into(), "busy".into(), false),
        20..=22 => ("放松".into(), "free".into(), true),
        _ => ("准备睡觉".into(), "sleeping".into(), false),
    }
}

/// Returns a matching slot: (activity, availability, allow_proactive, source).
pub(crate) fn effective_slot(conn: &Connection, cid: &str, now: DateTime<FixedOffset>) -> (String, String, bool, String) {
    let date = now.date_naive().to_string();
    if let Ok(Some((activity, availability, allow))) = conn.query_row(
        "SELECT activity, availability, allow_proactive FROM character_life_overrides WHERE character_id=? AND date=? AND activity<>''",
        params![cid, date], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)? != 0))
    ).optional() {
        return (activity, availability, allow, "override".into());
    }
    let weekday = now.weekday().number_from_monday() as i64;
    let prev = if weekday <= 1 { 7 } else { weekday - 1 };
    let cur = now.hour() as i64 * 60 + now.minute() as i64;
    if let Ok(mut st) = conn.prepare("SELECT weekday,start_time,end_time,activity,availability,allow_proactive FROM character_life_schedule WHERE character_id=? ORDER BY weekday, start_time") {
        if let Ok(rows) = st.query_map(params![cid], |r| Ok((r.get::<_,i64>(0)?, r.get::<_,String>(1)?, r.get::<_,String>(2)?, r.get::<_,String>(3)?, r.get::<_,String>(4)?, r.get::<_,i64>(5)? != 0))) {
            let mut any = false;
            for (wd, start, end, activity, availability, allow) in rows.flatten() {
                if !valid_hhmm(&start) || !valid_hhmm(&end) { continue; }
                any = true;
                let s = minutes(&start); let e = minutes(&end);
                let hit = if s < e { wd == weekday && cur >= s && cur < e }
                    else if s > e { (wd == weekday && cur >= s) || (wd == prev && cur < e) }
                    else { false };
                if hit { return (activity, availability, allow, "schedule".into()); }
            }
            if any { return ("空闲".into(), "free".into(), true, "schedule".into()); }
        }
    }
    let (a, av, al) = default_slot(now);
    (a, av, al, "default".into())
}

fn active_state_chat_id(conn: &Connection, cid: &str) -> Option<String> {
    conn.query_row(
        "SELECT id FROM chats WHERE character_id=? AND (id=(SELECT active_chat_id FROM characters WHERE id=?) OR kind='normal') \
         ORDER BY CASE WHEN id=(SELECT active_chat_id FROM characters WHERE id=?) THEN 0 ELSE 1 END, updated_at DESC, created_at DESC, id DESC LIMIT 1",
        params![cid, cid, cid], |r| r.get(0),
    ).optional().ok().flatten()
}

fn life_value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Array(a) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("、"),
        other => other.to_string(),
    }
}

fn chat_life_state(conn: &Connection, chat_id: &str) -> (bool, std::collections::HashMap<String, Value>) {
    let flag: i64 = conn.query_row(
        "SELECT COALESCE(state_initialized,0) FROM chats WHERE id=?", params![chat_id], |r| r.get(0),
    ).optional().ok().flatten().unwrap_or(0);
    let mut map = std::collections::HashMap::new();
    if let Ok(mut stmt) = conn.prepare("SELECT name, value_json FROM state_values WHERE chat_id=?") {
        if let Ok(rows) = stmt.query_map(params![chat_id], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?))) {
            for (name, raw) in rows.flatten() {
                if let Ok(v) = serde_json::from_str::<Value>(&raw) { map.insert(name, v); }
            }
        }
    }
    let authoritative = flag != 0 || !map.is_empty();
    (authoritative, map)
}

pub(crate) fn current_state_json(conn: &Connection, cid: &str) -> Result<Value, ApiError> {
    let active = active_state_chat_id(conn, cid);
    current_state_json_for_chat(conn, cid, active.as_deref())
}

/// 当前聊天状态：当前 chat 的 state_values 优先（已初始化或已有值），旧 character_states 仅作兼容/初始化来源。
pub(crate) fn current_state_json_for_chat(conn: &Connection, cid: &str, chat_id: Option<&str>) -> Result<Value, ApiError> {
    require_character_exists(conn, cid)?;
    let row = conn.query_row(
        "SELECT current_status, life_line, COALESCE(emotion,''), updated_at, \
                COALESCE(location,''), COALESCE(activity,''), COALESCE(energy,60), COALESCE(availability,'free'), \
                activity_updated_at, status_updated_at \
         FROM character_states WHERE character_id=?",
        params![cid], |r| Ok((
            r.get::<_,String>(0)?, r.get::<_,String>(1)?, r.get::<_,String>(2)?, r.get::<_,Option<String>>(3)?,
            r.get::<_,String>(4)?, r.get::<_,String>(5)?, r.get::<_,i64>(6)?, r.get::<_,String>(7)?,
            r.get::<_,Option<String>>(8)?, r.get::<_,Option<String>>(9)?
        ))
    ).optional()?;
    let now = bj();
    let (sched_activity, sched_avail, sched_allow, sched_source) = effective_slot(conn, cid, now);
    let (mut status, life, mut emo, updated, mut location, mut activity, energy, availability, act_updated, status_updated) = match row {
        Some(v) => v,
        None => (
            String::new(), String::new(), String::new(), None,
            String::new(), String::new(), 60, "free".to_string(), None, None,
        ),
    };
    let (chat_state_authoritative, chat_values) = match chat_id {
        Some(id) => chat_life_state(conn, id),
        None => (false, std::collections::HashMap::new()),
    };
    let mut chat_availability_explicit = None;
    if chat_state_authoritative {
        let get = |name: &str| chat_values.get(name).map(life_value_text).unwrap_or_default();
        status = get("current_status");
        emo = get("mood");
        location = get("current_location");
        activity = get("current_activity");
        let av = get("availability");
        if !av.trim().is_empty() { chat_availability_explicit = Some(av.trim().to_string()); }
    }
    let fresh = |ts: Option<&str>| ts.and_then(parse_ts).map(|t| (Utc::now() - t).num_hours() < 8).unwrap_or(false);
    let manual_fresh = !chat_state_authoritative && !status.trim().is_empty() && fresh(status_updated.as_deref());
    let chat_activity_fresh = if chat_state_authoritative { !activity.trim().is_empty() } else { !activity.trim().is_empty() && fresh(act_updated.as_deref()) };
    let explicit_activity = chat_activity_fresh;
    let current_activity = if chat_activity_fresh { activity.trim().to_string() } else { sched_activity.clone() };
    // chat 权威状态不再混用角色级旧 availability：有当前状态 availability 用它，否则按当前作息推导。
    let current_availability = if chat_state_authoritative {
        chat_availability_explicit.clone().unwrap_or_else(|| sched_avail.clone())
    } else if chat_activity_fresh {
        availability.clone()
    } else {
        sched_avail.clone()
    };
    let allow_proactive = if chat_state_authoritative && chat_availability_explicit.is_some() {
        current_availability == "free"
    } else if chat_activity_fresh {
        current_availability == "free"
    } else {
        sched_allow
    };
    // 同一时间只有一个统一当前状态：当前 chat 的 state_values > 手动新鲜 > 聊天 activity 新鲜 > 作息有效时段。
    let (summary, status_source) = if chat_state_authoritative {
        if !status.trim().is_empty() {
            (status.trim().to_string(), "chat_state".to_string())
        } else if !activity.trim().is_empty() {
            (activity.trim().to_string(), "auto:chat".to_string())
        } else {
            (sched_activity.clone(), format!("auto:{}", sched_source))
        }
    } else if manual_fresh {
        (status.trim().to_string(), "manual".to_string())
    } else if chat_activity_fresh {
        (activity.trim().to_string(), "auto:chat".to_string())
    } else {
        (sched_activity.clone(), format!("auto:{}", sched_source))
    };
    let manual_status = if status_source == "manual" || status_source == "chat_state" { summary.clone() } else { String::new() };
    let mood = if emo.trim().is_empty() { "平静" } else { emo.trim() };
    Ok(json!({
        "character_id": cid, "current_status": summary.clone(), "life_line": life,
        "emotion": emo, "mood": mood, "life_status": summary,
        "location": location, "activity": current_activity, "energy": energy,
        "availability": current_availability, "allow_proactive": allow_proactive,
        "status_source": status_source,
        "activity_source": if explicit_activity { "chat/manual".to_string() } else { sched_source },
        "manual_status": manual_status,
        "updated_at": updated, "activity_updated_at": act_updated,
        "time_bj": now.format("%Y-%m-%d %H:%M").to_string(),
    }))
}

pub(crate) fn current_context_text(conn: &Connection, cid: &str) -> String {
    let active = active_state_chat_id(conn, cid);
    current_context_text_for_chat(conn, cid, active.as_deref())
}

pub(crate) fn current_context_text_for_chat(conn: &Connection, cid: &str, chat_id: Option<&str>) -> String {
    current_context_text_for_chat_opts(conn, cid, chat_id, false)
}

/// `omit_status=true` 用于提示词中已有【当前状态快照】的 current_status 场景，避免同一当前状态注入两次。
pub(crate) fn current_context_text_for_chat_opts(conn: &Connection, cid: &str, chat_id: Option<&str>, omit_status: bool) -> String {
    let Ok(v) = current_state_json_for_chat(conn, cid, chat_id) else { return String::new(); };
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let explicit = matches!(s("status_source").as_str(), "manual" | "chat_state");
    let mut parts: Vec<String> = Vec::new();
    let time = s("time_bj"); if !time.is_empty() { parts.push(format!("现在 {time}")); }
    let status = s("current_status"); if !omit_status && !status.is_empty() { parts.push(format!("当前状态：{status}")); }
    let loc = s("location"); if !loc.is_empty() { parts.push(format!("地点：{loc}")); }
    let mood = s("mood"); if !mood.is_empty() { parts.push(format!("心情：{mood}")); }
    let avail = s("availability");
    // 明确状态（手动/当前 chat 状态）优先时不注入可能冲突的作息 availability（如“休息中/在忙”）。
    if !explicit && !avail.is_empty() {
        parts.push(format!("是否方便聊天：{}", match avail.as_str() { "sleeping" => "休息中", "busy" => "忙碌", _ => "空闲" }));
    }
    if parts.is_empty() { return String::new(); }
    let tail = if !explicit && avail != "free" { "。此时简短回复或说明在忙/休息，不要强行长聊。" } else { "" };
    format!("此刻背景（自然影响回复语气和时机，不要每轮复述）：{}{}", parts.join("；"), tail)
}

fn life_payload(conn: &Connection, cid: &str) -> Result<Value, ApiError> {
    let mut st = conn.prepare("SELECT id,weekday,start_time,end_time,activity,availability,allow_proactive FROM character_life_schedule WHERE character_id=? ORDER BY weekday,start_time")?;
    let items: Vec<Value> = st.query_map(params![cid], |r| Ok(json!({
        "id": r.get::<_,String>(0)?, "weekday": r.get::<_,i64>(1)?, "start_time": r.get::<_,String>(2)?, "end_time": r.get::<_,String>(3)?,
        "activity": r.get::<_,String>(4)?, "availability": r.get::<_,String>(5)?, "allow_proactive": r.get::<_,i64>(6)? != 0
    })))?.collect::<Result<Vec<_>,_>>()?;
    let today = bj().date_naive().to_string();
    let ov = conn.query_row("SELECT date,activity,availability,allow_proactive,note FROM character_life_overrides WHERE character_id=? AND date=?", params![cid,today], |r| Ok(json!({
        "date": r.get::<_,String>(0)?, "activity": r.get::<_,String>(1)?, "availability": r.get::<_,String>(2)?, "allow_proactive": r.get::<_,i64>(3)? != 0, "note": r.get::<_,String>(4)?
    }))).optional()?;
    let state = current_state_json(conn, cid)?;
    Ok(json!({"character_id": cid, "items": items, "today_override": ov, "current_state": state}))
}

fn validate_slot(item: &Value) -> Result<(), ApiError> {
    let wd = item.get("weekday").and_then(Value::as_i64).unwrap_or(0);
    if !(1..=7).contains(&wd) { return Err(ApiError::validation("weekday must be 1..7")); }
    let start = item.get("start_time").and_then(Value::as_str).unwrap_or("");
    let end = item.get("end_time").and_then(Value::as_str).unwrap_or("");
    if !valid_hhmm(start) || !valid_hhmm(end) || start == end { return Err(ApiError::validation("start_time/end_time must be HH:MM")); }
    let act = item.get("activity").and_then(Value::as_str).unwrap_or("").trim();
    if act.is_empty() || act.chars().count() > 80 { return Err(ApiError::validation("activity is required (max 80 chars)")); }
    let av = item.get("availability").and_then(Value::as_str).unwrap_or("free");
    if !["free","busy","sleeping"].contains(&av) { return Err(ApiError::validation("availability must be free/busy/sleeping")); }
    Ok(())
}

pub async fn get_life(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let v = db_task(&state, move |conn| { require_character_exists(&conn, &cid)?; life_payload(&conn, &cid) }).await?;
    Ok(Json(v))
}

pub async fn put_schedule(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let items = body.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
    if items.len() > 60 { return Err(ApiError::validation("too many schedule items")); }
    for it in &items { validate_slot(it)?; }
    let now = now_utc();
    let v = db_task(&state, move |mut conn| {
        require_character_exists(&conn, &cid)?;
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM character_life_schedule WHERE character_id=?", params![cid])?;
        for it in &items {
            let id = format!("ls_{}", random_hex(8));
            let av = it.get("availability").and_then(Value::as_str).unwrap_or("free");
            tx.execute("INSERT INTO character_life_schedule(id,character_id,weekday,start_time,end_time,activity,availability,allow_proactive,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?)",
                params![id, cid, it["weekday"].as_i64().unwrap_or(1), it["start_time"].as_str().unwrap_or("00:00"), it["end_time"].as_str().unwrap_or("00:00"), it["activity"].as_str().unwrap_or(""), av, if it.get("allow_proactive").and_then(Value::as_bool).unwrap_or(av == "free") {1} else {0}, now, now])?;
        }
        tx.commit()?;
        life_payload(&conn, &cid)
    }).await?;
    Ok(Json(v))
}

pub async fn apply_preset(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let preset = body.get("preset").and_then(Value::as_str).unwrap_or("none").to_string();
    let mut rows: Vec<(i64,String,String,String,String,bool)> = Vec::new();
    let mut push = |d: i64, a: &str, b: &str, act: &str, av: &str, allow: bool| {
        rows.push((d, a.to_string(), b.to_string(), act.to_string(), av.to_string(), allow));
    };
    match preset.as_str() {
        "office" => {
            for d in 1..=5 {
                push(d,"00:00","07:30","睡觉","sleeping",false);
                push(d,"07:30","09:00","通勤","busy",false);
                push(d,"09:00","12:00","上班","busy",false);
                push(d,"12:00","13:30","午饭/午休","free",true);
                push(d,"13:30","18:00","上班","busy",false);
                push(d,"18:00","19:30","下班通勤","busy",false);
                push(d,"23:00","24:00","准备睡觉","sleeping",false);
            }
            for d in 6..=7 {
                push(d,"00:00","08:00","睡觉","sleeping",false);
                push(d,"08:00","23:00","周末空闲","free",true);
                push(d,"23:00","24:00","准备睡觉","sleeping",false);
            }
        }
        "night" => {
            for d in 1..=5 {
                push(d,"00:00","04:00","夜班","busy",false);
                push(d,"04:00","08:00","下班休息","sleeping",false);
                push(d,"08:00","16:00","睡觉","sleeping",false);
                push(d,"16:00","18:00","空闲","free",true);
                push(d,"18:00","19:00","吃饭","free",true);
                push(d,"20:00","04:00","夜班","busy",false);
            }
            for d in 6..=7 {
                push(d,"04:00","08:00","下班休息","sleeping",false);
                push(d,"08:00","16:00","睡觉","sleeping",false);
                push(d,"16:00","23:00","周末空闲","free",true);
                push(d,"23:00","24:00","准备夜班","free",true);
            }
        }
        "freelance" => {
            for d in 1..=7 {
                push(d,"00:00","09:30","睡觉","sleeping",false);
                push(d,"09:30","12:00","自由工作","free",true);
                push(d,"12:00","14:00","午饭午休","free",true);
                push(d,"14:00","18:00","自由工作","free",true);
                push(d,"18:00","23:30","空闲","free",true);
                push(d,"23:30","24:00","准备睡觉","sleeping",false);
            }
        }
        "student" => {
            for d in 1..=5 {
                push(d,"00:00","07:30","睡觉","sleeping",false);
                push(d,"07:30","08:30","上学通勤","busy",false);
                push(d,"08:30","12:00","上课","busy",false);
                push(d,"12:00","14:00","午饭午休","free",true);
                push(d,"14:00","17:30","上课","busy",false);
                push(d,"17:30","22:30","自习/空闲","free",true);
                push(d,"22:30","24:00","准备睡觉","sleeping",false);
            }
            for d in 6..=7 {
                push(d,"00:00","08:30","睡觉","sleeping",false);
                push(d,"08:30","23:00","周末空闲","free",true);
                push(d,"23:00","24:00","准备睡觉","sleeping",false);
            }
        }
        _ => {}
    }
    let now = now_utc();
    let v = db_task(&state, move |mut conn| {
        require_character_exists(&conn, &cid)?;
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM character_life_schedule WHERE character_id=?", params![cid])?;
        for (wd, start, end, act, av, allow) in &rows {
            let id = format!("ls_{}", random_hex(8));
            tx.execute("INSERT INTO character_life_schedule(id,character_id,weekday,start_time,end_time,activity,availability,allow_proactive,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?)",
                params![id, cid, wd, start, end, act, av, if *allow {1} else {0}, now, now])?;
        }
        tx.commit()?;
        life_payload(&conn, &cid)
    }).await?;
    Ok(Json(v))
}

pub async fn put_override(State(state): State<AppState>, headers: HeaderMap, AxumPath(cid): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let date = body.get("date").and_then(Value::as_str).unwrap_or("").to_string();
    let date = if date.is_empty() { bj().date_naive().to_string() } else { date };
    let activity = body.get("activity").and_then(Value::as_str).unwrap_or("").trim().chars().take(80).collect::<String>();
    let availability = body.get("availability").and_then(Value::as_str).unwrap_or("free").to_string();
    if !["free","busy","sleeping"].contains(&availability.as_str()) { return Err(ApiError::validation("availability must be free/busy/sleeping")); }
    let allow = body.get("allow_proactive").and_then(Value::as_bool).unwrap_or(availability == "free");
    let note = body.get("note").and_then(Value::as_str).unwrap_or("").trim().chars().take(120).collect::<String>();
    let now = now_utc();
    let v = db_task(&state, move |conn| {
        require_character_exists(&conn, &cid)?;
        if activity.is_empty() {
            conn.execute("DELETE FROM character_life_overrides WHERE character_id=? AND date=?", params![cid, date])?;
        } else {
            conn.execute("INSERT INTO character_life_overrides(character_id,date,activity,availability,allow_proactive,note,updated_at) VALUES(?,?,?,?,?,?,?) ON CONFLICT(character_id,date) DO UPDATE SET activity=excluded.activity,availability=excluded.availability,allow_proactive=excluded.allow_proactive,note=excluded.note,updated_at=excluded.updated_at",
                params![cid, date, activity, availability, if allow {1} else {0}, note, now])?;
        }
        life_payload(&conn, &cid)
    }).await?;
    Ok(Json(v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use std::path::PathBuf;

    struct TempDb { dir: PathBuf, path: PathBuf }
    impl TempDb {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("roleplay_life_test_{}", crate::random_hex(8)));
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

    fn insert_char(conn: &Connection, cid: &str) {
        conn.execute("INSERT INTO characters(id,name) VALUES(?,?)", params![cid, "测试角色"]).unwrap();
    }

    fn insert_all_day_sleep_schedule(conn: &Connection, cid: &str) {
        for wd in 1..=7 {
            for (suffix, start, end) in [("day", "00:00", "23:59"), ("night", "23:59", "00:00")] {
                conn.execute(
                    "INSERT INTO character_life_schedule(id,character_id,weekday,start_time,end_time,activity,availability,allow_proactive,created_at,updated_at) \
                     VALUES(?,?,?,?,?,?,?,?,?,?)",
                    params![format!("sleep-{wd}-{suffix}"), cid, wd, start, end, "睡觉", "sleeping", 0i64, "2026-01-01T00:00:00.000Z", "2026-01-01T00:00:00.000Z"],
                ).unwrap();
            }
        }
    }

    fn hours_ago(hours: i64) -> String {
        (Utc::now() - chrono::Duration::hours(hours)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    }

    fn set_state_row(conn: &Connection, cid: &str, status: &str, status_updated: Option<&str>, activity: &str, activity_updated: Option<&str>, availability: &str) {
        conn.execute(
            "INSERT INTO character_states(character_id,current_status,status_updated_at,activity,activity_updated_at,availability,updated_at) \
             VALUES(?,?,?,?,?,?,'2026-12-23T00:00:00.000Z') \
             ON CONFLICT(character_id) DO UPDATE SET current_status=excluded.current_status, status_updated_at=excluded.status_updated_at, activity=excluded.activity, activity_updated_at=excluded.activity_updated_at, availability=excluded.availability",
            params![cid, status, status_updated, activity, activity_updated, availability],
        ).unwrap();
    }

    #[test]
    fn manual_fresh_overrides_sleep_schedule_and_context_uses_only_unified_status() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1");
        insert_all_day_sleep_schedule(&conn, "c1");
        let fresh_at = hours_ago(1);
        set_state_row(&conn, "c1", "上班", Some(&fresh_at), "", None, "free");
        let v = current_state_json(&conn, "c1").unwrap();
        assert_eq!(v["current_status"], "上班");
        assert_eq!(v["life_status"], "上班");
        assert_eq!(v["manual_status"], "上班");
        assert_eq!(v["status_source"], "manual");
        assert_eq!(v["activity"], "睡觉");
        assert_eq!(v["availability"], "sleeping");
        let ctx = current_context_text(&conn, "c1");
        assert!(ctx.contains("当前状态：上班"), "{ctx}");
        assert_eq!(ctx.matches("当前状态：").count(), 1, "{ctx}");
        assert!(!ctx.contains("睡觉"), "{ctx}");
        assert!(!ctx.contains("休息中"), "{ctx}");
        assert!(!ctx.contains("是否方便聊天"), "{ctx}");
    }

    #[test]
    fn manual_expired_falls_back_to_sleep_schedule_and_clears_manual_status() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1");
        insert_all_day_sleep_schedule(&conn, "c1");
        let old_at = hours_ago(9);
        set_state_row(&conn, "c1", "上班", Some(&old_at), "", None, "free");
        let v = current_state_json(&conn, "c1").unwrap();
        assert_eq!(v["current_status"], "睡觉");
        assert_eq!(v["life_status"], "睡觉");
        assert_eq!(v["manual_status"], "");
        assert_eq!(v["status_source"], "auto:schedule");
        let ctx = current_context_text(&conn, "c1");
        assert!(ctx.contains("当前状态：睡觉"), "{ctx}");
        assert_eq!(ctx.matches("当前状态：").count(), 1, "{ctx}");
        assert!(!ctx.contains("上班"), "{ctx}");
        assert!(ctx.contains("是否方便聊天：休息中"), "{ctx}");
    }

    #[test]
    fn old_manual_row_without_status_updated_at_is_treated_expired() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1");
        insert_all_day_sleep_schedule(&conn, "c1");
        set_state_row(&conn, "c1", "上班", None, "", None, "free");
        let v = current_state_json(&conn, "c1").unwrap();
        assert_eq!(v["current_status"], "睡觉");
        assert_eq!(v["manual_status"], "");
        assert_eq!(v["status_source"], "auto:schedule");
    }

    #[test]
    fn fresh_chat_activity_used_when_no_manual() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1");
        insert_all_day_sleep_schedule(&conn, "c1");
        let act_at = hours_ago(1);
        set_state_row(&conn, "c1", "", None, "散步", Some(&act_at), "free");
        let v = current_state_json(&conn, "c1").unwrap();
        assert_eq!(v["current_status"], "散步");
        assert_eq!(v["life_status"], "散步");
        assert_eq!(v["manual_status"], "");
        assert_eq!(v["status_source"], "auto:chat");
        assert_eq!(v["activity"], "散步");
        assert_eq!(v["availability"], "free");
        let ctx = current_context_text(&conn, "c1");
        assert!(ctx.contains("当前状态：散步"), "{ctx}");
        assert!(!ctx.contains("睡觉"), "{ctx}");
        assert!(ctx.contains("是否方便聊天：空闲"), "{ctx}");
    }

    #[test]
    fn chat_authoritative_state_does_not_use_legacy_manual_availability() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1");
        insert_all_day_sleep_schedule(&conn, "c1");
        // 角色级旧 availability 是 free，但当前作息全天休眠；chat 权威状态应使用当前作息，而不是旧手动值。
        set_state_row(&conn, "c1", "手动上班", None, "", None, "free");
        conn.execute("INSERT INTO chats(id,character_id,title,kind,state_initialized) VALUES('chat1','c1','聊天','normal',1)", []).unwrap();
        conn.execute("INSERT INTO state_values(chat_id,name,value_json,updated_at) VALUES('chat1','current_status','\"工作中\"','2026-12-23T00:00:00.000Z')", []).unwrap();
        let v = current_state_json_for_chat(&conn, "c1", Some("chat1")).unwrap();
        assert_eq!(v["current_status"], "工作中");
        assert_eq!(v["availability"], "sleeping", "chat 权威状态不能混用旧 availability: {v}");
        // 当前状态里显式提供的 availability 优先于作息。
        conn.execute("INSERT INTO state_values(chat_id,name,value_json,updated_at) VALUES('chat1','availability','\"busy\"','2026-12-23T00:00:01.000Z')", []).unwrap();
        let v2 = current_state_json_for_chat(&conn, "c1", Some("chat1")).unwrap();
        assert_eq!(v2["availability"], "busy");
    }

    #[test]
    fn manual_wins_over_fresh_chat_activity_with_single_status() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1");
        insert_all_day_sleep_schedule(&conn, "c1");
        let status_at = hours_ago(1);
        let act_at = hours_ago(1);
        set_state_row(&conn, "c1", "上班", Some(&status_at), "散步", Some(&act_at), "free");
        let v = current_state_json(&conn, "c1").unwrap();
        assert_eq!(v["current_status"], "上班");
        assert_eq!(v["life_status"], "上班");
        assert_eq!(v["manual_status"], "上班");
        assert_eq!(v["status_source"], "manual");
        assert_eq!(v["activity"], "散步");
        let ctx = current_context_text(&conn, "c1");
        assert!(ctx.contains("当前状态：上班"), "{ctx}");
        assert_eq!(ctx.matches("当前状态：").count(), 1, "{ctx}");
        assert!(!ctx.contains("当前状态：散步"), "{ctx}");
        assert!(!ctx.contains("散步"), "{ctx}");
        assert!(!ctx.contains("是否方便聊天"), "{ctx}");
    }

    fn slot(weekday: i64, start: &str, end: &str, activity: &str, availability: &str) -> Value {
        json!({
            "weekday": weekday,
            "start_time": start,
            "end_time": end,
            "activity": activity,
            "availability": availability,
        })
    }

    fn assert_valid(item: &Value) {
        assert!(validate_slot(item).is_ok(), "slot should be valid: {}", item);
    }

    fn assert_invalid(item: &Value) {
        let err = validate_slot(item).expect_err("slot should be rejected");
        assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(err.code, "validation_error");
    }

    #[test]
    fn validate_slot_accepts_weekday_boundaries_and_optional_allow_proactive() {
        for weekday in [1, 7] {
            assert_valid(&slot(weekday, "09:00", "10:00", "上班", "busy"));
        }
        // allow_proactive 为可选字段，缺失、true、false 都不影响校验。
        let mut with_true = slot(1, "09:00", "10:00", "上班", "free");
        with_true["allow_proactive"] = json!(true);
        assert_valid(&with_true);
        let mut with_false = slot(7, "09:00", "10:00", "休息", "sleeping");
        with_false["allow_proactive"] = json!(false);
        assert_valid(&with_false);
    }

    #[test]
    fn validate_slot_rejects_weekday_outside_one_to_seven() {
        for weekday in [0, 8] {
            assert_invalid(&slot(weekday, "09:00", "10:00", "上班", "busy"));
        }
        let missing = json!({
            "start_time": "09:00", "end_time": "10:00",
            "activity": "上班", "availability": "busy",
        });
        assert_invalid(&missing);
        let wrong_type = json!({
            "weekday": "1", "start_time": "09:00", "end_time": "10:00",
            "activity": "上班", "availability": "busy",
        });
        assert_invalid(&wrong_type);
    }

    #[test]
    fn validate_slot_accepts_time_boundaries_and_cross_midnight() {
        // valid_hhmm 接受 00:00–23:59（时 < 24、分 < 60），允许跨午夜时段。
        assert_valid(&slot(1, "00:00", "23:59", "全天", "free"));
        assert_valid(&slot(1, "23:00", "07:00", "夜班", "busy"));
        assert_valid(&slot(7, "23:59", "00:00", "跨午夜", "sleeping"));
    }

    #[test]
    fn validate_slot_rejects_invalid_or_out_of_range_times() {
        let bad_times = ["", " 09:00", "09:00 ", "9:00", "09:0", "09:000", "09-00", "ab:cd", "24:00", "25:00", "23:60", "12:60"];
        for bad in bad_times {
            let mut start = slot(1, "09:00", "10:00", "上班", "busy");
            start["start_time"] = json!(bad);
            assert_invalid(&start);
            let mut end = slot(1, "09:00", "10:00", "上班", "busy");
            end["end_time"] = json!(bad);
            assert_invalid(&end);
        }
        let missing_end = json!({
            "weekday": 1, "start_time": "09:00",
            "activity": "上班", "availability": "busy",
        });
        assert_invalid(&missing_end);
    }

    #[test]
    fn validate_slot_rejects_equal_start_and_end() {
        assert_invalid(&slot(1, "09:00", "09:00", "上班", "busy"));
        assert_invalid(&slot(1, "00:00", "00:00", "睡觉", "sleeping"));
    }

    #[test]
    fn validate_slot_accepts_activity_length_boundaries() {
        assert_valid(&slot(1, "09:00", "10:00", "工", "busy"));
        // 按 trim 后的 Unicode 字符数（非字节数）计数：80 个中文字符（240 字节）通过。
        let max_activity = "字".repeat(80);
        assert_valid(&slot(1, "09:00", "10:00", &max_activity, "busy"));
        let padded = format!("  {}  ", max_activity);
        assert_valid(&slot(1, "09:00", "10:00", &padded, "busy"));
    }

    #[test]
    fn validate_slot_rejects_empty_or_too_long_activity() {
        assert_invalid(&slot(1, "09:00", "10:00", "", "busy"));
        assert_invalid(&slot(1, "09:00", "10:00", "   \t\n", "busy"));
        let too_long = "字".repeat(81);
        assert_invalid(&slot(1, "09:00", "10:00", &too_long, "busy"));
        let padded_too_long = format!(" {} ", too_long);
        assert_invalid(&slot(1, "09:00", "10:00", &padded_too_long, "busy"));
        let missing = json!({
            "weekday": 1, "start_time": "09:00", "end_time": "10:00",
            "availability": "busy",
        });
        assert_invalid(&missing);
    }

    #[test]
    fn validate_slot_accepts_supported_and_default_availability() {
        for availability in ["free", "busy", "sleeping"] {
            assert_valid(&slot(1, "09:00", "10:00", "上班", availability));
        }
        // availability 缺省时按 free 处理（沿用原校验默认值）。
        let without_availability = json!({
            "weekday": 1, "start_time": "09:00", "end_time": "10:00", "activity": "上班",
        });
        assert_valid(&without_availability);
    }

    #[test]
    fn validate_slot_rejects_unknown_availability() {
        for availability in ["online", "working", "FREE", "free ", ""] {
            assert_invalid(&slot(1, "09:00", "10:00", "上班", availability));
        }
    }
}
