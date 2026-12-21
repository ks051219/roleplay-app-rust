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

pub(crate) fn current_state_json(conn: &Connection, cid: &str) -> Result<Value, ApiError> {
    require_character_exists(conn, cid)?;
    let row = conn.query_row(
        "SELECT current_status, life_line, COALESCE(emotion,''), COALESCE(life_status,''), COALESCE(status_source,'manual'), updated_at, \
                COALESCE(location,''), COALESCE(activity,''), COALESCE(energy,60), COALESCE(availability,'free'), activity_updated_at \
         FROM character_states WHERE character_id=?",
        params![cid], |r| Ok((
            r.get::<_,String>(0)?, r.get::<_,String>(1)?, r.get::<_,String>(2)?, r.get::<_,String>(3)?, r.get::<_,String>(4)?,
            r.get::<_,Option<String>>(5)?, r.get::<_,String>(6)?, r.get::<_,String>(7)?, r.get::<_,i64>(8)?, r.get::<_,String>(9)?, r.get::<_,Option<String>>(10)?
        ))
    ).optional()?;
    let now = bj();
    let (sched_activity, sched_avail, sched_allow, sched_source) = effective_slot(conn, cid, now);
    let (status, life, emo, life_status, source, updated, location, activity, energy, availability, act_updated) = match row {
        Some(v) => v,
        None => (String::new(), String::new(), String::new(), String::new(), "auto".to_string(), None, String::new(), String::new(), 60, "free".to_string(), None),
    };
    let fresh = act_updated.as_deref().and_then(parse_ts).map(|t| (Utc::now() - t).num_hours() < 8).unwrap_or(false);
    let explicit_activity = !activity.trim().is_empty() && fresh;
    let current_activity = if explicit_activity { activity.clone() } else { sched_activity.clone() };
    let current_availability = if explicit_activity { availability.clone() } else { sched_avail.clone() };
    let allow_proactive = if explicit_activity { current_availability == "free" } else { sched_allow };
    let mood = if emo.trim().is_empty() { "平静" } else { emo.trim() };
    let summary = if !status.trim().is_empty() { status.trim().to_string() } else { current_activity.clone() };
    Ok(json!({
        "character_id": cid, "current_status": summary, "life_line": life,
        "emotion": emo, "mood": mood, "life_status": if explicit_activity { current_activity.clone() } else { if life_status.trim().is_empty() { current_activity.clone() } else { life_status.clone() } },
        "location": location, "activity": current_activity, "energy": energy,
        "availability": current_availability, "allow_proactive": allow_proactive,
        "status_source": if explicit_activity { source } else { format!("auto:{}", sched_source) },
        "activity_source": if explicit_activity { "chat/manual".to_string() } else { sched_source },
        "updated_at": updated, "activity_updated_at": act_updated,
        "time_bj": now.format("%Y-%m-%d %H:%M").to_string(),
    }))
}

pub(crate) fn current_context_text(conn: &Connection, cid: &str) -> String {
    let Ok(v) = current_state_json(conn, cid) else { return String::new(); };
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let mut parts: Vec<String> = Vec::new();
    let time = s("time_bj"); if !time.is_empty() { parts.push(format!("现在 {time}")); }
    let activity = s("activity"); if !activity.is_empty() { parts.push(format!("正在{activity}")); }
    let loc = s("location"); if !loc.is_empty() { parts.push(format!("地点：{loc}")); }
    let mood = s("mood"); if !mood.is_empty() { parts.push(format!("心情：{mood}")); }
    let avail = s("availability");
    if !avail.is_empty() { parts.push(format!("是否方便聊天：{}", match avail.as_str() { "sleeping" => "休息中", "busy" => "忙碌", _ => "空闲" })); }
    if parts.is_empty() { return String::new(); }
    format!("此刻背景（自然影响回复语气和时机，不要每轮复述）：{}{}", parts.join("；"), if s("availability") != "free" { "。此时简短回复或说明在忙/休息，不要强行长聊。" } else { "" })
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
