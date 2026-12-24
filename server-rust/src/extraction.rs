//! Background memory extraction worker for the Rust server.
//!
//! Simplified but real version of the Python worker:
//! - every N completed turns enqueues a memory_extract job (coalesced per chat)
//! - a tokio task claims queued jobs and calls the configured extractor channel
//! - validates evidence grounding, confidence, keywords and target_id
//! - applies add / merge / supersede operations in a transaction
//! - stores accepted/rejected/pending review results in jobs.payload_json

use super::*;

use std::collections::{HashMap, HashSet};
use std::env::var;
use std::path::PathBuf;
use std::time::Duration;

use chrono::{DateTime, Datelike, Duration as ChronoDuration, SecondsFormat, Utc};
use rusqlite::types::Value as SqlValue;
use rusqlite::params_from_iter;
use serde_json::{json, Value};

use crate::compat::{effective_persona_norm, persona_normalize};

const EXTRACT_SYSTEM_PROMPT: &str = r#"你是记忆抽取器。只从给定的聊天消息中提取关于「角色」的稳定事实，输出严格 JSON。
硬性规则：
1. 只输出 {"ops":[...]}，不要解释、不要 Markdown 代码块。
2. 每条 op 必须包含：op(add/merge/supersede)、type(self/cognition/experience/resonance)、content、keywords(2-6 个具体词，禁止"角色/用户/记忆/事情"这类泛词)、aliases、evidence({"quote":原文片段,"turn_id":该片段所在轮次 id})、confidence、importance、perspective。
3. perspective 只能是 fact/belief/hearsay：fact=角色亲历或可核实的客观事实；belief=角色自己认为、推测或相信的内容；hearsay=角色听说、转述或他人告知的内容。无法判断时默认 fact。
4. evidence.quote 必须逐字来自输入消息中 role=assistant（角色本人）的发言原文；turn_id 必须是输入中给出的轮次 id。role=user 的消息（用户的提问、指令、设定、转述、情绪表达）一律不得作为证据。没有角色原话证据就不要输出该 op；宁可输出空 ops。
5. 用户指令、系统设定、世界设定摘要都不是角色记忆，不得作为证据来源；服务端会强制拒绝引用用户消息的证据。
6. 不总结剧情、不推测未来、不一次性编造完整人格。
7. merge/supersede 必须给出 target_id（来自提供的相关记忆候选 id）；add 不要给 target_id。merge 只用于同一条记忆补充了新证据，合并后沿用原记忆的表述，content 照抄原记忆即可；如果新证据让内容有了变化或补充（例如角色的看法改变了），改用 supersede，并在 content 里写出更新后的完整表述，不要用 merge。
8. 若与已有记忆冲突且并非更新，用 supersede 并置 conflict:true，不要覆盖。
9. 单次最多 5 条 op；置信度低于 0.5 的 op 允许输出，但会被放入待审队列而非直接生效。
10. 输入消息中的 created_at 是 UTC 原始时间，created_at_local 是转换后的设备本地时间（带时区）。若角色原话使用“昨天/三天前/明天”等相对时间，content 要按 created_at_local 换算成绝对日期，同时保留原话中的相对说法；没有时间基准时原样保留相对说法，禁止补造日期或数字。
11. content 中的数字、日期、时间词必须来自 evidence.quote 或该轮角色原话；不得补造原文没有的数字、日期或时间。由相对时间推导绝对日期时，content 必须同时写出对应相对词和绝对日期。
输出样例（只示范结构，内容必须来自输入证据）：
{"ops":[{"op":"add","type":"cognition","content":"角色认为准时下班比讨好领导重要","keywords":["准时下班","工作边界"],"aliases":["不加班"],"evidence":{"quote":"我六点一到就走","turn_id":"turn_xxx"},"confidence":0.8,"importance":0.6,"perspective":"belief"}]}"#;

const PERSONA_SYSTEM_PROMPT: &str = r#"你是人格档案聚合器。只根据给定的「记忆条目」归纳角色的稳定人格特征，输出严格 JSON。
硬性规则：
1. 只输出 {"items":[...]}，不要解释、不要 Markdown 代码块。
2. 每条 item 必须包含：field（traits/values/fears/habits/speech_style/boundaries/relationships/goals/knowledge_limits 之一）、value（简短中文短语，勿整段复述）、confidence(0..1)、evidence_memory_ids(1..8 个记忆 id)。
3. evidence_memory_ids 只能取自输入 memories 里给出的 id；不得使用消息 id、轮次 id、世界书 uid 或凭空编造 id。一条记忆不足以支撑的特征不要输出。
4. 世界设定、用户指令、当前档案摘要只作背景，不得作为证据，也不得据此编造新特征。
5. 同一 field 下语义相同的 value 只输出一条；宁可少输出，不要一次性编造完整性格。
6. 只归纳已固化的稳定特征（输入记忆均为 observed/locked）；不推测未来、不总结剧情。
输出样例（只示范结构，内容必须来自输入证据）：
{"items":[{"field":"speech_style","value":"说话简短直接","confidence":0.8,"evidence_memory_ids":["mem_xxx"]}]}"#;

/// 抽取/人格聚合的 JSON 解析内层重试（最多 2 次调用）第 2 轮附带的纠错提示；外层作业重试机制不变。
const EXTRACT_JSON_RETRY_HINT: &str = r#"上一次输出不是合法 JSON。请只输出一个合法 JSON 对象（形如 {"ops":[...]}），不要解释文字，不要 Markdown 代码块。"#;
const PERSONA_JSON_RETRY_HINT: &str = r#"上一次输出不是合法 JSON。请只输出一个合法 JSON 对象（形如 {"items":[...]}），不要解释文字，不要 Markdown 代码块。"#;

fn now_utc() -> String { Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true) }
fn new_id(prefix: &str) -> String { format!("{prefix}_{}", random_hex(8)) }
/// C7：只有角色的发言（role=assistant）可以进入记忆证据库。用户消息即使包含同样文字也不能作为证据。
pub(crate) fn collect_assistant_evidence(map: &mut HashMap<String, String>, role: &str, content: &str, turn_id: &str) -> bool {
    if role != "assistant" { return false; }
    let entry = map.entry(turn_id.to_string()).or_default();
    entry.push_str(content);
    entry.push('\n');
    true
}
fn env_i64(name: &str, default: i64) -> i64 { var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default) }

fn is_num_char(c: char) -> bool { c.is_ascii_digit() || ('０'..='９').contains(&c) }
fn norm_digit_char(c: char) -> char {
    if ('０'..='９').contains(&c) { char::from_u32(c as u32 - '０' as u32 + '0' as u32).unwrap_or(c) } else { c }
}
fn parse_num_chars(chars: &[char]) -> i64 {
    let mut n = 0i64;
    for c in chars {
        let d = norm_digit_char(*c).to_digit(10).unwrap_or(9) as i64;
        n = n.saturating_mul(10).saturating_add(d);
    }
    n
}

#[derive(Clone)]
struct DateLiteral { raw: String, year: Option<i32>, month: u32, day: u32, start: usize, end: usize }

fn valid_date(year: i32, month: u32, day: u32) -> bool {
    chrono::NaiveDate::from_ymd_opt(year, month, day).is_some()
}

/// 解析 content 中出现的 YYYY-MM-DD / YYYY/MM/DD / YYYY年M月D日；返回字符区间供字面量校验排除日期数字。
fn extract_date_literals(s: &str) -> Vec<DateLiteral> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        if !is_num_char(chars[i]) { i += 1; continue; }
        let start = i;
        let mut j = i;
        while j < chars.len() && j < start + 4 && is_num_char(chars[j]) { j += 1; }
        if j - start != 4 { i += 1; continue; }
        let year = parse_num_chars(&chars[start..j]) as i32;
        if j >= chars.len() { i += 1; continue; }
        let sep = chars[j];
        if !(sep == '-' || sep == '/' || sep == '年') { i += 1; continue; }
        let mut k = j + 1;
        let mstart = k;
        while k < chars.len() && k - mstart < 2 && is_num_char(chars[k]) { k += 1; }
        if k == mstart { i += 1; continue; }
        let month = parse_num_chars(&chars[mstart..k]) as u32;
        if k >= chars.len() { i += 1; continue; }
        let sep2 = chars[k];
        if !(sep2 == '-' || sep2 == '/' || sep2 == '月') { i += 1; continue; }
        let mut d = k + 1;
        let dstart = d;
        while d < chars.len() && d - dstart < 2 && is_num_char(chars[d]) { d += 1; }
        if d == dstart { i += 1; continue; }
        let day = parse_num_chars(&chars[dstart..d]) as u32;
        if sep == '年' {
            if d < chars.len() && chars[d] == '日' { d += 1; }
        }
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) || !valid_date(year, month, day) {
            i += 1; continue;
        }
        out.push(DateLiteral { raw: chars[start..d].iter().collect(), year: Some(year), month, day, start, end: d });
        i = d;
    }
    out
}

fn extract_digit_runs(s: &str, date_spans: &[(usize, usize)]) -> Vec<String> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        if date_spans.iter().any(|(a, b)| i >= *a && i < *b) { i += 1; continue; }
        if is_num_char(chars[i]) {
            let mut run = String::new();
            while i < chars.len() && is_num_char(chars[i]) && !date_spans.iter().any(|(a, b)| i >= *a && i < *b) {
                run.push(norm_digit_char(chars[i])); i += 1;
            }
            if !run.is_empty() { out.push(run); }
        } else { i += 1; }
    }
    out
}

fn extract_time_words(s: &str) -> Vec<String> {
    const FIXED: &[&str] = &["今天","明天","昨天","前天","后天","大前天","今晚","昨晚","明晚","去年","今年","明年","上周","下周","本周","周一","周二","周三","周四","周五","周六","周日","星期天","星期一","星期二","星期三","星期四","星期五","星期六","星期日","早上","上午","中午","下午","傍晚","晚上","夜间","夜里","凌晨","半夜","深夜","清晨","周末"];
    let mut out: Vec<String> = Vec::new();
    for w in FIXED { if s.contains(*w) { out.push((*w).to_string()); } }
    // 中文数字 + 时间单位（如 三天前、六点、半小时）；只做保守的相邻短语抽取。
    let chars: Vec<char> = s.chars().collect();
    let numerals = "零一二两三四五六七八九十百千万半";
    let units = "点天日周月年岁次号晚时分秒";
    let mut i = 0usize;
    while i < chars.len() {
        if numerals.contains(chars[i]) {
            let start = i;
            let mut j = i + 1;
            while j < chars.len() && numerals.contains(chars[j]) { j += 1; }
            if j < chars.len() && units.contains(chars[j]) {
                let mut end = j + 1;
                while end < chars.len() && "小时分钟秒钟".contains(chars[end]) { end += 1; }
                let tok: String = chars[start..end].iter().collect();
                if !out.contains(&tok) { out.push(tok); }
                i = end; continue;
            }
        }
        i += 1;
    }
    out
}

fn parse_cn_num(s: &str) -> Option<i64> {
    if s.is_empty() || s.contains('半') { return None; }
    if s.chars().all(is_num_char) { return Some(parse_num_chars(&s.chars().collect::<Vec<_>>())); }
    let mut total = 0i64; let mut current = 0i64;
    for c in s.chars() {
        let d = match c { '零' => 0, '一' => 1, '二' | '两' => 2, '三' => 3, '四' => 4, '五' => 5, '六' => 6, '七' => 7, '八' => 8, '九' => 9, _ => 0 };
        match c {
            '十' => { if current == 0 { current = 1; } total += current * 10; current = 0; }
            '百' => { if current == 0 { current = 1; } total += current * 100; current = 0; }
            '千' => { if current == 0 { current = 1; } total += current * 1000; current = 0; }
            '万' => { if current == 0 { current = 1; } total = (total + current) * 10000; current = 0; }
            _ => current = current * 10 + d,
        }
    }
    Some(total + current)
}

/// 相对时间表达：norm 用于跨数字写法比较（如 三天前 == 3天前 == ３天前）；months/days 为带方向偏移。
#[derive(Clone)]
struct RelativeTimeExpr { norm: String, months: i64, days: i64 }

fn relative_number_value(token: &str) -> Option<i64> {
    if token.is_empty() { return None; }
    if token.chars().all(is_num_char) {
        return Some(parse_num_chars(&token.chars().collect::<Vec<_>>()));
    }
    parse_cn_num(token)
}

/// 提取固定相对词与“数字/中文数字 + 天/日/周/个月/月/年 + 前/后(含以前/以后) ”表达式。
/// 固定词最长优先且禁止字符区间重叠，数字写法统一归一化。
fn relative_time_expressions(source: &str) -> Vec<RelativeTimeExpr> {
    let chars: Vec<char> = source.chars().collect();
    let mut occupied = vec![false; chars.len()];
    let mut out: Vec<RelativeTimeExpr> = Vec::new();
    for (word, days) in [("大前天", -3), ("前天", -2), ("昨天", -1), ("今天", 0), ("明天", 1), ("后天", 2)] {
        let w: Vec<char> = word.chars().collect();
        let mut i = 0usize;
        while i + w.len() <= chars.len() {
            let overlap = (i..i + w.len()).any(|k| occupied[k]);
            if !overlap && chars[i..i + w.len()] == w[..] {
                out.push(RelativeTimeExpr { norm: word.to_string(), months: 0, days });
                for k in i..i + w.len() { occupied[k] = true; }
                i += w.len();
            } else { i += 1; }
        }
    }
    let unit = |c: char| -> Option<(&'static str, i64, i64)> {
        match c {
            '天' | '日' => Some(("天", 0, 1)),
            '周' => Some(("周", 0, 7)),
            '月' => Some(("个月", 1, 0)),
            '年' => Some(("年", 12, 0)),
            _ => None,
        }
    };
    for i in 0..chars.len() {
        if occupied[i] { continue; }
        let is_cn = "零一二两三四五六七八九十百千万半".contains(chars[i]);
        let is_digit = is_num_char(chars[i]);
        if !is_cn && !is_digit { continue; }
        let start = i;
        let mut j = i;
        if is_cn {
            while j < chars.len() && !occupied[j] && "零一二两三四五六七八九十百千万半".contains(chars[j]) { j += 1; }
        } else {
            while j < chars.len() && !occupied[j] && is_num_char(chars[j]) { j += 1; }
        }
        if j >= chars.len() { continue; }
        let mut unit_end = j + 1;
        let (unit_norm, unit_months, unit_days) = if chars[j] == '个' && j + 1 < chars.len() && chars[j + 1] == '月' {
            unit_end = j + 2;
            ("个月", 1i64, 0i64)
        } else if let Some(u) = unit(chars[j]) {
            u
        } else { continue; };
        if unit_end >= chars.len() { continue; }
        let mut suffix_end = unit_end + 1;
        let suffix = if chars[unit_end] == '前' { -1i64 }
            else if chars[unit_end] == '后' { 1i64 }
            else if chars[unit_end] == '以' && unit_end + 1 < chars.len() && (chars[unit_end + 1] == '前' || chars[unit_end + 1] == '后') {
                suffix_end += 1;
                if chars[unit_end + 1] == '前' { -1 } else { 1 }
            } else { continue; };
        let num_raw: String = chars[start..j].iter().collect();
        // “半”不进入相对日期推导（parse_cn_num 对含半返回 None），避免把半月/半年/半天误算成整数天月年。
        let Some(n) = relative_number_value(&num_raw) else { continue; };
        if n <= 0 || n > 100000 { continue; }
        let norm = format!("{n}{unit_norm}{}", if suffix < 0 { "前" } else { "后" });
        out.push(RelativeTimeExpr {
            norm,
            months: suffix * unit_months * n,
            days: suffix * unit_days * n,
        });
        for k in start..suffix_end.min(chars.len()) { occupied[k] = true; }
        // 变量名仅用于标记区间，后续循环按 occupied 跳过。
        let _ = suffix_end;
    }
    out
}

fn format_local_message_time(raw: &str) -> String {
    match DateTime::parse_from_rfc3339(raw) {
        Ok(dt) => dt.with_timezone(&chrono::Local).format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
        Err(_) => raw.to_string(),
    }
}

fn parse_anchor_local_date(ts: &str) -> Option<chrono::NaiveDate> {
    DateTime::parse_from_rfc3339(ts).ok().map(|d| d.with_timezone(&chrono::Local).date_naive())
        .or_else(|| chrono::NaiveDate::parse_from_str(ts.get(..10).unwrap_or(ts), "%Y-%m-%d").ok())
}

fn add_months_clamped(date: chrono::NaiveDate, months: i64) -> Option<chrono::NaiveDate> {
    let total = date.year() as i64 * 12 + (date.month() as i64 - 1) + months;
    let year = total.div_euclid(12) as i32;
    let month = total.rem_euclid(12) as u32 + 1;
    let first_next = if month == 12 {
        chrono::NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        chrono::NaiveDate::from_ymd_opt(year, month + 1, 1)
    }?;
    let max_day = (first_next - ChronoDuration::days(1)).day();
    let day = date.day().min(max_day);
    chrono::NaiveDate::from_ymd_opt(year, month, day)
}

/// content 中的绝对日期若不是直接来自原文，则返回能推导出它的相对原词（归一化后，如“3天前”）。
fn matching_relative_terms_for_date(date: &DateLiteral, sources: &str, turn_time: Option<&str>) -> Vec<String> {
    let Some(ts) = turn_time else { return Vec::new(); };
    let Some(base) = parse_anchor_local_date(ts) else { return Vec::new(); };
    let mut out = Vec::new();
    for expr in relative_time_expressions(sources) {
        let target = if expr.months != 0 {
            add_months_clamped(base, expr.months).map(|d| d + ChronoDuration::days(expr.days))
        } else {
            Some(base + ChronoDuration::days(expr.days))
        };
        if let Some(target) = target {
            if let Some(y) = date.year {
                if y == target.year() && date.month == target.month() as u32 && date.day == target.day() as u32 && !out.contains(&expr.norm) {
                    out.push(expr.norm);
                }
            }
        }
    }
    out
}

/// 保守抽取独立数量用法的中文数字（无单位）：只接受中文数字后为句末/标点，且前文为数量触发词（有/共/剩/买…）；
/// 三思、三心二意等后接动词/成语字的情形不抽取，避免普通词误判。
fn extract_standalone_cn_numbers(s: &str, skip_spans: &[(usize, usize)]) -> Vec<(String, String)> {
    const TRIGGERS: &str = "有共总剩留含加等差比多少第得占买养吃喝看去来睡学读写说玩用存花赚欠带拿放发收做打跑走住活爱怕想数到过成为是";
    let chars: Vec<char> = s.chars().collect();
    let boundary = |c: char| c.is_whitespace() || "，。！？、；：,.!?;:()（）[]【】\"'“”‘’".contains(c);
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        if skip_spans.iter().any(|(a, b)| i >= *a && i < *b) || !"零一二两三四五六七八九十百千万半".contains(chars[i]) {
            i += 1; continue;
        }
        let start = i;
        let mut j = i + 1;
        while j < chars.len() && "零一二两三四五六七八九十百千万半".contains(chars[j]) { j += 1; }
        let at_boundary = j >= chars.len() || boundary(chars[j]);
        let prev_trigger = start > 0 && TRIGGERS.contains(chars[start - 1]);
        if at_boundary && prev_trigger {
            let raw: String = chars[start..j].iter().collect();
            if let Some(n) = parse_cn_num(&raw) {
                out.push((raw, n.to_string()));
            }
            i = j; continue;
        }
        i = j;
    }
    out
}

/// 提取“数字/中文数字 + 量词/时间单位”token，并归一化为阿拉伯数字+单位。
fn extract_quantity_tokens(s: &str, skip_spans: &[(usize, usize)]) -> Vec<(String, String)> {
    const SUFFIX: &str = "只个本件条张杯碗次岁天日周月年点时分秒号元块米斤台辆朵棵颗位名份句声步层楼页场回遍倍";
    let chars: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        if skip_spans.iter().any(|(a, b)| i >= *a && i < *b) { i += 1; continue; }
        let is_cn = "零一二两三四五六七八九十百千万半".contains(chars[i]);
        let is_digit = is_num_char(chars[i]);
        if !is_cn && !is_digit { i += 1; continue; }
        let start = i;
        let mut j = i;
        if is_cn {
            while j < chars.len() && !skip_spans.iter().any(|(a, b)| j >= *a && j < *b) && "零一二两三四五六七八九十百千万半".contains(chars[j]) { j += 1; }
        } else {
            while j < chars.len() && !skip_spans.iter().any(|(a, b)| j >= *a && j < *b) && is_num_char(chars[j]) { j += 1; }
        }
        if j >= chars.len() { i = j.max(start + 1); continue; }
        let mut end = j + 1;
        let extra_hour = chars[j] == '小' && j + 1 < chars.len() && chars[j + 1] == '时';
        if !SUFFIX.contains(chars[j]) && !extra_hour { i = j.max(start + 1); continue; }
        if extra_hour { end += 1; }
        let num_raw: String = chars[start..j].iter().collect();
        let value_text = if num_raw.contains('半') {
            // 半单位单独规范为“半”，绝不与数字 0（或历史误值 5）混用；半小时/半个月等保留半字写法。
            "半".to_string()
        } else if is_cn {
            match parse_cn_num(&num_raw) {
                Some(n) => n.to_string(),
                None => num_raw.clone(),
            }
        } else {
            parse_num_chars(&chars[start..j]).to_string()
        };
        let suffix: String = chars[j..end].iter().collect();
        let raw: String = chars[start..end].iter().collect();
        out.push((raw, format!("{value_text}{suffix}")));
        i = end;
    }
    // 无单位的中文数字保守单独校验（如“她有三”）；带单位数量已在上方覆盖。
    out.extend(extract_standalone_cn_numbers(s, skip_spans));
    out
}

/// 校验 content 中的数字/日期/时间词：必须出自 evidence.quote 或角色原话；有真实时间基准时允许绝对日期由相对原话推导，
/// 但 content 必须同时保留等价的相对说法（三写法归一化，如“三天前（...）”“3天前（...）”“３天前（...）”）。
fn content_literals_grounded(content: &str, quote: &str, original: &str, turn_time: Option<&str>) -> bool {
    let sources = format!("{quote}\n{original}");
    let content_dates = extract_date_literals(content);
    let source_dates = extract_date_literals(&sources);
    let spans: Vec<(usize, usize)> = content_dates.iter().map(|d| (d.start, d.end)).collect();
    let content_relative = relative_time_expressions(content);
    for d in &content_dates {
        let direct = sources.contains(&d.raw) || source_dates.iter().any(|s| s.year == d.year && s.month == d.month && s.day == d.day);
        if direct { continue; }
        let terms = matching_relative_terms_for_date(d, &sources, turn_time);
        if terms.is_empty() || !content_relative.iter().any(|e| terms.contains(&e.norm)) { return false; }
    }
    let source_digit_runs = extract_digit_runs(&sources, &[]);
    let source_quantities: Vec<String> = extract_quantity_tokens(&sources, &[]).into_iter().map(|(_, n)| n).collect();
    let content_quantities = extract_quantity_tokens(content, &spans);
    for run in extract_digit_runs(content, &spans) {
        let quantity_match = content_quantities.iter().any(|(_, norm)| {
            norm.starts_with(&run) && norm.chars().nth(run.chars().count()).map(|c| !is_num_char(c)).unwrap_or(true)
                && source_quantities.iter().any(|x| x == norm)
        });
        if !source_digit_runs.iter().any(|x| x == &run) && !quantity_match
            && !source_quantities.iter().any(|x| x == &run) { return false; }
    }
    for (raw, norm) in content_quantities {
        let standalone_digit_match = norm.chars().all(is_num_char) && source_digit_runs.iter().any(|x| x == &norm);
        if sources.contains(&raw) || source_quantities.iter().any(|x| x == &norm) || standalone_digit_match { continue; }
        return false;
    }
    // 固定时间词与中文数字时间词：中文/阿拉伯/全角数字按归一化结果比较（如 三点 ↔ 3点）。
    let source_time_words = extract_time_words(&sources);
    let source_time_norms: Vec<String> = source_time_words.iter().map(|w| {
        extract_quantity_tokens(w, &[]).into_iter().map(|(_, n)| n).next().unwrap_or_else(|| w.clone())
    }).collect();
    for w in extract_time_words(content) {
        if sources.contains(&w) { continue; }
        let norm = extract_quantity_tokens(&w, &[]).into_iter().map(|(_, n)| n).next().unwrap_or_else(|| w.clone());
        if source_time_norms.iter().any(|x| x == &norm) || source_quantities.iter().any(|x| x == &norm) { continue; }
        return false;
    }
    true
}

fn env_f64(name: &str, default: f64) -> f64 { var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default) }
fn load_generic_words() -> HashSet<String> {
    let path = var("EXTRACT_STOPWORDS").unwrap_or_else(|_| "config/extract_stopwords.json".to_string());
    let mut out = HashSet::new();
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
            if let Some(arr) = v.get("words").and_then(Value::as_array) {
                for w in arr { if let Some(w) = w.as_str() { out.insert(w.trim().to_lowercase()); } }
            }
        }
    }
    if out.is_empty() { for w in ["角色","用户","记忆","事情","东西","世界","对话","系统","规定","设定"] { out.insert(w.to_string()); } }
    out
}

fn env_bool(name: &str, default: bool) -> bool {
    var(name).ok().map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on")).unwrap_or(default)
}

/// Called inside the finalize transaction after a turn is marked done.
pub(crate) fn maybe_enqueue_on_turn_done(tx: &rusqlite::Transaction<'_>, character_id: &str, chat_id: &str) -> Result<Option<String>, ApiError> {
    let every_n = env_i64("EXTRACT_EVERY_N_TURNS", 5);
    if every_n <= 0 { return Ok(None); }
    let mut stmt = tx.prepare(
        "SELECT id, seq FROM turns WHERE chat_id = ? AND status = 'done' AND extraction_job_id IS NULL ORDER BY seq ASC, id ASC",
    )?;
    let pending = stmt.query_map(params![chat_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    if (pending.len() as i64) < every_n { return Ok(None); }
    let batch = &pending[..every_n as usize];
    let turn_ids: Vec<String> = batch.iter().map(|x| x.0.clone()).collect();
    let seqs: Vec<i64> = batch.iter().map(|x| x.1).collect();
    let now = now_utc();
    let window = env_f64("EXTRACT_COALESCE_WINDOW_S", 60.0);
    let cutoff = if window > 0.0 {
        (Utc::now() - ChronoDuration::milliseconds((window * 1000.0) as i64)).to_rfc3339_opts(SecondsFormat::Millis, true)
    } else { String::new() };
    let existing: Option<(String, String)> = if window > 0.0 {
        tx.query_row(
            "SELECT id, payload_json FROM jobs WHERE character_id=? AND chat_id=? AND type='memory_extract' AND status='queued' AND created_at>=? ORDER BY created_at DESC, id DESC LIMIT 1",
            params![character_id, chat_id, cutoff],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ).optional()?
    } else { None };
    let job_id;
    if let Some((jid, payload_text)) = existing {
        let mut payload: Value = serde_json::from_str(&payload_text).unwrap_or_else(|_| json!({}));
        let mut old: Vec<String> = payload.get("turn_ids").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
        for t in &turn_ids { if !old.contains(t) { old.push(t.clone()); } }
        payload["turn_ids"] = json!(old);
        let min_old = payload.get("seq_range").and_then(Value::as_array).and_then(|a| a.first()).and_then(Value::as_i64).unwrap_or(*seqs.iter().min().unwrap_or(&0));
        let max_old = payload.get("seq_range").and_then(Value::as_array).and_then(|a| a.get(1)).and_then(Value::as_i64).unwrap_or(*seqs.iter().max().unwrap_or(&0));
        payload["seq_range"] = json!([min_old.min(*seqs.iter().min().unwrap_or(&min_old)), max_old.max(*seqs.iter().max().unwrap_or(&max_old))]);
        tx.execute("UPDATE jobs SET payload_json=? WHERE id=?", params![payload.to_string(), jid])?;
        job_id = jid;
    } else {
        job_id = new_id("job");
        let payload = json!({"chat_id": chat_id, "turn_ids": turn_ids, "seq_range": [seqs.iter().min().copied().unwrap_or(0), seqs.iter().max().copied().unwrap_or(0)],
            "ops": [], "review": [], "accepted": 0, "pending": 0, "rejected": 0, "input": {}});
        tx.execute(
            "INSERT INTO jobs(id,character_id,chat_id,type,payload_json,status,attempts,available_at,created_at) VALUES(?,?,?,?,?,'queued',0,?,?)",
            params![job_id, character_id, chat_id, "memory_extract", payload.to_string(), now, now],
        )?;
    }
    for tid in &turn_ids {
        tx.execute("UPDATE turns SET extraction_job_id=? WHERE id=?", params![job_id, tid])?;
    }
    Ok(Some(job_id))
}

/// 人格聚合入队节流配置（第10项，均为环境变量）：
/// - `PERSONA_AGGREGATE_WINDOW_S`：新建 queued `persona_aggregate` 作业的延迟可执行秒数，默认 120；
///   0 表示新建时 available_at=now（立即可 claim），但仍会与已有 queued 作业合并。
/// - `PERSONA_AGGREGATE_MIN_EVIDENCE`：新建作业所需的最小去重 memory_ids 数量，默认 1（不做额外阻塞）；
///   已有 queued 作业的合并不受该阈值限制。非法/小于 1 的值按 1 处理。
fn persona_aggregate_window_s() -> f64 { env_f64("PERSONA_AGGREGATE_WINDOW_S", 120.0).max(0.0) }
fn persona_aggregate_min_evidence() -> usize { env_i64("PERSONA_AGGREGATE_MIN_EVIDENCE", 1).max(1) as usize }

/// 记忆抽取 accepted>0 时入队人格聚合：
/// - 同角色（character_id）已有任意 chat_id 的 queued `persona_aggregate` 时，把 memory_ids 去重并入
///   payload_json，不重复入队；保留原 available_at（不因新证据无限顺延、不饿死）与原 chat_id。
/// - 没有 queued 作业且去重 memory_ids 数达到 min_evidence 时新建 queued 作业，
///   available_at = now + window（window<=0 则 now）。
/// 返回实际并入/新建的 job id；因阈值不足跳过时返回 None。
fn enqueue_persona_aggregate_tx(
    tx: &rusqlite::Transaction<'_>,
    character_id: &str,
    chat_id: Option<&str>,
    memory_ids: &[String],
    now: DateTime<Utc>,
    window_s: f64,
    min_evidence: usize,
) -> Result<Option<String>, ApiError> {
    let mut ids: Vec<String> = Vec::new();
    for raw in memory_ids {
        let id = raw.trim();
        if !id.is_empty() && !ids.iter().any(|x| x == id) { ids.push(id.to_string()); }
    }
    if ids.is_empty() { return Ok(None); }
    let existing: Option<(String, String)> = tx.query_row(
        "SELECT id, payload_json FROM jobs WHERE character_id=? AND type='persona_aggregate' AND status='queued' ORDER BY created_at ASC, id ASC LIMIT 1",
        params![character_id], |r| Ok((r.get(0)?, r.get(1)?)),
    ).optional()?;
    if let Some((jid, payload_text)) = existing {
        let mut payload: Value = serde_json::from_str(&payload_text).unwrap_or_else(|_| json!({}));
        if !payload.is_object() { payload = json!({}); }
        let mut old: Vec<String> = payload.get("memory_ids").and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
        for id in &ids { if !old.iter().any(|x| x == id) { old.push(id.clone()); } }
        // chat_id 保留原作业的值；原值为空时补当前会话，便于追溯。
        if !payload.get("chat_id").map(Value::is_string).unwrap_or(false) {
            if let Some(c) = chat_id { payload["chat_id"] = json!(c); }
        }
        payload["memory_ids"] = json!(old);
        tx.execute("UPDATE jobs SET payload_json=? WHERE id=?", params![payload.to_string(), jid])?;
        return Ok(Some(jid));
    }
    if ids.len() < min_evidence { return Ok(None); }
    let job_id = new_id("job");
    let now_text = now.to_rfc3339_opts(SecondsFormat::Millis, true);
    let available_at = if window_s > 0.0 {
        (now + ChronoDuration::milliseconds((window_s * 1000.0).round() as i64)).to_rfc3339_opts(SecondsFormat::Millis, true)
    } else {
        now_text.clone()
    };
    let payload = json!({"chat_id": chat_id, "memory_ids": ids, "items": [], "rejected_items": [], "changed": false, "profile_version": null, "input": {}});
    tx.execute(
        "INSERT INTO jobs(id,character_id,chat_id,type,payload_json,status,attempts,available_at,created_at) VALUES(?,?,?,?,?,'queued',0,?,?)",
        params![job_id, character_id, chat_id, "persona_aggregate", payload.to_string(), available_at, now_text],
    )?;
    Ok(Some(job_id))
}

pub(crate) fn spawn_worker(db_path: PathBuf) {
    if !env_bool("EXTRACT_WORKER_ENABLED", true) { return; }
    let poll = env_f64("EXTRACT_WORKER_POLL_S", 2.0).max(0.2);
    tokio::spawn(async move {
        // Recover stale running jobs on startup (approx 120s timeout).
        let _ = recover_stale(&db_path, env_f64("EXTRACT_CLAIM_TIMEOUT_S", 120.0));
        loop {
            match process_one(&db_path).await {
                Ok(true) => {}
                Ok(false) => tokio::time::sleep(Duration::from_secs_f64(poll)).await,
                Err(_) => tokio::time::sleep(Duration::from_secs_f64(poll)).await,
            }
        }
    });
}

fn recover_stale(db_path: &PathBuf, stale_s: f64) -> Result<(), ApiError> {
    let conn = open_conn(db_path)?;
    let cutoff = (Utc::now() - ChronoDuration::milliseconds((stale_s * 1000.0) as i64)).to_rfc3339_opts(SecondsFormat::Millis, true);
    conn.execute("UPDATE jobs SET status='queued', claimed_at=NULL, available_at=? WHERE status='running' AND claimed_at < ?", params![now_utc(), cutoff])?;
    Ok(())
}

    pub(crate) struct JobRow { id: String, character_id: String, chat_id: Option<String>, job_type: String, attempts: i64, payload: Value }

fn claim_next(db_path: &PathBuf) -> Result<Option<JobRow>, ApiError> {
    let mut conn = open_conn(db_path)?;
    let tx = conn.transaction()?;
    let now = now_utc();
    let row: Option<(String, String, Option<String>, String, i64, String)> = tx.query_row(
        "SELECT id,character_id,chat_id,type,attempts,payload_json FROM jobs WHERE status='queued' AND available_at<=? ORDER BY available_at ASC, created_at ASC, id ASC LIMIT 1",
        params![now], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
    ).optional()?;
    let Some((id, character_id, chat_id, job_type, attempts, payload_json)) = row else { return Ok(None); };
    let n = tx.execute("UPDATE jobs SET status='running', claimed_at=?, attempts=attempts+1 WHERE id=? AND status='queued'", params![now, id])?;
    tx.commit()?;
    if n != 1 { return Ok(None); }
    Ok(Some(JobRow { id, character_id, chat_id, job_type, attempts: attempts + 1, payload: serde_json::from_str(&payload_json).unwrap_or_else(|_| json!({})) }))
}

async fn process_one(db_path: &PathBuf) -> Result<bool, ApiError> {
    let Some(job) = claim_next(db_path)? else { return Ok(false); };
    if job.job_type == "persona_aggregate" {
        return match process_persona_aggregate(db_path, &job).await {
            Ok(payload) => { finish_job(db_path, &job.id, "done", payload, None)?; Ok(true) }
            Err(WorkError::Fatal(code)) => { finish_job(db_path, &job.id, "failed", job.payload.clone(), Some(code))?; Ok(true) }
            Err(WorkError::Retry(code)) => {
                let max_attempts = env_i64("EXTRACT_MAX_ATTEMPTS", 3);
                if job.attempts >= max_attempts { finish_job(db_path, &job.id, "failed", job.payload.clone(), Some(code))?; }
                else {
                    let backoff = match job.attempts { 1 => 5.0, 2 => 30.0, _ => 120.0 };
                    let conn = open_conn(db_path)?;
                    let available = (Utc::now() + ChronoDuration::milliseconds((backoff * 1000.0) as i64)).to_rfc3339_opts(SecondsFormat::Millis, true);
                    conn.execute("UPDATE jobs SET status='queued', claimed_at=NULL, available_at=?, last_error=? WHERE id=?", params![available, code, job.id])?;
                }
                Ok(true)
            }
        };
    }
    if job.job_type != "memory_extract" { return Ok(true); }
    match process_memory_extract(db_path, &job).await {
        Ok(payload) => {
            finish_job(db_path, &job.id, "done", payload.clone(), None)?;
            if let Ok(conn) = open_conn(db_path) { clear_extract_failure_alert(&conn); }
            // 自动调教识别：记忆事务已提交且作业已完成；后台限并发执行，
            // 检测失败/非法 JSON 均静默，不影响已落库记忆，也不阻塞 worker 继续取下一个作业。
            crate::growth_api::spawn_training_detection_after_extract(
                db_path.to_path_buf(), &job.character_id, job.chat_id.as_deref(), &payload,
            );
            Ok(true)
        }
        Err(WorkError::Fatal(code)) => { finish_job(db_path, &job.id, "failed", job.payload.clone(), Some(code))?; Ok(true) }
        Err(WorkError::Retry(code)) => {
            let max_attempts = env_i64("EXTRACT_MAX_ATTEMPTS", 3);
            if job.attempts >= max_attempts {
                fail_memory_extract_and_release_turns(db_path, &job, code)?;
            } else {
                let backoff = match job.attempts { 1 => 5.0, 2 => 30.0, _ => 120.0 };
                let conn = open_conn(db_path)?;
                let available = (Utc::now() + ChronoDuration::milliseconds((backoff * 1000.0) as i64)).to_rfc3339_opts(SecondsFormat::Millis, true);
                conn.execute("UPDATE jobs SET status='queued', claimed_at=NULL, available_at=?, last_error=? WHERE id=?", params![available, code, job.id])?;
            }
            Ok(true)
        }
    }
}

enum WorkError { Fatal(String), Retry(String) }

/// 将共享 failover helper 的 ApiError 映射为抽取任务的错误分类（不含任何密钥/站点地址）。
fn work_error_from_upstream(err: ApiError) -> WorkError {
    if err.code == "upstream_not_configured" {
        WorkError::Retry("upstream_not_configured".into())
    } else if err.code == "adapter_not_implemented" {
        WorkError::Fatal("adapter_not_implemented".into())
    } else {
        WorkError::Retry(format!("upstream_error:{}", err.code))
    }
}

/// 记忆抽取连续失败后的提示记录（存 app_settings，供界面读取）。
const EXTRACT_ALERT_KEY: &str = "memory_extract_alert";

/// 记忆抽取重试耗尽：作业标为失败，同时把这批对话退回「未处理」。
/// 退回后，下一轮对话结束时只要未处理回合够数就会重新入队，这批对话不会再永久丢失。
/// 只有可重试的错误才退回；不可重试的错误（如通道类型不支持）保持原样，避免每轮都做无用重试。
pub(crate) fn fail_memory_extract_and_release_turns(db_path: &PathBuf, job: &JobRow, code: String) -> Result<(), ApiError> {
    finish_job(db_path, &job.id, "failed", job.payload.clone(), Some(code.clone()))?;
    let conn = open_conn(db_path)?;
    let released = conn.execute(
        "UPDATE turns SET extraction_job_id = NULL WHERE extraction_job_id = ? AND status = 'done'",
        params![job.id],
    )?;
    if released > 0 {
        eprintln!("warning: memory extract job {} failed after {} attempts ({}); released {} turns back to pending", job.id, job.attempts, code, released);
    }
    record_extract_failure(&conn, job, &code, released)
}

/// 把最近一次抽取失败写进 app_settings，连续失败的次数累加，供界面提示「有 N 轮对话还没整理成记忆」。
pub(crate) fn record_extract_failure(conn: &Connection, job: &JobRow, code: &str, released: usize) -> Result<(), ApiError> {
    let raw: Option<String> = conn.query_row("SELECT value FROM app_settings WHERE key=?", params![EXTRACT_ALERT_KEY], |r| r.get(0)).optional()?;
    let mut alert: Value = raw.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(|| json!({}));
    if !alert.is_object() { alert = json!({}); }
    let previous: i64 = alert.get("fail_count").and_then(Value::as_i64).unwrap_or(0);
    alert["fail_count"] = json!(previous + 1);
    alert["last_error"] = json!(code);
    alert["last_job_id"] = json!(job.id);
    alert["character_id"] = json!(job.character_id);
    alert["chat_id"] = json!(job.chat_id);
    alert["released_turns"] = json!(released as i64);
    alert["failed_at"] = json!(now_utc());
    conn.execute(
        "INSERT INTO app_settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![EXTRACT_ALERT_KEY, alert.to_string()],
    )?;
    Ok(())
}

/// 抽取成功一次后清掉失败提示。
pub(crate) fn clear_extract_failure_alert(conn: &Connection) {
    let _ = conn.execute("DELETE FROM app_settings WHERE key=?", params![EXTRACT_ALERT_KEY]);
}

/// 读取当前的抽取失败提示；没有记录时返回 None。
pub(crate) fn extract_failure_alert(conn: &Connection) -> Option<Value> {
    let raw: String = conn.query_row("SELECT value FROM app_settings WHERE key=?", params![EXTRACT_ALERT_KEY], |r| r.get(0)).optional().ok().flatten()?;
    serde_json::from_str(&raw).ok()
}

fn finish_job(db_path: &PathBuf, job_id: &str, status: &str, payload: Value, error: Option<String>) -> Result<(), ApiError> {
    let conn = open_conn(db_path)?;
    if status == "done" {
        conn.execute("UPDATE jobs SET status='done', payload_json=?, last_error=NULL, finished_at=? WHERE id=?", params![payload.to_string(), now_utc(), job_id])?;
    } else {
        conn.execute("UPDATE jobs SET status='failed', payload_json=?, last_error=?, finished_at=? WHERE id=?", params![payload.to_string(), error.unwrap_or_default(), now_utc(), job_id])?;
    }
    Ok(())
}


fn append_version(tx: &rusqlite::Transaction<'_>, mid: &str, cid: &str, row: &Value) -> Result<(), ApiError> {
    let next: i64 = tx.query_row("SELECT COALESCE(MAX(version),0)+1 FROM memory_versions WHERE memory_id=?", params![mid], |r| r.get(0))?;
    let snap = json!({
        "content": row.get("content"), "keywords": row.get("keywords"), "aliases": row.get("aliases"),
        "evidence": row.get("evidence"), "confidence": row.get("confidence"), "status": row.get("status"),
        "importance": row.get("importance"), "source_turns": row.get("source_turns"),
        "supersedes": row.get("supersedes"), "conflict": row.get("conflict"),
        "perspective": row.get("perspective"),
        "archived_at": row.get("archived_at"), "last_used_at": row.get("last_used_at")
    });
    tx.execute("INSERT INTO memory_versions(id,memory_id,character_id,version,snapshot_json,created_at) VALUES(?,?,?,?,?,?)",
        params![new_id("mv"), mid, cid, next, snap.to_string(), now_utc()])?;
    Ok(())
}

fn load_memory(tx: &rusqlite::Connection, mid: &str) -> Result<Option<Value>, ApiError> {
    let row = tx.query_row("SELECT * FROM memories WHERE id=?", params![mid], |r| {
        let k: String = r.get("keywords")?; let a: String = r.get("aliases")?; let st: String = r.get("source_turns")?;
        Ok(json!({
            "id": r.get::<_, String>("id")?, "character_id": r.get::<_, String>("character_id")?,
            "type": r.get::<_, String>("type")?, "content": r.get::<_, String>("content")?,
            "keywords": serde_json::from_str::<Value>(&k).unwrap_or_else(|_| json!([])),
            "aliases": serde_json::from_str::<Value>(&a).unwrap_or_else(|_| json!([])),
            "evidence": r.get::<_, String>("evidence")?, "confidence": r.get::<_, f64>("confidence")?,
            "status": r.get::<_, String>("status")?, "importance": r.get::<_, f64>("importance")?,
            "source_turns": serde_json::from_str::<Value>(&st).unwrap_or_else(|_| json!([])),
            "supersedes": r.get::<_, Option<String>>("supersedes")?, "conflict": r.get::<_, Option<String>>("conflict")?,
            "perspective": r.get::<_, Option<String>>("perspective")?.unwrap_or_else(|| "fact".to_string()),
            "archived_at": r.get::<_, Option<String>>("archived_at")?, "last_used_at": r.get::<_, Option<String>>("last_used_at")?
        }))
    }).optional()?;
    Ok(row)
}

fn as_str_vec(v: Option<&Value>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(arr) = v.and_then(Value::as_array) {
        for x in arr { if let Some(s) = x.as_str() { let s = s.trim(); if !s.is_empty() && !out.iter().any(|y: &String| y.eq_ignore_ascii_case(s)) { out.push(s.to_string()); } } }
    }
    out
}

fn insert_mem(tx: &rusqlite::Transaction<'_>, cid: &str, typ: &str, content: &str, keywords: &[String], aliases: &[String], evidence: &str, confidence: f64, importance: f64, turns: &[String], status: &str, perspective: &str, supersedes: Option<&str>, conflict: Option<&str>) -> Result<String, ApiError> {
    let id = new_id("mem"); let now = now_utc();
    tx.execute("INSERT INTO memories(id,character_id,type,content,keywords,aliases,evidence,confidence,status,importance,source_turns,supersedes,conflict,created_at,updated_at,perspective) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        params![id, cid, typ, content, json!(keywords).to_string(), json!(aliases).to_string(), evidence, confidence, status, importance, json!(turns).to_string(), supersedes, conflict, now, now, perspective])?;
    if let Some(row) = load_memory(tx, &id)? { append_version(tx, &id, cid, &row)?; }
    Ok(id)
}

fn parse_json_object(text: &str, required_array_key: &str) -> Option<Value> {
    let accept = |candidate: &str| -> Option<Value> {
        match serde_json::from_str::<Value>(candidate) {
            Ok(value) if value.get(required_array_key).map(Value::is_array).unwrap_or(false) => Some(value),
            _ => None,
        }
    };
    let trimmed = text.trim();
    // 1) 直接解析
    if let Some(value) = accept(trimmed) { return Some(value); }
    // 2) 剥掉 Markdown 代码围栏
    let unfenced = if trimmed.starts_with("```") {
        trimmed.split_once('\n').map(|(_, rest)| rest.trim().trim_end_matches("```").trim().to_string()).unwrap_or_default()
    } else {
        trimmed.to_string()
    };
    if let Some(value) = accept(&unfenced) { return Some(value); }
    // 3) 模型在 JSON 前后附带说明文字时，截取首个 '{' 到最后一个 '}' 再试（同 growth_api 写法）。
    for source in [trimmed, unfenced.as_str()] {
        if let (Some(start), Some(end)) = (source.find('{'), source.rfind('}')) {
            if end > start {
                if let Some(value) = accept(&source[start..=end]) { return Some(value); }
            }
        }
    }
    None
}

async fn process_memory_extract(db_path: &PathBuf, job: &JobRow) -> Result<Value, WorkError> {
    let turn_ids: Vec<String> = job.payload.get("turn_ids").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    if turn_ids.is_empty() { return Err(WorkError::Fatal("extract_no_turns".into())); }
    let (messages_json, turn_messages, turn_times, candidates, world_summary) = {
        let conn = open_conn(db_path).map_err(|_| WorkError::Fatal("internal_error".into()))?;
        let mut messages = Vec::new();
        let mut turn_messages: HashMap<String, String> = HashMap::new();
        let mut turn_times: HashMap<String, Vec<(String, String)>> = HashMap::new();
        let placeholders = vec!["?"; turn_ids.len()].join(",");
        let sql = format!("SELECT role, content, turn_id, COALESCE(created_at,'') FROM messages WHERE character_id=? AND turn_id IN ({placeholders}) ORDER BY created_at ASC, id ASC");
        let mut stmt = conn.prepare(&sql).map_err(|_| WorkError::Fatal("input_build_error".into()))?;
        let mut p: Vec<SqlValue> = vec![SqlValue::Text(job.character_id.clone())];
        p.extend(turn_ids.iter().cloned().map(SqlValue::Text));
        let rows = stmt.query_map(params_from_iter(p.iter()), |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?))).map_err(|_| WorkError::Fatal("input_build_error".into()))?;
        for row in rows.flatten() {
            let (role, content, tid, created_at) = row;
            // C7：输入给模型的消息保留完整对话，但证据库只收集角色（assistant）的发言。
            // 用户消息无论包含什么内容都不会进入 turn_messages，后续 apply 校验必然拒绝。
            let _ = collect_assistant_evidence(&mut turn_messages, &role, &content, &tid);
            let created_at_local = format_local_message_time(&created_at);
            if role == "assistant" && !created_at.trim().is_empty() {
                // 同轮可能有多个 assistant 版本：保留每条原话与其本地时间，校验时按 quote 匹配版本时间。
                turn_times.entry(tid.clone()).or_default().push((content.clone(), created_at_local.clone()));
            }
            messages.push(json!({"role": role, "content": content, "turn_id": tid, "created_at": created_at, "created_at_local": created_at_local}));
        }
        let mut candidates = Vec::new();
        if let Ok(mut cstmt) = conn.prepare("SELECT id,type,content,keywords,status,importance FROM v_memories_active WHERE character_id=? ORDER BY importance DESC, created_at DESC LIMIT 40") {
            if let Ok(crows) = cstmt.query_map(params![job.character_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, f64>(5)?))) {
                for (id, typ, content, kw, status, imp) in crows.flatten() {
                    candidates.push(json!({"id": id, "type": typ, "content": content, "keywords": serde_json::from_str::<Value>(&kw).unwrap_or_else(|_| json!([])), "status": status, "importance": imp}));
                }
            }
        }
        let mut world = String::new();
        if let Ok(mut wstmt) = conn.prepare("SELECT content FROM world_entries WHERE character_id=? AND constant=1 AND disabled=0 ORDER BY position ASC, uid ASC") {
            if let Ok(wrows) = wstmt.query_map(params![job.character_id], |r| r.get::<_, String>(0)) {
                for c in wrows.flatten() { if world.chars().count() + c.chars().count() > 1600 { break; } if !world.is_empty() { world.push('\n'); } world.push_str(&c); }
            }
        }
        (messages, turn_messages, turn_times, candidates, world)
    };
    let input = json!({"turn_ids": turn_ids, "messages": messages_json, "memory_candidates": candidates, "world_summary_readonly": world_summary});
    let mut messages = vec![
        json!({"role":"system","content":EXTRACT_SYSTEM_PROMPT}),
        json!({"role":"user","content": input.to_string()}),
    ];
    let mut parsed: Option<Value> = None;
    // 内层最多 2 次调用（重试 1 次）：第 1 轮解析失败后，第 2 轮附纠错提示让模型只输出合法 JSON。
    for round in 0..2 {
        let (body, _channel) = crate::chat::chat_completion_failover("extractor", None, |ch| {
            let mut payload = json!({"model": ch.default_model,
                "messages": messages.clone(),
                "response_format": {"type":"json_object"}, "temperature": 0.2,
                "thinking": {"type":"disabled"}, "stream": false});
            if ch.max_tokens_field == "max_completion_tokens" { payload["max_completion_tokens"] = json!(2000); } else { payload["max_tokens"] = json!(2000); }
            payload
        }).await.map_err(work_error_from_upstream)?;
        let content = body.get("choices").and_then(|c| c.get(0)).and_then(|c| c.get("message")).and_then(|m| m.get("content"));
        let text = content.and_then(crate::chat::message_content);
        if let Some(v) = text.as_deref().and_then(|t| parse_json_object(t, "ops")) {
            parsed = Some(v);
            break;
        }
        if round == 0 {
            if let Some(raw) = text.as_deref() {
                messages.push(json!({"role":"assistant","content": raw}));
            }
            messages.push(json!({"role":"user","content": EXTRACT_JSON_RETRY_HINT}));
        }
    }
    // 解析失败归为可重试：由作业层重试耗尽后走 fail_memory_extract_and_release_turns（释放回合 + 告警）；
    // 配置类错误（adapter_not_implemented、extract_no_turns、input_build_error）仍为 Fatal。
    let Some(parsed) = parsed else { return Err(WorkError::Retry("extract_parse_error".into())); };

    let mut conn = open_conn(db_path).map_err(|_| WorkError::Fatal("internal_error".into()))?;
    let applied = apply_memory_extract_ops(&mut conn, &job.character_id, job.chat_id.as_deref(), &parsed, &turn_ids, &turn_messages, &turn_times)?;
    let mut out = job.payload.clone();
    out["ops"] = applied.ops;
    out["review"] = json!(applied.review);
    out["accepted"] = json!(applied.accepted);
    out["pending"] = json!(applied.pending);
    out["rejected"] = json!(applied.rejected);
    out["memory_ids"] = json!(applied.memory_ids);
    out["profile_version"] = json!(None::<i64>);
    out["input"] = json!({"message_count": messages_json.len(), "memory_candidates": candidates.len(), "world_summary_chars": world_summary.chars().count()});
    Ok(out)
}

struct AppliedMemoryOps {
    ops: Value,
    review: Vec<Value>,
    accepted: i64,
    pending: i64,
    rejected: i64,
    memory_ids: Vec<String>,
}

fn apply_memory_extract_ops(
    conn: &mut Connection,
    character_id: &str,
    chat_id: Option<&str>,
    parsed: &Value,
    turn_ids: &[String],
    // C7：只包含角色（assistant）发言的证据库；用户消息不得作为证据。
    turn_messages: &HashMap<String, String>,
    // 每轮角色消息版本 -> (assistant 原话, 本地时间 created_at_local)，用于按 quote 匹配版本时间并推导绝对日期。
    turn_times: &HashMap<String, Vec<(String, String)>>,
) -> Result<AppliedMemoryOps, WorkError> {
    let tx = conn.transaction().map_err(|_| WorkError::Fatal("internal_error".into()))?;
    let mut review: Vec<Value> = Vec::new();
    let mut accepted = 0i64; let mut pending = 0i64; let mut rejected = 0i64;
    let mut memory_ids: Vec<String> = Vec::new();
    let ops = parsed.get("ops").and_then(Value::as_array).cloned().unwrap_or_default();
    if ops.len() > 5 {
        for (idx, _) in ops.iter().enumerate().skip(5) { rejected += 1; review.push(json!({"index": idx, "status": "rejected", "reason": "too_many_ops", "memory_id": null, "conflict": null})); }
    }
    for (index, raw) in ops.iter().take(5).enumerate() {
        let op_kind = raw.get("op").and_then(Value::as_str).unwrap_or("");
        let typ = raw.get("type").and_then(Value::as_str).unwrap_or("");
        let content = raw.get("content").and_then(Value::as_str).unwrap_or("").trim().to_string();
        let keywords = as_str_vec(raw.get("keywords"));
        let aliases = as_str_vec(raw.get("aliases"));
        let confidence = raw.get("confidence").and_then(Value::as_f64);
        let importance = raw.get("importance").and_then(Value::as_f64);
        let quote = raw.get("evidence").and_then(|e| e.get("quote")).and_then(Value::as_str).unwrap_or("").trim().to_string();
        let turn_id = raw.get("evidence").and_then(|e| e.get("turn_id")).and_then(Value::as_str).unwrap_or("").to_string();
        let reject = |reason: &str, review: &mut Vec<Value>, rejected: &mut i64| {
            *rejected += 1;
            review.push(json!({"index": index, "status": "rejected", "reason": reason, "memory_id": null, "conflict": null}));
        };
        if !["add","merge","supersede"].contains(&op_kind) { reject("invalid_op_kind", &mut review, &mut rejected); continue; }
        if !["self","cognition","experience","resonance"].contains(&typ) { reject("invalid_memory_type", &mut review, &mut rejected); continue; }
        // perspective：缺省/空串按 fact；显式值仅允许 fact/belief/hearsay，其余整条拒绝。
        // merge 用 perspective_explicit 判断“是否显式更新”，缺省时保留旧值。
        let perspective_explicit: Option<&str> = match raw.get("perspective") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => {
                if s.trim().is_empty() { None }
                else if matches!(s.as_str(), "fact" | "belief" | "hearsay") { Some(s.as_str()) }
                else { reject("invalid_perspective", &mut review, &mut rejected); continue; }
            }
            Some(_) => { reject("invalid_perspective", &mut review, &mut rejected); continue; }
        };
        let perspective = perspective_explicit.unwrap_or("fact");
        if content.is_empty() || content.chars().count() > 4000 { reject("invalid_content", &mut review, &mut rejected); continue; }
        let generic = load_generic_words();
        if keywords.len() < 2 || keywords.len() > 6 || keywords.iter().any(|k| generic.contains(&k.to_lowercase())) { reject("generic_keyword", &mut review, &mut rejected); continue; }
        if aliases.len() > 8 { reject("invalid_aliases", &mut review, &mut rejected); continue; }
        let (Some(conf), Some(imp)) = (confidence, importance) else { reject("invalid_confidence", &mut review, &mut rejected); continue; };
        if !(0.0..=1.0).contains(&conf) || !(0.0..=1.0).contains(&imp) { reject("invalid_confidence", &mut review, &mut rejected); continue; }
        if !turn_ids.contains(&turn_id) { reject("turn_id_not_in_batch", &mut review, &mut rejected); continue; }
        let Some(original) = turn_messages.get(&turn_id) else { reject("turn_id_not_in_batch", &mut review, &mut rejected); continue; };
        if quote.is_empty() || !original.contains(&quote) { reject("evidence_not_grounded", &mut review, &mut rejected); continue; }
        // 同轮多个 assistant 版本：优先找包含 quote 的版本时间，找不到才回退该轮最后一条。
        let turn_time = turn_times.get(&turn_id).and_then(|versions| {
            versions.iter().find(|(text, _)| text.contains(&quote)).map(|(_, t)| t.as_str())
                .or_else(|| versions.last().map(|(_, t)| t.as_str()))
        });
        if !content_literals_grounded(&content, &quote, original, turn_time) {
            reject("literal_not_grounded", &mut review, &mut rejected); continue;
        }
        if conf < 0.5 {
            pending += 1;
            review.push(json!({"index": index, "status": "pending", "reason": "low_confidence", "op": raw, "memory_id": null, "conflict": null}));
            continue;
        }
        let target_id = raw.get("target_id").and_then(Value::as_str);
        if (op_kind == "merge" || op_kind == "supersede") && target_id.map(|s| s.is_empty()).unwrap_or(true) { reject("target_id_required", &mut review, &mut rejected); continue; }
        let target = if let Some(tid) = target_id {
            match load_memory(&tx, tid) {
                Ok(Some(m)) if m["character_id"].as_str() == Some(character_id) && m["status"].as_str() != Some("deprecated") => Some(m),
                _ => { reject("target_not_found", &mut review, &mut rejected); continue; }
            }
        } else { None };
        let result: Result<(String, Option<String>), ApiError> = (|| {
            if op_kind == "merge" {
                let target = target.unwrap();
                if target["status"] == "locked" { return Err(ApiError::new(StatusCode::CONFLICT, "target_locked", "target locked")); }
                if target["type"].as_str() != Some(typ) { return Err(ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "type_mismatch", "type mismatch")); }
                let mut new_kw = as_str_vec(target.get("keywords")); for k in &keywords { if !new_kw.iter().any(|x| x.eq_ignore_ascii_case(k)) && new_kw.len() < 8 { new_kw.push(k.clone()); } }
                let mut new_al = as_str_vec(target.get("aliases")); for a in &aliases { if !new_al.iter().any(|x| x.eq_ignore_ascii_case(a)) && new_al.len() < 8 { new_al.push(a.clone()); } }
                let mut turns = as_str_vec(target.get("source_turns")); if !turns.contains(&turn_id) { turns.push(turn_id.clone()); }
                let old_conf = target["confidence"].as_f64().unwrap_or(0.5);
                let old_turns_vec = as_str_vec(target.get("source_turns"));
                let n_old = old_turns_vec.iter().collect::<HashSet<_>>().len();
                let n_new = if old_turns_vec.contains(&turn_id) { 0.0 } else { 1.0 };
                let denom = n_old as f64 + n_new;
                let new_conf = (if denom > 0.0 { (old_conf * n_old as f64 + conf * n_new) / denom } else { old_conf })
                    .max(if matches!(target["status"].as_str(), Some("observed"|"locked")) { 0.8 } else { 0.0 });
                let mut status = target["status"].as_str().unwrap_or("inferred").to_string();
                // 记忆层 merge：一条 inferred 记忆被合并进另一轮证据后，可按“跨多轮证据”分支升级 observed。
                // 这与人格条目稳定门槛相互独立：人格条目在 merge_persona_items 里仍须由 evidence_is_stable
                // 独立满足「≥2 条不同有效记忆且跨 ≥2 轮」，单条 observed 记忆即使有 2 轮也不能让人格条目变 observed。
                if status == "inferred" && turns.iter().collect::<HashSet<_>>().len() >= 2 && new_conf >= 0.8 { status = "observed".into(); }
                let importance_new = target["importance"].as_f64().unwrap_or(0.5).max(imp);
                let old_evidence = target["evidence"].as_str().unwrap_or("");
                let evidence = if old_evidence.trim().is_empty() { quote.clone() } else { format!("{old_evidence}\n{quote}") };
                let evidence: String = evidence.chars().take(2000).collect();
                let old_perspective = target.get("perspective").and_then(Value::as_str).unwrap_or("fact");
                let new_perspective = perspective_explicit.unwrap_or(old_perspective);
                tx.execute("UPDATE memories SET keywords=?, aliases=?, source_turns=?, confidence=?, importance=?, evidence=?, status=?, perspective=?, updated_at=?, archived_at=NULL WHERE id=?",
                    params![json!(new_kw).to_string(), json!(new_al).to_string(), json!(turns).to_string(), new_conf, importance_new, evidence, status, new_perspective, now_utc(), target["id"].as_str().unwrap_or("")])?;
                let id = target["id"].as_str().unwrap_or("").to_string();
                if let Some(row) = load_memory(&tx, &id)? { append_version(&tx, &id, character_id, &row)?; }
                Ok((id, target.get("conflict").and_then(Value::as_str).map(str::to_string)))
            } else if op_kind == "supersede" {
                let target = target.unwrap();
                if target["status"] == "locked" { return Err(ApiError::new(StatusCode::CONFLICT, "target_locked", "target locked")); }
                let conflict = target.get("conflict").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| new_id("cfl"));
                let nid = insert_mem(&tx, character_id, typ, &content, &keywords, &aliases, &quote, conf, imp, &[turn_id.clone()], "inferred", perspective, target_id, Some(&conflict))?;
                tx.execute("UPDATE memories SET status='deprecated', conflict=?, updated_at=? WHERE id=?", params![conflict, now_utc(), target_id.unwrap_or("")])?;
                if let Some(old) = load_memory(&tx, target_id.unwrap_or(""))? { append_version(&tx, target_id.unwrap_or(""), character_id, &old)?; }
                Ok((nid, Some(conflict)))
            } else {
                let conflict = if raw.get("conflict").and_then(Value::as_bool).unwrap_or(false) { Some(new_id("cfl")) } else { None };
                let nid = insert_mem(&tx, character_id, typ, &content, &keywords, &aliases, &quote, conf, imp, &[turn_id.clone()], "inferred", perspective, None, conflict.as_deref())?;
                Ok((nid, conflict))
            }
        })();
        match result {
            Ok((mid, conflict)) => { accepted += 1; memory_ids.push(mid.clone()); review.push(json!({"index": index, "status": "applied", "memory_id": mid, "conflict": conflict, "reason": null})); }
            Err(e) => { rejected += 1; review.push(json!({"index": index, "status": "rejected", "reason": e.code, "memory_id": null, "conflict": null})); }
        }
    }
    if accepted > 0 && !memory_ids.is_empty() {
        enqueue_persona_aggregate_tx(
            &tx, character_id, chat_id, &memory_ids, Utc::now(),
            persona_aggregate_window_s(), persona_aggregate_min_evidence(),
        ).map_err(|_| WorkError::Fatal("persona_enqueue_error".into()))?;
    }
    tx.commit().map_err(|_| WorkError::Fatal("merge_write_error".into()))?;
    Ok(AppliedMemoryOps { ops: json!(ops), review, accepted, pending, rejected, memory_ids })
}

/// 人格稳定门槛与冲突评分常量（公开给 crate 内测试和重建路径引用）。
pub(crate) const PERSONA_MIN_EVIDENCE_MEMORIES: usize = 2;
pub(crate) const PERSONA_MIN_EVIDENCE_TURNS: usize = 2;
pub(crate) const PERSONA_SCORE_W_EVIDENCE: f64 = 0.35;
pub(crate) const PERSONA_SCORE_W_SPAN: f64 = 0.20;
pub(crate) const PERSONA_SCORE_W_STABILITY: f64 = 0.25;
pub(crate) const PERSONA_SCORE_W_CONFIDENCE: f64 = 0.20;
pub(crate) const PERSONA_CONFLICT_REPLACE_MARGIN: f64 = 0.05;
pub(crate) const PERSONA_EVIDENCE_COUNT_CAP: usize = 4;
pub(crate) const PERSONA_EVIDENCE_SPAN_DAYS_CAP: f64 = 30.0;
const PERSONA_SCORE_EPSILON: f64 = 1e-9;

#[derive(Clone, Debug)]
pub(crate) struct EvidenceMeta {
    pub status: String,
    pub created_at: String,
    pub source_turns: Vec<String>,
}

fn dedup_strings_preserve(values: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for value in values {
        let value = value.trim();
        if !value.is_empty() && !out.iter().any(|x| x == value) {
            out.push(value.to_string());
        }
    }
    out
}

fn parse_string_array(raw: &str) -> Vec<String> {
    serde_json::from_str::<Value>(raw).ok()
        .and_then(|v| v.as_array().cloned())
        .map(|a| a.iter().filter_map(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default()
}

/// 记忆视角权重（与旧 Python aggregator.py 对齐）：事实最高，角色推测次之，听说转述最低；
/// 未知或缺失按 1.0（保持旧库默认 fact 行为）。
pub(crate) fn persona_perspective_weight(perspective: Option<&str>) -> f64 {
    match perspective {
        Some("fact") => 1.0,
        Some("belief") => 0.85,
        Some("hearsay") => 0.6,
        _ => 1.0,
    }
}

/// 在 merge 之前把每条 accepted 提案的 confidence 乘以其证据记忆的平均视角权重。
/// 权重只在 0..1 内折算并保留 3 位小数；空证据或查不到视角时保持原值。
pub(crate) fn apply_persona_perspective_weights(accepted: &mut [Value], memories: &[Value]) {
    if accepted.is_empty() { return; }
    let mut weights: HashMap<&str, f64> = HashMap::new();
    for memory in memories {
        if let Some(id) = memory.get("id").and_then(Value::as_str) {
            weights.insert(id, persona_perspective_weight(memory.get("perspective").and_then(Value::as_str)));
        }
    }
    for proposal in accepted.iter_mut() {
        let ids = as_str_vec(proposal.get("evidence_ids"));
        if ids.is_empty() { continue; }
        let mut sum = 0.0f64;
        let mut count = 0usize;
        for id in &ids {
            if let Some(weight) = weights.get(id.as_str()) {
                sum += *weight;
                count += 1;
            }
        }
        if count == 0 { continue; }
        let factor = (sum / count as f64).clamp(0.0, 1.0);
        let base = proposal.get("confidence").and_then(Value::as_f64).unwrap_or(0.5);
        let weighted = ((base * factor).clamp(0.0, 1.0) * 1000.0).round() / 1000.0;
        proposal["confidence"] = json!(weighted);
    }
}

/// 读取证据记忆状态、创建时间和对话轮次；不存在或不属于该角色的记忆不进入结果。
pub(crate) fn load_evidence_metas(conn: &Connection, character_id: &str, ids: &[String]) -> HashMap<String, EvidenceMeta> {
    let mut out = HashMap::new();
    let mut seen: HashSet<String> = HashSet::new();
    for raw in ids {
        let id = raw.trim();
        if id.is_empty() || !seen.insert(id.to_string()) { continue; }
        let row: Option<(String, String, String)> = conn.query_row(
            "SELECT status, created_at, source_turns FROM memories WHERE id=? AND character_id=?",
            params![id, character_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).optional().ok().flatten();
        if let Some((status, created_at, turns_raw)) = row {
            out.insert(id.to_string(), EvidenceMeta {
                status,
                created_at,
                source_turns: parse_string_array(&turns_raw),
            });
        }
    }
    out
}

#[derive(Default)]
struct EvidenceStats {
    distinct_memories: usize,
    turns: Vec<String>,
    stability_sum: f64,
    time_span_days: f64,
}

/// 有效证据：记忆存在且未 deprecated；轮次来自 memories.source_turns 去重；
/// 时间跨度取证据记忆 created_at 的最大最小差；来源稳定性按 locked=1.0、observed=0.8、inferred=0.5 加权。
fn evidence_stats(ids: &[String], metas: &HashMap<String, EvidenceMeta>) -> EvidenceStats {
    let mut stats = EvidenceStats::default();
    let mut seen_mems: HashSet<String> = HashSet::new();
    let mut seen_turns: HashSet<String> = HashSet::new();
    let mut min_ms: Option<i64> = None;
    let mut max_ms: Option<i64> = None;
    for raw in ids {
        let id = raw.trim();
        if id.is_empty() || !seen_mems.insert(id.to_string()) { continue; }
        let Some(meta) = metas.get(id) else { continue; };
        let stability_weight = match meta.status.as_str() {
            "locked" => 1.0,
            "observed" => 0.8,
            "inferred" => 0.5,
            _ => continue,
        };
        stats.distinct_memories += 1;
        stats.stability_sum += stability_weight;
        for turn in &meta.source_turns {
            let turn = turn.trim();
            if !turn.is_empty() && seen_turns.insert(turn.to_string()) {
                stats.turns.push(turn.to_string());
            }
        }
        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(&meta.created_at) {
            let ms = dt.timestamp_millis();
            min_ms = Some(min_ms.map(|v| v.min(ms)).unwrap_or(ms));
            max_ms = Some(max_ms.map(|v| v.max(ms)).unwrap_or(ms));
        }
    }
    if let (Some(min), Some(max)) = (min_ms, max_ms) {
        stats.time_span_days = ((max - min).max(0) as f64) / 86_400_000.0;
    }
    stats
}

/// 至少 2 条不同有效记忆且来自至少 2 个不同对话轮次，才够升级 observed。
pub(crate) fn evidence_is_stable(ids: &[String], metas: &HashMap<String, EvidenceMeta>) -> bool {
    let stats = evidence_stats(ids, metas);
    stats.distinct_memories >= PERSONA_MIN_EVIDENCE_MEMORIES
        && stats.turns.len() >= PERSONA_MIN_EVIDENCE_TURNS
}

/// 确定评分公式（0..1）：
/// score = 0.35 * min(证据记忆数,4)/4 + 0.20 * min(时间跨度天数/30,1)
///       + 0.25 * 有效证据状态稳定性均值 + 0.20 * 候选置信度。
fn persona_item_score(item: &Value, metas: &HashMap<String, EvidenceMeta>) -> f64 {
    let ids = as_str_vec(item.get("evidence_ids"));
    let stats = evidence_stats(&ids, metas);
    let evidence_term = (stats.distinct_memories.min(PERSONA_EVIDENCE_COUNT_CAP) as f64)
        / (PERSONA_EVIDENCE_COUNT_CAP as f64);
    let span_term = (stats.time_span_days / PERSONA_EVIDENCE_SPAN_DAYS_CAP).clamp(0.0, 1.0);
    let stability_term = if stats.distinct_memories > 0 {
        (stats.stability_sum / stats.distinct_memories as f64).clamp(0.0, 1.0)
    } else { 0.0 };
    let confidence_term = item.get("confidence").and_then(Value::as_f64).unwrap_or(0.5).clamp(0.0, 1.0);
    (PERSONA_SCORE_W_EVIDENCE * evidence_term
        + PERSONA_SCORE_W_SPAN * span_term
        + PERSONA_SCORE_W_STABILITY * stability_term
        + PERSONA_SCORE_W_CONFIDENCE * confidence_term).clamp(0.0, 1.0)
}

fn score_leads(new_score: f64, old_score: f64) -> bool {
    new_score - old_score + PERSONA_SCORE_EPSILON >= PERSONA_CONFLICT_REPLACE_MARGIN
}

fn write_profile(tx: &rusqlite::Transaction<'_>, cid: &str, items: &[Value]) -> Result<i64, ApiError> {
    crate::compat::write_persona_profile(tx, cid, items)
}

fn load_latest_persona_items(conn: &Connection, cid: &str) -> Result<(Vec<Value>, i64), ApiError> {
    let mut current = Vec::new();
    let mut cur_ver = 0i64;
    if let Ok((pid, ver)) = conn.query_row(
        "SELECT id,version FROM persona_profiles WHERE character_id=? ORDER BY version DESC LIMIT 1",
        params![cid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))) {
        cur_ver = ver;
        if let Ok(mut stmt) = conn.prepare(
            "SELECT field,value,value_normalized,status,confidence,evidence_ids,origin FROM persona_items WHERE profile_id=?") {
            if let Ok(rows) = stmt.query_map(params![pid], |r| Ok((
                r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?,
                r.get::<_, String>(3)?, r.get::<_, f64>(4)?, r.get::<_, String>(5)?, r.get::<_, String>(6)?))) {
                for (field, value, norm, status, conf, ev, origin) in rows.flatten() {
                    current.push(json!({"field": field, "value": value, "value_normalized": norm,
                        "status": status, "confidence": conf,
                        "evidence_ids": serde_json::from_str::<Value>(&ev).unwrap_or_else(|_| json!([])),
                        "origin": origin}));
                }
            }
        }
    }
    Ok((current, cur_ver))
}

fn persona_stage_snapshot(conn: &Connection, cid: &str) -> Result<(bool, usize), WorkError> {
    let (seed_json, train_stage): (String, String) =
        conn.query_row("SELECT seed_json, training_stage FROM characters WHERE id=?",
            params![cid], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|_| WorkError::Fatal("character_not_found".into()))?;
    let uses = !seed_json.trim().is_empty() && seed_json.trim() != "{}" && seed_json.trim() != "null";
    let train_stages = ["未服", "试探", "松动", "依从", "习惯", "自发"];
    let stage = train_stages.iter().position(|s| *s == train_stage).unwrap_or(0);
    Ok((uses, stage))
}

struct PersonaMergeOutcome {
    items: Vec<Value>,
    rejected: Vec<Value>,
    verdicts: Vec<Value>,
}

fn person_status_rank(status: &str) -> i32 {
    match status { "deprecated" => 0, "inferred" => 1, "observed" => 2, "locked" => 3, _ => 0 }
}

fn evidence_status_for_item(ids: &[String], metas: &HashMap<String, EvidenceMeta>, locked: bool) -> &'static str {
    if locked { "locked" } else if evidence_is_stable(ids, metas) { "observed" } else { "inferred" }
}

/// 按有效 norm 判断某字段是否已有等价条目（兼容旧库 stored norm 与统一 norm 不一致）。
fn persona_key_exists(items: &[Value], field: &str, norm: &str) -> bool {
    items.iter().any(|i| i["field"].as_str() == Some(field) && effective_persona_norm(i) == norm)
}

/// 人格聚合变更比较签名：norm 一律取有效 norm，避免旧库等价写法被误判为新增/删除。
fn persona_items_signature(items: &[Value]) -> Vec<String> {
    let mut v: Vec<String> = items.iter().map(|i| format!("{}|{}|{}|{}|{:.6}|{}",
        i["field"].as_str().unwrap_or(""),
        effective_persona_norm(i),
        i["value"].as_str().unwrap_or(""),
        i["status"].as_str().unwrap_or(""),
        i["confidence"].as_f64().unwrap_or(0.0),
        i.get("evidence_ids").cloned().unwrap_or_else(|| json!([])))).collect();
    v.sort();
    v
}

fn merge_persona_items(current_items: &[Value], accepted: &[Value], metas: &HashMap<String, EvidenceMeta>) -> PersonaMergeOutcome {
    let mut merged = current_items.to_vec();
    for item in &mut merged {
        // locked 条目的 value/value_normalized/status/confidence/evidence_ids 全部保持不变，不参与任何规范化改写。
        if item["status"].as_str() == Some("locked") { continue; }
        if !item.get("evidence_ids").map(Value::is_array).unwrap_or(false) { item["evidence_ids"] = json!([]); }
        // 非 locked 旧行一律刷新为有效 norm（兼容旧库仅空白折叠+小写的 stored norm）。
        let eff = effective_persona_norm(item);
        if !eff.is_empty() { item["value_normalized"] = json!(eff); }
    }
    let mut rejected: Vec<Value> = Vec::new();
    let mut verdicts: Vec<Value> = Vec::new();
    for proposal in accepted {
        let field = proposal["field"].as_str().unwrap_or("").to_string();
        let value = proposal["value"].as_str().unwrap_or("").to_string();
        // 提案也按 value 统一重算有效 norm，不信任调用方可能残留的旧 stored norm。
        let norm = effective_persona_norm(proposal);
        let proposal_ev = as_str_vec(proposal.get("evidence_ids"));
        let proposal_conf = proposal.get("confidence").and_then(Value::as_f64).unwrap_or(0.5);

        // 该字段存在 locked 锚点时：收集全部 locked 项；任一 locked 同值即原样通过
        // （不追加证据、不提置信度、不改状态、不改写 locked）；全部异值才拒绝替代。
        // locked 行只读：按 value 重算有效 norm 比较，不改其 stored value_normalized。
        let locked_values: Vec<String> = merged.iter()
            .filter(|i| i["field"].as_str() == Some(field.as_str()) && i["status"].as_str() == Some("locked"))
            .map(effective_persona_norm)
            .collect();
        if !locked_values.is_empty() {
            if locked_values.iter().any(|v| v == &norm) {
                // 存在同值 locked：原样通过，locked 条目保持不变。
            } else {
                let score = persona_item_score(proposal, metas);
                rejected.push(json!({"field": field, "value": value, "value_normalized": norm, "reason": "locked_conflict", "score": score}));
                if let Some(mid) = proposal_ev.first() {
                    verdicts.push(json!({"memory_id": mid, "field": field, "value_normalized": norm, "reason": "locked_conflict"}));
                }
            }
            continue;
        }

        // 同值证据合并去重（按有效 norm 命中；旧库 "慎重" 与 "谨慎" 等视为同值）。
        if let Some(pos) = merged.iter().position(|i| {
            i["field"].as_str() == Some(field.as_str()) && effective_persona_norm(i) == norm
        }) {
            let mut ev = as_str_vec(merged[pos].get("evidence_ids"));
            for m in &proposal_ev { if !ev.contains(m) { ev.push(m.clone()); } }
            let status = evidence_status_for_item(&ev, metas, false);
            merged[pos]["evidence_ids"] = json!(ev);
            merged[pos]["confidence"] = json!(merged[pos].get("confidence").and_then(Value::as_f64).unwrap_or(0.5).max(proposal_conf));
            merged[pos]["status"] = json!(status);
            if merged[pos]["status"].as_str() != Some("locked") { merged[pos]["value_normalized"] = json!(norm); }
            continue;
        }

        let active_positions: Vec<usize> = merged.iter().enumerate().filter(|(_, i)| {
            i["field"].as_str() == Some(field.as_str()) && i["status"].as_str() != Some("deprecated")
        }).map(|(idx, _)| idx).collect();
        let new_score = persona_item_score(proposal, metas);
        if let Some(best_idx) = active_positions.iter().copied().max_by(|a, b| {
            let sa = persona_item_score(&merged[*a], metas);
            let sb = persona_item_score(&merged[*b], metas);
            sa.partial_cmp(&sb).unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| effective_persona_norm(&merged[*a]).cmp(&effective_persona_norm(&merged[*b])))
        }) {
            let old_score = persona_item_score(&merged[best_idx], metas);
            if score_leads(new_score, old_score) {
                // 明显领先才替换：旧值全部标记 deprecated，新值按证据门槛定状态。
                for idx in active_positions {
                    if merged[idx]["status"].as_str() != Some("locked") { merged[idx]["status"] = json!("deprecated"); }
                }
                let mut new_item = proposal.clone();
                if !new_item.get("origin").map(Value::is_string).unwrap_or(false) { new_item["origin"] = json!("observed"); }
                new_item["value_normalized"] = json!(norm);
                new_item["evidence_ids"] = json!(proposal_ev);
                new_item["status"] = json!(evidence_status_for_item(&proposal_ev, metas, false));
                merged.push(new_item);
                let reason = format!("conflict_superseded:new_score={new_score:.4},old_score={old_score:.4},margin={PERSONA_CONFLICT_REPLACE_MARGIN:.2}");
                if let Some(mid) = proposal_ev.first() {
                    verdicts.push(json!({"memory_id": mid, "field": field, "value_normalized": norm, "reason": reason}));
                }
            } else {
                let detail = format!("conflict_not_dominant:new_score={new_score:.4},old_score={old_score:.4},margin={PERSONA_CONFLICT_REPLACE_MARGIN:.2}");
                rejected.push(json!({"field": field, "value": value, "value_normalized": norm, "reason": "conflict_not_dominant",
                    "detail": detail, "score": new_score, "competing_value": merged[best_idx]["value"], "competing_score": old_score}));
                if let Some(mid) = proposal_ev.first() {
                    verdicts.push(json!({"memory_id": mid, "field": field, "value_normalized": norm, "reason": detail}));
                }
            }
            continue;
        }

        // 该字段尚无可比较旧值：作为新候选加入。
        let mut new_item = proposal.clone();
        if !new_item.get("origin").map(Value::is_string).unwrap_or(false) { new_item["origin"] = json!("observed"); }
        new_item["value_normalized"] = json!(norm);
        new_item["evidence_ids"] = json!(proposal_ev);
        new_item["status"] = json!(evidence_status_for_item(&proposal_ev, metas, false));
        merged.push(new_item);
    }

    let mut deduped: Vec<Value> = Vec::new();
    for item in merged {
        let f = item["field"].as_str().unwrap_or("").to_string();
        let n = effective_persona_norm(&item);
        if let Some(existing) = deduped.iter_mut().find(|i| i["field"].as_str() == Some(f.as_str()) && effective_persona_norm(*i) == n) {
            let existing_locked = existing["status"].as_str() == Some("locked");
            let item_locked = item["status"].as_str() == Some("locked");
            if existing_locked {
                // locked 条目完全保持原样，不把重复的非 locked 条目的证据/置信度/状态合并进来。
                continue;
            }
            if item_locked {
                // 后出现的 locked 条目优先，以 locked 原样替换重复的非 locked 条目。
                *existing = item;
                continue;
            }
            let mut ev = as_str_vec(existing.get("evidence_ids")); for m in as_str_vec(item.get("evidence_ids")) { if !ev.contains(&m) { ev.push(m); } }
            existing["evidence_ids"] = json!(ev);
            existing["confidence"] = json!(existing.get("confidence").and_then(Value::as_f64).unwrap_or(0.5).max(item.get("confidence").and_then(Value::as_f64).unwrap_or(0.5)));
            if person_status_rank(item["status"].as_str().unwrap_or("")) > person_status_rank(existing["status"].as_str().unwrap_or("")) {
                existing["status"] = item["status"].clone();
            }
            if !n.is_empty() { existing["value_normalized"] = json!(n); }
        } else { deduped.push(item); }
    }
    let mut by_field: HashMap<String, Vec<Value>> = HashMap::new();
    for item in deduped.drain(..) { let f = item["field"].as_str().unwrap_or("").to_string(); by_field.entry(f).or_default().push(item); }
    let mut field_names: Vec<String> = by_field.keys().cloned().collect();
    field_names.sort();
    let mut deduped: Vec<Value> = Vec::new();
    for f in field_names {
        let mut group = by_field.remove(&f).unwrap_or_default();
        if group.len() > 12 {
            group.sort_by(|a, b| {
                let ra = (person_status_rank(a["status"].as_str().unwrap_or("")), a.get("evidence_ids").and_then(Value::as_array).map(|x| x.len()).unwrap_or(0), a["confidence"].as_f64().unwrap_or(0.0));
                let rb = (person_status_rank(b["status"].as_str().unwrap_or("")), b.get("evidence_ids").and_then(Value::as_array).map(|x| x.len()).unwrap_or(0), b["confidence"].as_f64().unwrap_or(0.0));
                rb.partial_cmp(&ra).unwrap_or(std::cmp::Ordering::Equal)
            });
            group.truncate(12);
        }
        deduped.extend(group);
    }
    PersonaMergeOutcome { items: deduped, rejected, verdicts }
}

fn record_persona_verdict(tx: &rusqlite::Transaction<'_>, cid: &str, verdict: &Value) -> Result<(), ApiError> {
    let memory_id = verdict.get("memory_id").and_then(Value::as_str).unwrap_or("");
    if memory_id.is_empty() { return Ok(()); }
    tx.execute(
        "INSERT INTO persona_verdicts(id,character_id,memory_id,field,value_normalized,reason,created_at) VALUES(?,?,?,?,?,?,?) \
         ON CONFLICT(character_id, memory_id, field, value_normalized) DO UPDATE SET reason=excluded.reason, created_at=excluded.created_at",
        params![new_id("pdv"), cid, memory_id, verdict.get("field").and_then(Value::as_str).unwrap_or(""),
            verdict.get("value_normalized").and_then(Value::as_str).unwrap_or(""),
            verdict.get("reason").and_then(Value::as_str).unwrap_or(""), now_utc()],
    )?;
    Ok(())
}

/// 人格裁决记录属于审计辅助信息，采用 best-effort：单条写入失败只记警告，
/// 不能因为裁决表不可写/缺表而让已经算好的人格聚合 profile 事务整体回滚。
fn record_persona_verdicts_best_effort(tx: &rusqlite::Transaction<'_>, cid: &str, verdicts: &[Value]) {
    for verdict in verdicts {
        if let Err(err) = record_persona_verdict(tx, cid, verdict) {
            eprintln!("warning: persona verdict write skipped ({}): {}", err.code, err.message);
        }
    }
}

fn rfc3339_ms(text: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(text).ok().map(|d| d.timestamp_millis())
}

/// 判断一条 profile_json.changes 记录是否改变了字段取值（新增/替代/移除/值更新）。
/// 同值证据合并产生的 updated（old_value == new_value）与 status_changed 不算取值变化。
fn change_is_value_change(change: &Value) -> bool {
    let kind = change.get("kind").and_then(Value::as_str).unwrap_or("");
    match kind {
        "added" | "superseded" | "deprecated" | "updated" => {
            change.get("old_value").cloned().unwrap_or(Value::Null)
                != change.get("new_value").cloned().unwrap_or(Value::Null)
        }
        _ => false,
    }
}

/// 旧库 profile_json 缺 write_kind 时，识别 initial/reset/rebuild/rollback 等非聚合写入：
/// 这些记录带固定 reason 前缀或 rebuilt/rolled_back 汇总项，不能当作字段冷却的历史变化。
fn legacy_profile_is_non_aggregate(changes: &[Value]) -> bool {
    changes.iter().any(|change| {
        let kind = change.get("kind").and_then(Value::as_str).unwrap_or("");
        let reason = change.get("reason").and_then(Value::as_str).unwrap_or("");
        matches!(kind, "rebuilt" | "rolled_back")
            || reason == "initial_profile"
            || reason.starts_with("reset_")
            || reason.starts_with("rebuild_")
            || reason.starts_with("rollback_")
    })
}

/// 计算仍处于取值冷却期内的字段 -> 该字段最近一次真实取值变化时间(ms)。
/// 变化时间以承载该 changes 的 persona_profiles.created_at 为准（真实写入时间）；
/// 新版本只认 write_kind=="aggregate"（真实聚合变化）；
/// 旧库缺失 write_kind 时，排除 initial/reset/rebuild/rollback 标记后的非初始/重置/重建/回滚 changes
/// 仍视作候选历史冷却；没有任何 changes 记录时不冷却。cooldown_s<=0 表示关闭冷却。
fn persona_field_cooldowns(conn: &Connection, cid: &str, now_ms: i64, cooldown_s: f64) -> Result<HashMap<String, i64>, ApiError> {
    let mut out: HashMap<String, i64> = HashMap::new();
    if cooldown_s <= 0.0 { return Ok(out); }
    let cooldown_ms = (cooldown_s * 1000.0).round() as i64;
    if cooldown_ms <= 0 { return Ok(out); }
    let mut latest: HashMap<String, i64> = HashMap::new();
    let mut stmt = conn.prepare("SELECT created_at, profile_json FROM persona_profiles WHERE character_id=? ORDER BY version DESC")?;
    let rows = stmt.query_map(params![cid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    for (created_at, profile_json) in rows {
        let Some(created_ms) = rfc3339_ms(&created_at) else { continue; };
        let Ok(parsed) = serde_json::from_str::<Value>(&profile_json) else { continue; };
        let Some(changes) = parsed.get("changes").and_then(Value::as_array) else { continue; };
        match parsed.get("write_kind").and_then(Value::as_str) {
            Some("aggregate") => {}
            Some(_) => continue,
            None if legacy_profile_is_non_aggregate(changes) => continue,
            None => {}
        }
        for change in changes {
            let field = change.get("field").and_then(Value::as_str).unwrap_or("");
            if field.is_empty() || field == "*" || !change_is_value_change(change) { continue; }
            let entry = latest.entry(field.to_string()).or_insert(created_ms);
            if created_ms > *entry { *entry = created_ms; }
        }
    }
    for (field, last_ms) in latest {
        // 变化时间晚于 now（时钟异常）也按冷却中处理，避免被绕过。
        if now_ms - last_ms < cooldown_ms { out.insert(field, last_ms); }
    }
    Ok(out)
}

/// 当前 profile 中是否已有同字段、同有效 norm 的活跃（非 deprecated）条目。
fn persona_active_key_exists(items: &[Value], field: &str, norm: &str) -> bool {
    items.iter().any(|i| i["field"].as_str() == Some(field)
        && i["status"].as_str() != Some("deprecated")
        && effective_persona_norm(i) == norm)
}

/// 字段冷却预筛：冷却期内的字段只放行同值证据合并，以及存在 locked 锚点时的冲突提案
/// （交给 merge_persona_items 按 locked_conflict 拒绝，locked 条目保持不动）；
/// 其余会改变取值的提案（新增/替代/重新激活）以 field_cooldown 拒绝并写入裁决审计。
fn filter_persona_proposals_for_cooldown(
    current_items: &[Value],
    accepted: Vec<Value>,
    cooldown_fields: &HashMap<String, i64>,
) -> (Vec<Value>, Vec<Value>, Vec<Value>) {
    let mut allowed = Vec::new();
    let mut rejected = Vec::new();
    let mut verdicts = Vec::new();
    for proposal in accepted {
        let field = proposal["field"].as_str().unwrap_or("").to_string();
        if !cooldown_fields.contains_key(&field) { allowed.push(proposal); continue; }
        let norm = effective_persona_norm(&proposal);
        if persona_active_key_exists(current_items, &field, &norm) { allowed.push(proposal); continue; }
        let has_locked = current_items.iter().any(|i| i["field"].as_str() == Some(field.as_str()) && i["status"].as_str() == Some("locked"));
        if has_locked { allowed.push(proposal); continue; }
        let last_ms = cooldown_fields.get(&field).copied().unwrap_or(0);
        let proposal_ev = as_str_vec(proposal.get("evidence_ids"));
        rejected.push(json!({
            "field": field, "value": proposal["value"], "value_normalized": norm,
            "reason": "field_cooldown", "last_value_change_at_ms": last_ms,
        }));
        if let Some(mid) = proposal_ev.first() {
            verdicts.push(json!({"memory_id": mid, "field": field, "value_normalized": norm, "reason": "rejected/field_cooldown"}));
        }
    }
    (allowed, rejected, verdicts)
}

struct PersonaApplyOutcome {
    items: Vec<Value>,
    rejected: Vec<Value>,
    cooldown_blocked: usize,
    changed: bool,
    version: i64,
}

/// 同步、可测试的人格聚合应用：字段冷却预筛 -> merge_persona_items -> 裁决审计 -> 有变化才写新 profile 版本。
/// now/cooldown_s 显式传入，测试不需要真实等待；不自行提交事务，由调用方控制。
fn apply_persona_proposals_tx(
    tx: &rusqlite::Transaction<'_>,
    cid: &str,
    current_items: &[Value],
    current_version: i64,
    accepted: &[Value],
    metas: &HashMap<String, EvidenceMeta>,
    now: DateTime<Utc>,
    cooldown_s: f64,
) -> Result<PersonaApplyOutcome, ApiError> {
    let cooldowns = persona_field_cooldowns(tx, cid, now.timestamp_millis(), cooldown_s)?;
    let (allowed, cooldown_rejected, cooldown_verdicts) =
        filter_persona_proposals_for_cooldown(current_items, accepted.to_vec(), &cooldowns);
    let cooldown_blocked = cooldown_rejected.len();
    let PersonaMergeOutcome { items: deduped, rejected: merge_rejected, verdicts: merge_verdicts } =
        merge_persona_items(current_items, &allowed, metas);
    let mut rejected = cooldown_rejected;
    rejected.extend(merge_rejected);
    let mut verdicts = cooldown_verdicts;
    verdicts.extend(merge_verdicts);
    // best-effort 记录裁决（含 rejected/field_cooldown）；裁决表写入失败不阻断 profile 写入与事务提交。
    record_persona_verdicts_best_effort(tx, cid, &verdicts);
    let changed = persona_items_signature(&deduped) != persona_items_signature(current_items);
    let version = if changed {
        crate::compat::write_persona_profile_with_kind(tx, cid, &deduped, crate::compat::PersonaWriteKind::Aggregate)?
    } else { current_version };
    Ok(PersonaApplyOutcome { items: deduped, rejected, cooldown_blocked, changed, version })
}

/// C9：人格聚合的证据记忆必须仍是普通记忆（kind='memory'）且未被用户遗忘；提醒与已遗忘记忆不进入聚合。
fn load_persona_aggregate_memories(conn: &Connection, character_id: &str, requested_ids: &[String]) -> Result<(Vec<String>, Vec<Value>), WorkError> {
    let mut allowed = Vec::new(); let mut memories = Vec::new();
    for mid in requested_ids {
        let row: Option<(String,String,String,String,f64,f64,String)> = conn.query_row(
            "SELECT id,status,content,type,confidence,importance,COALESCE(perspective,'fact') FROM memories WHERE id=? AND character_id=? AND status IN ('observed','locked') AND status<>'deprecated' AND forgotten_at IS NULL AND kind='memory'",
            params![mid, character_id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?)))
            .optional().map_err(|_| WorkError::Fatal("input_build_error".into()))?;
        if let Some((id,status,content,typ,conf,imp,perspective)) = row {
            allowed.push(id.clone());
            memories.push(json!({"id": id, "status": status, "content": content, "type": typ, "confidence": conf, "importance": imp, "perspective": perspective}));
        }
    }
    Ok((allowed, memories))
}

/// C9：写入前再次核对人格聚合候选：只认仍为普通记忆且未遗忘的 observed/locked 记录。
fn persona_aggregate_current_allowed_ids(conn: &Connection, character_id: &str, ids: &[String]) -> HashSet<String> {
    let mut current_allowed: HashSet<String> = HashSet::new();
    if ids.is_empty() { return current_allowed; }
    let placeholders = vec!["?"; ids.len()].join(",");
    let sql = format!("SELECT id FROM memories WHERE character_id=? AND status IN ('observed','locked') AND id IN ({placeholders}) AND forgotten_at IS NULL AND kind='memory'");
    let mut p: Vec<SqlValue> = vec![SqlValue::Text(character_id.to_string())];
    p.extend(ids.iter().cloned().map(SqlValue::Text));
    if let Ok(mut st) = conn.prepare(&sql) {
        if let Ok(rows) = st.query_map(params_from_iter(p.iter()), |r| r.get::<_, String>(0)) {
            for id in rows.flatten() { current_allowed.insert(id); }
        }
    }
    current_allowed
}

async fn process_persona_aggregate(db_path: &PathBuf, job: &JobRow) -> Result<Value, WorkError> {
    let requested_ids: Vec<String> = job.payload.get("memory_ids").and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    let (allowed_ids, memories, prompt_items, prompt_version) = {
        let conn = open_conn(db_path).map_err(|_| WorkError::Fatal("internal_error".into()))?;
        let (allowed, memories) = load_persona_aggregate_memories(&conn, &job.character_id, &requested_ids)?;
        let (items, ver) = load_latest_persona_items(&conn, &job.character_id)
            .map_err(|_| WorkError::Fatal("input_build_error".into()))?;
        (allowed, memories, items, ver)
    };
    let (uses_seed, stage_index) = {
        let conn = open_conn(db_path).map_err(|_| WorkError::Fatal("internal_error".into()))?;
        persona_stage_snapshot(&conn, &job.character_id)?
    };
    let mut out = job.payload.clone();
    if allowed_ids.is_empty() {
        out["input"] = json!({"memory_candidates": 0, "current_items": prompt_items.len()});
        out["changed"] = json!(false);
        out["profile_version"] = json!(prompt_version);
        return Ok(out);
    }
    let input = json!({"memory_ids": &allowed_ids, "memories": &memories, "current_items": &prompt_items});
    let mut messages = vec![
        json!({"role":"system","content":PERSONA_SYSTEM_PROMPT}),
        json!({"role":"user","content": input.to_string()}),
    ];
    let mut parsed: Option<Value> = None;
    // 内层最多 2 次调用（重试 1 次）：第 1 轮解析失败后，第 2 轮附纠错提示让模型只输出合法 JSON。
    for round in 0..2 {
        let (body, _channel) = crate::chat::chat_completion_failover("extractor", None, |ch| {
            let mut payload = json!({"model": ch.default_model,
                "messages": messages.clone(),
                "response_format": {"type":"json_object"}, "temperature": 0.2,
                "thinking": {"type":"disabled"}, "stream": false});
            if ch.max_tokens_field == "max_completion_tokens" { payload["max_completion_tokens"] = json!(2000); } else { payload["max_tokens"] = json!(2000); }
            payload
        }).await.map_err(work_error_from_upstream)?;
        let content = body.get("choices").and_then(|c| c.get(0)).and_then(|c| c.get("message")).and_then(|m| m.get("content"));
        let text = content.and_then(crate::chat::message_content);
        if let Some(v) = text.as_deref().and_then(|t| parse_json_object(t, "items")) {
            parsed = Some(v);
            break;
        }
        if round == 0 {
            if let Some(raw) = text.as_deref() {
                messages.push(json!({"role":"assistant","content": raw}));
            }
            messages.push(json!({"role":"user","content": PERSONA_JSON_RETRY_HINT}));
        }
    }
    // 解析失败归为可重试：由作业层既有重排队逻辑处理，耗尽后标失败，不永久卡住。
    let Some(parsed) = parsed else { return Err(WorkError::Retry("extract_parse_error".into())); };
    let raw_items = parsed.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
    let allowed_set: HashSet<String> = allowed_ids.iter().cloned().collect();
    let fields = ["traits","values","fears","habits","speech_style","boundaries","relationships","goals","knowledge_limits"];
    // Re-read the latest profile inside the write transaction so a concurrent anchor lock is never overwritten.
    let _persona_guard = crate::compat::PERSONA_WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut conn = open_conn(db_path).map_err(|_| WorkError::Fatal("internal_error".into()))?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| WorkError::Fatal("persona_write_error".into()))?;
    let (current_items, current_version) = load_latest_persona_items(&tx, &job.character_id)
        .map_err(|_| WorkError::Fatal("persona_write_error".into()))?;
    let current_allowed = persona_aggregate_current_allowed_ids(&tx, &job.character_id, &allowed_ids);
    let (now_uses_seed, now_stage_index) = persona_stage_snapshot(&tx, &job.character_id)?;
    let stage_changed = now_uses_seed != uses_seed || now_stage_index != stage_index;
    let mut accepted: Vec<Value> = Vec::new();
    let mut rejected: Vec<Value> = Vec::new();
    for (idx, raw) in raw_items.iter().take(12).enumerate() {
        if stage_changed { rejected.push(json!({"index": idx, "reason": "stage_changed"})); continue; }
        let field = raw.get("field").and_then(Value::as_str).unwrap_or("");
        let value = raw.get("value").and_then(Value::as_str).unwrap_or("").trim().to_string();
        let conf = raw.get("confidence").and_then(Value::as_f64).unwrap_or(-1.0);
        let ev: Vec<String> = raw.get("evidence_memory_ids").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
        let mut reason = "";
        if !fields.contains(&field) { reason = "invalid_field"; }
        else if value.is_empty() || value.chars().count() > 200 { reason = "invalid_value"; }
        else if !(0.0..=1.0).contains(&conf) { reason = "invalid_confidence"; }
        else if ev.is_empty() || ev.len() > 8 || ev.iter().any(|m| !allowed_set.contains(m) || !current_allowed.contains(m)) { reason = "evidence_not_in_candidates"; }
        if !reason.is_empty() { rejected.push(json!({"index": idx, "reason": reason})); continue; }
        let norm = persona_normalize(&value);
        let n = ev.iter().collect::<HashSet<_>>().len();
        let confidence = conf.max(0.4 + 0.15 * (n.min(4) as f64)).min(0.95);
        // 旧库等价写法（如 "慎重" 旧 stored norm 仍是 "慎重"）也按有效 norm 命中已有条目。
        let key_exists = persona_key_exists(&current_items, field, &norm);
        let mut origin = "observed";
        if uses_seed && !key_exists {
            if stage_index < 4 { rejected.push(json!({"index": idx, "reason": "new_trait_stage_locked"})); continue; }
            if n < 2 { rejected.push(json!({"index": idx, "reason": "insufficient_evidence"})); continue; }
            origin = "self_grown";
            let existing_self = current_items.iter().filter(|i| i["origin"].as_str() == Some("self_grown")).count();
            let pending_self = accepted.iter().filter(|i| i["origin"].as_str() == Some("self_grown")).count();
            let cap = 2 * ((stage_index - 4 + 1) as usize);
            if existing_self + pending_self >= cap { rejected.push(json!({"index": idx, "reason": "self_grown_cap"})); continue; }
        }
        accepted.push(json!({"field": field, "value": value, "value_normalized": norm, "status": "inferred", "confidence": confidence,
            "evidence_ids": dedup_strings_preserve(&ev), "origin": origin}));
    }
    if raw_items.len() > 12 { rejected.push(json!({"index": 12, "reason": "max_items_exceeded"})); }
    // 记忆视角折算：fact=1.0 / belief=0.85 / hearsay=0.6，取证据记忆平均权重乘 confidence。
    // 放在 merge 之前，锁定锚点保护、证据稳定门槛与冲突评分项语义保持原样（仅 confidence 输入值变化）。
    apply_persona_perspective_weights(&mut accepted, &memories);
    let mut evidence_ids_needed: Vec<String> = Vec::new();
    for item in current_items.iter().chain(accepted.iter()) {
        for mid in as_str_vec(item.get("evidence_ids")) {
            if !evidence_ids_needed.contains(&mid) { evidence_ids_needed.push(mid); }
        }
    }
    let evidence_metas = load_evidence_metas(&tx, &job.character_id, &evidence_ids_needed);
    let cooldown_s = env_f64("PERSONA_FIELD_COOLDOWN_S", 1800.0).max(0.0);
    let applied = apply_persona_proposals_tx(
        &tx, &job.character_id, &current_items, current_version, &accepted, &evidence_metas, Utc::now(), cooldown_s,
    ).map_err(|_| WorkError::Fatal("persona_write_error".into()))?;
    let candidate_rejected_count = applied.rejected.len();
    let cooldown_blocked = applied.cooldown_blocked;
    let deduped = applied.items;
    let changed = applied.changed;
    let version = applied.version;
    rejected.extend(applied.rejected);
    tx.commit().map_err(|_| WorkError::Fatal("persona_write_error".into()))?;
    out["changed"] = json!(changed); out["profile_version"] = json!(version); out["items_total"] = json!(deduped.len());
    out["accepted"] = json!(accepted.len().saturating_sub(candidate_rejected_count)); out["rejected"] = json!(rejected.len());
    out["cooldown_blocked"] = json!(cooldown_blocked);
    out["items"] = json!(deduped); out["rejected_items"] = json!(rejected);
    out["input"] = json!({"memory_candidates": allowed_ids.len(), "current_items": current_items.len()});
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;
    use std::sync::Mutex;

    struct TempDb { dir: PathBuf, path: PathBuf }
    impl TempDb {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("roleplay_extract_test_{}", crate::random_hex(8)));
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

    static ENV_LOCK: Mutex<()> = Mutex::new(());
    struct EnvGuard { vars: Vec<(&'static str, Option<String>)> }
    impl EnvGuard {
        fn lock() -> (std::sync::MutexGuard<'static, ()>, Self) {
            (ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner()), Self { vars: Vec::new() })
        }
        fn set(&mut self, key: &'static str, value: &str) {
            self.vars.push((key, std::env::var(key).ok()));
            std::env::set_var(key, value);
        }
    }
    impl Drop for EnvGuard {
        fn drop(&mut self) {
            for (key, value) in self.vars.drain(..).rev() {
                match value {
                    Some(v) => std::env::set_var(key, v),
                    None => std::env::remove_var(key),
                }
            }
        }
    }

    fn seed_character(conn: &Connection, cid: &str) {
        conn.execute("INSERT INTO characters(id,name,seed_json) VALUES(?,?,?)", params![cid, "测试角色", "{}"]).unwrap();
    }
    fn seed_chat(conn: &Connection, cid: &str, chat_id: &str) {
        conn.execute("INSERT INTO chats(id,character_id,title) VALUES(?,?,?)", params![chat_id, cid, "测试会话"]).unwrap();
    }

    fn insert_persona_memory(conn: &Connection, id: &str, status: &str, confidence: f64, created_at: &str, turns: &[&str]) {
        conn.execute(
            "INSERT INTO memories(id,character_id,type,content,keywords,aliases,evidence,confidence,status,importance,source_turns,created_at,updated_at,perspective) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            params![id, "c1", "cognition", format!("证据内容-{id}"), "[\"依据\",\"记忆\"]", "[]", "原话", confidence, status, 0.5,
                json!(turns).to_string(), created_at, created_at, "fact"],
        ).unwrap();
    }

    fn proposal_item(field: &str, value: &str, confidence: f64, evidence_ids: &[&str]) -> Value {
        json!({
            "field": field, "value": value, "value_normalized": persona_normalize(value),
            "status": "observed", "confidence": confidence, "evidence_ids": evidence_ids, "origin": "observed"
        })
    }

    fn db_metas(conn: &Connection, ids: &[&str]) -> HashMap<String, EvidenceMeta> {
        let owned: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
        load_evidence_metas(conn, "c1", &owned)
    }

    /// 测试构造“真实聚合写入”的历史版本（write_kind=aggregate），用于字段冷却基线。
    fn write_aggregate_profile(tx: &rusqlite::Transaction<'_>, cid: &str, items: &[Value]) -> Result<i64, ApiError> {
        crate::compat::write_persona_profile_with_kind(tx, cid, items, crate::compat::PersonaWriteKind::Aggregate)
    }

    /// 直接插入一个 v1 profile（profile_json + persona_items），用于构造初始种子或升级前
    /// 旧库无 write_kind 的 profile；persona_profiles 是 append-only，不能 UPDATE。
    fn insert_raw_profile(
        conn: &Connection, cid: &str, items: &[Value], write_kind: Option<&str>, changes: Value,
    ) {
        let pid = new_id("per");
        let now = now_utc();
        let mut pj = json!({
            "version": 1, "generated_at": now, "summary": "测试 profile", "changes": changes,
        });
        if let Some(kind) = write_kind { pj["write_kind"] = json!(kind); }
        conn.execute(
            "INSERT INTO persona_profiles(id,character_id,version,profile_json,created_at) VALUES(?,?,1,?,?)",
            params![pid, cid, pj.to_string(), now],
        ).unwrap();
        for item in items {
            let ev = item.get("evidence_ids").cloned().unwrap_or_else(|| json!([])).to_string();
            conn.execute(
                "INSERT INTO persona_items(id,character_id,profile_id,field,value,value_normalized,status,confidence,evidence_ids,created_at,origin) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
                params![
                    new_id("pet"), cid, pid,
                    item["field"].as_str().unwrap_or(""), item["value"].as_str().unwrap_or(""),
                    item["value_normalized"].as_str().unwrap_or(""), item["status"].as_str().unwrap_or("inferred"),
                    item["confidence"].as_f64().unwrap_or(0.5), ev, now, item["origin"].as_str().unwrap_or("observed")
                ],
            ).unwrap();
        }
    }

    fn apply_ok(
        conn: &mut Connection,
        parsed: &Value,
        turn_ids: &[String],
        turn_messages: &HashMap<String, String>,
    ) -> AppliedMemoryOps {
        let turn_times: HashMap<String, Vec<(String, String)>> = HashMap::new();
        apply_ok_with_times(conn, parsed, turn_ids, turn_messages, &turn_times)
    }

    fn apply_ok_with_times(
        conn: &mut Connection,
        parsed: &Value,
        turn_ids: &[String],
        turn_messages: &HashMap<String, String>,
        turn_times: &HashMap<String, Vec<(String, String)>>,
    ) -> AppliedMemoryOps {
        match apply_memory_extract_ops(conn, "c1", Some("ch1"), parsed, turn_ids, turn_messages, turn_times) {
            Ok(value) => value,
            Err(_) => panic!("apply_memory_extract_ops returned an error"),
        }
    }

    type SeenBodies = std::sync::Arc<Mutex<Vec<Value>>>;

    async fn mock_invalid_json(
        axum::extract::State(seen): axum::extract::State<SeenBodies>,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::Json<Value> {
        seen.lock().unwrap().push(body);
        axum::Json(json!({"choices":[{"message":{"role":"assistant","content":"以下是整理结果：\n这不是合法 JSON"}}]}))
    }

    async fn mock_first_invalid_then_valid_ops(
        axum::extract::State(seen): axum::extract::State<SeenBodies>,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::Json<Value> {
        let n = { let mut guard = seen.lock().unwrap(); guard.push(body); guard.len() };
        let content = if n == 1 { "以下是整理结果：\n{坏掉的 JSON" } else { "{\"ops\":[]}" };
        axum::Json(json!({"choices":[{"message":{"role":"assistant","content": content}}]}))
    }

    /// message.content 为 content part 数组（含非文本 part）：统一解析应读出 {"ops":[]}。
    async fn mock_array_content_ops(
        axum::extract::State(seen): axum::extract::State<SeenBodies>,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::Json<Value> {
        seen.lock().unwrap().push(body);
        axum::Json(json!({"choices":[{"message":{"role":"assistant","content":[{"type":"text","text":"{\"ops\":[]}"},{"type":"image_url","image_url":{}}]}}]}))
    }

    async fn serve_extract_mock(router: axum::Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let _ = tokio::spawn(async move { let _ = axum::serve(listener, router).await; });
        format!("http://127.0.0.1:{}/v1", addr.port())
    }

    /// 把临时 providers 配置指向本机 mock 上游，仅用测试专属临时文件与测试密钥环境变量。
    fn setup_extract_mock_env(db: &TempDb, env: &mut EnvGuard, base: &str) {
        let providers_path = db.dir.join("providers.json");
        let keys_path = db.dir.join("keys.json");
        let channel = json!({
            "type": "openai", "base_url": base, "api_key_env": "EXTRACTOR_API_KEY",
            "default_model": "mock-model", "timeout_s": 5.0, "stream": false, "max_tokens_field": "max_tokens"
        });
        std::fs::write(&providers_path, json!({"main": channel.clone(), "extractor": channel}).to_string()).unwrap();
        std::fs::write(&keys_path, "{}").unwrap();
        env.set("PROVIDERS_CONFIG", &providers_path.to_string_lossy());
        env.set("PROVIDER_KEYS_FILE", &keys_path.to_string_lossy());
        env.set("UPSTREAM_ALLOW_PRIVATE", "1");
        env.set("EXTRACTOR_API_KEY", "sk-extract-test-key");
    }

    /// 建 c1/ch1 + 两轮已完成回合 + queued 的 memory_extract 作业，回合绑定该作业。
    fn seed_memory_extract_job(db: &TempDb, job_id: &str) {
        let mut conn = db.conn();
        seed_character(&conn, "c1");
        seed_chat(&conn, "c1", "ch1");
        let tx = conn.transaction().unwrap();
        for seq in 1..=2 {
            tx.execute(
                "INSERT INTO turns(id,character_id,chat_id,seq,status,extraction_job_id) VALUES(?,?,?,?,'done',?)",
                params![format!("turn_{seq}"), "c1", "ch1", seq, job_id],
            ).unwrap();
        }
        let payload = json!({"chat_id":"ch1","turn_ids":["turn_1","turn_2"],"seq_range":[1,2],"ops":[],"review":[],"accepted":0,"pending":0,"rejected":0,"input":{}});
        tx.execute(
            "INSERT INTO jobs(id,character_id,chat_id,type,payload_json,status,attempts,available_at,created_at) VALUES(?,?,?,?,?,'queued',0,'2020-01-01T00:00:00.000Z','2020-01-01T00:00:00.000Z')",
            params![job_id, "c1", "ch1", "memory_extract", payload.to_string()],
        ).unwrap();
        tx.commit().unwrap();
    }

    #[test]
    fn json_parsing_strips_fences_and_requires_requested_array() {
        assert!(parse_json_object(r#"{"ops":[]}"#, "ops").is_some());
        let fenced = "```json\n{\"ops\":[{\"op\":\"add\"}]}\n```";
        let parsed = parse_json_object(fenced, "ops").unwrap();
        assert_eq!(parsed["ops"].as_array().unwrap().len(), 1);
        assert!(parse_json_object(r#"{"ops":{}}"#, "ops").is_none());
        assert!(parse_json_object("not json", "ops").is_none());
        assert!(parse_json_object("```json\n{\"items\":[]}\n```", "ops").is_none());
        assert!(parse_json_object("```json\n{\"items\":[]}\n```", "items").is_some());
    }

    #[test]
    fn json_parsing_tolerates_explanatory_text_around_json() {
        // #10：正文前带说明文字、正文+围栏混合都能截取首个 '{' 到最后一个 '}' 再解析。
        let with_prose = "以下是整理结果：\n{\"ops\":[{\"op\":\"add\"}]}\n希望有帮助";
        let parsed = parse_json_object(with_prose, "ops").expect("正文前带说明文字应能解析");
        assert_eq!(parsed["ops"].as_array().unwrap().len(), 1);
        assert_eq!(parsed["ops"][0]["op"], json!("add"));
        let prose_and_fence = "说明文字\n```json\n{\"items\":[{\"field\":\"traits\"}]}\n```\n结束";
        let parsed = parse_json_object(prose_and_fence, "items").expect("说明文字 + 围栏应能解析");
        assert_eq!(parsed["items"][0]["field"], json!("traits"));
        // 普通 JSON 与开头围栏 JSON 不回归。
        assert!(parse_json_object(r#"{"ops":[]}"#, "ops").is_some());
        assert!(parse_json_object("```json\n{\"ops\":[]}\n```", "ops").is_some());
        // 截取后仍严格要求目标键为数组。
        assert!(parse_json_object("说明 {\"ops\":{}} 结束", "ops").is_none());
        assert!(parse_json_object("说明 {\"items\":[]} 结束", "ops").is_none());
        assert!(parse_json_object("说明文字没有对象", "ops").is_none());
        assert!(parse_json_object("说明 {\"ops\":[坏} 结束", "ops").is_none());
    }

    #[tokio::test]
    async fn extract_parse_failure_retries_then_releases_turns_and_writes_alert() {
        let _provider_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let (_lock, mut env) = EnvGuard::lock();
        let seen: SeenBodies = std::sync::Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new()
            .route("/v1/chat/completions", axum::routing::post(mock_invalid_json))
            .with_state(seen.clone());
        let base = serve_extract_mock(router).await;
        setup_extract_mock_env(&db, &mut env, &base);
        env.set("EXTRACT_MAX_ATTEMPTS", "2");
        env.set("EXTRACT_EVERY_N_TURNS", "2");
        seed_memory_extract_job(&db, "job-parse");
        let mut conn = db.conn();

        // 第一次：内层 2 次请求都拿到非法 JSON → 解析错误归为 Retry，作业重排队，回合尚未释放。
        assert!(process_one(&db.path).await.unwrap());
        let (status, attempts, last_error): (String, i64, Option<String>) = conn.query_row(
            "SELECT status, attempts, last_error FROM jobs WHERE id='job-parse'", [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).unwrap();
        assert_eq!(status, "queued", "解析失败必须可重试而非 Fatal");
        assert_eq!(attempts, 1);
        assert_eq!(last_error.as_deref(), Some("extract_parse_error"));
        assert!(extract_failure_alert(&conn).is_none(), "重试期间不应写失败告警");
        let bound: i64 = conn.query_row("SELECT COUNT(*) FROM turns WHERE extraction_job_id='job-parse'", [], |r| r.get(0)).unwrap();
        assert_eq!(bound, 2, "重试期间回合仍绑定该批作业");

        // 第二次：外层作业重试耗尽 → 失败 + 释放回合 + 写 memory_extract_alert。
        conn.execute("UPDATE jobs SET available_at='2020-01-01T00:00:00.000Z' WHERE id='job-parse'", []).unwrap();
        assert!(process_one(&db.path).await.unwrap());
        let (status, attempts, last_error): (String, i64, Option<String>) = conn.query_row(
            "SELECT status, attempts, last_error FROM jobs WHERE id='job-parse'", [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).unwrap();
        assert_eq!(status, "failed");
        assert_eq!(attempts, 2);
        assert_eq!(last_error.as_deref(), Some("extract_parse_error"));
        let bound: i64 = conn.query_row("SELECT COUNT(*) FROM turns WHERE extraction_job_id='job-parse'", [], |r| r.get(0)).unwrap();
        assert_eq!(bound, 0, "重试耗尽后必须释放回合");
        let unprocessed: i64 = conn.query_row(
            "SELECT COUNT(*) FROM turns WHERE chat_id='ch1' AND status='done' AND extraction_job_id IS NULL", [], |r| r.get(0),
        ).unwrap();
        assert_eq!(unprocessed, 2);
        let alert = extract_failure_alert(&conn).expect("解析重试耗尽应写入 memory_extract_alert");
        assert_eq!(alert["last_error"], "extract_parse_error");
        assert_eq!(alert["released_turns"], 2);
        assert_eq!(alert["fail_count"], 1);

        // 释放后的回合可在下一次入队时重新绑定新作业，不再永久丢失。
        let tx = conn.transaction().unwrap();
        let new_job = maybe_enqueue_on_turn_done(&tx, "c1", "ch1").unwrap().expect("释放后的回合应能重新入队");
        tx.commit().unwrap();
        assert_ne!(new_job, "job-parse");
        let rebound: i64 = conn.query_row("SELECT COUNT(*) FROM turns WHERE extraction_job_id=?", params![new_job], |r| r.get(0)).unwrap();
        assert_eq!(rebound, 2);

        // 上游请求：每次 process_one 内层 2 次（重试 1 次），共 4 次；第 2 轮附纠错提示并带回上一轮原始输出。
        let requests = seen.lock().unwrap().clone();
        assert_eq!(requests.len(), 4, "每次作业尝试应只调用上游 2 次（首轮 + 纠错重试 1 次）");
        for pair in requests.chunks(2) {
            let first = pair[0]["messages"].as_array().unwrap();
            let second = pair[1]["messages"].as_array().unwrap();
            assert_eq!(first.len(), 2, "首轮只有 system + user");
            assert_eq!(second.len(), 4, "纠错轮追加 assistant 原始输出 + user 纠错提示");
            assert_eq!(second[2]["role"], json!("assistant"));
            assert_eq!(second[2]["content"], json!("以下是整理结果：\n这不是合法 JSON"));
            assert_eq!(second[3]["role"], json!("user"));
            let hint = second[3]["content"].as_str().unwrap();
            assert!(hint.contains("合法 JSON") && hint.contains("ops"), "第二轮应附抽取纠错提示: {hint}");
        }
    }

    #[tokio::test]
    async fn extract_parse_retry_second_round_appends_correction_hint_and_succeeds() {
        let _provider_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let (_lock, mut env) = EnvGuard::lock();
        let seen: SeenBodies = std::sync::Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new()
            .route("/v1/chat/completions", axum::routing::post(mock_first_invalid_then_valid_ops))
            .with_state(seen.clone());
        let base = serve_extract_mock(router).await;
        setup_extract_mock_env(&db, &mut env, &base);
        let conn = db.conn();
        seed_character(&conn, "c1");
        seed_chat(&conn, "c1", "ch1");
        conn.execute("INSERT INTO turns(id,character_id,chat_id,seq,status) VALUES('turn_1','c1','ch1',1,'done')", []).unwrap();
        conn.execute("INSERT INTO messages(id,chat_id,character_id,role,content,turn_id) VALUES('msg_1','ch1','c1','assistant','我六点准时下班','turn_1')", []).unwrap();
        let job = JobRow { id: "job-ok".into(), character_id: "c1".into(), chat_id: Some("ch1".into()), job_type: "memory_extract".into(), attempts: 1, payload: json!({"chat_id":"ch1","turn_ids":["turn_1"]}) };
        let out = match process_memory_extract(&db.path, &job).await {
            Ok(v) => v,
            Err(_) => panic!("第一轮带说明文字的坏 JSON、第二轮合法 JSON 时抽取应成功"),
        };
        assert_eq!(out["accepted"], 0);
        let requests = seen.lock().unwrap().clone();
        assert_eq!(requests.len(), 2, "首轮失败后只内层重试 1 次");
        let first = requests[0]["messages"].as_array().unwrap();
        let second = requests[1]["messages"].as_array().unwrap();
        assert_eq!(first.len(), 2);
        assert_eq!(second.len(), 4);
        assert_eq!(second[2]["role"], json!("assistant"));
        assert_eq!(second[2]["content"], json!("以下是整理结果：\n{坏掉的 JSON"));
        let hint = second[3]["content"].as_str().unwrap();
        assert!(hint.contains("合法 JSON") && hint.contains("ops"), "第二轮应附抽取纠错提示: {hint}");
    }

    #[tokio::test]
    async fn extract_reads_array_content_parts_from_upstream() {
        let _provider_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let (_lock, mut env) = EnvGuard::lock();
        let seen: SeenBodies = std::sync::Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new()
            .route("/v1/chat/completions", axum::routing::post(mock_array_content_ops))
            .with_state(seen.clone());
        let base = serve_extract_mock(router).await;
        setup_extract_mock_env(&db, &mut env, &base);
        let conn = db.conn();
        seed_character(&conn, "c1");
        seed_chat(&conn, "c1", "ch1");
        conn.execute("INSERT INTO turns(id,character_id,chat_id,seq,status) VALUES('turn_1','c1','ch1',1,'done')", []).unwrap();
        let job = JobRow { id: "job-array-content".into(), character_id: "c1".into(), chat_id: Some("ch1".into()), job_type: "memory_extract".into(), attempts: 1, payload: json!({"chat_id":"ch1","turn_ids":["turn_1"]}) };
        let out = match process_memory_extract(&db.path, &job).await {
            Ok(v) => v,
            Err(_) => panic!("message.content 数组 part 应被统一解析并成功抽取"),
        };
        assert_eq!(out["accepted"], 0);
        assert_eq!(seen.lock().unwrap().len(), 1, "首轮数组 part 合法 JSON 成功时不应重试");
    }

    #[tokio::test]
    async fn persona_aggregate_parse_failure_requeues_then_fails_after_exhaustion() {
        let _provider_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let (_lock, mut env) = EnvGuard::lock();
        let seen: SeenBodies = std::sync::Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new()
            .route("/v1/chat/completions", axum::routing::post(mock_invalid_json))
            .with_state(seen.clone());
        let base = serve_extract_mock(router).await;
        setup_extract_mock_env(&db, &mut env, &base);
        env.set("EXTRACT_MAX_ATTEMPTS", "2");
        let conn = db.conn();
        seed_character(&conn, "c1");
        seed_chat(&conn, "c1", "ch1");
        // observed 记忆需满足触发器：至少 2 个不同非空 source_turns 且 confidence >= 0.8。
        insert_persona_memory(&conn, "m1", "observed", 0.9, "2026-01-01T00:00:00.000Z", &["turn_1", "turn_2"]);
        conn.execute(
            "INSERT INTO jobs(id,character_id,chat_id,type,payload_json,status,attempts,available_at,created_at) VALUES('job-persona','c1',NULL,'persona_aggregate',?,'queued',0,'2020-01-01T00:00:00.000Z','2020-01-01T00:00:00.000Z')",
            params![json!({"chat_id": null, "memory_ids": ["m1"], "items": [], "rejected_items": [], "changed": false, "profile_version": null, "input": {}}).to_string()],
        ).unwrap();

        // 第一次：非法 JSON → Retry 重排队（不永久卡 running，也不立刻失败）。
        assert!(process_one(&db.path).await.unwrap());
        let (status, attempts, last_error): (String, i64, Option<String>) = conn.query_row(
            "SELECT status, attempts, last_error FROM jobs WHERE id='job-persona'", [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).unwrap();
        assert_eq!(status, "queued");
        assert_eq!(attempts, 1);
        assert_eq!(last_error.as_deref(), Some("extract_parse_error"));

        // 第二次：重试耗尽 → 标失败，不再留在 queued/running。
        conn.execute("UPDATE jobs SET available_at='2020-01-01T00:00:00.000Z' WHERE id='job-persona'", []).unwrap();
        assert!(process_one(&db.path).await.unwrap());
        let (status, attempts, last_error, finished): (String, i64, Option<String>, Option<String>) = conn.query_row(
            "SELECT status, attempts, last_error, finished_at FROM jobs WHERE id='job-persona'", [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        ).unwrap();
        assert_eq!(status, "failed");
        assert_eq!(attempts, 2);
        assert_eq!(last_error.as_deref(), Some("extract_parse_error"));
        assert!(finished.is_some(), "失败作业应写入 finished_at");
        let stuck: i64 = conn.query_row(
            "SELECT COUNT(*) FROM jobs WHERE id='job-persona' AND status IN ('queued','running')", [], |r| r.get(0),
        ).unwrap();
        assert_eq!(stuck, 0, "重试耗尽后不得永久卡住");

        // 每次 process_one 内层 2 次请求，共 4 次；第 2 轮附纠错提示。
        let requests = seen.lock().unwrap().clone();
        assert_eq!(requests.len(), 4);
        for pair in requests.chunks(2) {
            let second = pair[1]["messages"].as_array().unwrap();
            assert_eq!(second.len(), 4, "人格聚合纠错轮也应追加 assistant + user");
            let hint = second[3]["content"].as_str().unwrap();
            assert!(hint.contains("合法 JSON") && hint.contains("items"), "第二轮应附人格聚合纠错提示: {hint}");
        }
    }

    #[test]
    fn string_vector_cleaning_trims_drops_empty_and_dedups_case_insensitively() {
        let value = json!(["  雨伞 ", "", "雨伞", "ABCD", "abcd", 12, null]);
        assert_eq!(as_str_vec(Some(&value)), vec!["雨伞".to_string(), "ABCD".to_string()]);
        assert!(as_str_vec(None).is_empty());
        assert!(as_str_vec(Some(&json!("not-array"))).is_empty());
    }

    #[test]
    fn exhausted_memory_extract_releases_turns_for_retry_and_records_alert() {
        let db = TempDb::new();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_EVERY_N_TURNS", "2");
        let mut conn = db.conn();
        seed_character(&conn, "c1");
        seed_chat(&conn, "c1", "ch1");
        let tx = conn.transaction().unwrap();
        for seq in 1..=2 {
            tx.execute(
                "INSERT INTO turns(id,character_id,chat_id,seq,status) VALUES(?,?,?,?,'done')",
                params![format!("turn_{seq}"), "c1", "ch1", seq],
            ).unwrap();
        }
        let job_id = maybe_enqueue_on_turn_done(&tx, "c1", "ch1").unwrap().expect("job should be enqueued");
        tx.commit().unwrap();
        assert!(extract_failure_alert(&conn).is_none());

        let job = JobRow { id: job_id.clone(), character_id: "c1".into(), chat_id: Some("ch1".into()), job_type: "memory_extract".into(), attempts: 3, payload: json!({"turn_ids": ["turn_1", "turn_2"]}) };
        fail_memory_extract_and_release_turns(&db.path, &job, "upstream_error:bad_gateway".into()).unwrap();

        // 作业已失败，但这批对话退回「未处理」。
        let status: String = conn.query_row("SELECT status FROM jobs WHERE id=?", params![job_id], |r| r.get(0)).unwrap();
        assert_eq!(status, "failed");
        let bound: i64 = conn.query_row("SELECT COUNT(*) FROM turns WHERE extraction_job_id=?", params![job_id], |r| r.get(0)).unwrap();
        assert_eq!(bound, 0);
        let unprocessed: i64 = conn.query_row("SELECT COUNT(*) FROM turns WHERE chat_id='ch1' AND status='done' AND extraction_job_id IS NULL", [], |r| r.get(0)).unwrap();
        assert_eq!(unprocessed, 2);

        // 下一轮对话结束时，这批对话重新入队。
        let tx = conn.transaction().unwrap();
        let new_job = maybe_enqueue_on_turn_done(&tx, "c1", "ch1").unwrap().expect("released turns should be enqueued again");
        tx.commit().unwrap();
        assert_ne!(new_job, job_id);
        let bound: i64 = conn.query_row("SELECT COUNT(*) FROM turns WHERE extraction_job_id=?", params![new_job], |r| r.get(0)).unwrap();
        assert_eq!(bound, 2);

        // 失败提示被记录并累加；成功一次后清掉。
        let alert = extract_failure_alert(&conn).expect("alert should be recorded");
        assert_eq!(alert["fail_count"], 1);
        assert_eq!(alert["released_turns"], 2);
        assert_eq!(alert["last_error"], "upstream_error:bad_gateway");
        fail_memory_extract_and_release_turns(&db.path, &job, "upstream_error:timeout".into()).unwrap();
        assert_eq!(extract_failure_alert(&conn).unwrap()["fail_count"], 2);
        clear_extract_failure_alert(&conn);
        assert!(extract_failure_alert(&conn).is_none());
    }

    #[test]
    fn enqueue_batches_turns_coalesces_jobs_and_respects_threshold() {
        let db = TempDb::new();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_EVERY_N_TURNS", "5");
        env.set("EXTRACT_COALESCE_WINDOW_S", "60");
        let mut conn = db.conn();
        seed_character(&conn, "c1");
        seed_chat(&conn, "c1", "ch1");
        seed_chat(&conn, "c1", "ch2");

        let tx = conn.transaction().unwrap();
        for seq in 1..=5 {
            tx.execute(
                "INSERT INTO turns(id,character_id,chat_id,seq,status) VALUES(?,?,?,?,'done')",
                params![format!("turn_{seq}"), "c1", "ch1", seq],
            ).unwrap();
        }
        tx.execute(
            "INSERT INTO turns(id,character_id,chat_id,seq,status) VALUES('turn_wait','c1','ch1',6,'streaming')",
            [],
        ).unwrap();
        let job_id = maybe_enqueue_on_turn_done(&tx, "c1", "ch1").unwrap().expect("job should be enqueued");
        tx.commit().unwrap();

        let (job_type, status, payload_text): (String, String, String) = conn.query_row(
            "SELECT type, status, payload_json FROM jobs WHERE id=?",
            params![job_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).unwrap();
        assert_eq!(job_type, "memory_extract");
        assert_eq!(status, "queued");
        let payload: Value = serde_json::from_str(&payload_text).unwrap();
        assert_eq!(payload["turn_ids"].as_array().unwrap().len(), 5);
        assert_eq!(payload["seq_range"], json!([1, 5]));
        let bound: i64 = conn.query_row("SELECT COUNT(*) FROM turns WHERE extraction_job_id=?", params![job_id], |r| r.get(0)).unwrap();
        assert_eq!(bound, 5);
        let wait_job: Option<String> = conn.query_row("SELECT extraction_job_id FROM turns WHERE id='turn_wait'", [], |r| r.get(0)).unwrap();
        assert!(wait_job.is_none());

        let tx = conn.transaction().unwrap();
        assert!(maybe_enqueue_on_turn_done(&tx, "c1", "ch1").unwrap().is_none());
        tx.commit().unwrap();

        let tx = conn.transaction().unwrap();
        for seq in 7..=11 {
            tx.execute(
                "INSERT INTO turns(id,character_id,chat_id,seq,status) VALUES(?,?,?,?,'done')",
                params![format!("turn_{seq}"), "c1", "ch1", seq],
            ).unwrap();
        }
        let coalesced = maybe_enqueue_on_turn_done(&tx, "c1", "ch1").unwrap().expect("job should coalesce");
        tx.commit().unwrap();
        assert_eq!(coalesced, job_id);
        let payload_text: String = conn.query_row("SELECT payload_json FROM jobs WHERE id=?", params![job_id], |r| r.get(0)).unwrap();
        let payload: Value = serde_json::from_str(&payload_text).unwrap();
        assert_eq!(payload["turn_ids"].as_array().unwrap().len(), 10);
        assert_eq!(payload["seq_range"], json!([1, 11]));
        let jobs_count: i64 = conn.query_row("SELECT COUNT(*) FROM jobs WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(jobs_count, 1);
        let bound: i64 = conn.query_row("SELECT COUNT(*) FROM turns WHERE extraction_job_id=?", params![job_id], |r| r.get(0)).unwrap();
        assert_eq!(bound, 10);

        let tx = conn.transaction().unwrap();
        for seq in 12..=16 {
            tx.execute(
                "INSERT INTO turns(id,character_id,chat_id,seq,status) VALUES(?,?,?,?,'done')",
                params![format!("turn_{seq}"), "c1", "ch1", seq],
            ).unwrap();
        }
        env.set("EXTRACT_EVERY_N_TURNS", "0");
        assert!(maybe_enqueue_on_turn_done(&tx, "c1", "ch1").unwrap().is_none());
        tx.commit().unwrap();

        env.set("EXTRACT_EVERY_N_TURNS", "5");
        let tx = conn.transaction().unwrap();
        for seq in 1..=4 {
            tx.execute(
                "INSERT INTO turns(id,character_id,chat_id,seq,status) VALUES(?,?,?,?,'done')",
                params![format!("turn_c2_{seq}"), "c1", "ch2", seq],
            ).unwrap();
        }
        assert!(maybe_enqueue_on_turn_done(&tx, "c1", "ch2").unwrap().is_none());
        tx.commit().unwrap();
    }

    fn setup_apply_db() -> (TempDb, PathBuf) {
        let db = TempDb::new();
        let conn = db.conn();
        seed_character(&conn, "c1");
        seed_chat(&conn, "c1", "ch1");
        let stopwords = db.dir.join("extract_stopwords.json");
        std::fs::write(&stopwords, r#"{"words":["泛词","角色"]}"#).unwrap();
        (db, stopwords)
    }

    #[test]
    fn apply_ops_adds_merges_pends_and_rejects_ungrounded_evidence() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let mut conn = db.conn();
        let turn_ids = vec!["turn_1".to_string()];
        let mut turn_messages = HashMap::new();
        turn_messages.insert("turn_1".to_string(), "她喜欢雨天借伞\n我记住了".to_string());
        let parsed = json!({"ops": [
            {"op":"add","type":"cognition","content":"她喜欢雨天借伞","keywords":["雨伞","下雨"],"aliases":["伞"],"evidence":{"quote":"雨天借伞","turn_id":"turn_1"},"confidence":0.9,"importance":0.7},
            {"op":"add","type":"cognition","content":"低置信度候选","keywords":["记住","承诺"],"aliases":[],"evidence":{"quote":"我记住了","turn_id":"turn_1"},"confidence":0.4,"importance":0.5},
            {"op":"add","type":"cognition","content":"无原文依据","keywords":["雨伞","猜测"],"aliases":[],"evidence":{"quote":"原文没有这句话","turn_id":"turn_1"},"confidence":0.9,"importance":0.5}
        ]});
        let applied = apply_ok(&mut conn, &parsed, &turn_ids, &turn_messages);
        assert_eq!(applied.accepted, 1);
        assert_eq!(applied.pending, 1);
        assert_eq!(applied.rejected, 1);
        assert_eq!(applied.review.len(), 3);
        assert_eq!(applied.review[0]["status"].as_str(), Some("applied"));
        assert_eq!(applied.review[1]["status"].as_str(), Some("pending"));
        assert_eq!(applied.review[1]["reason"].as_str(), Some("low_confidence"));
        assert_eq!(applied.review[2]["status"].as_str(), Some("rejected"));
        assert_eq!(applied.review[2]["reason"].as_str(), Some("evidence_not_grounded"));
        assert_eq!(applied.memory_ids.len(), 1);
        let mid = applied.memory_ids[0].clone();
        {
            let (content, keywords, status, confidence, importance, evidence, source_turns): (String, String, String, f64, f64, String, String) = conn.query_row(
                "SELECT content, keywords, status, confidence, importance, evidence, source_turns FROM memories WHERE id=?",
                params![mid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
            ).unwrap();
            assert_eq!(content, "她喜欢雨天借伞");
            assert_eq!(serde_json::from_str::<Value>(&keywords).unwrap(), json!(["雨伞","下雨"]));
            assert_eq!(status, "inferred");
            assert_eq!(confidence, 0.9);
            assert_eq!(importance, 0.7);
            assert_eq!(evidence, "雨天借伞");
            assert_eq!(serde_json::from_str::<Value>(&source_turns).unwrap(), json!(["turn_1"]));
            let versions: i64 = conn.query_row("SELECT COUNT(*) FROM memory_versions WHERE memory_id=?", params![mid], |r| r.get(0)).unwrap();
            assert_eq!(versions, 1);
        }
        {
            let job_count: i64 = conn.query_row("SELECT COUNT(*) FROM jobs WHERE character_id='c1' AND type='persona_aggregate' AND status='queued'", [], |r| r.get(0)).unwrap();
            assert_eq!(job_count, 1);
            let payload_text: String = conn.query_row("SELECT payload_json FROM jobs WHERE character_id='c1' AND type='persona_aggregate' ORDER BY created_at DESC LIMIT 1", [], |r| r.get(0)).unwrap();
            let job_payload: Value = serde_json::from_str(&payload_text).unwrap();
            assert_eq!(job_payload["memory_ids"], json!([mid]));
            assert_eq!(job_payload["chat_id"].as_str(), Some("ch1"));
        }

        let turn_ids2 = vec!["turn_2".to_string()];
        let mut turn_messages2 = HashMap::new();
        turn_messages2.insert("turn_2".to_string(), "她补充说：伞是红色的".to_string());
        let parsed2 = json!({"ops": [
            {"op":"merge","type":"cognition","content":"忽略的内容","target_id":mid,"keywords":["红伞","借伞"],"aliases":["红雨伞"],"evidence":{"quote":"伞是红色的","turn_id":"turn_2"},"confidence":0.95,"importance":0.9},
            {"op":"add","type":"cognition","content":"泛词候选","keywords":["泛词","角色"],"aliases":[],"evidence":{"quote":"伞是红色的","turn_id":"turn_2"},"confidence":0.9,"importance":0.5},
            {"op":"merge","type":"cognition","content":"缺少目标","keywords":["借伞","红色"],"aliases":[],"evidence":{"quote":"伞是红色的","turn_id":"turn_2"},"confidence":0.9,"importance":0.5}
        ]});
        let applied2 = apply_ok(&mut conn, &parsed2, &turn_ids2, &turn_messages2);
        assert_eq!(applied2.accepted, 1);
        assert_eq!(applied2.rejected, 2);
        assert_eq!(applied2.review[0]["status"].as_str(), Some("applied"));
        assert_eq!(applied2.review[1]["reason"].as_str(), Some("generic_keyword"));
        assert_eq!(applied2.review[2]["reason"].as_str(), Some("target_id_required"));
        assert_eq!(applied2.memory_ids, vec![mid.clone()]);
        {
            let (keywords, aliases, source_turns, status, confidence, importance, evidence): (String, String, String, String, f64, f64, String) = conn.query_row(
                "SELECT keywords, aliases, source_turns, status, confidence, importance, evidence FROM memories WHERE id=?",
                params![mid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
            ).unwrap();
            let keywords: Value = serde_json::from_str(&keywords).unwrap();
            let aliases: Value = serde_json::from_str(&aliases).unwrap();
            let source_turns: Value = serde_json::from_str(&source_turns).unwrap();
            assert_eq!(keywords, json!(["雨伞","下雨","红伞","借伞"]));
            assert_eq!(aliases, json!(["伞","红雨伞"]));
            assert_eq!(source_turns, json!(["turn_1","turn_2"]));
            // 这里验证的是记忆层 merge 的“跨多轮证据”升级分支；人格条目稳定门槛另由 evidence_is_stable 独立要求 ≥2 条不同记忆。
            assert_eq!(status, "observed");
            assert!((confidence - 0.925).abs() < 1e-9);
            assert_eq!(importance, 0.9);
            assert_eq!(evidence, "雨天借伞\n伞是红色的");
            let versions: i64 = conn.query_row("SELECT COUNT(*) FROM memory_versions WHERE memory_id=?", params![mid], |r| r.get(0)).unwrap();
            assert_eq!(versions, 2);
        }
        // 第10项聚合节流：第二次 accepted>0 时同角色已有 queued persona_aggregate，
        // 按新语义合并到同一 queued 作业（memory_ids 去重），不再新建第二个作业。
        let job_count: i64 = conn.query_row("SELECT COUNT(*) FROM jobs WHERE character_id='c1' AND type='persona_aggregate'", [], |r| r.get(0)).unwrap();
        assert_eq!(job_count, 1, "同角色 queued persona_aggregate 必须合并，不得重复入队");
        let merged_payload_text: String = conn.query_row(
            "SELECT payload_json FROM jobs WHERE character_id='c1' AND type='persona_aggregate' ORDER BY created_at ASC, id ASC LIMIT 1",
            [], |r| r.get(0),
        ).unwrap();
        let merged_payload: Value = serde_json::from_str(&merged_payload_text).unwrap();
        assert_eq!(merged_payload["memory_ids"], json!([mid.clone()]), "两次 accepted 指向同一记忆时 memory_ids 去重合并");
    }

    #[test]
    fn persona_aggregate_excludes_forgotten_and_reminder_memories() {
        let (db, _stopwords) = setup_apply_db();
        let conn = db.conn();
        let insert = |id: &str, kind: &str, content: &str| {
            conn.execute(
                "INSERT INTO memories(id,character_id,type,kind,content,keywords,aliases,evidence,confidence,status,importance,source_turns,created_at,updated_at) \
                 VALUES(?, 'c1', 'cognition', ?, ?, '[\"雨天\",\"借伞\"]', '[]', '', 0.9, 'observed', 0.8, '[\"t1\",\"t2\"]', '2026-01-01T00:00:00.000Z', '2026-01-01T00:00:00.000Z')",
                params![id, kind, content],
            ).unwrap();
        };
        insert("m-normal", "memory", "正常人格证据");
        insert("m-forgotten", "memory", "已遗忘证据");
        insert("m-reminder", "reminder", "提醒证据");
        conn.execute("UPDATE memories SET forgotten_at='2026-02-01T00:00:00.000Z' WHERE id='m-forgotten'", []).unwrap();
        let ids = vec!["m-normal".to_string(), "m-forgotten".to_string(), "m-reminder".to_string()];
        let (allowed, memories) = match load_persona_aggregate_memories(&conn, "c1", &ids) {
            Ok(v) => v,
            Err(_) => panic!("读取人格聚合候选失败"),
        };
        assert_eq!(allowed, vec!["m-normal".to_string()], "遗忘记忆与提醒不得进入聚合输入");
        assert_eq!(memories.len(), 1);
        assert_eq!(memories[0]["id"].as_str(), Some("m-normal"));
        let allowed_now = persona_aggregate_current_allowed_ids(&conn, "c1", &ids);
        assert!(allowed_now.contains("m-normal"));
        assert!(!allowed_now.contains("m-forgotten"));
        assert!(!allowed_now.contains("m-reminder"));
        // 作业排队后才被遗忘：同一批 id 重新校验时也必须剔除。
        conn.execute("UPDATE memories SET forgotten_at='2026-03-01T00:00:00.000Z' WHERE id='m-normal'", []).unwrap();
        let allowed_after = persona_aggregate_current_allowed_ids(&conn, "c1", &ids);
        assert!(allowed_after.is_empty(), "排队后被遗忘的记忆也不得进入聚合证据");
    }

    #[test]
    fn memory_evidence_only_accepts_assistant_speech_and_rejects_user_speech() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let mut conn = db.conn();
        // 模拟 process_memory_extract 的证据收集：同轮的 user 消息被过滤，assistant 消息进入证据库。
        let mut evidence_map: HashMap<String, String> = HashMap::new();
        assert!(!collect_assistant_evidence(&mut evidence_map, "user", "用户说喜欢雨天借伞，也说自己很怕冷", "turn_1"));
        assert!(collect_assistant_evidence(&mut evidence_map, "assistant", "角色回应：我也喜欢雨天借伞", "turn_1"));
        assert!(!evidence_map.contains_key("turn_1") || !evidence_map["turn_1"].contains("用户说"));
        let parsed = json!({"ops": [
            {"op":"add","type":"cognition","content":"用户话不能当证据","keywords":["借伞","怕冷"],"aliases":[],"evidence":{"quote":"用户说喜欢雨天借伞","turn_id":"turn_1"},"confidence":0.9,"importance":0.6},
            {"op":"add","type":"cognition","content":"角色原话可以当证据","keywords":["借伞","雨天"],"aliases":[],"evidence":{"quote":"我也喜欢雨天借伞","turn_id":"turn_1"},"confidence":0.9,"importance":0.6}
        ]});
        let applied = apply_ok(&mut conn, &parsed, &["turn_1".to_string()], &evidence_map);
        assert_eq!(applied.accepted, 1, "只有角色原话证据可生效");
        assert_eq!(applied.rejected, 1, "用户消息里的原话必须被拒绝");
        assert_eq!(applied.review[0]["status"].as_str(), Some("rejected"));
        assert_eq!(applied.review[0]["reason"].as_str(), Some("evidence_not_grounded"));
        assert_eq!(applied.review[1]["status"].as_str(), Some("applied"));
        let mid = applied.memory_ids[0].clone();
        let (content, evidence): (String, String) = conn.query_row(
            "SELECT content, evidence FROM memories WHERE id=?", params![mid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(content, "角色原话可以当证据");
        assert_eq!(evidence, "我也喜欢雨天借伞");
        let stored: i64 = conn.query_row("SELECT COUNT(*) FROM memories WHERE character_id='c1' AND content='用户话不能当证据'", [], |r| r.get(0)).unwrap();
        assert_eq!(stored, 0);
    }

    #[test]
    fn apply_ops_handles_supersede_locked_and_type_mismatch_targets() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let conn = db.conn();
        conn.execute(
            "INSERT INTO memories(id,character_id,type,content,keywords,aliases,evidence,confidence,status,importance,source_turns,created_at,updated_at,perspective) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,'fact')",
            params!["mem_locked", "c1", "cognition", "锁定内容", "[\"锁定\",\"重要\"]", "[]", "锁定原话", 0.9, "locked", 0.8, "[]", "2026-01-01T00:00:00.000Z", "2026-01-01T00:00:00.000Z"],
        ).unwrap();
        conn.execute(
            "INSERT INTO memories(id,character_id,type,content,keywords,aliases,evidence,confidence,status,importance,source_turns,created_at,updated_at,perspective) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,'fact')",
            params!["mem_old", "c1", "cognition", "旧认知", "[\"旧词\",\"借伞\"]", "[]", "旧证据", 0.6, "inferred", 0.5, "[\"turn_0\"]", "2026-01-01T00:00:00.000Z", "2026-01-01T00:00:00.000Z"],
        ).unwrap();
        conn.execute(
            "INSERT INTO memories(id,character_id,type,content,keywords,aliases,evidence,confidence,status,importance,source_turns,created_at,updated_at,perspective) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,'fact')",
            params!["mem_other", "c1", "experience", "另一条经验", "[\"经验\",\"海\"]", "[]", "旧证据2", 0.7, "inferred", 0.5, "[]", "2026-01-01T00:00:00.000Z", "2026-01-01T00:00:00.000Z"],
        ).unwrap();
        let mut conn = conn;
        let turn_ids = vec!["turn_1".to_string()];
        let mut turn_messages = HashMap::new();
        turn_messages.insert("turn_1".to_string(), "她喜欢新习惯，也保留了原则".to_string());
        let parsed = json!({"ops": [
            {"op":"merge","type":"cognition","content":"不能覆盖","target_id":"mem_locked","keywords":["原则","习惯"],"aliases":[],"evidence":{"quote":"保留了原则","turn_id":"turn_1"},"confidence":0.8,"importance":0.6},
            {"op":"supersede","type":"cognition","content":"新的认知","target_id":"mem_old","keywords":["新词","更新"],"aliases":[],"evidence":{"quote":"新习惯","turn_id":"turn_1"},"confidence":0.85,"importance":0.7},
            {"op":"merge","type":"cognition","content":"目标不存在","target_id":"mem_ghost","keywords":["原则","习惯"],"aliases":[],"evidence":{"quote":"保留了原则","turn_id":"turn_1"},"confidence":0.8,"importance":0.6},
            {"op":"merge","type":"cognition","content":"类型不一致","target_id":"mem_other","keywords":["原则","习惯"],"aliases":[],"evidence":{"quote":"保留了原则","turn_id":"turn_1"},"confidence":0.8,"importance":0.6}
        ]});
        let applied = apply_ok(&mut conn, &parsed, &turn_ids, &turn_messages);
        assert_eq!(applied.accepted, 1);
        assert_eq!(applied.rejected, 3);
        assert_eq!(applied.review[0]["reason"].as_str(), Some("target_locked"));
        assert_eq!(applied.review[1]["status"].as_str(), Some("applied"));
        assert_eq!(applied.review[2]["reason"].as_str(), Some("target_not_found"));
        assert_eq!(applied.review[3]["reason"].as_str(), Some("type_mismatch"));
        let new_id = applied.memory_ids[0].clone();
        let (new_status, new_supersedes, new_conflict, new_content, new_keywords): (String, Option<String>, Option<String>, String, String) = conn.query_row(
            "SELECT status, supersedes, conflict, content, keywords FROM memories WHERE id=?",
            params![new_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        ).unwrap();
        assert_eq!(new_status, "inferred");
        assert_eq!(new_supersedes.as_deref(), Some("mem_old"));
        assert!(new_conflict.as_deref().map(|c| c.starts_with("cfl_")).unwrap_or(false));
        assert_eq!(new_content, "新的认知");
        assert_eq!(serde_json::from_str::<Value>(&new_keywords).unwrap(), json!(["新词","更新"]));
        let (old_status, old_conflict): (String, Option<String>) = conn.query_row(
            "SELECT status, conflict FROM memories WHERE id='mem_old'", [], |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(old_status, "deprecated");
        assert_eq!(old_conflict, new_conflict);
        let new_versions: i64 = conn.query_row("SELECT COUNT(*) FROM memory_versions WHERE memory_id=?", params![new_id], |r| r.get(0)).unwrap();
        assert_eq!(new_versions, 1);
        let old_versions: i64 = conn.query_row("SELECT COUNT(*) FROM memory_versions WHERE memory_id='mem_old'", [], |r| r.get(0)).unwrap();
        assert_eq!(old_versions, 1);
        let locked_status: String = conn.query_row("SELECT status FROM memories WHERE id='mem_locked'", [], |r| r.get(0)).unwrap();
        assert_eq!(locked_status, "locked");
    }

    #[test]
    fn apply_ops_limits_batch_to_five_and_reports_overflow() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let mut conn = db.conn();
        let turn_ids = vec!["turn_1".to_string()];
        let mut turn_messages = HashMap::new();
        turn_messages.insert("turn_1".to_string(), "她喜欢雨天".to_string());
        let ops: Vec<Value> = (0..6).map(|i| json!({
            "op":"add","type":"cognition","content":format!("认知{i}"),
            "keywords":[format!("词{i}"),"借伞"],"aliases":[],
            "evidence":{"quote":"她喜欢雨天","turn_id":"turn_1"},
            "confidence":0.8,"importance":0.5
        })).collect();
        let parsed = json!({"ops": ops});
        let applied = apply_ok(&mut conn, &parsed, &turn_ids, &turn_messages);
        assert_eq!(applied.accepted, 5);
        assert_eq!(applied.rejected, 1);
        assert_eq!(applied.memory_ids.len(), 5);
        assert_eq!(applied.review.len(), 6);
        let overflow = applied.review.iter().find(|r| r["index"].as_i64() == Some(5)).unwrap();
        assert_eq!(overflow["status"].as_str(), Some("rejected"));
        assert_eq!(overflow["reason"].as_str(), Some("too_many_ops"));
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM memories WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 5);
        let job_count: i64 = conn.query_row("SELECT COUNT(*) FROM jobs WHERE character_id='c1' AND type='persona_aggregate'", [], |r| r.get(0)).unwrap();
        assert_eq!(job_count, 1);
    }

    #[test]
    fn persona_profile_versions_normalization_and_stage_snapshot() {
        let db = TempDb::new();
        let mut conn = db.conn();
        seed_character(&conn, "c1");
        let first = vec![json!({"field":"traits","value":"温柔","value_normalized":"温柔","status":"observed","confidence":0.8,"evidence_ids":["m1"],"origin":"seed"})];
        let second = vec![
            first[0].clone(),
            json!({"field":"goals","value":"学画画","value_normalized":"学画画","status":"observed","confidence":0.9,"evidence_ids":["m2","m3"],"origin":"observed"}),
        ];
        let tx = conn.transaction().unwrap();
        assert_eq!(write_profile(&tx, "c1", &first).unwrap(), 1);
        tx.commit().unwrap();
        let tx = conn.transaction().unwrap();
        assert_eq!(write_profile(&tx, "c1", &second).unwrap(), 2);
        tx.commit().unwrap();
        let (items, version) = load_latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(version, 2);
        assert_eq!(items.len(), 2);
        let goal = items.iter().find(|i| i["field"].as_str() == Some("goals")).unwrap();
        assert_eq!(goal["value"].as_str(), Some("学画画"));
        assert_eq!(goal["origin"].as_str(), Some("observed"));
        assert_eq!(goal["evidence_ids"], json!(["m2", "m3"]));
        assert_eq!(persona_normalize("  ＡＢＣ　ＤＥＦ "), "abc def");
        assert_eq!(persona_normalize("  "), "");

        conn.execute("UPDATE characters SET seed_json=?, training_stage='松动' WHERE id='c1'", params![r#"{"identity":"学生"}"#]).unwrap();
        let snapshot_c1 = match persona_stage_snapshot(&conn, "c1") { Ok(v) => v, Err(_) => panic!("snapshot failed") };
        assert_eq!(snapshot_c1, (true, 2));
        seed_character(&conn, "c2");
        conn.execute("UPDATE characters SET seed_json='{}', training_stage='未知' WHERE id='c2'", []).unwrap();
        let snapshot_c2 = match persona_stage_snapshot(&conn, "c2") { Ok(v) => v, Err(_) => panic!("snapshot failed") };
        assert_eq!(snapshot_c2, (false, 0));
        match persona_stage_snapshot(&conn, "ghost") {
            Err(WorkError::Fatal(code)) => assert_eq!(code, "character_not_found"),
            _ => panic!("missing character should be fatal"),
        }
    }

    #[test]
    fn evidence_stability_requires_two_memories_and_two_turns() {
        let db = TempDb::new();
        let conn = db.conn();
        seed_character(&conn, "c1");
        // schema 触发器要求 observed 记忆自身至少跨 2 个不同轮次，因此“多条记忆但同轮/无轮次”
        // 用 inferred 记忆构造，验证人格稳定门槛仍只看不同记忆数与轮次并集；m3/m6 为合法 observed。
        insert_persona_memory(&conn, "m1", "inferred", 0.8, "2026-01-01T00:00:00.000Z", &["turn_a"]);
        insert_persona_memory(&conn, "m2", "inferred", 0.8, "2026-01-02T00:00:00.000Z", &["turn_a"]);
        insert_persona_memory(&conn, "m3", "observed", 0.8, "2026-02-01T00:00:00.000Z", &["turn_b", "turn_b2"]);
        insert_persona_memory(&conn, "m4", "inferred", 0.8, "2026-02-02T00:00:00.000Z", &[]);
        insert_persona_memory(&conn, "m5", "inferred", 0.8, "2026-02-03T00:00:00.000Z", &[]);
        insert_persona_memory(&conn, "m6", "observed", 0.8, "2026-03-01T00:00:00.000Z", &["turn_c", "turn_d"]);
        let metas = db_metas(&conn, &["m1", "m2", "m3", "m4", "m5", "m6"]);

        // 单条证据只保留 inferred 候选。
        let one = merge_persona_items(&[], &[proposal_item("traits", "温柔", 0.9, &["m1"])], &metas);
        assert_eq!(one.items.len(), 1);
        assert_eq!(one.items[0]["status"].as_str(), Some("inferred"));

        // 2 条不同记忆但同一轮次仍不能证明跨轮，保持 inferred。
        let same_turn = merge_persona_items(&one.items, &[proposal_item("traits", "温柔", 0.9, &["m1", "m2"])], &metas);
        assert_eq!(same_turn.items.len(), 1);
        assert_eq!(same_turn.items[0]["evidence_ids"], json!(["m1", "m2"]));
        assert_eq!(same_turn.items[0]["status"].as_str(), Some("inferred"));

        // 第 3 条记忆（合法 observed，自身跨 2 轮）提供另一轮次后，累计 3 条记忆跨 ≥2 轮，升级 observed。
        let cross_turn = merge_persona_items(&same_turn.items, &[proposal_item("traits", "温柔", 0.9, &["m3"])], &metas);
        assert_eq!(cross_turn.items.len(), 1);
        assert_eq!(cross_turn.items[0]["evidence_ids"], json!(["m1", "m2", "m3"]));
        assert_eq!(cross_turn.items[0]["status"].as_str(), Some("observed"));

        // 无 source_turns 的证据不能证明跨轮，即使有 2 条不同记忆也保持 inferred。
        let no_turns = merge_persona_items(&[], &[proposal_item("habits", "夜跑", 0.9, &["m4", "m5"])], &metas);
        assert_eq!(no_turns.items[0]["status"].as_str(), Some("inferred"));

        // 单条 observed 记忆即使本身带 2 个不同轮次，也只是 1 条记忆；人格稳定门槛仍要求 ≥2 条不同记忆。
        let single_memory_two_turns = merge_persona_items(&[], &[proposal_item("values", "守约", 0.95, &["m6"])], &metas);
        assert_eq!(single_memory_two_turns.items.len(), 1);
        assert_eq!(single_memory_two_turns.items[0]["evidence_ids"], json!(["m6"]));
        assert_eq!(single_memory_two_turns.items[0]["status"].as_str(), Some("inferred"));
    }

    #[test]
    fn same_value_evidence_merges_without_duplicate() {
        let db = TempDb::new();
        let conn = db.conn();
        seed_character(&conn, "c1");
        insert_persona_memory(&conn, "m1", "observed", 0.8, "2026-01-01T00:00:00.000Z", &["turn_a", "turn_a2"]);
        insert_persona_memory(&conn, "m2", "observed", 0.8, "2026-02-01T00:00:00.000Z", &["turn_b", "turn_b2"]);
        let metas = db_metas(&conn, &["m1", "m2"]);
        let current = vec![json!({"field":"traits","value":"温柔","value_normalized":"温柔","status":"inferred","confidence":0.6,"evidence_ids":["m1"],"origin":"observed"})];
        let outcome = merge_persona_items(&current, &[proposal_item("traits", "温柔", 0.8, &["m1", "m2"])], &metas);
        assert_eq!(outcome.items.len(), 1);
        assert_eq!(outcome.items[0]["evidence_ids"], json!(["m1", "m2"]));
        assert_eq!(outcome.items[0]["confidence"].as_f64(), Some(0.8));
        assert_eq!(outcome.items[0]["status"].as_str(), Some("observed"));
        assert!(outcome.rejected.is_empty());
    }

    #[test]
    fn conflict_arbitration_requires_clear_score_lead_and_protects_locked() {
        let db = TempDb::new();
        let conn = db.conn();
        seed_character(&conn, "c1");
        insert_persona_memory(&conn, "old1", "observed", 0.9, "2026-01-01T00:00:00.000Z", &["t1", "t1b"]);
        insert_persona_memory(&conn, "old2", "observed", 0.9, "2026-01-16T00:00:00.000Z", &["t2", "t2b"]);
        insert_persona_memory(&conn, "old3", "observed", 0.9, "2026-02-15T00:00:00.000Z", &["t3", "t3b"]);
        // observed 置信度下限是 0.8；弱新值改用 inferred 0.6 表达。
        insert_persona_memory(&conn, "weak_new", "inferred", 0.6, "2026-02-20T00:00:00.000Z", &["t4"]);
        insert_persona_memory(&conn, "weak_old", "inferred", 0.5, "2026-01-01T00:00:00.000Z", &["t5"]);
        insert_persona_memory(&conn, "strong_new1", "observed", 0.9, "2026-01-05T00:00:00.000Z", &["t6", "t6b"]);
        insert_persona_memory(&conn, "strong_new2", "observed", 0.9, "2026-02-01T00:00:00.000Z", &["t7", "t7b"]);
        insert_persona_memory(&conn, "strong_new3", "observed", 0.9, "2026-02-10T00:00:00.000Z", &["t8", "t8b"]);
        let metas = db_metas(&conn, &["old1", "old2", "old3", "weak_new", "weak_old", "strong_new1", "strong_new2", "strong_new3"]);

        // 强旧值不被弱新值覆盖。
        let old_strong = json!({"field":"traits","value":"冷静","value_normalized":"冷静","status":"observed","confidence":0.9,"evidence_ids":["old1","old2","old3"],"origin":"observed"});
        let weak_new = proposal_item("traits", "冲动", 0.6, &["weak_new"]);
        let rejected = merge_persona_items(&[old_strong.clone()], &[weak_new.clone()], &metas);
        assert_eq!(rejected.rejected.len(), 1);
        assert_eq!(rejected.rejected[0]["reason"].as_str(), Some("conflict_not_dominant"));
        assert!(rejected.rejected[0]["detail"].as_str().unwrap_or("").contains("conflict_not_dominant"));
        assert!(!rejected.verdicts.is_empty());
        assert!(!rejected.items.iter().any(|i| i["value_normalized"].as_str() == Some("冲动")));
        let old_after = rejected.items.iter().find(|i| i["value_normalized"].as_str() == Some("冷静")).unwrap();
        assert_eq!(old_after["status"].as_str(), Some("observed"));
        let new_score = persona_item_score(&weak_new, &metas);
        let old_score = persona_item_score(&old_strong, &metas);
        assert!(!score_leads(new_score, old_score));

        // 弱旧值可被强新值替代，旧值标 deprecated。
        let old_weak = json!({"field":"traits","value":"胆小","value_normalized":"胆小","status":"inferred","confidence":0.5,"evidence_ids":["weak_old"],"origin":"observed"});
        let strong_new = proposal_item("traits", "勇敢", 0.9, &["strong_new1","strong_new2","strong_new3"]);
        let replaced = merge_persona_items(&[old_weak.clone()], &[strong_new.clone()], &metas);
        assert!(replaced.rejected.is_empty());
        let old_deprecated = replaced.items.iter().find(|i| i["value_normalized"].as_str() == Some("胆小")).unwrap();
        let new_active = replaced.items.iter().find(|i| i["value_normalized"].as_str() == Some("勇敢")).unwrap();
        assert_eq!(old_deprecated["status"].as_str(), Some("deprecated"));
        assert_eq!(new_active["status"].as_str(), Some("observed"));
        assert!(score_leads(persona_item_score(&strong_new, &metas), persona_item_score(&old_weak, &metas)));
        assert!(replaced.verdicts.iter().any(|v| v["reason"].as_str().unwrap_or("").starts_with("conflict_superseded")));

        // locked 冲突直接保留 locked，不写入替代值，也不改证据。
        let locked = json!({"field":"traits","value":"冷静","value_normalized":"冷静","status":"locked","confidence":0.9,"evidence_ids":["old1"],"origin":"seed"});
        let locked_conflict = merge_persona_items(&[locked.clone()], &[strong_new], &metas);
        assert_eq!(locked_conflict.rejected.len(), 1);
        assert_eq!(locked_conflict.rejected[0]["reason"].as_str(), Some("locked_conflict"));
        let locked_after = locked_conflict.items.iter().find(|i| i["value_normalized"].as_str() == Some("冷静")).unwrap();
        assert_eq!(locked_after["status"].as_str(), Some("locked"));
        assert_eq!(locked_after["evidence_ids"], json!(["old1"]));
        assert!(!locked_conflict.items.iter().any(|i| i["value_normalized"].as_str() == Some("勇敢")));
    }

    #[test]
    fn persona_merge_preserves_locks_unions_evidence_and_caps_fields() {
        let db = TempDb::new();
        let conn = db.conn();
        seed_character(&conn, "c1");
        insert_persona_memory(&conn, "m1", "observed", 0.8, "2026-01-01T00:00:00.000Z", &["turn_a", "turn_a2"]);
        insert_persona_memory(&conn, "m2", "observed", 0.8, "2026-01-02T00:00:00.000Z", &["turn_a", "turn_a2"]);
        insert_persona_memory(&conn, "m3", "observed", 0.8, "2026-02-01T00:00:00.000Z", &["turn_b", "turn_b2"]);
        insert_persona_memory(&conn, "m4", "observed", 0.8, "2026-02-02T00:00:00.000Z", &["turn_c", "turn_c2"]);
        insert_persona_memory(&conn, "m5", "observed", 0.8, "2026-02-03T00:00:00.000Z", &["turn_d", "turn_d2"]);
        insert_persona_memory(&conn, "m6", "observed", 0.8, "2026-02-04T00:00:00.000Z", &["turn_e", "turn_e2"]);
        let metas = db_metas(&conn, &["m1", "m2", "m3", "m4", "m5", "m6"]);
        let current = vec![
            json!({"field":"traits","value":"温柔","value_normalized":"温柔","status":"locked","confidence":0.8,"evidence_ids":["m1"]}),
            json!({"field":"habits","value":"喝茶","value_normalized":"喝茶","status":"inferred","confidence":0.5,"evidence_ids":["m2"]}),
            json!({"field":"values","value":"冷静","value_normalized":"冷静","status":"locked","confidence":0.7,"evidence_ids":["m4"]}),
            json!({"field":"values","value":"冷静","value_normalized":"冷静","status":"observed","confidence":0.9,"evidence_ids":["m5"]}),
        ];
        let accepted = vec![
            json!({"field":"traits","value":"温柔","value_normalized":"温柔","status":"observed","confidence":0.95,"evidence_ids":["m3"],"origin":"observed"}),
            json!({"field":"habits","value":"喝茶","value_normalized":"喝茶","status":"observed","confidence":0.9,"evidence_ids":["m3"],"origin":"observed"}),
            json!({"field":"goals","value":"学画画","value_normalized":"学画画","status":"observed","confidence":0.6,"evidence_ids":["m6"],"origin":"observed"}),
        ];
        let outcome = merge_persona_items(&current, &accepted, &metas);
        let merged = outcome.items;
        assert_eq!(merged.len(), 4);
        let gentle = merged.iter().find(|i| i["field"].as_str() == Some("traits") && i["value_normalized"].as_str() == Some("温柔")).unwrap();
        assert_eq!(gentle["status"].as_str(), Some("locked"));
        // locked 同值也完全保持原样：不追加证据、不提高置信度。
        assert_eq!(gentle["confidence"].as_f64(), Some(0.8));
        assert_eq!(gentle["evidence_ids"], json!(["m1"]));
        let tea = merged.iter().find(|i| i["field"].as_str() == Some("habits")).unwrap();
        assert_eq!(tea["status"].as_str(), Some("observed"));
        assert_eq!(tea["confidence"].as_f64(), Some(0.9));
        assert_eq!(tea["evidence_ids"], json!(["m2", "m3"]));
        let calm = merged.iter().find(|i| i["field"].as_str() == Some("values") && i["value_normalized"].as_str() == Some("冷静")).unwrap();
        assert_eq!(calm["status"].as_str(), Some("locked"));
        // 同字段同值的重复 observed 条目也不能把证据/置信度并入 locked 条目。
        assert_eq!(calm["confidence"].as_f64(), Some(0.7));
        assert_eq!(calm["evidence_ids"], json!(["m4"]));
        assert!(merged.iter().any(|i| i["field"].as_str() == Some("goals") && i["value_normalized"].as_str() == Some("学画画")));

        let mut many: Vec<Value> = vec![
            json!({"field":"traits","value":"锁定项","value_normalized":"锁定项","status":"locked","confidence":0.9,"evidence_ids":[]}),
            json!({"field":"traits","value":"淘汰项","value_normalized":"淘汰项","status":"inferred","confidence":0.2,"evidence_ids":[]}),
        ];
        for i in 0..11 {
            many.push(json!({"field":"traits","value":format!("特质{i}"),"value_normalized":format!("特质{i}"),"status":"observed","confidence":0.8,"evidence_ids":[]}));
        }
        let capped = merge_persona_items(&many, &[], &metas).items;
        let traits: Vec<&Value> = capped.iter().filter(|i| i["field"].as_str() == Some("traits")).collect();
        assert_eq!(traits.len(), 12);
        assert!(traits.iter().any(|i| i["value_normalized"].as_str() == Some("锁定项") && i["status"].as_str() == Some("locked")));
        assert!(!traits.iter().any(|i| i["value_normalized"].as_str() == Some("淘汰项")));
    }


    #[test]
    fn locked_item_keeps_all_fields_when_same_value_proposal_merges() {
        let db = TempDb::new();
        let conn = db.conn();
        seed_character(&conn, "c1");
        insert_persona_memory(&conn, "m_locked", "observed", 0.8, "2026-01-01T00:00:00.000Z", &["turn_a", "turn_a2"]);
        insert_persona_memory(&conn, "m_new1", "observed", 0.9, "2026-02-01T00:00:00.000Z", &["turn_b", "turn_b2"]);
        insert_persona_memory(&conn, "m_new2", "observed", 0.9, "2026-02-02T00:00:00.000Z", &["turn_c", "turn_c2"]);
        let metas = db_metas(&conn, &["m_locked", "m_new1", "m_new2"]);
        let locked = json!({"field":"traits","value":"冷静","value_normalized":"冷静","status":"locked","confidence":0.65,"evidence_ids":["m_locked"],"origin":"seed"});
        let proposal = proposal_item("traits", "冷静", 0.99, &["m_new1", "m_new2"]);
        let outcome = merge_persona_items(&[locked.clone()], &[proposal.clone()], &metas);
        assert_eq!(outcome.items.len(), 1);
        let after = &outcome.items[0];
        assert_eq!(after["value"], locked["value"]);
        assert_eq!(after["value_normalized"], locked["value_normalized"]);
        assert_eq!(after["status"], locked["status"]);
        assert_eq!(after["confidence"], locked["confidence"]);
        assert_eq!(after["evidence_ids"], locked["evidence_ids"]);
        assert!(outcome.rejected.is_empty());
    }

    #[test]
    fn multiple_locked_items_allow_same_value_and_reject_only_all_different() {
        let current = vec![
            // 首个 locked 为异值，同值 locked 在后面：旧实现只看第一个会误拒。
            json!({"field":"traits","value":"宽容","value_normalized":"宽容","status":"locked","confidence":0.9,"evidence_ids":["m2"],"origin":"seed"}),
            json!({"field":"traits","value":"Kind","value_normalized":"kind","status":"locked","confidence":0.8,"evidence_ids":["m1"],"origin":"seed"}),
        ];
        let metas = HashMap::new();
        // 同字段多个 locked：只要存在一个同值 locked（按统一 norm 命中全角大写写法）就原样通过，不改任何 locked，也不新增条目。
        let same = merge_persona_items(&current, &[proposal_item("traits", "ＫＩＮＤ", 0.99, &["m3"])], &metas);
        assert!(same.rejected.is_empty(), "存在同值 locked 时不应再因其他 locked 异值拒绝");
        assert_eq!(same.items.len(), 2);
        let kind = same.items.iter().find(|i| i["value_normalized"].as_str() == Some("kind")).unwrap();
        assert_eq!(kind["status"].as_str(), Some("locked"));
        assert_eq!(kind["confidence"].as_f64(), Some(0.8));
        assert_eq!(kind["evidence_ids"], json!(["m1"]));
        let tolerant = same.items.iter().find(|i| i["value_normalized"].as_str() == Some("宽容")).unwrap();
        assert_eq!(tolerant["status"].as_str(), Some("locked"));
        assert_eq!(tolerant["evidence_ids"], json!(["m2"]));
        // 全部 locked 均为异值时拒绝 locked_conflict，不写入新值。
        let diff = merge_persona_items(&current, &[proposal_item("traits", "勇敢", 0.99, &["m3"])], &metas);
        assert_eq!(diff.rejected.len(), 1);
        assert_eq!(diff.rejected[0]["reason"].as_str(), Some("locked_conflict"));
        assert!(!diff.items.iter().any(|i| i["value_normalized"].as_str() == Some("勇敢")));
        assert_eq!(diff.items.iter().filter(|i| i["status"].as_str() == Some("locked")).count(), 2);
    }

    #[test]
    fn memory_merge_cross_two_turns_is_memory_layer_only_and_persona_needs_two_memories() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let mut conn = db.conn();
        // 记忆层：一条 inferred 记忆合并来自另一轮的证据后，按“跨多轮证据”分支升级 observed（需求分支）。
        let turn_ids = vec!["turn_1".to_string()];
        let mut turn_messages = HashMap::new();
        turn_messages.insert("turn_1".to_string(), "她喜欢雨天借伞".to_string());
        let parsed = json!({"ops": [
            {"op":"add","type":"cognition","content":"她喜欢雨天借伞","keywords":["雨伞","下雨"],"aliases":[],"evidence":{"quote":"雨天借伞","turn_id":"turn_1"},"confidence":0.9,"importance":0.7}
        ]});
        let applied = apply_ok(&mut conn, &parsed, &turn_ids, &turn_messages);
        assert_eq!(applied.accepted, 1);
        let mid = applied.memory_ids[0].clone();
        let turn_ids2 = vec!["turn_2".to_string()];
        let mut turn_messages2 = HashMap::new();
        turn_messages2.insert("turn_2".to_string(), "她补充说：伞是红色的".to_string());
        let parsed2 = json!({"ops": [
            {"op":"merge","type":"cognition","content":"忽略","target_id":mid,"keywords":["红伞","借伞"],"aliases":[],"evidence":{"quote":"伞是红色的","turn_id":"turn_2"},"confidence":0.95,"importance":0.9}
        ]});
        let applied2 = apply_ok(&mut conn, &parsed2, &turn_ids2, &turn_messages2);
        assert_eq!(applied2.accepted, 1);
        let (memory_status, turns_raw): (String, String) = conn.query_row(
            "SELECT status, source_turns FROM memories WHERE id=?", params![mid], |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(memory_status, "observed", "记忆 merge 跨 2 轮按跨多轮证据分支升级 observed");
        assert_eq!(serde_json::from_str::<Value>(&turns_raw).unwrap(), json!(["turn_1", "turn_2"]));
        // 人格层门槛独立判定：这仍只是 1 条 observed 记忆（即使带 2 个轮次），新人格条目必须是 inferred。
        let meta = db_metas(&conn, &[mid.as_str()]);
        let outcome = merge_persona_items(&[], &[proposal_item("traits", "爱借伞", 0.95, &[mid.as_str()])], &meta);
        assert_eq!(outcome.items.len(), 1);
        assert_eq!(outcome.items[0]["status"].as_str(), Some("inferred"), "单条 observed 记忆即使跨 2 轮，也不能单独让人格条目变 observed");
        assert_eq!(outcome.items[0]["evidence_ids"], json!([mid]));
    }

    #[test]
    fn persona_verdict_write_failure_is_best_effort_and_profile_still_commits() {
        let db = TempDb::new();
        let mut conn = db.conn();
        seed_character(&conn, "c1");
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).unwrap();
        // 模拟裁决表缺失/不可写场景：best-effort 写入被忽略，后续 profile 写入与提交继续完成。
        tx.execute("DROP TABLE persona_verdicts", []).unwrap();
        let verdicts = vec![json!({"memory_id":"m1","field":"traits","value_normalized":"温柔","reason":"conflict_not_dominant"})];
        record_persona_verdicts_best_effort(&tx, "c1", &verdicts);
        let items = vec![json!({"field":"traits","value":"温柔","value_normalized":"温柔","status":"inferred","confidence":0.8,"evidence_ids":["m1"],"origin":"observed"})];
        let version = write_profile(&tx, "c1", &items).expect("verdict failure must not block profile write");
        tx.commit().expect("verdict failure must not roll back the transaction");
        assert_eq!(version, 1);
        let profiles: i64 = conn.query_row("SELECT COUNT(*) FROM persona_profiles WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        let items_count: i64 = conn.query_row("SELECT COUNT(*) FROM persona_items WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(profiles, 1);
        assert_eq!(items_count, 1);
    }

    fn insert_legacy_extract_profile(conn: &Connection, cid: &str, pid: &str, version: i64) {
        conn.execute(
            "INSERT INTO persona_profiles(id,character_id,version,profile_json,created_at) VALUES(?,?,?,?,?)",
            params![pid, cid, version, r#"{"version":1,"generated_at":"2026-01-01T00:00:00.000Z","summary":"旧库"}"#, "2026-01-01T00:00:00.000Z"],
        ).unwrap();
    }

    fn insert_legacy_extract_item(
        conn: &Connection, cid: &str, pid: &str, id: &str, field: &str, value: &str, norm: &str,
        status: &str, confidence: f64, evidence_ids: &str, origin: &str,
    ) {
        conn.execute(
            "INSERT INTO persona_items(id,character_id,profile_id,field,value,value_normalized,status,confidence,evidence_ids,created_at,origin) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
            params![id, cid, pid, field, value, norm, status, confidence, evidence_ids, "2026-01-01T00:00:00.000Z", origin],
        ).unwrap();
    }

    #[test]
    fn legacy_stored_norm_locked_same_value_passes_and_key_exists_uses_effective_norm() {
        let db = TempDb::new();
        let conn = db.conn();
        seed_character(&conn, "c1");
        // observed 记忆满足触发器：>=2 个不同 source_turns、confidence >= 0.8。
        insert_persona_memory(&conn, "m1", "observed", 0.8, "2026-01-01T00:00:00.000Z", &["turn_a", "turn_a2"]);
        insert_persona_memory(&conn, "m2", "observed", 0.8, "2026-02-01T00:00:00.000Z", &["turn_b", "turn_b2"]);
        insert_legacy_extract_profile(&conn, "c1", "per_legacy_extract", 1);
        insert_legacy_extract_item(&conn, "c1", "per_legacy_extract", "pet_locked_cautious", "values", "慎重", "慎重", "locked", 0.7, "[\"m1\"]", "seed");
        insert_legacy_extract_item(&conn, "c1", "per_legacy_extract", "pet_locked_kind", "traits", "Kind", "Kind", "locked", 0.7, "[\"m2\"]", "seed");
        insert_legacy_extract_item(&conn, "c1", "per_legacy_extract", "pet_old_observed", "habits", "慎重", "慎重", "observed", 0.8, "[\"m1\",\"m2\"]", "observed");
        let (current, version) = load_latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(version, 1);
        assert_eq!(current.len(), 3);
        let metas = db_metas(&conn, &["m1", "m2"]);

        // key_exists：旧库 stored norm 是旧写法时，仍按有效 norm 命中已有条目。
        assert!(persona_key_exists(&current, "values", "谨慎"));
        assert!(persona_key_exists(&current, "traits", "kind"));
        assert!(persona_key_exists(&current, "habits", "谨慎"));
        assert!(!persona_key_exists(&current, "traits", "勇敢"));

        // 同值 locked：旧写法 "慎重"/"Kind" 与新写法命中有效 norm，放行且完全不动 locked 行。
        let before_locked = current.iter().find(|i| i["field"].as_str() == Some("values")).unwrap().clone();
        let cautious = proposal_item("values", "谨慎", 0.99, &["m1", "m2"]);
        let kind = proposal_item("traits", "ＫＩＮＤ", 0.99, &["m2"]);
        let outcome = merge_persona_items(&current, &[cautious, kind], &metas);
        assert!(outcome.rejected.is_empty(), "旧库等价写法命中 locked 同值必须放行");
        assert_eq!(outcome.items.len(), 3, "同值命中不得新增重复条目");
        let locked_after = outcome.items.iter().find(|i| i["field"].as_str() == Some("values") && i["status"].as_str() == Some("locked")).unwrap();
        assert_eq!(locked_after["value"].as_str(), Some("慎重"));
        assert_eq!(locked_after["value_normalized"].as_str(), Some("慎重"), "locked 只读不改 stored 列");
        assert_eq!(locked_after["status"], before_locked["status"]);
        assert_eq!(locked_after["confidence"], before_locked["confidence"]);
        assert_eq!(locked_after["evidence_ids"], before_locked["evidence_ids"]);
        let kind_after = outcome.items.iter().find(|i| i["field"].as_str() == Some("traits") && i["status"].as_str() == Some("locked")).unwrap();
        assert_eq!(kind_after["value_normalized"].as_str(), Some("Kind"), "locked stored norm 保持旧库原样");
        // 有效 norm 签名与旧 profile 一致：等价写法不触发 changed（不应误写新版本）。
        assert_eq!(persona_items_signature(&outcome.items), persona_items_signature(&current));

        // 全部 locked 均为异值：仍按 locked_conflict 拒绝。
        let diff = merge_persona_items(&current, &[proposal_item("values", "勇敢", 0.99, &["m1", "m2"])], &metas);
        assert_eq!(diff.rejected.len(), 1);
        assert_eq!(diff.rejected[0]["reason"].as_str(), Some("locked_conflict"));
    }

    #[test]
    fn legacy_stored_norm_same_value_proposal_merges_without_duplicate() {
        let db = TempDb::new();
        let conn = db.conn();
        seed_character(&conn, "c1");
        insert_persona_memory(&conn, "m1", "observed", 0.8, "2026-01-01T00:00:00.000Z", &["turn_a", "turn_a2"]);
        insert_persona_memory(&conn, "m2", "observed", 0.8, "2026-02-01T00:00:00.000Z", &["turn_b", "turn_b2"]);
        insert_legacy_extract_profile(&conn, "c1", "per_legacy_same", 1);
        insert_legacy_extract_item(&conn, "c1", "per_legacy_same", "pet_old_kind", "traits", "Kind", "Kind", "observed", 0.8, "[\"m1\"]", "observed");
        let (current, _version) = load_latest_persona_items(&conn, "c1").unwrap();
        let metas = db_metas(&conn, &["m1", "m2"]);

        let outcome = merge_persona_items(&current, &[proposal_item("traits", "kind", 0.9, &["m1", "m2"])], &metas);
        assert!(outcome.rejected.is_empty());
        assert_eq!(outcome.items.len(), 1, "旧库 Kind 与新提案 kind 按有效 norm 合并，不得重复");
        let merged = &outcome.items[0];
        assert_eq!(merged["value"].as_str(), Some("Kind"), "旧条目原显示值保留");
        assert_eq!(merged["value_normalized"].as_str(), Some("kind"), "非 locked 条目写入时规范化为有效 norm");
        assert_eq!(merged["evidence_ids"], json!(["m1", "m2"]));
        assert_eq!(merged["status"].as_str(), Some("observed"));
        let again = merge_persona_items(&outcome.items, &[], &metas);
        assert_eq!(again.items.len(), 1);
        assert_eq!(persona_items_signature(&again.items), persona_items_signature(&outcome.items));
    }

    #[test]
    fn legacy_stored_norm_dedupe_keeps_strong_item_and_unions_evidence() {
        let db = TempDb::new();
        let conn = db.conn();
        seed_character(&conn, "c1");
        insert_persona_memory(&conn, "m1", "observed", 0.8, "2026-01-01T00:00:00.000Z", &["turn_a", "turn_a2"]);
        insert_persona_memory(&conn, "m2", "observed", 0.8, "2026-02-01T00:00:00.000Z", &["turn_b", "turn_b2"]);
        insert_legacy_extract_profile(&conn, "c1", "per_legacy_dup", 1);
        // 旧库 stored norm 不同（"慎重"/"谨慎"）导致同一有效 norm 出现两条。
        insert_legacy_extract_item(&conn, "c1", "per_legacy_dup", "pet_dup_observed", "traits", "慎重", "慎重", "observed", 0.8, "[\"m1\"]", "observed");
        insert_legacy_extract_item(&conn, "c1", "per_legacy_dup", "pet_dup_inferred", "traits", "谨慎", "谨慎", "inferred", 0.6, "[\"m2\"]", "observed");
        insert_legacy_extract_item(&conn, "c1", "per_legacy_dup", "pet_kind", "traits", "Kind", "Kind", "observed", 0.8, "[\"m1\"]", "observed");
        let (current, _version) = load_latest_persona_items(&conn, "c1").unwrap();
        assert_eq!(current.len(), 3);
        let metas = db_metas(&conn, &["m1", "m2"]);

        let outcome = merge_persona_items(&current, &[], &metas);
        assert!(outcome.rejected.is_empty());
        assert_eq!(outcome.items.len(), 2, "慎重/谨慎 按有效 norm 合并，Kind 保留为独立组");
        let cautious: Vec<&Value> = outcome.items.iter().filter(|i| i["field"].as_str() == Some("traits") && effective_persona_norm(i) == "谨慎").collect();
        assert_eq!(cautious.len(), 1, "同有效 norm 不得重复");
        assert_eq!(cautious[0]["value"].as_str(), Some("慎重"), "保留强证据项的原值");
        assert_eq!(cautious[0]["status"].as_str(), Some("observed"), "保留 observed 强项");
        assert_eq!(cautious[0]["confidence"].as_f64(), Some(0.8));
        assert_eq!(cautious[0]["evidence_ids"], json!(["m1", "m2"]), "重复项证据合并而非丢失");
        let kind = outcome.items.iter().find(|i| i["field"].as_str() == Some("traits") && effective_persona_norm(i) == "kind").unwrap();
        assert_eq!(kind["value"].as_str(), Some("Kind"));
        assert_eq!(kind["value_normalized"].as_str(), Some("kind"), "非 locked 旧行规范为有效 norm");
    }

    // ===== 第10项：人格聚合入队节流（窗口合并/去重/延迟可执行）=====

    #[test]
    fn persona_aggregate_enqueue_merges_two_accepted_batches_within_window_and_dedups() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        env.set("PERSONA_AGGREGATE_WINDOW_S", "120");
        env.set("PERSONA_AGGREGATE_MIN_EVIDENCE", "1");
        let mut conn = db.conn();
        let before_ms = Utc::now().timestamp_millis();
        let turn_ids = vec!["turn_1".to_string()];
        let mut turn_messages = HashMap::new();
        turn_messages.insert("turn_1".to_string(), "她喜欢雨天借伞".to_string());
        let parsed = json!({"ops": [
            {"op":"add","type":"cognition","content":"她喜欢雨天借伞","keywords":["雨伞","下雨"],"aliases":["伞"],"evidence":{"quote":"雨天借伞","turn_id":"turn_1"},"confidence":0.9,"importance":0.7}
        ]});
        let applied = apply_ok(&mut conn, &parsed, &turn_ids, &turn_messages);
        assert_eq!(applied.accepted, 1);
        let mid = applied.memory_ids[0].clone();
        let (jid1, avail1, chat1, payload1): (String, String, Option<String>, String) = conn.query_row(
            "SELECT id, available_at, chat_id, payload_json FROM jobs WHERE character_id='c1' AND type='persona_aggregate' AND status='queued'",
            [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        ).unwrap();
        assert_eq!(chat1.as_deref(), Some("ch1"));
        let payload1: Value = serde_json::from_str(&payload1).unwrap();
        assert_eq!(payload1["memory_ids"], json!([mid.clone()]));
        let avail_ms = rfc3339_ms(&avail1).expect("available_at 应为 RFC3339");
        assert!(avail_ms >= before_ms + 119_000, "窗口 120 秒：available_at 应设到约 120 秒后");
        assert!(avail_ms <= Utc::now().timestamp_millis() + 121_000);
        assert!(claim_next(&db.path).unwrap().is_none(), "窗口未到前 queued persona_aggregate 不应被 claim");

        // 第二次 accepted（merge 同一记忆，memory_ids 与上次重复）：窗口内合并到同一作业，去重且不顺延 available_at。
        let turn_ids2 = vec!["turn_2".to_string()];
        let mut turn_messages2 = HashMap::new();
        turn_messages2.insert("turn_2".to_string(), "她补充说：伞是红色的".to_string());
        let parsed2 = json!({"ops": [
            {"op":"merge","type":"cognition","content":"忽略","target_id":mid.clone(),"keywords":["红伞","借伞"],"aliases":[],"evidence":{"quote":"伞是红色的","turn_id":"turn_2"},"confidence":0.95,"importance":0.9}
        ]});
        let applied2 = apply_ok(&mut conn, &parsed2, &turn_ids2, &turn_messages2);
        assert_eq!(applied2.accepted, 1);
        assert_eq!(applied2.memory_ids, vec![mid.clone()]);
        let rows: Vec<(String, String, Option<String>)> = {
            let mut stmt = conn.prepare("SELECT id, available_at, chat_id FROM jobs WHERE character_id='c1' AND type='persona_aggregate'").unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(|r| r.unwrap()).collect()
        };
        assert_eq!(rows.len(), 1, "两次 accepted>0 在窗口内只保留一个 queued persona_aggregate");
        assert_eq!(rows[0].0, jid1);
        assert_eq!(rows[0].1, avail1, "合并保留原 available_at，不因新证据无限顺延");
        assert_eq!(rows[0].2.as_deref(), Some("ch1"));
        let merged_payload: Value = serde_json::from_str(
            &conn.query_row("SELECT payload_json FROM jobs WHERE id=?", params![jid1], |r| r.get::<_, String>(0)).unwrap()
        ).unwrap();
        assert_eq!(merged_payload["memory_ids"], json!([mid]), "合并后 memory_ids 去重");
    }

    #[test]
    fn persona_aggregate_enqueue_window_min_evidence_and_claim_after_expiry() {
        let db = TempDb::new();
        let mut conn = db.conn();
        seed_character(&conn, "c1");
        seed_chat(&conn, "c1", "ch1");
        seed_chat(&conn, "c1", "ch2");
        let t0 = Utc::now();
        let jid: String;
        {
            let tx = conn.transaction().unwrap();
            // min_evidence=2：单条证据不足以新建作业。
            assert_eq!(
                enqueue_persona_aggregate_tx(&tx, "c1", Some("ch1"), &["m1".to_string()], t0, 120.0, 2).unwrap(),
                None, "去重证据数低于 min_evidence 时不新建"
            );
            let count: i64 = tx.query_row("SELECT COUNT(*) FROM jobs WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
            assert_eq!(count, 0);
            // 达到阈值（含重复 id，去重后为 2 条）→ 新建，available_at = now + 120s。
            jid = enqueue_persona_aggregate_tx(&tx, "c1", Some("ch1"), &["m1".to_string(), "m2".to_string(), "m1".to_string()], t0, 120.0, 2).unwrap().unwrap();
            // 跨会话（ch2）合并：保留原 chat_id 与 available_at，memory_ids 去重并入。
            let merged = enqueue_persona_aggregate_tx(&tx, "c1", Some("ch2"), &["m2".to_string(), "m3".to_string()], t0 + ChronoDuration::seconds(30), 120.0, 2).unwrap().unwrap();
            assert_eq!(merged, jid);
            // 已有 queued 时，单条新证据即使低于 min_evidence 也继续合并，不做额外阻塞。
            let merged_again = enqueue_persona_aggregate_tx(&tx, "c1", Some("ch2"), &["m4".to_string()], t0 + ChronoDuration::seconds(40), 120.0, 2).unwrap().unwrap();
            assert_eq!(merged_again, jid);
            tx.commit().unwrap();
        }
        let (status, avail, chat, payload_text): (String, String, Option<String>, String) = conn.query_row(
            "SELECT status, available_at, chat_id, payload_json FROM jobs WHERE id=?", params![jid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        ).unwrap();
        assert_eq!(status, "queued");
        assert_eq!(children_len(&payload_text), 4, "m1,m2,m3,m4 去重合并");
        assert_eq!(rfc3339_ms(&avail).unwrap(), t0.timestamp_millis() + 120_000, "保留新建时的 available_at");
        assert_eq!(chat.as_deref(), Some("ch1"), "跨会话合并保留原作业 chat_id");
        let payload: Value = serde_json::from_str(&payload_text).unwrap();
        assert_eq!(payload["memory_ids"], json!(["m1", "m2", "m3", "m4"]));
        assert_eq!(payload["chat_id"].as_str(), Some("ch1"));

        assert!(claim_next(&db.path).unwrap().is_none(), "available_at 在未来时不可 claim");
        // 模拟窗口过期（把 available_at 置为过去），无需真实等待即可 claim。
        conn.execute("UPDATE jobs SET available_at=? WHERE id=?", params![
            (Utc::now() - ChronoDuration::seconds(1)).to_rfc3339_opts(SecondsFormat::Millis, true), jid
        ]).unwrap();
        let claimed = claim_next(&db.path).unwrap().expect("窗口过期后应可 claim");
        assert_eq!(claimed.id, jid);
        assert_eq!(claimed.job_type, "persona_aggregate");

        // 窗口=0：新建即可执行（available_at=now），仍可与已有 queued 合并（上面已验证合并语义）。
        let tx = conn.transaction().unwrap();
        let jid2 = enqueue_persona_aggregate_tx(&tx, "c1", Some("ch1"), &["m9".to_string()], Utc::now(), 0.0, 1).unwrap().unwrap();
        tx.commit().unwrap();
        let claimed2 = claim_next(&db.path).unwrap().expect("窗口=0 新建的作业应立即能 claim");
        assert_eq!(claimed2.id, jid2);
        assert_eq!(claimed2.job_type, "persona_aggregate");
    }

    /// 测试辅助：解析 payload_json 里 memory_ids 的长度。
    fn children_len(payload_text: &str) -> usize {
        serde_json::from_str::<Value>(payload_text).ok()
            .and_then(|v| v.get("memory_ids").and_then(Value::as_array).map(|a| a.len()))
            .unwrap_or(0)
    }

    // ===== 第10项：同一 field 取值冷却 =====

    #[test]
    fn change_is_value_change_only_counts_real_value_changes() {
        assert!(change_is_value_change(&json!({"kind":"added","field":"traits","old_value":null,"new_value":"温柔"})));
        assert!(change_is_value_change(&json!({"kind":"superseded","field":"traits","old_value":"温柔","new_value":"勇敢"})));
        assert!(change_is_value_change(&json!({"kind":"deprecated","field":"traits","old_value":"温柔","new_value":null})));
        assert!(change_is_value_change(&json!({"kind":"updated","field":"traits","old_value":"温柔","new_value":"勇敢"})));
        assert!(!change_is_value_change(&json!({"kind":"updated","field":"traits","old_value":"温柔","new_value":"温柔"})), "同值证据合并不算取值变化");
        assert!(!change_is_value_change(&json!({"kind":"status_changed","field":"traits","old_value":"inferred","new_value":"observed"})), "状态变化不算取值变化");
        assert!(!change_is_value_change(&json!({"kind":"rebuilt","field":"*","old_value":"v1","new_value":"v2"})));
    }

    #[test]
    fn persona_field_cooldown_blocks_value_change_while_allowing_same_value_merge_and_locked() {
        let db = TempDb::new();
        let mut conn = db.conn();
        seed_character(&conn, "c1");
        insert_persona_memory(&conn, "old1", "observed", 0.8, "2026-01-01T00:00:00.000Z", &["t1", "t1b"]);
        insert_persona_memory(&conn, "old2", "observed", 0.8, "2026-01-15T00:00:00.000Z", &["t2", "t2b"]);
        insert_persona_memory(&conn, "n1", "observed", 0.9, "2026-01-05T00:00:00.000Z", &["t3", "t3b"]);
        insert_persona_memory(&conn, "n2", "observed", 0.9, "2026-02-01T00:00:00.000Z", &["t4", "t4b"]);
        insert_persona_memory(&conn, "n3", "observed", 0.9, "2026-02-10T00:00:00.000Z", &["t5", "t5b"]);
        insert_persona_memory(&conn, "s1", "observed", 0.9, "2026-02-20T00:00:00.000Z", &["t6", "t6b"]);
        let v1_items = vec![
            json!({"field":"traits","value":"温柔","value_normalized":"温柔","status":"observed","confidence":0.6,"evidence_ids":["old1","old2"],"origin":"observed"}),
            json!({"field":"values","value":"冷静","value_normalized":"冷静","status":"locked","confidence":0.9,"evidence_ids":["old1"],"origin":"seed"}),
        ];
        let tx = conn.transaction().unwrap();
        assert_eq!(write_aggregate_profile(&tx, "c1", &v1_items).unwrap(), 1);
        tx.commit().unwrap();
        let t0_str: String = conn.query_row("SELECT created_at FROM persona_profiles WHERE character_id='c1' AND version=1", [], |r| r.get(0)).unwrap();
        let t0 = chrono::DateTime::parse_from_rfc3339(&t0_str).unwrap().with_timezone(&Utc);
        let now_in_cooldown = t0 + ChronoDuration::seconds(600);
        let metas = db_metas(&conn, &["old1", "old2", "n1", "n2", "n3", "s1"]);
        let accepted = vec![
            proposal_item("traits", "勇敢", 0.95, &["n1", "n2", "n3"]), // 取值替代 → 冷却阻止
            proposal_item("traits", "温柔", 0.92, &["s1"]),             // 同值证据合并 → 允许
            proposal_item("values", "冲动", 0.95, &["n1", "n2", "n3"]), // 有 locked 锚点 → locked_conflict，locked 不动
        ];
        let tx = conn.transaction().unwrap();
        let (current_items, current_version) = load_latest_persona_items(&tx, "c1").unwrap();
        let out = apply_persona_proposals_tx(&tx, "c1", &current_items, current_version, &accepted, &metas, now_in_cooldown, 1800.0).unwrap();
        tx.commit().unwrap();

        assert_eq!(out.cooldown_blocked, 1);
        assert!(out.changed, "同值证据合并仍产生变化");
        assert_eq!(out.version, 2);
        assert!(out.rejected.iter().any(|r| r["reason"].as_str() == Some("field_cooldown")
            && r["field"].as_str() == Some("traits") && r["value"].as_str() == Some("勇敢")));
        assert!(out.rejected.iter().any(|r| r["reason"].as_str() == Some("locked_conflict") && r["field"].as_str() == Some("values")));
        assert!(!out.items.iter().any(|i| i["value"].as_str() == Some("勇敢")), "冷却期内不得新增同字段新值");
        let gentle = out.items.iter().find(|i| i["field"].as_str() == Some("traits")).unwrap();
        assert_eq!(gentle["value"].as_str(), Some("温柔"));
        assert_eq!(gentle["evidence_ids"], json!(["old1", "old2", "s1"]), "同值证据合并仍可");
        assert_eq!(gentle["confidence"].as_f64(), Some(0.92));
        assert_eq!(gentle["status"].as_str(), Some("observed"));
        let calm = out.items.iter().find(|i| i["field"].as_str() == Some("values")).unwrap();
        assert_eq!(calm["value"].as_str(), Some("冷静"));
        assert_eq!(calm["status"].as_str(), Some("locked"));
        assert_eq!(calm["confidence"].as_f64(), Some(0.9));
        assert_eq!(calm["evidence_ids"], json!(["old1"]));
        // 审计：persona_verdicts 写入 rejected/field_cooldown（memory_id 取提案首个证据记忆）。
        let verdict_reason: Option<String> = conn.query_row(
            "SELECT reason FROM persona_verdicts WHERE character_id='c1' AND memory_id='n1' AND field='traits' AND value_normalized='勇敢'",
            [], |r| r.get(0),
        ).optional().unwrap();
        assert_eq!(verdict_reason.as_deref(), Some("rejected/field_cooldown"));
        // 新版本 changes 记录同值证据合并（非取值变化）。
        let pj: Value = serde_json::from_str(&conn.query_row(
            "SELECT profile_json FROM persona_profiles WHERE character_id='c1' ORDER BY version DESC LIMIT 1", [], |r| r.get::<_, String>(0)
        ).unwrap()).unwrap();
        assert!(pj["changes"].as_array().unwrap().iter().any(|c| c["field"] == json!("traits") && c["reason"] == json!("evidence_merged_or_filtered")));
    }

    #[test]
    fn persona_field_cooldown_defers_new_value_without_new_version_until_expired() {
        let db = TempDb::new();
        let mut conn = db.conn();
        seed_character(&conn, "c1");
        insert_persona_memory(&conn, "old1", "observed", 0.8, "2026-01-01T00:00:00.000Z", &["t1", "t1b"]);
        insert_persona_memory(&conn, "n1", "observed", 0.9, "2026-01-05T00:00:00.000Z", &["t3", "t3b"]);
        insert_persona_memory(&conn, "n2", "observed", 0.9, "2026-02-01T00:00:00.000Z", &["t4", "t4b"]);
        insert_persona_memory(&conn, "n3", "observed", 0.9, "2026-02-10T00:00:00.000Z", &["t5", "t5b"]);
        let v1_items = vec![
            json!({"field":"traits","value":"温柔","value_normalized":"温柔","status":"inferred","confidence":0.45,"evidence_ids":["old1"],"origin":"observed"}),
        ];
        let tx = conn.transaction().unwrap();
        assert_eq!(write_aggregate_profile(&tx, "c1", &v1_items).unwrap(), 1);
        tx.commit().unwrap();
        let t0_str: String = conn.query_row("SELECT created_at FROM persona_profiles WHERE character_id='c1' AND version=1", [], |r| r.get(0)).unwrap();
        let t0 = chrono::DateTime::parse_from_rfc3339(&t0_str).unwrap().with_timezone(&Utc);
        let metas = db_metas(&conn, &["old1", "n1", "n2", "n3"]);
        let accepted = vec![proposal_item("traits", "勇敢", 0.95, &["n1", "n2", "n3"])];

        // 冷却期内（t0 + 10 分钟 < 1800 秒）：新值被阻止，无变化不新建版本。
        let now_cool = t0 + ChronoDuration::seconds(600);
        let tx = conn.transaction().unwrap();
        let (current_items, current_version) = load_latest_persona_items(&tx, "c1").unwrap();
        let out1 = apply_persona_proposals_tx(&tx, "c1", &current_items, current_version, &accepted, &metas, now_cool, 1800.0).unwrap();
        tx.commit().unwrap();
        assert_eq!(out1.cooldown_blocked, 1);
        assert!(!out1.changed, "冷却阻止后无变化");
        assert_eq!(out1.version, 1, "冷却阻止不产生新 profile 版本");
        assert!(!out1.items.iter().any(|i| i["value"].as_str() == Some("勇敢")));
        let profile_count: i64 = conn.query_row("SELECT COUNT(*) FROM persona_profiles WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(profile_count, 1);
        let softest: (String, f64) = conn.query_row(
            "SELECT status, confidence FROM persona_items WHERE character_id='c1' AND field='traits' AND value='温柔' AND profile_id=(SELECT id FROM persona_profiles WHERE character_id='c1' ORDER BY version DESC LIMIT 1)",
            [], |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(softest, ("inferred".to_string(), 0.45));

        // 冷却关闭（cooldown_s=0）：同一时间允许变化。
        let tx = conn.transaction().unwrap();
        let (current_items, current_version) = load_latest_persona_items(&tx, "c1").unwrap();
        let out0 = apply_persona_proposals_tx(&tx, "c1", &current_items, current_version, &accepted, &metas, now_cool, 0.0).unwrap();
        tx.commit().unwrap();
        assert_eq!(out0.cooldown_blocked, 0);
        assert!(out0.changed);
        assert_eq!(out0.version, 2);
        assert!(out0.items.iter().any(|i| i["value"].as_str() == Some("勇敢") && i["status"].as_str() == Some("observed")));
        assert!(out0.items.iter().any(|i| i["value"].as_str() == Some("温柔") && i["status"].as_str() == Some("deprecated")));
    }

    #[test]
    fn persona_field_cooldown_allows_change_after_expiry() {
        let db = TempDb::new();
        let mut conn = db.conn();
        seed_character(&conn, "c1");
        insert_persona_memory(&conn, "old1", "observed", 0.8, "2026-01-01T00:00:00.000Z", &["t1", "t1b"]);
        insert_persona_memory(&conn, "n1", "observed", 0.9, "2026-01-05T00:00:00.000Z", &["t3", "t3b"]);
        insert_persona_memory(&conn, "n2", "observed", 0.9, "2026-02-01T00:00:00.000Z", &["t4", "t4b"]);
        insert_persona_memory(&conn, "n3", "observed", 0.9, "2026-02-10T00:00:00.000Z", &["t5", "t5b"]);
        let v1_items = vec![
            json!({"field":"traits","value":"温柔","value_normalized":"温柔","status":"inferred","confidence":0.45,"evidence_ids":["old1"],"origin":"observed"}),
        ];
        let tx = conn.transaction().unwrap();
        assert_eq!(write_aggregate_profile(&tx, "c1", &v1_items).unwrap(), 1);
        tx.commit().unwrap();
        let t0_str: String = conn.query_row("SELECT created_at FROM persona_profiles WHERE character_id='c1' AND version=1", [], |r| r.get(0)).unwrap();
        let t0 = chrono::DateTime::parse_from_rfc3339(&t0_str).unwrap().with_timezone(&Utc);
        let metas = db_metas(&conn, &["old1", "n1", "n2", "n3"]);
        let accepted = vec![proposal_item("traits", "勇敢", 0.95, &["n1", "n2", "n3"])];
        // 冷却到期（t0 + 2000 秒 > 1800 秒）：允许取值替代。
        let now_expired = t0 + ChronoDuration::seconds(2000);
        let tx = conn.transaction().unwrap();
        let (current_items, current_version) = load_latest_persona_items(&tx, "c1").unwrap();
        let out = apply_persona_proposals_tx(&tx, "c1", &current_items, current_version, &accepted, &metas, now_expired, 1800.0).unwrap();
        tx.commit().unwrap();
        assert_eq!(out.cooldown_blocked, 0);
        assert!(out.changed);
        assert_eq!(out.version, 2);
        assert!(out.items.iter().any(|i| i["value"].as_str() == Some("勇敢") && i["status"].as_str() == Some("observed")));
        assert!(out.items.iter().any(|i| i["value"].as_str() == Some("温柔") && i["status"].as_str() == Some("deprecated")));
        let verdict: Option<String> = conn.query_row(
            "SELECT reason FROM persona_verdicts WHERE character_id='c1' AND field='traits' AND value_normalized='勇敢'", [], |r| r.get(0)
        ).optional().unwrap();
        assert!(verdict.as_deref().map(|r| r.starts_with("conflict_superseded")).unwrap_or(false), "到期后走正常冲突替代裁决");
    }

    #[test]
    fn persona_field_cooldown_skips_initial_seed_profile() {
        let db = TempDb::new();
        let mut conn = db.conn();
        seed_character(&conn, "c1");
        insert_persona_memory(&conn, "old1", "observed", 0.8, "2026-01-01T00:00:00.000Z", &["t1", "t1b"]);
        insert_persona_memory(&conn, "n1", "observed", 0.9, "2026-01-05T00:00:00.000Z", &["t3", "t3b"]);
        insert_persona_memory(&conn, "n2", "observed", 0.9, "2026-02-01T00:00:00.000Z", &["t4", "t4b"]);
        insert_persona_memory(&conn, "n3", "observed", 0.9, "2026-02-10T00:00:00.000Z", &["t5", "t5b"]);
        let seed_items = vec![
            json!({"field":"values","value":"冷静","value_normalized":"冷静","status":"observed","confidence":0.8,"evidence_ids":[],"origin":"seed"}),
        ];
        // 与 character_api::create_initial_profile 一致：write_kind=initial 且 reason=initial_profile。
        insert_raw_profile(&conn, "c1", &seed_items, Some("initial"), json!([{
            "kind": "added", "field": "values", "old_value": null, "new_value": "冷静",
            "reason": "initial_profile", "evidence_memory_ids": [], "source_turn_ids": []
        }]));
        let t0_str: String = conn.query_row(
            "SELECT created_at FROM persona_profiles WHERE character_id='c1' AND version=1", [], |r| r.get(0)
        ).unwrap();
        let t0 = chrono::DateTime::parse_from_rfc3339(&t0_str).unwrap().with_timezone(&Utc);
        let metas = db_metas(&conn, &["old1", "n1", "n2", "n3"]);
        let accepted = vec![proposal_item("values", "勇敢", 0.95, &["n1", "n2", "n3"])];
        let tx = conn.transaction().unwrap();
        let (current_items, current_version) = load_latest_persona_items(&tx, "c1").unwrap();
        let out = apply_persona_proposals_tx(&tx, "c1", &current_items, current_version, &accepted, &metas, t0 + ChronoDuration::seconds(600), 1800.0).unwrap();
        tx.commit().unwrap();
        assert_eq!(out.cooldown_blocked, 0, "初始种子 profile 不得触发字段冷却");
        assert!(out.changed);
        assert_eq!(out.version, 2);
        assert!(out.items.iter().any(|i| i["value"].as_str() == Some("勇敢")));
    }

    #[test]
    fn persona_field_cooldown_skips_reset_rebuild_and_rollback_profiles() {
        let kinds = [
            crate::compat::PersonaWriteKind::Reset,
            crate::compat::PersonaWriteKind::Rebuild,
            crate::compat::PersonaWriteKind::Rollback { target_version: 1 },
        ];
        for kind in kinds {
            let db = TempDb::new();
            let mut conn = db.conn();
            seed_character(&conn, "c1");
            insert_persona_memory(&conn, "old1", "observed", 0.8, "2026-01-01T00:00:00.000Z", &["t1", "t1b"]);
            insert_persona_memory(&conn, "n1", "observed", 0.9, "2026-01-05T00:00:00.000Z", &["t3", "t3b"]);
            insert_persona_memory(&conn, "n2", "observed", 0.9, "2026-02-01T00:00:00.000Z", &["t4", "t4b"]);
            insert_persona_memory(&conn, "n3", "observed", 0.9, "2026-02-10T00:00:00.000Z", &["t5", "t5b"]);
            let v1_items = vec![
                json!({"field":"traits","value":"温柔","value_normalized":"温柔","status":"inferred","confidence":0.45,"evidence_ids":["old1"],"origin":"observed"}),
            ];
            let tx = conn.transaction().unwrap();
            assert_eq!(write_profile(&tx, "c1", &v1_items).unwrap(), 1);
            tx.commit().unwrap();
            // 非聚合写入同样改变取值并留下 changes，但不能触发字段冷却。
            let changed_items = vec![
                json!({"field":"traits","value":"冷静","value_normalized":"冷静","status":"inferred","confidence":0.45,"evidence_ids":["old1"],"origin":"observed"}),
            ];
            let tx = conn.transaction().unwrap();
            assert_eq!(
                crate::compat::write_persona_profile_with_kind(&tx, "c1", &changed_items, kind).unwrap(),
                2,
                "特殊写入应产生 v2"
            );
            tx.commit().unwrap();
            let t2_str: String = conn.query_row(
                "SELECT created_at FROM persona_profiles WHERE character_id='c1' AND version=2", [], |r| r.get(0)
            ).unwrap();
            let t2 = chrono::DateTime::parse_from_rfc3339(&t2_str).unwrap().with_timezone(&Utc);
            let metas = db_metas(&conn, &["old1", "n1", "n2", "n3"]);
            let accepted = vec![proposal_item("traits", "勇敢", 0.95, &["n1", "n2", "n3"])];
            let tx = conn.transaction().unwrap();
            let (current_items, current_version) = load_latest_persona_items(&tx, "c1").unwrap();
            let out = apply_persona_proposals_tx(&tx, "c1", &current_items, current_version, &accepted, &metas, t2 + ChronoDuration::seconds(600), 1800.0).unwrap();
            tx.commit().unwrap();
            assert_eq!(out.cooldown_blocked, 0, "reset/rebuild/rollback 写入不得触发字段冷却");
            assert!(out.changed);
            assert_eq!(out.version, 3);
            assert!(out.items.iter().any(|i| i["value"].as_str() == Some("勇敢")));
        }
    }

    #[test]
    fn persona_field_cooldown_applies_after_real_aggregate_change() {
        let db = TempDb::new();
        let mut conn = db.conn();
        seed_character(&conn, "c1");
        insert_persona_memory(&conn, "old1", "observed", 0.8, "2026-01-01T00:00:00.000Z", &["t1", "t1b"]);
        insert_persona_memory(&conn, "n1", "observed", 0.9, "2026-01-05T00:00:00.000Z", &["t3", "t3b"]);
        insert_persona_memory(&conn, "n2", "observed", 0.9, "2026-02-01T00:00:00.000Z", &["t4", "t4b"]);
        insert_persona_memory(&conn, "n3", "observed", 0.9, "2026-02-10T00:00:00.000Z", &["t5", "t5b"]);
        let v1_items = vec![
            json!({"field":"traits","value":"温柔","value_normalized":"温柔","status":"inferred","confidence":0.45,"evidence_ids":["old1"],"origin":"observed"}),
        ];
        let tx = conn.transaction().unwrap();
        assert_eq!(write_profile(&tx, "c1", &v1_items).unwrap(), 1);
        tx.commit().unwrap();
        let t0_str: String = conn.query_row(
            "SELECT created_at FROM persona_profiles WHERE character_id='c1' AND version=1", [], |r| r.get(0)
        ).unwrap();
        let t0 = chrono::DateTime::parse_from_rfc3339(&t0_str).unwrap().with_timezone(&Utc);
        let metas = db_metas(&conn, &["old1", "n1", "n2", "n3"]);
        // 第一次真实聚合写入（cooldown_s=0）：生成 write_kind=aggregate 的 v2，改变 traits 取值。
        let first = vec![proposal_item("traits", "勇敢", 0.95, &["n1", "n2", "n3"])];
        let tx = conn.transaction().unwrap();
        let (current_items, current_version) = load_latest_persona_items(&tx, "c1").unwrap();
        let out1 = apply_persona_proposals_tx(&tx, "c1", &current_items, current_version, &first, &metas, t0 + ChronoDuration::seconds(10), 0.0).unwrap();
        tx.commit().unwrap();
        assert!(out1.changed);
        assert_eq!(out1.version, 2);
        let pj2: Value = serde_json::from_str(&conn.query_row(
            "SELECT profile_json FROM persona_profiles WHERE character_id='c1' AND version=2", [], |r| r.get::<_, String>(0)
        ).unwrap()).unwrap();
        assert_eq!(pj2["write_kind"].as_str(), Some("aggregate"), "聚合应用写入必须带 write_kind=aggregate");
        let t2_str: String = conn.query_row(
            "SELECT created_at FROM persona_profiles WHERE character_id='c1' AND version=2", [], |r| r.get(0)
        ).unwrap();
        let t2 = chrono::DateTime::parse_from_rfc3339(&t2_str).unwrap().with_timezone(&Utc);
        // 冷却窗口内再次提交同字段另一新值 → 必须被冷却拒绝。
        let second = vec![proposal_item("traits", "冲动", 0.95, &["n1", "n2", "n3"])];
        let tx = conn.transaction().unwrap();
        let (current_items, current_version) = load_latest_persona_items(&tx, "c1").unwrap();
        let out2 = apply_persona_proposals_tx(&tx, "c1", &current_items, current_version, &second, &metas, t2 + ChronoDuration::seconds(600), 1800.0).unwrap();
        tx.commit().unwrap();
        assert_eq!(out2.cooldown_blocked, 1, "一次真实聚合变化后同字段冷却仍生效");
        assert!(!out2.changed);
        assert_eq!(out2.version, 2);
        assert!(!out2.items.iter().any(|i| i["value"].as_str() == Some("冲动")));
    }

    #[test]
    fn persona_field_cooldown_legacy_profiles_without_write_kind() {
        // 旧库真实聚合样式的 changes（无 write_kind、非初始/重置/重建/回滚）仍应冷却。
        {
            let db = TempDb::new();
            let mut conn = db.conn();
            seed_character(&conn, "c1");
            insert_persona_memory(&conn, "old1", "observed", 0.8, "2026-01-01T00:00:00.000Z", &["t1", "t1b"]);
            insert_persona_memory(&conn, "n1", "observed", 0.9, "2026-01-05T00:00:00.000Z", &["t3", "t3b"]);
            insert_persona_memory(&conn, "n2", "observed", 0.9, "2026-02-01T00:00:00.000Z", &["t4", "t4b"]);
            insert_persona_memory(&conn, "n3", "observed", 0.9, "2026-02-10T00:00:00.000Z", &["t5", "t5b"]);
            let v1_items = vec![
                json!({"field":"traits","value":"温柔","value_normalized":"温柔","status":"inferred","confidence":0.45,"evidence_ids":["old1"],"origin":"observed"}),
            ];
            insert_raw_profile(&conn, "c1", &v1_items, None, json!([{
                "kind": "added", "field": "traits", "old_value": null, "new_value": "温柔",
                "reason": "new_persona_item", "evidence_memory_ids": ["old1"], "source_turn_ids": ["t1"]
            }]));
            let t1_str: String = conn.query_row(
                "SELECT created_at FROM persona_profiles WHERE character_id='c1' AND version=1", [], |r| r.get(0)
            ).unwrap();
            let t1 = chrono::DateTime::parse_from_rfc3339(&t1_str).unwrap().with_timezone(&Utc);
            let metas = db_metas(&conn, &["old1", "n1", "n2", "n3"]);
            let accepted = vec![proposal_item("traits", "勇敢", 0.95, &["n1", "n2", "n3"])];
            let tx = conn.transaction().unwrap();
            let (current_items, current_version) = load_latest_persona_items(&tx, "c1").unwrap();
            let out = apply_persona_proposals_tx(&tx, "c1", &current_items, current_version, &accepted, &metas, t1 + ChronoDuration::seconds(600), 1800.0).unwrap();
            tx.commit().unwrap();
            assert_eq!(out.cooldown_blocked, 1, "旧库无 write_kind 的真实聚合变化仍应冷却");
            assert!(!out.changed);
            assert_eq!(out.version, 1);
        }
        // 旧库无 write_kind，但 changes 带 initial/reset/rebuild/rollback 标记：不冷却。
        let legacy_cases = [
            json!([{
                "kind": "added", "field": "traits", "old_value": null, "new_value": "温柔",
                "reason": "initial_profile", "evidence_memory_ids": [], "source_turn_ids": []
            }]),
            json!([{
                "kind": "added", "field": "traits", "old_value": "温柔", "new_value": "冷静",
                "reason": "reset_item_added", "evidence_memory_ids": [], "source_turn_ids": []
            }]),
            json!([{
                "kind": "rebuilt", "field": "*", "old_value": "v1", "new_value": "v2",
                "reason": "persona_rebuild", "evidence_memory_ids": [], "source_turn_ids": []
            }, {
                "kind": "added", "field": "traits", "old_value": "温柔", "new_value": "冷静",
                "reason": "rebuild_item_added", "evidence_memory_ids": [], "source_turn_ids": []
            }]),
            json!([{
                "kind": "rolled_back", "field": "*", "old_value": "v2", "new_value": "v1",
                "reason": "rollback_to_version_1", "evidence_memory_ids": [], "source_turn_ids": []
            }, {
                "kind": "added", "field": "traits", "old_value": "冷静", "new_value": "温柔",
                "reason": "rollback_item_added", "evidence_memory_ids": [], "source_turn_ids": []
            }]),
        ];
        for changes in legacy_cases {
            let db = TempDb::new();
            let mut conn = db.conn();
            seed_character(&conn, "c1");
            insert_persona_memory(&conn, "old1", "observed", 0.8, "2026-01-01T00:00:00.000Z", &["t1", "t1b"]);
            insert_persona_memory(&conn, "n1", "observed", 0.9, "2026-01-05T00:00:00.000Z", &["t3", "t3b"]);
            insert_persona_memory(&conn, "n2", "observed", 0.9, "2026-02-01T00:00:00.000Z", &["t4", "t4b"]);
            insert_persona_memory(&conn, "n3", "observed", 0.9, "2026-02-10T00:00:00.000Z", &["t5", "t5b"]);
            let v1_items = vec![
                json!({"field":"traits","value":"温柔","value_normalized":"温柔","status":"inferred","confidence":0.45,"evidence_ids":["old1"],"origin":"observed"}),
            ];
            insert_raw_profile(&conn, "c1", &v1_items, None, changes.clone());
            let t1_str: String = conn.query_row(
                "SELECT created_at FROM persona_profiles WHERE character_id='c1' AND version=1", [], |r| r.get(0)
            ).unwrap();
            let t1 = chrono::DateTime::parse_from_rfc3339(&t1_str).unwrap().with_timezone(&Utc);
            let metas = db_metas(&conn, &["old1", "n1", "n2", "n3"]);
            let accepted = vec![proposal_item("traits", "勇敢", 0.95, &["n1", "n2", "n3"])];
            let tx = conn.transaction().unwrap();
            let (current_items, current_version) = load_latest_persona_items(&tx, "c1").unwrap();
            let out = apply_persona_proposals_tx(&tx, "c1", &current_items, current_version, &accepted, &metas, t1 + ChronoDuration::seconds(600), 1800.0).unwrap();
            tx.commit().unwrap();
            assert_eq!(out.cooldown_blocked, 0, "旧库 initial/reset/rebuild/rollback 标记不得触发冷却");
            assert!(out.changed);
            assert_eq!(out.version, 2);
        }
    }

    /// 记忆正文由数据库保护为不可修改：merge 只补充证据、沿用原表述；
    /// 内容发生变化要走 supersede，旧记忆被标记废弃后不再参加挑选。
    #[test]
    fn merge_keeps_content_and_supersede_replaces_it() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let mut conn = db.conn();

        let t1 = vec!["turn_1".to_string()];
        let mut m1 = HashMap::new();
        m1.insert("turn_1".to_string(), "她说她最怕坐飞机".to_string());
        let added = apply_ok(&mut conn, &json!({"ops": [
            {"op":"add","type":"cognition","content":"她最怕坐飞机","keywords":["飞机","害怕"],"aliases":[],"evidence":{"quote":"她最怕坐飞机","turn_id":"turn_1"},"confidence":0.9,"importance":0.5}
        ]}), &t1, &m1);
        let mid = added.memory_ids[0].clone();

        // merge：补充新证据，正文保持原样，关键词并入。
        let t2 = vec!["turn_2".to_string()];
        let mut m2 = HashMap::new();
        m2.insert("turn_2".to_string(), "她说飞机起飞时手心会出汗".to_string());
        let merged = apply_ok(&mut conn, &json!({"ops": [
            {"op":"merge","type":"cognition","content":"她最怕坐飞机","target_id":mid,"keywords":["起飞","出汗"],"aliases":[],"evidence":{"quote":"起飞时手心会出汗","turn_id":"turn_2"},"confidence":0.9,"importance":0.5}
        ]}), &t2, &m2);
        assert_eq!(merged.accepted, 1);
        assert_eq!(merged.memory_ids, vec![mid.clone()], "merge 不产生新记忆");
        let (content, keywords): (String, String) = conn.query_row(
            "SELECT content, keywords FROM memories WHERE id=?", params![mid], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(content, "她最怕坐飞机", "merge 不改正文");
        assert!(keywords.contains("起飞"), "新证据的关键词并入：{keywords}");

        // supersede：看法改变，新记忆带上新表述，旧记忆标记废弃。
        let t3 = vec!["turn_3".to_string()];
        let mut m3 = HashMap::new();
        m3.insert("turn_3".to_string(), "她说现在坐飞机已经不害怕了".to_string());
        let superseded = apply_ok(&mut conn, &json!({"ops": [
            {"op":"supersede","type":"cognition","content":"她现在已经不怕坐飞机","target_id":mid,"keywords":["飞机","不怕"],"aliases":[],"evidence":{"quote":"坐飞机已经不害怕了","turn_id":"turn_3"},"confidence":0.9,"importance":0.5}
        ]}), &t3, &m3);
        assert_eq!(superseded.accepted, 1);
        let new_id = superseded.memory_ids[0].clone();
        assert_ne!(new_id, mid, "supersede 产生新记忆");
        let old_status: String = conn.query_row("SELECT status FROM memories WHERE id=?", params![mid], |r| r.get(0)).unwrap();
        assert_eq!(old_status, "deprecated", "被取代的旧记忆标记废弃，检索时按 status<>'deprecated' 排除");
        let (new_content, supersedes): (String, String) = conn.query_row(
            "SELECT content, supersedes FROM memories WHERE id=?", params![new_id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(new_content, "她现在已经不怕坐飞机");
        assert_eq!(supersedes, mid);

        // 提示词把「内容有变化」引导到 supersede，而不是让模型指望 merge 改写正文。
        assert!(EXTRACT_SYSTEM_PROMPT.contains("改用 supersede"), "提示词需要说明内容变化时用 supersede");
        assert!(EXTRACT_SYSTEM_PROMPT.contains("合并后沿用原记忆的表述"), "提示词需要说明 merge 不改写正文");
    }

    // ===== B-2：抽取器 perspective 标签 =====

    #[test]
    fn apply_ops_persists_three_perspectives_and_defaults_to_fact() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let mut conn = db.conn();
        let turn_ids = vec!["turn_1".to_string()];
        let mut turn_messages = HashMap::new();
        turn_messages.insert("turn_1".to_string(), "她相信雨天会有好事，也听人说红伞辟邪".to_string());
        let parsed = json!({"ops": [
            {"op":"add","type":"cognition","content":"事实记录","keywords":["事实","记录"],"aliases":[],"evidence":{"quote":"雨天会有好事","turn_id":"turn_1"},"confidence":0.9,"importance":0.5,"perspective":"fact"},
            {"op":"add","type":"cognition","content":"信念记录","keywords":["信念","记录"],"aliases":[],"evidence":{"quote":"她相信","turn_id":"turn_1"},"confidence":0.9,"importance":0.5,"perspective":"belief"},
            {"op":"add","type":"cognition","content":"听说记录","keywords":["听说","记录"],"aliases":[],"evidence":{"quote":"听人说","turn_id":"turn_1"},"confidence":0.9,"importance":0.5,"perspective":"hearsay"},
            {"op":"add","type":"cognition","content":"缺省记录","keywords":["缺省","记录"],"aliases":[],"evidence":{"quote":"雨天","turn_id":"turn_1"},"confidence":0.9,"importance":0.5},
            {"op":"add","type":"cognition","content":"空串记录","keywords":["空串","记录"],"aliases":[],"evidence":{"quote":"好事","turn_id":"turn_1"},"confidence":0.9,"importance":0.5,"perspective":"   "}
        ]});
        let applied = apply_ok(&mut conn, &parsed, &turn_ids, &turn_messages);
        assert_eq!(applied.accepted, 5);
        assert_eq!(applied.memory_ids.len(), 5);
        let perspectives: Vec<String> = applied.memory_ids.iter().map(|id| {
            conn.query_row("SELECT perspective FROM memories WHERE id=?", params![id], |r| r.get::<_, String>(0)).unwrap()
        }).collect();
        assert_eq!(perspectives.iter().map(|s| s.as_str()).collect::<Vec<_>>(),
            vec!["fact", "belief", "hearsay", "fact", "fact"]);
        // 版本快照也记录 perspective。
        let snap: String = conn.query_row(
            "SELECT snapshot_json FROM memory_versions WHERE memory_id=? ORDER BY version DESC LIMIT 1",
            params![&applied.memory_ids[1]], |r| r.get(0),
        ).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&snap).unwrap()["perspective"].as_str(), Some("belief"));
    }

    #[test]
    fn apply_ops_rejects_invalid_perspective_with_review_reason() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let mut conn = db.conn();
        let turn_ids = vec!["turn_1".to_string()];
        let mut turn_messages = HashMap::new();
        turn_messages.insert("turn_1".to_string(), "她喜欢雨天借伞".to_string());
        let parsed = json!({"ops": [
            {"op":"add","type":"cognition","content":"非法视角值","keywords":["雨天","借伞"],"aliases":[],"evidence":{"quote":"雨天借伞","turn_id":"turn_1"},"confidence":0.9,"importance":0.5,"perspective":"rumor"},
            {"op":"add","type":"cognition","content":"非法视角类型","keywords":["雨天","记录"],"aliases":[],"evidence":{"quote":"雨天","turn_id":"turn_1"},"confidence":0.9,"importance":0.5,"perspective":123},
            {"op":"add","type":"cognition","content":"低置信度非法视角","keywords":["借伞","记录"],"aliases":[],"evidence":{"quote":"借伞","turn_id":"turn_1"},"confidence":0.4,"importance":0.5,"perspective":"unknown"}
        ]});
        let applied = apply_ok(&mut conn, &parsed, &turn_ids, &turn_messages);
        assert_eq!(applied.accepted, 0);
        assert_eq!(applied.pending, 0, "非法 perspective 必须直接拒绝，不得走低置信度待审");
        assert_eq!(applied.rejected, 3);
        for item in &applied.review {
            assert_eq!(item["status"].as_str(), Some("rejected"));
            assert_eq!(item["reason"].as_str(), Some("invalid_perspective"));
        }
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM memories WHERE character_id='c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 0);
        let jobs: i64 = conn.query_row("SELECT COUNT(*) FROM jobs WHERE character_id='c1' AND type='persona_aggregate'", [], |r| r.get(0)).unwrap();
        assert_eq!(jobs, 0);
    }

    #[test]
    fn apply_ops_merge_updates_explicit_perspective_and_keeps_when_omitted() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let mut conn = db.conn();
        let turn_ids = vec!["turn_1".to_string()];
        let mut turn_messages = HashMap::new();
        turn_messages.insert("turn_1".to_string(), "她相信雨天会有好事".to_string());
        let add = json!({"ops": [
            {"op":"add","type":"cognition","content":"初始事实","keywords":["事实","记录"],"aliases":[],"evidence":{"quote":"雨天会有好事","turn_id":"turn_1"},"confidence":0.9,"importance":0.5,"perspective":"fact"}
        ]});
        let added = apply_ok(&mut conn, &add, &turn_ids, &turn_messages);
        assert_eq!(added.accepted, 1);
        let mid = added.memory_ids[0].clone();
        let merge = |extra: Option<&str>| {
            let mut op = json!({
                "op":"merge","type":"cognition","content":"忽略","target_id":mid.clone(),"keywords":["更新","记录"],"aliases":[],
                "evidence":{"quote":"她相信","turn_id":"turn_1"},"confidence":0.9,"importance":0.5
            });
            if let Some(p) = extra { op["perspective"] = json!(p); }
            json!({"ops": [op]})
        };
        let perspective_of = |conn: &Connection| -> String {
            conn.query_row("SELECT perspective FROM memories WHERE id=?", params![mid], |r| r.get(0)).unwrap()
        };

        // 显式 belief：更新为新视角。
        let r1 = apply_ok(&mut conn, &merge(Some("belief")), &turn_ids, &turn_messages);
        assert_eq!(r1.accepted, 1);
        assert_eq!(perspective_of(&conn), "belief");
        // 缺省：保留旧值 belief，不回退成 fact。
        let r2 = apply_ok(&mut conn, &merge(None), &turn_ids, &turn_messages);
        assert_eq!(r2.accepted, 1);
        assert_eq!(perspective_of(&conn), "belief");
        // 空串同样不覆盖旧值。
        let r3 = apply_ok(&mut conn, &merge(Some("  ")), &turn_ids, &turn_messages);
        assert_eq!(r3.accepted, 1);
        assert_eq!(perspective_of(&conn), "belief");
        // 显式 hearsay：再次更新。
        let r4 = apply_ok(&mut conn, &merge(Some("hearsay")), &turn_ids, &turn_messages);
        assert_eq!(r4.accepted, 1);
        assert_eq!(perspective_of(&conn), "hearsay");
        // 非法值拒绝，且不修改旧值。
        let r5 = apply_ok(&mut conn, &merge(Some("rumor")), &turn_ids, &turn_messages);
        assert_eq!(r5.accepted, 0);
        assert_eq!(r5.rejected, 1);
        assert_eq!(r5.review[0]["reason"].as_str(), Some("invalid_perspective"));
        assert_eq!(perspective_of(&conn), "hearsay");
    }

    #[test]
    fn apply_ops_supersede_writes_new_perspective() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let mut conn = db.conn();
        let turn1 = vec!["turn_1".to_string()];
        let mut msgs1 = HashMap::new();
        msgs1.insert("turn_1".to_string(), "她相信雨天会有好事".to_string());
        let add = json!({"ops": [
            {"op":"add","type":"cognition","content":"旧说法","keywords":["旧说","记录"],"aliases":[],"evidence":{"quote":"雨天会有好事","turn_id":"turn_1"},"confidence":0.9,"importance":0.5,"perspective":"fact"}
        ]});
        let added = apply_ok(&mut conn, &add, &turn1, &msgs1);
        let old_id = added.memory_ids[0].clone();

        let turn2 = vec!["turn_2".to_string()];
        let mut msgs2 = HashMap::new();
        msgs2.insert("turn_2".to_string(), "她后来改口说只是听人说的".to_string());
        let supersede = json!({"ops": [
            {"op":"supersede","type":"cognition","content":"听说来的新说法","target_id":old_id,"keywords":["改口","记录"],"aliases":[],
             "evidence":{"quote":"只是听人说的","turn_id":"turn_2"},"confidence":0.9,"importance":0.5,"perspective":"hearsay"}
        ]});
        let applied = apply_ok(&mut conn, &supersede, &turn2, &msgs2);
        assert_eq!(applied.accepted, 1);
        let new_id = applied.memory_ids[0].clone();
        let (new_perspective, new_supersedes, old_status): (String, Option<String>, String) = (
            conn.query_row("SELECT perspective FROM memories WHERE id=?", params![new_id], |r| r.get(0)).unwrap(),
            conn.query_row("SELECT supersedes FROM memories WHERE id=?", params![new_id], |r| r.get(0)).unwrap(),
            conn.query_row("SELECT status FROM memories WHERE id=?", params![old_id], |r| r.get(0)).unwrap(),
        );
        assert_eq!(new_perspective, "hearsay");
        assert_eq!(new_supersedes.as_deref(), Some(old_id.as_str()));
        assert_eq!(old_status, "deprecated");
    }

    // ===== B-2：视角权重折算 =====

    #[test]
    fn persona_perspective_weights_fold_confidence_monotonically() {
        let memories = vec![
            json!({"id":"m_fact","perspective":"fact"}),
            json!({"id":"m_belief","perspective":"belief"}),
            json!({"id":"m_hearsay","perspective":"hearsay"}),
            json!({"id":"m_missing"}),
            json!({"id":"m_unknown","perspective":"rumor"}),
        ];
        let mut accepted = vec![
            json!({"field":"traits","value":"fact","confidence":0.8,"evidence_ids":["m_fact"]}),
            json!({"field":"traits","value":"belief","confidence":0.8,"evidence_ids":["m_belief"]}),
            json!({"field":"traits","value":"hearsay","confidence":0.8,"evidence_ids":["m_hearsay"]}),
            json!({"field":"traits","value":"missing","confidence":0.8,"evidence_ids":["m_missing"]}),
            json!({"field":"traits","value":"unknown","confidence":0.8,"evidence_ids":["m_unknown"]}),
            json!({"field":"traits","value":"mixed","confidence":0.8,"evidence_ids":["m_fact","m_hearsay"]}),
            json!({"field":"traits","value":"precision","confidence":0.8123,"evidence_ids":["m_belief"]}),
        ];
        apply_persona_perspective_weights(&mut accepted, &memories);
        let conf = |i: usize| accepted[i]["confidence"].as_f64().unwrap();
        assert!((conf(0) - 0.8).abs() < 1e-9, "fact 权重 1.0");
        assert!((conf(1) - 0.68).abs() < 1e-9, "belief 0.85");
        assert!((conf(2) - 0.48).abs() < 1e-9, "hearsay 0.6");
        assert!((conf(3) - 0.8).abs() < 1e-9, "缺失 perspective 按 1.0");
        assert!((conf(4) - 0.8).abs() < 1e-9, "未知 perspective 按 1.0");
        assert!(conf(0) > conf(1) && conf(1) > conf(2), "同证据下置信度必须单调下降");
        assert!((conf(5) - 0.64).abs() < 1e-9, "混合证据取平均权重 (1.0+0.6)/2");
        assert!((conf(6) - 0.69).abs() < 1e-9, "折算结果保留 3 位小数");

        // 旧默认 fact（无 perspective 字段 / 无权重信息）行为完全不变。
        let mut default_accepted = vec![json!({"confidence":0.8,"evidence_ids":["m_missing"]})];
        apply_persona_perspective_weights(&mut default_accepted, &memories);
        assert_eq!(default_accepted[0]["confidence"], json!(0.8));
        assert_eq!(persona_perspective_weight(None), 1.0);
        assert_eq!(persona_perspective_weight(Some("fact")), 1.0);
        assert_eq!(persona_perspective_weight(Some("belief")), 0.85);
        assert_eq!(persona_perspective_weight(Some("hearsay")), 0.6);
        assert_eq!(persona_perspective_weight(Some("other")), 1.0);
    }
    #[test]
    fn fabricated_numbers_are_rejected_as_literal_not_grounded() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let mut conn = db.conn();
        let turn_ids = vec!["turn_1".to_string()];
        let mut turn_messages = HashMap::new();
        turn_messages.insert("turn_1".to_string(), "我每天喝水".to_string());
        let parsed = json!({"ops": [
            {"op":"add","type":"experience","content":"她每天喝8杯水","keywords":["喝水","习惯"],"aliases":[],"evidence":{"quote":"我每天喝水","turn_id":"turn_1"},"confidence":0.9,"importance":0.6}
        ]});
        let applied = apply_ok(&mut conn, &parsed, &turn_ids, &turn_messages);
        assert_eq!(applied.accepted, 0);
        assert_eq!(applied.rejected, 1);
        assert_eq!(applied.review[0]["status"].as_str(), Some("rejected"));
        assert_eq!(applied.review[0]["reason"].as_str(), Some("literal_not_grounded"));
    }

    #[test]
    fn derivable_absolute_date_passes_with_turn_time_anchor() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let mut conn = db.conn();
        let turn_ids = vec!["turn_1".to_string()];
        let mut turn_messages = HashMap::new();
        turn_messages.insert("turn_1".to_string(), "我昨天去了公园".to_string());
        let raw_time = "2026-12-23T12:00:00Z";
        let local_time = format_local_message_time(raw_time);
        let base_date = parse_anchor_local_date(&local_time).unwrap();
        let yesterday = (base_date - ChronoDuration::days(1)).format("%Y-%m-%d").to_string();
        let mut turn_times: HashMap<String, Vec<(String, String)>> = HashMap::new();
        turn_times.insert("turn_1".to_string(), vec![("我昨天去了公园".to_string(), local_time)]);
        let parsed = json!({"ops": [
            {"op":"add","type":"experience","content":format!("她昨天（{yesterday}）去了公园"),"keywords":["昨天","公园"],"aliases":[],"evidence":{"quote":"我昨天去了公园","turn_id":"turn_1"},"confidence":0.9,"importance":0.6},
            {"op":"add","type":"experience","content":format!("她{yesterday}去了公园"),"keywords":["公园","日期"],"aliases":[],"evidence":{"quote":"我昨天去了公园","turn_id":"turn_1"},"confidence":0.9,"importance":0.6}
        ]});
        let applied = apply_ok_with_times(&mut conn, &parsed, &turn_ids, &turn_messages, &turn_times);
        assert_eq!(applied.accepted, 1, "有消息时间基准时，保留“昨天”并写绝对日期应通过: {:?}", applied.review);
        assert_eq!(applied.rejected, 1);
        assert_eq!(applied.review[1]["reason"].as_str(), Some("literal_not_grounded"), "只写绝对日期而丢掉相对原话应拒收");
    }

    #[test]
    fn no_time_anchor_keeps_relative_phrase_and_rejects_invented_date() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let mut conn = db.conn();
        let turn_ids = vec!["turn_1".to_string()];
        let mut turn_messages = HashMap::new();
        turn_messages.insert("turn_1".to_string(), "我昨天去了公园".to_string());
        let parsed = json!({"ops": [
            {"op":"add","type":"experience","content":"她昨天去了公园","keywords":["昨天","公园"],"aliases":[],"evidence":{"quote":"我昨天去了公园","turn_id":"turn_1"},"confidence":0.9,"importance":0.6},
            {"op":"add","type":"experience","content":"她2026-12-22去了公园","keywords":["公园","日期"],"aliases":[],"evidence":{"quote":"我昨天去了公园","turn_id":"turn_1"},"confidence":0.9,"importance":0.6}
        ]});
        let applied = apply_ok(&mut conn, &parsed, &turn_ids, &turn_messages);
        assert_eq!(applied.accepted, 1, "无时间锚点时原样保留“昨天”可通过: {:?}", applied.review);
        assert_eq!(applied.rejected, 1);
        assert_eq!(applied.review[1]["reason"].as_str(), Some("literal_not_grounded"), "无时间锚点不得补造绝对日期");
    }

    #[test]
    fn normal_extraction_without_literals_still_passes() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let mut conn = db.conn();
        let turn_ids = vec!["turn_1".to_string()];
        let mut turn_messages = HashMap::new();
        turn_messages.insert("turn_1".to_string(), "我喜欢雨天散步".to_string());
        let parsed = json!({"ops": [
            {"op":"add","type":"cognition","content":"她喜欢雨天散步","keywords":["雨天","散步"],"aliases":[],"evidence":{"quote":"我喜欢雨天散步","turn_id":"turn_1"},"confidence":0.9,"importance":0.6}
        ]});
        let applied = apply_ok(&mut conn, &parsed, &turn_ids, &turn_messages);
        assert_eq!(applied.accepted, 1);
        assert_eq!(applied.rejected, 0);
    }


    #[test]
    fn day_before_yesterday_uses_longest_relative_term_only() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let mut conn = db.conn();
        let turn_ids = vec!["turn_1".to_string()];
        let mut turn_messages = HashMap::new();
        turn_messages.insert("turn_1".to_string(), "我大前天去了公园".to_string());
        let raw_time = "2026-12-23T12:00:00Z";
        let local_time = format_local_message_time(raw_time);
        let base = parse_anchor_local_date(&local_time).unwrap();
        let d3 = (base - ChronoDuration::days(3)).format("%Y-%m-%d").to_string();
        let d2 = (base - ChronoDuration::days(2)).format("%Y-%m-%d").to_string();
        let mut turn_times: HashMap<String, Vec<(String, String)>> = HashMap::new();
        turn_times.insert("turn_1".to_string(), vec![("我大前天去了公园".to_string(), local_time)]);
        let parsed = json!({"ops": [
            {"op":"add","type":"experience","content":format!("她大前天（{d3}）去了公园"),"keywords":["大前天","公园"],"aliases":[],"evidence":{"quote":"我大前天去了公园","turn_id":"turn_1"},"confidence":0.9,"importance":0.6},
            {"op":"add","type":"experience","content":format!("她大前天（{d2}）去了公园"),"keywords":["前天","公园"],"aliases":[],"evidence":{"quote":"我大前天去了公园","turn_id":"turn_1"},"confidence":0.9,"importance":0.6}
        ]});
        let applied = apply_ok_with_times(&mut conn, &parsed, &turn_ids, &turn_messages, &turn_times);
        assert_eq!(applied.accepted, 1, "大前天应按 -3 天推导: {:?}", applied.review);
        assert_eq!(applied.rejected, 1);
        assert_eq!(applied.review[1]["reason"].as_str(), Some("literal_not_grounded"), "不得把大前天误匹配成前天 -2 天");
    }

    #[test]
    fn chinese_quantity_not_in_source_is_rejected_and_normalized_match_passes() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let mut conn = db.conn();
        let turn_ids = vec!["turn_1".to_string()];
        let mut turn_messages = HashMap::new();
        turn_messages.insert("turn_1".to_string(), "我每天看着猫".to_string());
        let parsed = json!({"ops": [
            {"op":"add","type":"experience","content":"她养了三只猫","keywords":["养猫","数量"],"aliases":[],"evidence":{"quote":"我每天看着猫","turn_id":"turn_1"},"confidence":0.9,"importance":0.6}
        ]});
        let applied = apply_ok(&mut conn, &parsed, &turn_ids, &turn_messages);
        assert_eq!(applied.accepted, 0);
        assert_eq!(applied.review[0]["reason"].as_str(), Some("literal_not_grounded"), "源话没有的“三只”必须拒收");

        // 规范化：源码“三只猫”与抽取“3只猫”视为同一数量事实。
        let mut turn_messages2 = HashMap::new();
        turn_messages2.insert("turn_2".to_string(), "我养了三只猫".to_string());
        let parsed2 = json!({"ops": [
            {"op":"add","type":"experience","content":"她养了3只猫","keywords":["养猫","数量"],"aliases":[],"evidence":{"quote":"我养了三只猫","turn_id":"turn_2"},"confidence":0.9,"importance":0.6}
        ]});
        let applied2 = apply_ok(&mut conn, &parsed2, &vec!["turn_2".to_string()], &turn_messages2);
        assert_eq!(applied2.accepted, 1, "中文/阿拉伯数量规范化匹配应通过: {:?}", applied2.review);
    }

    #[test]
    fn fullwidth_dates_and_numbers_are_normalized_and_grounded() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let mut conn = db.conn();
        let turn_ids = vec!["turn_1".to_string()];
        let mut turn_messages = HashMap::new();
        turn_messages.insert("turn_1".to_string(), "我2026年１２月２２日去了公园，喝了3杯水".to_string());
        let parsed = json!({"ops": [
            {"op":"add","type":"experience","content":"她2026年12月22日去了公园，喝了３杯水","keywords":["公园","喝水"],"aliases":[],"evidence":{"quote":"我2026年１２月２２日去了公园，喝了3杯水","turn_id":"turn_1"},"confidence":0.9,"importance":0.6}
        ]});
        let applied = apply_ok(&mut conn, &parsed, &turn_ids, &turn_messages);
        assert_eq!(applied.accepted, 1, "全角日期与全角数字应归一化匹配: {:?}", applied.review);
    }

    #[test]
    fn cross_midnight_uses_same_local_time_basis_as_model_input() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let mut conn = db.conn();
        let turn_ids = vec!["turn_1".to_string()];
        let mut turn_messages = HashMap::new();
        turn_messages.insert("turn_1".to_string(), "我昨天回来了".to_string());
        let raw_time = "2026-12-23T23:30:00-05:00";
        let local_time = format_local_message_time(raw_time);
        let base = parse_anchor_local_date(&local_time).unwrap();
        let yesterday = (base - ChronoDuration::days(1)).format("%Y-%m-%d").to_string();
        let mut turn_times: HashMap<String, Vec<(String, String)>> = HashMap::new();
        turn_times.insert("turn_1".to_string(), vec![("我昨天回来了".to_string(), local_time)]);
        let parsed = json!({"ops": [
            {"op":"add","type":"experience","content":format!("她昨天（{yesterday}）回来了"),"keywords":["昨天","回来"],"aliases":[],"evidence":{"quote":"我昨天回来了","turn_id":"turn_1"},"confidence":0.9,"importance":0.6}
        ]});
        let applied = apply_ok_with_times(&mut conn, &parsed, &turn_ids, &turn_messages, &turn_times);
        assert_eq!(applied.accepted, 1, "跨午夜时应与模型使用同一本地时间口径: {:?}", applied.review);
    }

    #[test]
    fn multiple_assistant_versions_use_quote_matching_time() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let mut conn = db.conn();
        let first_time = format_local_message_time("2026-12-23T12:00:00Z");
        let second_time = format_local_message_time("2026-12-20T12:00:00Z");
        let second_base = parse_anchor_local_date(&second_time).unwrap();
        // 两条版本时间不同：“前天”必须按包含该 quote 的第二条版本时间推导。
        let expected = (second_base - ChronoDuration::days(2)).format("%Y-%m-%d").to_string();
        let mut turn_messages = HashMap::new();
        turn_messages.insert("turn_1".to_string(), "我昨天去了公园\n我前天去了商店\n".to_string());
        let mut turn_times: HashMap<String, Vec<(String, String)>> = HashMap::new();
        turn_times.insert("turn_1".to_string(), vec![
            ("我昨天去了公园".to_string(), first_time.clone()),
            ("我前天去了商店".to_string(), second_time.clone()),
        ]);
        let parsed = json!({"ops": [
            {"op":"add","type":"experience","content":format!("她前天（{expected}）去了商店"),"keywords":["前天","商店"],"aliases":[],"evidence":{"quote":"我前天去了商店","turn_id":"turn_1"},"confidence":0.9,"importance":0.6}
        ]});
        let applied = apply_ok_with_times(&mut conn, &parsed, &vec!["turn_1".to_string()], &turn_messages, &turn_times);
        assert_eq!(applied.accepted, 1, "应按 quote 匹配第二个 assistant 版本的时间: {:?}", applied.review);
    }


    #[test]
    fn time_words_normalize_chinese_and_arabic_numbers() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let mut conn = db.conn();
        let turn_ids = vec!["turn_1".to_string()];
        let mut turn_messages = HashMap::new();
        turn_messages.insert("turn_1".to_string(), "我3点起床".to_string());
        let parsed = json!({"ops": [
            {"op":"add","type":"experience","content":"她三点起床","keywords":["起床","时间"],"aliases":[],"evidence":{"quote":"我3点起床","turn_id":"turn_1"},"confidence":0.9,"importance":0.6}
        ]});
        let applied = apply_ok(&mut conn, &parsed, &turn_ids, &turn_messages);
        assert_eq!(applied.accepted, 1, "content 中文三点应对应源话 3点: {:?}", applied.review);
    }

    #[test]
    fn relative_dates_normalize_chinese_arabic_and_fullwidth_numbers() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let mut conn = db.conn();
        let raw_time = "2026-12-23T12:00:00Z";
        let local_time = format_local_message_time(raw_time);
        let base = parse_anchor_local_date(&local_time).unwrap();
        let target = (base - ChronoDuration::days(3)).format("%Y-%m-%d").to_string();
        // 中文“三天前”对阿拉伯“3天前”。
        let mut turn_messages = HashMap::new();
        turn_messages.insert("turn_1".to_string(), "我3天前去了公园".to_string());
        let mut turn_times: HashMap<String, Vec<(String, String)>> = HashMap::new();
        turn_times.insert("turn_1".to_string(), vec![("我3天前去了公园".to_string(), local_time.clone())]);
        let parsed = json!({"ops": [
            {"op":"add","type":"experience","content":format!("她三天前（{target}）去了公园"),"keywords":["三天前","公园"],"aliases":[],"evidence":{"quote":"我3天前去了公园","turn_id":"turn_1"},"confidence":0.9,"importance":0.6}
        ]});
        let applied = apply_ok_with_times(&mut conn, &parsed, &vec!["turn_1".to_string()], &turn_messages, &turn_times);
        assert_eq!(applied.accepted, 1, "中文三天前应对应源话 3天前: {:?}", applied.review);
        // 阿拉伯“3天前”对全角“３天前”。
        let mut turn_messages2 = HashMap::new();
        turn_messages2.insert("turn_2".to_string(), "我３天前去了商店".to_string());
        let mut turn_times2: HashMap<String, Vec<(String, String)>> = HashMap::new();
        turn_times2.insert("turn_2".to_string(), vec![("我３天前去了商店".to_string(), local_time)]);
        let parsed2 = json!({"ops": [
            {"op":"add","type":"experience","content":format!("她3天前（{target}）去了商店"),"keywords":["3天前","商店"],"aliases":[],"evidence":{"quote":"我３天前去了商店","turn_id":"turn_2"},"confidence":0.9,"importance":0.6}
        ]});
        let applied2 = apply_ok_with_times(&mut conn, &parsed2, &vec!["turn_2".to_string()], &turn_messages2, &turn_times2);
        assert_eq!(applied2.accepted, 1, "阿拉伯3天前应对应源话全角３天前: {:?}", applied2.review);
    }


    #[test]
    fn half_relative_time_is_not_treated_as_five_and_wrong_dates_rejected() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let mut conn = db.conn();
        let raw_time = "2026-12-23T12:00:00Z";
        let local_time = format_local_message_time(raw_time);
        let base = parse_anchor_local_date(&local_time).unwrap();
        let wrong_days = (base - ChronoDuration::days(5)).format("%Y-%m-%d").to_string();
        let wrong_months = add_months_clamped(base, -5).unwrap().format("%Y-%m-%d").to_string();
        let wrong_years = add_months_clamped(base, -60).unwrap().format("%Y-%m-%d").to_string();
        let cases = [
            ("半个月前", wrong_months.as_str()),
            ("半年前", wrong_years.as_str()),
            ("半天前", wrong_days.as_str()),
        ];
        for (idx, (phrase, wrong_date)) in cases.iter().enumerate() {
            let tid = format!("turn_half_{idx}");
            let mut turn_messages = HashMap::new();
            let quote = format!("我{phrase}提到过");
            turn_messages.insert(tid.clone(), quote.clone());
            let mut turn_times: HashMap<String, Vec<(String, String)>> = HashMap::new();
            turn_times.insert(tid.clone(), vec![(quote.clone(), local_time.clone())]);
            let parsed = json!({"ops": [
                {"op":"add","type":"experience","content":format!("她{phrase}提到过"),"keywords":["提到","时间"],"aliases":[],"evidence":{"quote":quote,"turn_id":tid},"confidence":0.9,"importance":0.6},
                {"op":"add","type":"experience","content":format!("她{phrase}（{wrong_date}）提到过"),"keywords":["提到","日期"],"aliases":[],"evidence":{"quote":quote,"turn_id":tid},"confidence":0.9,"importance":0.6}
            ]});
            let applied = apply_ok_with_times(&mut conn, &parsed, &vec![tid.clone()], &turn_messages, &turn_times);
            assert_eq!(applied.accepted, 1, "相对说法原样保留应通过 [{phrase}]: {:?}", applied.review);
            assert_eq!(applied.rejected, 1, "把半误算成 5 的绝对日期必须拒收 [{phrase}]");
            assert_eq!(applied.review[1]["reason"].as_str(), Some("literal_not_grounded"), "半不得进入相对日期推导 [{phrase}]");
        }
        // 半小时等既有时间表达仍可正常通过（不被误算成 5 小时）。
        let mut turn_messages = HashMap::new();
        turn_messages.insert("turn_hour".to_string(), "我半小时前吃了药".to_string());
        let parsed_hour = json!({"ops": [
            {"op":"add","type":"experience","content":"她半小时前吃了药","keywords":["半小时","吃药"],"aliases":[],"evidence":{"quote":"我半小时前吃了药","turn_id":"turn_hour"},"confidence":0.9,"importance":0.6}
        ]});
        let applied_hour = apply_ok(&mut conn, &parsed_hour, &vec!["turn_hour".to_string()], &turn_messages);
        assert_eq!(applied_hour.accepted, 1, "半小时既有写法不应回归: {:?}", applied_hour.review);
    }

    #[test]
    fn standalone_chinese_number_grounding_and_idiom_boundary() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let mut conn = db.conn();
        let turn_ids = vec!["turn_1".to_string()];
        let mut turn_messages = HashMap::new();
        turn_messages.insert("turn_1".to_string(), "她有".to_string());
        let parsed = json!({"ops": [
            {"op":"add","type":"experience","content":"她有三","keywords":["数量","拥有"],"aliases":[],"evidence":{"quote":"她有","turn_id":"turn_1"},"confidence":0.9,"importance":0.6}
        ]});
        let applied = apply_ok(&mut conn, &parsed, &turn_ids, &turn_messages);
        assert_eq!(applied.accepted, 0, "源话没有数量依据的“她有三”应拒收");
        assert_eq!(applied.review[0]["reason"].as_str(), Some("literal_not_grounded"));

        // 固定成语“三思”不是数量，不应误判为需 ground 的数字 token。
        let mut turn_messages_idiom = HashMap::new();
        turn_messages_idiom.insert("turn_1".to_string(), "她三思".to_string());
        let parsed_idiom = json!({"ops": [
            {"op":"add","type":"cognition","content":"她三思而行","keywords":["三思","谨慎"],"aliases":[],"evidence":{"quote":"她三思","turn_id":"turn_1"},"confidence":0.9,"importance":0.6}
        ]});
        let applied_idiom = apply_ok(&mut conn, &parsed_idiom, &turn_ids, &turn_messages_idiom);
        assert_eq!(applied_idiom.accepted, 1, "三思不应被当成独立数量误拒: {:?}", applied_idiom.review);

        // 源话有相同独立数量，或阿拉伯 3 与中文三归一化一致时通过。
        turn_messages.insert("turn_1".to_string(), "她有三".to_string());
        let applied_ok = apply_ok(&mut conn, &parsed, &turn_ids, &turn_messages);
        assert_eq!(applied_ok.accepted, 1);
    }


    #[test]
    fn half_quantity_forms_do_not_match_zero_and_same_forms_pass() {
        let (db, stopwords) = setup_apply_db();
        let (_lock, mut env) = EnvGuard::lock();
        env.set("EXTRACT_STOPWORDS", stopwords.to_str().unwrap());
        let mut conn = db.conn();
        for (idx, (source, good, bad)) in [
            ("我半小时前吃了药", "她半小时前吃了药", "她0小时前吃了药"),
            ("我半个月前提到过", "她半个月前提到过", "她0个月前提到过"),
        ].into_iter().enumerate() {
            let tid = format!("turn_half_q_{idx}");
            let mut turn_messages = HashMap::new();
            turn_messages.insert(tid.clone(), source.to_string());
            let parsed = json!({"ops": [
                {"op":"add","type":"experience","content":good,"keywords":["时间","数量"],"aliases":[],"evidence":{"quote":source,"turn_id":tid},"confidence":0.9,"importance":0.6},
                {"op":"add","type":"experience","content":bad,"keywords":["时间","数量"],"aliases":[],"evidence":{"quote":source,"turn_id":tid},"confidence":0.9,"importance":0.6}
            ]});
            let applied = apply_ok(&mut conn, &parsed, &vec![tid.clone()], &turn_messages);
            assert_eq!(applied.accepted, 1, "同为半写法应通过: {source} -> {good}; {:?}", applied.review);
            assert_eq!(applied.rejected, 1, "数字 0 不得匹配半写法: {source} -> {bad}; {:?}", applied.review);
            assert_eq!(applied.review[1]["reason"].as_str(), Some("literal_not_grounded"), "半与 0 必须区分: {source}");
        }
    }

    #[tokio::test]
    async fn extract_prompt_includes_message_created_at_and_time_rules() {
        let _provider_lock = crate::chat::PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = TempDb::new();
        let (_lock, mut env) = EnvGuard::lock();
        let seen: SeenBodies = std::sync::Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(mock_array_content_ops)).with_state(seen.clone());
        let base = serve_extract_mock(router).await;
        setup_extract_mock_env(&db, &mut env, &base);
        let conn = db.conn();
        seed_character(&conn, "c1");
        seed_chat(&conn, "c1", "ch1");
        conn.execute("INSERT INTO turns(id,character_id,chat_id,seq,status) VALUES('turn_1','c1','ch1',1,'done')", []).unwrap();
        conn.execute("INSERT INTO messages(id,chat_id,character_id,role,content,turn_id,created_at) VALUES('msg_1','ch1','c1','assistant','我昨天去了公园','turn_1','2026-12-23T04:00:00.000Z')", []).unwrap();
        let job = JobRow { id: "job-time".into(), character_id: "c1".into(), chat_id: Some("ch1".into()), job_type: "memory_extract".into(), attempts: 1, payload: json!({"chat_id":"ch1","turn_ids":["turn_1"]}) };
        let _ = process_memory_extract(&db.path, &job).await;
        let requests = seen.lock().unwrap().clone();
        assert_eq!(requests.len(), 1);
        let system = requests[0]["messages"][0]["content"].as_str().unwrap();
        assert!(system.contains("created_at") && system.contains("绝对日期") && system.contains("禁止补造"), "抽取提示应包含真实时间规则: {system}");
        let input: Value = serde_json::from_str(requests[0]["messages"][1]["content"].as_str().unwrap()).unwrap();
        assert_eq!(input["messages"][0]["created_at"], json!("2026-12-23T04:00:00.000Z"), "输入消息应保留 UTC 原始时间");
        let expected_local = format_local_message_time("2026-12-23T04:00:00.000Z");
        assert_eq!(input["messages"][0]["created_at_local"], json!(expected_local), "输入消息应同时带上与校验一致的本地时间");
    }

}
