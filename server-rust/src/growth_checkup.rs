//! 角色养成体检报告（只读）：不写库、不调用模型/外部网络。
//!
//! 接口 `GET /api/characters/:character_id/growth/checkup` 汇总现有聊天/状态/记忆/
//! 人格/关系数据，按固定检查项给出 pass / watch / fail 与下一步建议。

use super::*;
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::{DateTime, Duration as ChronoDuration, SecondsFormat, Utc};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};

/// 静态判断 extractor 的某个候选密钥环境变量是否可用；不读取/打印密钥内容。
fn extractor_key_ready<'a, I, F>(api_key_envs: I, mut has_key: F) -> bool
where
    I: IntoIterator<Item = &'a str>,
    F: FnMut(&str) -> bool,
{
    api_key_envs.into_iter().any(|raw| {
        let env_name = raw.trim();
        !env_name.is_empty() && has_key(env_name)
    })
}

/// 只做本地配置与密钥文件检查：配置能解析出 extractor 候选且至少一个候选有非空密钥即返回 true。
/// 这是配置检查，不代表密钥或通道可用；不发网络请求，也不输出任何密钥内容。
fn extractor_ready() -> bool {
    match crate::chat::resolve_provider_candidates("extractor") {
        Ok(candidates) => extractor_key_ready(
            candidates.iter().map(|c| c.api_key_env.as_str()),
            |env_name| !crate::chat::get_provider_key(env_name).is_empty(),
        ),
        Err(_) => false,
    }
}

fn check_item(id: &str, label: &str, status: &str, detail: impl Into<String>, advice: impl Into<String>) -> Value {
    let detail: String = detail.into();
    let advice: String = advice.into();
    json!({
        "id": id,
        "label": label,
        "status": status,
        "detail": detail,
        "advice": advice,
    })
}

#[derive(Debug, PartialEq)]
enum LatestStateTurn {
    None,
    Indeterminate,
    Turn { turn_id: String, assistant_message_id: Option<String>, completed_at: DateTime<Utc> },
}

#[derive(Debug, PartialEq)]
enum LatestAttemptTimeStatus {
    Ok,
    Missing,
    Invalid,
    BeforeTurn,
    OlderThan7d,
}

fn parse_state_turn_time(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw.trim()).ok().map(|dt| dt.with_timezone(&Utc))
}

/// 只考虑带 user_message_id 的已完成聊天回合；按真实时间选最新（相等时用 id 降序），任一候选时间不可解析则不确定。
fn resolve_latest_state_turn(rows: Vec<(String, String, Option<String>)>) -> LatestStateTurn {
    if rows.is_empty() {
        return LatestStateTurn::None;
    }
    let mut latest: Option<(String, DateTime<Utc>, Option<String>)> = None;
    for (id, raw_time, assistant_message_id) in rows {
        let Some(completed_at) = parse_state_turn_time(&raw_time) else {
            return LatestStateTurn::Indeterminate;
        };
        let replace = match &latest {
            None => true,
            Some((latest_id, latest_at, _)) => match completed_at.cmp(latest_at) {
                std::cmp::Ordering::Greater => true,
                std::cmp::Ordering::Equal => id.as_str() > latest_id.as_str(),
                std::cmp::Ordering::Less => false,
            },
        };
        if replace {
            latest = Some((id, completed_at, assistant_message_id));
        }
    }
    match latest {
        Some((turn_id, completed_at, assistant_message_id)) =>
            LatestStateTurn::Turn { turn_id, assistant_message_id, completed_at },
        None => LatestStateTurn::None,
    }
}

fn validate_latest_attempt_time(
    finished_at: &str,
    turn_completed_at: &DateTime<Utc>,
    cutoff: &DateTime<Utc>,
) -> LatestAttemptTimeStatus {
    let trimmed = finished_at.trim();
    if trimmed.is_empty() {
        return LatestAttemptTimeStatus::Missing;
    }
    let Some(finished) = parse_state_turn_time(trimmed) else {
        return LatestAttemptTimeStatus::Invalid;
    };
    if finished.cmp(turn_completed_at) == std::cmp::Ordering::Less {
        return LatestAttemptTimeStatus::BeforeTurn;
    }
    if finished.cmp(cutoff) == std::cmp::Ordering::Less {
        return LatestAttemptTimeStatus::OlderThan7d;
    }
    LatestAttemptTimeStatus::Ok
}

fn latest_attempt_time_reason(status: &LatestAttemptTimeStatus) -> &'static str {
    match status {
        LatestAttemptTimeStatus::Ok => "",
        LatestAttemptTimeStatus::Missing => "最新状态抽取记录缺少完成时间",
        LatestAttemptTimeStatus::Invalid => "最新状态抽取记录的完成时间格式异常",
        LatestAttemptTimeStatus::BeforeTurn => "最新状态抽取记录的完成时间早于该回合完成时间",
        LatestAttemptTimeStatus::OlderThan7d => "最新状态抽取记录的完成时间已超过 7 天",
    }
}

pub(crate) async fn growth_checkup(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(cid): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let extractor_configured = extractor_ready();
    let now = Utc::now();
    let value = db_task(&state, move |conn| build_checkup(&conn, &cid, extractor_configured, now)).await?;
    Ok(Json(value))
}

/// 纯读取构建体检报告；`now` 由调用方注入，便于单测固定近 7 天口径。
pub(crate) fn build_checkup(
    conn: &Connection,
    cid: &str,
    extractor_configured: bool,
    now: DateTime<Utc>,
) -> Result<Value, ApiError> {
    let character: Option<(String, f64, String, f64, f64)> = conn
        .query_row(
            "SELECT name, COALESCE(relation_score, 0), COALESCE(relation_stage, '初识'), COALESCE(story_days, 0), \
             COALESCE(active_days, 0) FROM characters WHERE id = ?",
            params![cid],
            |r| Ok((
                r.get::<_, String>(0)?, r.get::<_, f64>(1)?, r.get::<_, String>(2)?,
                r.get::<_, f64>(3)?, r.get::<_, f64>(4)?,
            )),
        )
        .optional()?;
    let Some((character_name, relation_score, relation_stage, story_days, active_days)) = character else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "角色不存在"));
    };

    let generated_at = now.to_rfc3339_opts(SecondsFormat::Millis, true);
    let cutoff_time = now.clone() - ChronoDuration::days(7);
    let cutoff = cutoff_time.to_rfc3339_opts(SecondsFormat::Millis, true);
    // 活跃天数按 UTC 日历日的近 7 天（含今天）去重，避免按 7×24 小时切出 8 个日期。
    let day_start = (now.date_naive() - ChronoDuration::days(6)).format("%Y-%m-%d").to_string();
    let day_end = now.date_naive().format("%Y-%m-%d").to_string();

    let done_turns: i64 = conn.query_row(
        "SELECT COUNT(*) FROM turns WHERE character_id = ? AND status = 'done'",
        params![cid], |r| r.get(0),
    )?;
    let normal_done_turns: i64 = conn.query_row(
        "SELECT COUNT(*) FROM turns t JOIN chats c ON c.id = t.chat_id \
         WHERE t.character_id = ? AND t.status = 'done' AND c.kind = 'normal'",
        params![cid], |r| r.get(0),
    )?;
    let theater_done_turns: i64 = conn.query_row(
        "SELECT COUNT(*) FROM turns t JOIN chats c ON c.id = t.chat_id \
         WHERE t.character_id = ? AND t.status = 'done' AND c.kind = 'theater'",
        params![cid], |r| r.get(0),
    )?;
    let active_days_7d: i64 = conn.query_row(
        "SELECT COUNT(DISTINCT substr(COALESCE(NULLIF(t.completed_at, ''), t.created_at), 1, 10)) \
         FROM turns t WHERE t.character_id = ? AND t.status = 'done' \
         AND substr(COALESCE(NULLIF(t.completed_at, ''), t.created_at), 1, 10) >= ? \
         AND substr(COALESCE(NULLIF(t.completed_at, ''), t.created_at), 1, 10) <= ?",
        params![cid, day_start, day_end], |r| r.get(0),
    )?;

    let (state_defs_total, state_defs_common): (i64, i64) = conn.query_row(
        "SELECT COUNT(*), COALESCE(SUM(CASE WHEN chat_id IS NULL THEN 1 ELSE 0 END), 0) \
         FROM state_defs WHERE character_id = ? AND enabled <> 0",
        params![cid], |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let state_changes_7d: i64 = conn.query_row(
        "SELECT COUNT(*) FROM state_changes WHERE character_id = ? AND created_at >= ?",
        params![cid, cutoff], |r| r.get(0),
    )?;
    // 旧库兼容：表不存在时按“近 7 天没有抽取记录”处理；正常启动由 init_db 幂等建表。
    let has_state_extract_attempts: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='state_extract_attempts')",
        [], |r| r.get::<_, i64>(0),
    ).map(|v| v != 0)?;
    let (state_extract_success_7d, state_extract_updated_7d, state_extract_failed_7d, state_extract_skipped_7d): (i64, i64, i64, i64) =
        if has_state_extract_attempts {
            conn.query_row(
                "SELECT \
                 COALESCE(SUM(CASE WHEN status IN ('updated', 'no_change') THEN 1 ELSE 0 END), 0), \
                 COALESCE(SUM(CASE WHEN status = 'updated' THEN 1 ELSE 0 END), 0), \
                 COALESCE(SUM(CASE WHEN status IN ('failed_extractor', 'failed_parse', 'failed_rejected', 'error') THEN 1 ELSE 0 END), 0), \
                 COALESCE(SUM(CASE WHEN status = 'skipped_no_defs' THEN 1 ELSE 0 END), 0) \
                 FROM state_extract_attempts WHERE character_id = ? AND finished_at >= ?",
                params![cid, cutoff], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?
        } else {
            (0, 0, 0, 0)
        };
    let latest_state_turn = match (|| -> rusqlite::Result<Vec<(String, String, Option<String>)>> {
        let mut stmt = conn.prepare(
            "SELECT id, COALESCE(NULLIF(completed_at, ''), created_at), assistant_message_id FROM turns \
             WHERE character_id = ? AND status = 'done' AND user_message_id IS NOT NULL",
        )?;
        let rows = stmt.query_map(params![cid], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get::<_, Option<String>>(2)?))
        })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })() {
        Ok(rows) => resolve_latest_state_turn(rows),
        Err(_) => LatestStateTurn::Indeterminate,
    };
    let latest_turn_attempt: Option<(String, String, String)> = match (&latest_state_turn, has_state_extract_attempts) {
        (LatestStateTurn::Turn { turn_id, assistant_message_id: Some(assistant_message_id), .. }, true)
            if !assistant_message_id.trim().is_empty() =>
        {
            conn.query_row(
                "SELECT status, error_message, finished_at FROM state_extract_attempts \
                 WHERE character_id = ? AND turn_id = ? AND assistant_message_id = ? \
                 ORDER BY finished_at DESC, id DESC LIMIT 1",
                params![cid, turn_id.as_str(), assistant_message_id.as_str()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            ).optional().ok().flatten()
        }
        _ => None,
    };

    // 记忆统计与服务端活跃视图一致：排除废弃/归档/已遗忘与提醒（reminder），只算普通记忆。
    let memories: i64 = conn.query_row(
        "SELECT COUNT(*) FROM memories WHERE character_id = ? AND kind = 'memory' \
         AND status <> 'deprecated' AND archived_at IS NULL AND forgotten_at IS NULL",
        params![cid], |r| r.get(0),
    )?;
    let memories_7d: i64 = conn.query_row(
        "SELECT COUNT(*) FROM memories WHERE character_id = ? AND kind = 'memory' \
         AND status <> 'deprecated' AND archived_at IS NULL AND forgotten_at IS NULL AND created_at >= ?",
        params![cid, cutoff], |r| r.get(0),
    )?;
    let memories_with_evidence: i64 = conn.query_row(
        "SELECT COUNT(*) FROM memories WHERE character_id = ? AND kind = 'memory' \
         AND status <> 'deprecated' AND archived_at IS NULL AND forgotten_at IS NULL AND trim(evidence) <> ''",
        params![cid], |r| r.get(0),
    )?;

    let persona_versions: i64 = conn.query_row(
        "SELECT COUNT(*) FROM persona_profiles WHERE character_id = ?",
        params![cid], |r| r.get(0),
    )?;
    let latest_profile_id: Option<String> = conn
        .query_row(
            "SELECT id FROM persona_profiles WHERE character_id = ? ORDER BY version DESC LIMIT 1",
            params![cid], |r| r.get(0),
        )
        .optional()?;
    // persona_items 保留原口径（最新档案 observed/locked 总数）；人格变化只看非 seed 的有效条目。
    // 表约束中的有效状态为 inferred/observed/locked，deprecated 不计；persona_items 没有 rejected 状态。
    let (persona_items, persona_seed_items, persona_learned_items, persona_confirmed_items) = match latest_profile_id {
        Some(pid) => conn.query_row(
            "SELECT \
             COALESCE(SUM(CASE WHEN status IN ('observed', 'locked') THEN 1 ELSE 0 END), 0), \
             COALESCE(SUM(CASE WHEN TRIM(COALESCE(origin, '')) = 'seed' AND status IN ('inferred', 'observed', 'locked') THEN 1 ELSE 0 END), 0), \
             COALESCE(SUM(CASE WHEN TRIM(COALESCE(origin, '')) NOT IN ('', 'seed') AND status IN ('inferred', 'observed', 'locked') THEN 1 ELSE 0 END), 0), \
             COALESCE(SUM(CASE WHEN TRIM(COALESCE(origin, '')) NOT IN ('', 'seed') AND status IN ('observed', 'locked') THEN 1 ELSE 0 END), 0) \
             FROM persona_items WHERE profile_id = ?",
            params![pid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?,
        None => (0, 0, 0, 0),
    };

    let extractor_check = if extractor_configured {
        check_item(
            "extractor", "抽取通道已配置", "pass",
            "抽取通道已配置（本次体检未联网验证密钥是否可用）。", "",
        )
    } else {
        check_item(
            "extractor", "抽取通道已配置", "fail",
            "抽取通道尚未配置完整。",
            "到「设置 → AI服务设置」检查抽取通道配置和密钥。",
        )
    };

    let state_defs_check = if state_defs_total == 0 {
        check_item(
            "state_defs", "状态变量已定义", "fail",
            "还没有启用的状态变量定义。",
            "成长 → 设置 → 更多功能 → 状态变量 → 加载默认模板",
        )
    } else if state_defs_common == 0 {
        check_item(
            "state_defs", "状态变量已定义", "watch",
            format!(
                "已启用 {} 个状态变量，但角色通用定义为 0 个（{} 个限定会话），只对部分会话生效，小剧场等可能不更新。",
                state_defs_total,
                state_defs_total - state_defs_common,
            ),
            "在「成长 → 设置 → 更多功能 → 状态变量」中为角色添加通用状态变量。",
        )
    } else {
        check_item(
            "state_defs", "状态变量已定义", "pass",
            format!(
                "已启用 {} 个状态变量：角色通用 {} 个，会话限定 {} 个。",
                state_defs_total, state_defs_common, state_defs_total - state_defs_common,
            ),
            "",
        )
    };

    let state_update_advice = "再聊 2–3 轮，并到「设置 → AI服务设置」检查抽取通道是否正常。";
    let state_updates_check = if done_turns == 0 {
        check_item(
            "state_updates", "状态能随聊天更新", "watch",
            "尚未完成聊天轮次。",
            "先完成几轮聊天，再体检看状态是否更新。",
        )
    } else {
        match &latest_state_turn {
            LatestStateTurn::None => check_item(
                "state_updates", "状态能随聊天更新", "watch",
                "尚未完成聊天回合。",
                "先完成几轮普通聊天，再体检看状态是否更新。",
            ),
            LatestStateTurn::Indeterminate => check_item(
                "state_updates", "状态能随聊天更新", "watch",
                "最新聊天回合的完成时间格式异常，暂时不能确定最新回合的状态抽取结果；请稍后刷新体检。",
                state_update_advice,
            ),
            LatestStateTurn::Turn { completed_at, .. } => match latest_turn_attempt.as_ref() {
                None => check_item(
                    "state_updates", "状态能随聊天更新", "watch",
                    "最新一轮聊天还没有当前版本的状态抽取记录，可能还在更新中；请稍后刷新体检。",
                    "稍后再刷新体检；若一直没有记录，到「设置 → AI服务设置」检查抽取通道。",
                ),
                Some((latest_status, latest_error, latest_finished_at)) => {
                    let latest_label = match latest_status.as_str() {
                        "updated" => "有变化",
                        "no_change" => "正常无变化",
                        "skipped_no_defs" => "因没有可用状态变量被跳过",
                        _ => "失败",
                    };
                    if latest_status.as_str() == "updated" || latest_status.as_str() == "no_change" {
                        let time_status = validate_latest_attempt_time(
                            latest_finished_at, completed_at, &cutoff_time,
                        );
                        if time_status != LatestAttemptTimeStatus::Ok {
                            let reason = latest_attempt_time_reason(&time_status);
                            check_item(
                                "state_updates", "状态能随聊天更新", "watch",
                                format!("{}，还不能确认该回合状态已更新；请稍后刷新体检。", reason),
                                state_update_advice,
                            )
                        } else if state_extract_failed_7d == 0 && state_extract_skipped_7d == 0 {
                            check_item(
                                "state_updates", "状态能随聊天更新", "pass",
                                format!(
                                    "近 7 天状态抽取成功 {} 次、有变化 {} 次，最近一次为{}。",
                                    state_extract_success_7d, state_extract_updated_7d, latest_label,
                                ),
                                "",
                            )
                        } else {
                            check_item(
                                "state_updates", "状态能随聊天更新", "watch",
                                format!(
                                    "近 7 天状态抽取成功 {} 次、失败 {} 次、跳过 {} 次；最近一次为{}。",
                                    state_extract_success_7d, state_extract_failed_7d, state_extract_skipped_7d,
                                    latest_label,
                                ),
                                "到「设置 → AI服务设置」检查抽取通道，并再聊几轮观察状态是否稳定更新。",
                            )
                        }
                    } else if latest_status.as_str() == "skipped_no_defs" {
                        check_item(
                            "state_updates", "状态能随聊天更新", "watch",
                            format!(
                                "最近一次状态抽取因没有可用状态变量被跳过（近7天成功{}次、失败{}次、跳过{}次）。",
                                state_extract_success_7d, state_extract_failed_7d, state_extract_skipped_7d,
                            ),
                            "到「成长 → 设置 → 更多功能 → 状态变量」检查状态变量是否启用。",
                        )
                    } else {
                        let reason = if latest_error.trim().is_empty() { "状态抽取出错" } else { latest_error.trim() };
                        check_item(
                            "state_updates", "状态能随聊天更新", "watch",
                            format!(
                                "最近一次状态抽取失败：{}（近7天成功{}次、失败{}次、跳过{}次）。",
                                reason, state_extract_success_7d, state_extract_failed_7d, state_extract_skipped_7d,
                            ),
                            "到「设置 → AI服务设置」检查抽取通道，并再聊几轮观察状态是否更新。",
                        )
                    }
                }
            },
        }
    };

    let memories_check = if memories > 0 {
        if memories_with_evidence > 0 {
            check_item(
                "memories", "记忆已开始积累", "pass",
                format!(
                    "已有 {} 条活跃记忆，其中 {} 条带证据原文（近 7 天新增 {} 条）。",
                    memories, memories_with_evidence, memories_7d,
                ),
                "",
            )
        } else {
            check_item(
                "memories", "记忆已开始积累", "watch",
                format!("已有 {} 条活跃记忆，但都缺少证据原文（近 7 天新增 {} 条）。", memories, memories_7d),
                "继续聊并观察新记忆是否带证据；若一直没有，到「设置 → AI服务设置」检查抽取通道。",
            )
        }
    } else if done_turns < 5 {
        check_item(
            "memories", "记忆已开始积累", "watch",
            format!("已完成 {} 轮，还没有积累记忆；通常约每 5 轮抽取一次。", done_turns),
            "再聊几轮（约每 5 轮抽取一次），并到「设置 → AI服务设置」检查抽取通道。",
        )
    } else if done_turns < 10 {
        check_item(
            "memories", "记忆已开始积累", "watch",
            format!("已完成 {} 轮，还没有积累记忆（通常约每 5 轮抽取一次）。", done_turns),
            "再聊几轮，并到「设置 → AI服务设置」检查抽取通道。",
        )
    } else {
        check_item(
            "memories", "记忆已开始积累", "fail",
            format!("已完成 {} 轮，仍没有积累任何记忆。", done_turns),
            "到「设置 → AI服务设置」检查抽取通道，并确认记忆抽取正常。",
        )
    };

    let persona_no_learned_note = if persona_seed_items > 0 {
        format!("当前 {} 条均为初始设定，初始设定不计入人格变化。", persona_seed_items)
    } else {
        "暂未发现后天新增/修改的条目，初始设定不计入人格变化。".to_string()
    };
    let persona_check = if persona_learned_items > 0 {
        check_item(
            "persona", "人格有变化", "pass",
            format!(
                "最新人格档案有 {} 条后天新增/修改的条目（已观察/锁定 {} 条）；初始设定 {} 条不计入变化。",
                persona_learned_items, persona_confirmed_items, persona_seed_items,
            ),
            "",
        )
    } else if done_turns < 10 {
        check_item(
            "persona", "人格有变化", "watch",
            format!(
                "已完成 {} 轮，最新人格档案还没有后天新增/修改的条目；{} 还需要继续聊。",
                done_turns, persona_no_learned_note,
            ),
            "继续聊到 10 轮以上，再体检看人格是否有变化。",
        )
    } else if memories >= 2 {
        check_item(
            "persona", "人格有变化", "fail",
            format!(
                "已完成 {} 轮且已有 {} 条活跃记忆，但最新人格档案还没有后天新增/修改的条目；{}",
                done_turns, memories, persona_no_learned_note,
            ),
            "继续聊并到「设置 → AI服务设置」检查抽取通道，观察人格是否更新。",
        )
    } else {
        check_item(
            "persona", "人格有变化", "watch",
            format!(
                "已完成 {} 轮，最新人格档案还没有后天新增/修改的条目；{} 活跃记忆只有 {} 条，继续聊观察。",
                done_turns, persona_no_learned_note, memories,
            ),
            "再积累一些记忆和对话，再看人格是否更新。",
        )
    };

    let relation_check = if relation_score > 0.0 {
        check_item(
            "relation", "关系轴开始推进", "pass",
            format!("关系轴已推进到「{}」，关系分 {:.1}。", relation_stage, relation_score),
            "",
        )
    } else if done_turns == 0 {
        check_item(
            "relation", "关系轴开始推进", "watch",
            "尚未完成聊天轮次，关系轴还未开始推进。",
            "先完成几轮聊天，再看关系轴是否推进。",
        )
    } else if done_turns >= 3 {
        check_item(
            "relation", "关系轴开始推进", "fail",
            format!("已完成 {} 轮，但关系分仍为 0，关系轴还没有推进。", done_turns),
            "继续聊并观察关系变化；若仍无变化，到「设置 → AI服务设置」检查抽取通道。",
        )
    } else {
        check_item(
            "relation", "关系轴开始推进", "watch",
            format!("已完成 {} 轮，关系分仍为 0，再聊几轮观察。", done_turns),
            "再聊 2–3 轮，看关系轴是否推进。",
        )
    };

    let checks = vec![
        extractor_check,
        state_defs_check,
        state_updates_check,
        memories_check,
        persona_check,
        relation_check,
    ];
    let overall = if checks.iter().any(|c| c["status"].as_str() == Some("fail")) {
        "fail"
    } else if checks.iter().any(|c| c["status"].as_str() == Some("watch")) {
        "watch"
    } else {
        "pass"
    };
    let headline = match overall {
        "pass" => "检查通过",
        "watch" => "还需观察",
        _ => "需要处理",
    };

    let mut next_steps: Vec<String> = Vec::new();
    if overall == "pass" {
        next_steps.push("继续正常聊天，7 天后再体检一次".to_string());
    } else {
        for check in &checks {
            if check["status"].as_str() != Some("pass") {
                let advice = check["advice"].as_str().unwrap_or("").trim();
                if !advice.is_empty() && !next_steps.iter().any(|s| s == advice) {
                    next_steps.push(advice.to_string());
                }
            }
        }
        next_steps.truncate(5);
        if next_steps.is_empty() {
            next_steps.push("继续正常聊天，7 天后再体检一次".to_string());
        }
    }

    let summary = format!(
        "已聊成 {} 轮（普通 {} / 小剧场 {}），近 7 天活跃 {} 天。",
        done_turns, normal_done_turns, theater_done_turns, active_days_7d,
    );

    Ok(json!({
        "generated_at": generated_at,
        "character_id": cid,
        "character_name": character_name,
        "overall": overall,
        "headline": headline,
        "summary": summary,
        "checks": checks,
        "stats": {
            "done_turns": done_turns,
            "normal_done_turns": normal_done_turns,
            "theater_done_turns": theater_done_turns,
            "active_days_7d": active_days_7d,
            "active_days": active_days,
            "state_defs": state_defs_total,
            "state_changes_7d": state_changes_7d,
            "memories": memories,
            "memories_7d": memories_7d,
            "memories_with_evidence": memories_with_evidence,
            "persona_versions": persona_versions,
            "persona_items": persona_items,
            "persona_seed_items": persona_seed_items,
            "persona_learned_items": persona_learned_items,
            "persona_confirmed_items": persona_confirmed_items,
            "relation_score": relation_score,
            "relation_stage": relation_stage,
            "story_days": story_days,
        },
        "next_steps": next_steps,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use chrono::{DateTime, Utc};
    use rusqlite::{params, Connection};
    use serde_json::{json, Value};
    use std::path::PathBuf;
    use std::sync::Arc;

    struct TempDb { dir: PathBuf, path: PathBuf }
    impl TempDb {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("roleplay_checkup_test_{}", crate::random_hex(8)));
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

    fn test_now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-23T12:00:00Z").unwrap().with_timezone(&Utc)
    }

    fn insert_char(conn: &Connection, id: &str, name: &str, relation_score: f64, relation_stage: &str, story_days: f64, active_days: f64) {
        conn.execute(
            "INSERT INTO characters(id, name, relation_stage, relation_score, story_days, active_days) VALUES(?, ?, ?, ?, ?, ?)",
            params![id, name, relation_stage, relation_score, story_days, active_days],
        ).unwrap();
    }

    fn insert_state_def(conn: &Connection, id: &str, cid: &str, chat_id: Option<&str>, name: &str) {
        conn.execute(
            "INSERT INTO state_defs(id, character_id, chat_id, name, label, kind, enabled, created_at, updated_at) \
             VALUES(?, ?, ?, ?, ?, 'string', 1, '2026-12-20T00:00:00.000Z', '2026-12-20T00:00:00.000Z')",
            params![id, cid, chat_id, name, name],
        ).unwrap();
    }

    fn insert_chat(conn: &Connection, id: &str, cid: &str, kind: &str) {
        conn.execute(
            "INSERT INTO chats(id, character_id, kind, created_at, updated_at) VALUES(?, ?, ?, ?, ?)",
            params![id, cid, kind, "2026-12-20T00:00:00.000Z", "2026-12-20T00:00:00.000Z"],
        ).unwrap();
    }

    fn insert_turn_row(
        conn: &Connection,
        id: &str,
        cid: &str,
        chat_id: &str,
        seq: i64,
        user_message_id: Option<&str>,
        assistant_message_id: Option<&str>,
        status: &str,
        created_at: &str,
        completed_at: Option<&str>,
    ) {
        conn.execute(
            "INSERT INTO turns(id, character_id, chat_id, seq, user_message_id, assistant_message_id, status, created_at, completed_at) VALUES(?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![id, cid, chat_id, seq, user_message_id, assistant_message_id, status, created_at, completed_at],
        ).unwrap();
    }

    fn insert_turn(conn: &Connection, id: &str, cid: &str, chat_id: &str, seq: i64, status: &str, created_at: &str, completed_at: Option<&str>) {
        let user_message_id = format!("user_{id}");
        let assistant_message_id = format!("assistant_{id}");
        insert_turn_row(
            conn, id, cid, chat_id, seq, Some(user_message_id.as_str()),
            Some(assistant_message_id.as_str()), status, created_at, completed_at,
        );
    }

    fn insert_opening_turn(conn: &Connection, id: &str, cid: &str, chat_id: &str, seq: i64, created_at: &str, completed_at: &str) {
        insert_turn_row(conn, id, cid, chat_id, seq, None, None, "done", created_at, Some(completed_at));
    }

    fn insert_state_change(conn: &Connection, id: &str, cid: &str, chat_id: &str, name: &str, payload: &str, created_at: &str) {
        conn.execute(
            "INSERT INTO state_changes(id, character_id, chat_id, op, name, payload_json, created_at) \
             VALUES(?, ?, ?, 'set', ?, ?, ?)",
            params![id, cid, chat_id, name, payload, created_at],
        ).unwrap();
    }

    fn insert_state_extract_attempt_with_assistant(
        conn: &Connection,
        id: &str,
        cid: &str,
        chat_id: &str,
        turn_id: &str,
        assistant_message_id: &str,
        status: &str,
        ops_count: i64,
        error_message: &str,
        finished_at: &str,
    ) {
        conn.execute(
            "INSERT INTO state_extract_attempts(id, character_id, chat_id, turn_id, assistant_message_id, status, ops_count, error_message, created_at, finished_at) \
             VALUES(?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![id, cid, chat_id, turn_id, assistant_message_id, status, ops_count, error_message, finished_at, finished_at],
        ).unwrap();
    }

    fn insert_state_extract_attempt(
        conn: &Connection,
        id: &str,
        cid: &str,
        chat_id: &str,
        turn_id: &str,
        status: &str,
        ops_count: i64,
        error_message: &str,
        finished_at: &str,
    ) {
        let assistant_message_id = format!("assistant_{turn_id}");
        insert_state_extract_attempt_with_assistant(
            conn, id, cid, chat_id, turn_id, assistant_message_id.as_str(), status,
            ops_count, error_message, finished_at,
        );
    }

    fn insert_memory(conn: &Connection, id: &str, cid: &str, content: &str, evidence: &str, created_at: &str) {
        conn.execute(
            "INSERT INTO memories(id, character_id, type, kind, content, evidence, status, created_at, updated_at) \
             VALUES(?, ?, 'cognition', 'memory', ?, ?, 'inferred', ?, ?)",
            params![id, cid, content, evidence, created_at, created_at],
        ).unwrap();
    }

    fn insert_persona_profile(conn: &Connection, pid: &str, cid: &str, version: i64) {
        conn.execute(
            "INSERT INTO persona_profiles(id, character_id, version, profile_json, created_at) \
             VALUES(?, ?, ?, '{}', '2026-12-21T00:00:00.000Z')",
            params![pid, cid, version],
        ).unwrap();
    }

    fn insert_persona_item(conn: &Connection, id: &str, cid: &str, pid: &str, value: &str, status: &str, origin: &str) {
        conn.execute(
            "INSERT INTO persona_items(id, character_id, profile_id, field, value, value_normalized, status, origin) \
             VALUES(?, ?, ?, 'traits', ?, ?, ?, ?)",
            params![id, cid, pid, value, value, status, origin],
        ).unwrap();
    }

    fn check<'a>(v: &'a Value, id: &str) -> &'a Value {
        v["checks"].as_array().unwrap().iter().find(|c| c["id"] == id).expect("check exists")
    }

    #[test]
    fn extractor_key_ready_requires_nonempty_env_and_available_key() {
        let keys = ["EXTRACTOR_API_KEY"];
        assert!(!extractor_key_ready(["", "  ", "MISSING"], |name| keys.contains(&name)));
        assert!(extractor_key_ready(["MISSING", " EXTRACTOR_API_KEY "], |name| keys.contains(&name)));
        assert!(!extractor_key_ready(["EXTRACTOR_API_KEY"], |_| false));
    }

    #[test]
    fn new_character_without_state_defs_or_chats_reports_fail() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "新角色", 0.0, "初识", 0.0, 0.0);
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        assert_eq!(v["overall"], "fail");
        assert_eq!(v["headline"], "需要处理");
        assert_eq!(v["summary"], "已聊成 0 轮（普通 0 / 小剧场 0），近 7 天活跃 0 天。");
        assert_eq!(check(&v, "extractor")["status"], "pass");
        assert_eq!(check(&v, "state_defs")["status"], "fail");
        assert!(check(&v, "state_defs")["advice"].as_str().unwrap().contains("成长 → 设置 → 更多功能 → 状态变量 → 加载默认模板"));
        assert_eq!(check(&v, "state_updates")["status"], "watch");
        let ids: Vec<&str> = v["checks"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
        assert_eq!(ids, vec!["extractor", "state_defs", "state_updates", "memories", "persona", "relation"]);
        assert!(v["checks"].as_array().unwrap().iter().any(|c| c["id"] == "state_defs" && c["status"] == "fail"));
    }

    #[test]
    fn common_state_def_without_done_turns_is_watch() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿甲", 0.0, "初识", 0.0, 0.0);
        insert_state_def(&conn, "sd1", "c1", None, "mood");
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        assert_eq!(check(&v, "state_defs")["status"], "pass");
        assert_eq!(check(&v, "state_updates")["status"], "watch");
        assert!(check(&v, "state_updates")["detail"].as_str().unwrap().contains("尚未完成聊天轮次"));
        assert_eq!(v["overall"], "watch");
        assert_eq!(v["headline"], "还需观察");
        assert_eq!(v["stats"]["state_defs"], 1);
    }

    #[test]
    fn healthy_character_passes_all_checks() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿乙", 12.5, "亲近", 7.5, 5.0);
        insert_state_def(&conn, "sd1", "c1", None, "mood");
        insert_chat(&conn, "chat-n", "c1", "normal");
        insert_chat(&conn, "chat-t", "c1", "theater");
        insert_turn(&conn, "t1", "c1", "chat-n", 1, "done", "2026-12-22T09:00:00.000Z", Some("2026-12-22T09:01:00.000Z"));
        insert_turn(&conn, "t2", "c1", "chat-n", 2, "done", "2026-12-22T10:00:00.000Z", Some("2026-12-22T10:01:00.000Z"));
        insert_turn(&conn, "t3", "c1", "chat-n", 3, "done", "2026-12-23T09:00:00.000Z", Some("2026-12-23T09:01:00.000Z"));
        insert_turn(&conn, "t4", "c1", "chat-n", 4, "done", "2026-12-23T10:00:00.000Z", Some("2026-12-23T10:01:00.000Z"));
        insert_turn(&conn, "tt1", "c1", "chat-t", 1, "done", "2026-12-23T11:00:00.000Z", Some("2026-12-23T11:01:00.000Z"));
        insert_turn(&conn, "tf1", "c1", "chat-n", 5, "failed", "2026-12-23T11:30:00.000Z", None);
        insert_state_change(&conn, "sc1", "c1", "chat-n", "mood", r#"{"value":"开心"}"#, "2026-12-23T11:30:00.000Z");
        insert_state_extract_attempt(&conn, "sea-healthy", "c1", "chat-n", "tt1", "updated", 1, "", "2026-12-23T11:30:05.000Z");
        insert_memory(&conn, "m1", "c1", "她喜欢海", "她亲口说的", "2026-12-23T09:00:00.000Z");
        insert_persona_profile(&conn, "pp1", "c1", 1);
        insert_persona_item(&conn, "pi1", "c1", "pp1", "勇敢", "observed", "trained");

        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        assert_eq!(v["overall"], "pass");
        assert_eq!(v["headline"], "检查通过");
        assert_eq!(v["summary"], "已聊成 5 轮（普通 4 / 小剧场 1），近 7 天活跃 2 天。");
        for id in ["extractor", "state_defs", "state_updates", "memories", "persona", "relation"] {
            assert_eq!(check(&v, id)["status"], "pass", "check {id} should pass");
        }
        assert_eq!(v["stats"]["done_turns"], 5);
        assert_eq!(v["stats"]["normal_done_turns"], 4);
        assert_eq!(v["stats"]["theater_done_turns"], 1);
        assert_eq!(v["stats"]["active_days_7d"], 2);
        assert_eq!(v["stats"]["active_days"], 5.0);
        assert_eq!(v["stats"]["state_defs"], 1);
        assert_eq!(v["stats"]["state_changes_7d"], 1);
        assert_eq!(v["stats"]["memories"], 1);
        assert_eq!(v["stats"]["memories_7d"], 1);
        assert_eq!(v["stats"]["memories_with_evidence"], 1);
        assert_eq!(v["stats"]["persona_versions"], 1);
        assert_eq!(v["stats"]["persona_items"], 1);
        assert_eq!(v["stats"]["persona_seed_items"], 0);
        assert_eq!(v["stats"]["persona_learned_items"], 1);
        assert_eq!(v["stats"]["persona_confirmed_items"], 1);
        assert_eq!(v["stats"]["relation_score"], 12.5);
        assert_eq!(v["stats"]["relation_stage"], "亲近");
        assert_eq!(v["stats"]["story_days"], 7.5);
        assert_eq!(check(&v, "extractor")["detail"], "抽取通道已配置（本次体检未联网验证密钥是否可用）。");
        assert_eq!(check(&v, "state_updates")["detail"], "近 7 天状态抽取成功 1 次、有变化 1 次，最近一次为有变化。");
        assert_eq!(check(&v, "relation")["detail"], "关系轴已推进到「亲近」，关系分 12.5。");
        assert!(!check(&v, "relation")["detail"].as_str().unwrap().contains("剧情天数"));
        assert_eq!(
            check(&v, "persona")["detail"],
            "最新人格档案有 1 条后天新增/修改的条目（已观察/锁定 1 条）；初始设定 0 条不计入变化。",
        );
        assert_eq!(v["next_steps"], json!(["继续正常聊天，7 天后再体检一次"]));
    }

    #[test]
    fn session_only_state_defs_is_watch() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿丙", 0.0, "初识", 0.0, 0.0);
        insert_state_def(&conn, "sd1", "c1", Some("chat-1"), "mood");
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        assert_eq!(check(&v, "state_defs")["status"], "watch");
        let detail = check(&v, "state_defs")["detail"].as_str().unwrap();
        assert!(detail.contains("只对部分会话生效"));
        assert!(detail.contains("小剧场"));
        assert_eq!(v["stats"]["state_defs"], 1);
        assert_eq!(v["overall"], "watch");
    }

    #[test]
    fn ten_done_turns_without_memories_fails_memories_and_persona_stays_watch() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿丁", 5.0, "熟悉", 1.0, 1.0);
        insert_state_def(&conn, "sd1", "c1", None, "mood");
        insert_chat(&conn, "chat-n", "c1", "normal");
        for seq in 1..=10 {
            let ts = format!("2026-12-23T{:02}:00:00.000Z", seq);
            insert_turn(&conn, &format!("t{seq}"), "c1", "chat-n", seq, "done", &ts, Some(&ts));
        }
        insert_state_change(&conn, "sc1", "c1", "chat-n", "mood", r#"{"value":"平静"}"#, "2026-12-23T11:30:00.000Z");
        insert_state_extract_attempt(&conn, "sea-10-no-mem", "c1", "chat-n", "t10", "updated", 1, "", "2026-12-23T11:30:05.000Z");
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        assert_eq!(check(&v, "memories")["status"], "fail");
        assert_eq!(check(&v, "persona")["status"], "watch");
        assert_eq!(check(&v, "extractor")["status"], "pass");
        assert_eq!(check(&v, "state_defs")["status"], "pass");
        assert_eq!(check(&v, "state_updates")["status"], "pass");
        assert_eq!(check(&v, "relation")["status"], "pass");
        assert_eq!(v["overall"], "fail");
        assert_eq!(v["stats"]["done_turns"], 10);
        assert_eq!(v["stats"]["memories"], 0);
        assert_eq!(v["stats"]["persona_items"], 0);
    }

    #[test]
    fn ten_done_turns_with_memories_and_no_persona_fails_persona() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿戊", 3.0, "熟悉", 2.0, 2.0);
        insert_state_def(&conn, "sd1", "c1", None, "mood");
        insert_chat(&conn, "chat-n", "c1", "normal");
        for seq in 1..=10 {
            let ts = format!("2026-12-23T{:02}:00:00.000Z", seq);
            insert_turn(&conn, &format!("t{seq}"), "c1", "chat-n", seq, "done", &ts, Some(&ts));
        }
        insert_state_change(&conn, "sc1", "c1", "chat-n", "mood", r#"{"value":"平静"}"#, "2026-12-23T11:30:00.000Z");
        insert_state_extract_attempt(&conn, "sea-10-mem", "c1", "chat-n", "t10", "updated", 1, "", "2026-12-23T11:30:05.000Z");
        insert_memory(&conn, "m1", "c1", "记忆一", "证据一", "2026-12-22T09:00:00.000Z");
        insert_memory(&conn, "m2", "c1", "记忆二", "证据二", "2026-12-23T09:00:00.000Z");
        // 最新 v2 只有已废弃项，旧 v1 的 observed 项不应被沿用，也不计入人格变化。
        insert_persona_profile(&conn, "pp1", "c1", 1);
        insert_persona_item(&conn, "pi1", "c1", "pp1", "勇敢", "observed", "trained");
        insert_persona_profile(&conn, "pp2", "c1", 2);
        insert_persona_item(&conn, "pi2", "c1", "pp2", "犹豫", "deprecated", "trained");
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        assert_eq!(check(&v, "memories")["status"], "pass");
        assert_eq!(check(&v, "persona")["status"], "fail");
        assert_eq!(v["stats"]["persona_versions"], 2);
        assert_eq!(v["stats"]["persona_items"], 0);
        assert_eq!(v["stats"]["persona_seed_items"], 0);
        assert_eq!(v["stats"]["persona_learned_items"], 0);
        assert_eq!(v["stats"]["persona_confirmed_items"], 0);
        assert!(check(&v, "persona")["detail"].as_str().unwrap().contains("初始设定不计入人格变化"));
        assert_eq!(v["overall"], "fail");
    }

    #[test]
    fn extractor_unconfigured_reports_incomplete_without_claiming_key_invalid() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿己", 0.0, "初识", 0.0, 0.0);
        let v = build_checkup(&conn, "c1", false, test_now()).unwrap();
        let c = check(&v, "extractor");
        assert_eq!(c["status"], "fail");
        assert_eq!(c["detail"], "抽取通道尚未配置完整。");
        assert_eq!(c["advice"], "到「设置 → AI服务设置」检查抽取通道配置和密钥。");
        assert!(!c["detail"].as_str().unwrap().contains("密钥不可用"));
    }

    #[test]
    fn resolve_latest_state_turn_parses_mixed_times_and_breaks_ties_by_id() {
        let rows = vec![
            ("turn-old-offset".to_string(), "2026-12-22T20:00:00-05:00".to_string(), Some("assistant-old".to_string())),
            ("turn-old-frac".to_string(), "2026-12-23T01:30:00.250Z".to_string(), Some("assistant-old-frac".to_string())),
            ("turn-latest-frac".to_string(), "2026-12-23T03:00:00.500Z".to_string(), Some("assistant-latest".to_string())),
            ("turn-latest-whole".to_string(), "2026-12-23T03:00:00Z".to_string(), Some("assistant-whole".to_string())),
            ("turn-mid-offset".to_string(), "2026-12-23T10:30:00+08:00".to_string(), Some("assistant-mid".to_string())),
        ];
        match resolve_latest_state_turn(rows) {
            LatestStateTurn::Turn { turn_id, assistant_message_id, .. } => {
                assert_eq!(turn_id, "turn-latest-frac");
                assert_eq!(assistant_message_id.as_deref(), Some("assistant-latest"));
            }
            other => panic!("unexpected latest turn: {:?}", other),
        }
        let tie = vec![
            ("a".to_string(), "2026-12-23T11:00:00+08:00".to_string(), Some("assistant-a".to_string())),
            ("b".to_string(), "2026-12-23T03:00:00Z".to_string(), Some("assistant-b".to_string())),
        ];
        match resolve_latest_state_turn(tie) {
            LatestStateTurn::Turn { turn_id, assistant_message_id, .. } => {
                assert_eq!(turn_id, "b");
                assert_eq!(assistant_message_id.as_deref(), Some("assistant-b"));
            }
            other => panic!("unexpected tie turn: {:?}", other),
        }
        assert_eq!(resolve_latest_state_turn(vec![]), LatestStateTurn::None);
        let invalid = vec![
            ("valid".to_string(), "2026-12-23T03:00:00Z".to_string(), Some("assistant-valid".to_string())),
            ("bad".to_string(), "not-a-time".to_string(), None),
        ];
        assert_eq!(resolve_latest_state_turn(invalid), LatestStateTurn::Indeterminate);
    }

    #[test]
    fn late_success_from_old_turn_does_not_cover_latest_turn() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿辰", 1.0, "初识", 0.0, 1.0);
        insert_state_def(&conn, "sd1", "c1", None, "mood");
        insert_chat(&conn, "chat-n", "c1", "normal");
        insert_turn(&conn, "t-old", "c1", "chat-n", 1, "done", "2026-12-23T09:00:00.000Z", Some("2026-12-23T09:01:00.000Z"));
        insert_turn(&conn, "t-new", "c1", "chat-n", 2, "done", "2026-12-23T10:59:00.000Z", Some("2026-12-23T11:00:00.000Z"));
        insert_state_extract_attempt(
            &conn, "sea-old-late", "c1", "chat-n", "t-old", "updated", 1, "",
            "2026-12-23T11:30:00.000Z",
        );
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "state_updates");
        assert_eq!(c["status"], "watch");
        assert!(c["detail"].as_str().unwrap().contains("最新一轮聊天还没有当前版本的状态抽取记录"));
    }

    #[test]
    fn success_from_other_chat_does_not_cover_latest_turn() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿巳", 1.0, "初识", 0.0, 1.0);
        insert_state_def(&conn, "sd1", "c1", None, "mood");
        insert_chat(&conn, "chat-a", "c1", "normal");
        insert_chat(&conn, "chat-b", "c1", "normal");
        insert_turn(&conn, "t-a", "c1", "chat-a", 1, "done", "2026-12-23T09:00:00.000Z", Some("2026-12-23T09:01:00.000Z"));
        insert_turn(&conn, "t-b", "c1", "chat-b", 1, "done", "2026-12-23T10:59:00.000Z", Some("2026-12-23T11:00:00.000Z"));
        insert_state_extract_attempt(
            &conn, "sea-chat-a", "c1", "chat-a", "t-a", "updated", 1, "",
            "2026-12-23T11:30:00.000Z",
        );
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "state_updates");
        assert_eq!(c["status"], "watch");
        assert!(c["detail"].as_str().unwrap().contains("最新一轮聊天还没有当前版本的状态抽取记录"));
    }

    #[test]
    fn opening_only_done_turn_is_watch_not_latest_chat() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿午", 1.0, "初识", 0.0, 1.0);
        insert_state_def(&conn, "sd1", "c1", None, "mood");
        insert_chat(&conn, "chat-n", "c1", "normal");
        insert_opening_turn(
            &conn, "open-1", "c1", "chat-n", 1,
            "2026-12-23T10:00:00.000Z", "2026-12-23T10:01:00.000Z",
        );
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "state_updates");
        assert_eq!(c["status"], "watch");
        assert!(c["detail"].as_str().unwrap().contains("尚未完成聊天回合"));
    }

    #[test]
    fn opening_done_turn_does_not_hide_older_chat_turn_result() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿酉", 1.0, "初识", 0.0, 1.0);
        insert_state_def(&conn, "sd1", "c1", None, "mood");
        insert_chat(&conn, "chat-n", "c1", "normal");
        insert_turn(&conn, "t1", "c1", "chat-n", 1, "done", "2026-12-23T09:00:00.000Z", Some("2026-12-23T09:01:00.000Z"));
        insert_opening_turn(
            &conn, "open-latest", "c1", "chat-n", 2,
            "2026-12-23T10:59:00.000Z", "2026-12-23T11:00:00.000Z",
        );
        insert_state_extract_attempt(&conn, "sea-t1", "c1", "chat-n", "t1", "updated", 1, "", "2026-12-23T09:01:05.000Z");
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "state_updates");
        assert_eq!(c["status"], "pass");
    }

    #[test]
    fn unparseable_latest_turn_time_is_watch_with_reason() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿未", 1.0, "初识", 0.0, 1.0);
        insert_state_def(&conn, "sd1", "c1", None, "mood");
        insert_chat(&conn, "chat-n", "c1", "normal");
        insert_turn(
            &conn, "t-bad", "c1", "chat-n", 1, "done",
            "2026-12-23T09:00:00.000Z", Some("not-a-time"),
        );
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "state_updates");
        assert_eq!(c["status"], "watch");
        assert!(c["detail"].as_str().unwrap().contains("时间格式异常"));
    }

    #[test]
    fn latest_attempt_time_validation_classifies_bounds() {
        let turn_at = parse_state_turn_time("2026-12-23T11:00:00Z").unwrap();
        let cutoff = parse_state_turn_time("2026-12-16T12:00:00Z").unwrap();
        assert_eq!(validate_latest_attempt_time("", &turn_at, &cutoff), LatestAttemptTimeStatus::Missing);
        assert_eq!(validate_latest_attempt_time("not-a-time", &turn_at, &cutoff), LatestAttemptTimeStatus::Invalid);
        assert_eq!(
            validate_latest_attempt_time("2026-12-23T10:59:59.999Z", &turn_at, &cutoff),
            LatestAttemptTimeStatus::BeforeTurn,
        );
        assert_eq!(
            validate_latest_attempt_time("2026-12-23T11:00:00Z", &turn_at, &cutoff),
            LatestAttemptTimeStatus::Ok,
        );
        assert_eq!(
            validate_latest_attempt_time("2026-12-23T19:00:00+08:00", &turn_at, &cutoff),
            LatestAttemptTimeStatus::Ok,
        );
        let older_turn = parse_state_turn_time("2026-12-10T11:00:00Z").unwrap();
        assert_eq!(
            validate_latest_attempt_time("2026-12-15T23:59:59Z", &older_turn, &cutoff),
            LatestAttemptTimeStatus::OlderThan7d,
        );
        assert_eq!(
            validate_latest_attempt_time("2026-12-16T12:00:00Z", &older_turn, &cutoff),
            LatestAttemptTimeStatus::Ok,
        );
    }

    #[test]
    fn latest_attempt_valid_time_after_turn_passes() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿戌", 1.0, "初识", 0.0, 1.0);
        insert_chat(&conn, "chat-n", "c1", "normal");
        insert_turn(&conn, "t1", "c1", "chat-n", 1, "done", "2026-12-23T09:00:00.000Z", Some("2026-12-23T09:01:00.000Z"));
        insert_state_extract_attempt(&conn, "sea-valid", "c1", "chat-n", "t1", "updated", 1, "", "2026-12-23T09:01:05.000Z");
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "state_updates");
        assert_eq!(c["status"], "pass");
    }

    #[test]
    fn latest_attempt_finished_before_turn_is_watch() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿亥", 1.0, "初识", 0.0, 1.0);
        insert_chat(&conn, "chat-n", "c1", "normal");
        insert_turn(&conn, "t1", "c1", "chat-n", 1, "done", "2026-12-23T09:00:00.000Z", Some("2026-12-23T09:01:00.000Z"));
        insert_state_extract_attempt(&conn, "sea-early", "c1", "chat-n", "t1", "updated", 1, "", "2026-12-23T09:00:05.000Z");
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "state_updates");
        assert_eq!(c["status"], "watch");
        assert!(c["detail"].as_str().unwrap().contains("早于该回合完成时间"));
    }

    #[test]
    fn latest_attempt_empty_finished_at_is_watch() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿木", 1.0, "初识", 0.0, 1.0);
        insert_chat(&conn, "chat-n", "c1", "normal");
        insert_turn(&conn, "t1", "c1", "chat-n", 1, "done", "2026-12-23T09:00:00.000Z", Some("2026-12-23T09:01:00.000Z"));
        insert_state_extract_attempt(&conn, "sea-empty-time", "c1", "chat-n", "t1", "updated", 1, "", "");
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "state_updates");
        assert_eq!(c["status"], "watch");
        assert!(c["detail"].as_str().unwrap().contains("缺少完成时间"));
    }

    #[test]
    fn latest_attempt_invalid_finished_at_is_watch() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿水", 1.0, "初识", 0.0, 1.0);
        insert_chat(&conn, "chat-n", "c1", "normal");
        insert_turn(&conn, "t1", "c1", "chat-n", 1, "done", "2026-12-23T09:00:00.000Z", Some("2026-12-23T09:01:00.000Z"));
        insert_state_extract_attempt(&conn, "sea-bad-time", "c1", "chat-n", "t1", "updated", 1, "", "not-a-time");
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "state_updates");
        assert_eq!(c["status"], "watch");
        assert!(c["detail"].as_str().unwrap().contains("格式异常"));
    }

    #[test]
    fn latest_turn_attempt_older_than_7_days_ignores_other_recent_success() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿火", 1.0, "初识", 0.0, 1.0);
        insert_chat(&conn, "chat-n", "c1", "normal");
        insert_turn(&conn, "t-old", "c1", "chat-n", 1, "done", "2026-12-08T09:00:00.000Z", Some("2026-12-08T09:01:00.000Z"));
        insert_turn(&conn, "t-latest", "c1", "chat-n", 2, "done", "2026-12-09T10:59:00.000Z", Some("2026-12-09T11:00:00.000Z"));
        insert_state_extract_attempt(&conn, "sea-old-recent", "c1", "chat-n", "t-old", "updated", 1, "", "2026-12-23T11:30:00.000Z");
        insert_state_extract_attempt(&conn, "sea-latest-old", "c1", "chat-n", "t-latest", "updated", 1, "", "2026-12-10T00:00:05.000Z");
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "state_updates");
        assert_eq!(c["status"], "watch");
        assert!(c["detail"].as_str().unwrap().contains("已超过 7 天"));
    }

    #[test]
    fn regenerated_turn_old_assistant_success_does_not_cover_current_version() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿土", 1.0, "初识", 0.0, 1.0);
        insert_chat(&conn, "chat-n", "c1", "normal");
        insert_turn(&conn, "t1", "c1", "chat-n", 1, "done", "2026-12-23T09:00:00.000Z", Some("2026-12-23T09:01:00.000Z"));
        insert_state_extract_attempt_with_assistant(
            &conn, "sea-old-assistant", "c1", "chat-n", "t1", "assistant_old",
            "updated", 1, "", "2026-12-23T09:01:05.000Z",
        );
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "state_updates");
        assert_eq!(c["status"], "watch");
        assert!(c["detail"].as_str().unwrap().contains("当前版本的状态抽取记录"));
    }

    #[test]
    fn regenerated_turn_current_assistant_failure_is_watch() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿金", 1.0, "初识", 0.0, 1.0);
        insert_chat(&conn, "chat-n", "c1", "normal");
        insert_turn(&conn, "t1", "c1", "chat-n", 1, "done", "2026-12-23T09:00:00.000Z", Some("2026-12-23T09:01:00.000Z"));
        insert_state_extract_attempt_with_assistant(
            &conn, "sea-old-assistant", "c1", "chat-n", "t1", "assistant_old",
            "updated", 1, "", "2026-12-23T09:01:05.000Z",
        );
        insert_state_extract_attempt(&conn, "sea-current-fail", "c1", "chat-n", "t1", "failed_parse", 0, "返回内容不是有效 JSON", "2026-12-23T10:01:05.000Z");
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "state_updates");
        assert_eq!(c["status"], "watch");
        let detail = c["detail"].as_str().unwrap();
        assert!(detail.contains("最近一次状态抽取失败"));
        assert!(detail.contains("返回内容不是有效 JSON"));
    }

    #[test]
    fn regenerated_turn_current_assistant_skip_is_watch() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿木二", 1.0, "初识", 0.0, 1.0);
        insert_chat(&conn, "chat-n", "c1", "normal");
        insert_turn(&conn, "t1", "c1", "chat-n", 1, "done", "2026-12-23T09:00:00.000Z", Some("2026-12-23T09:01:00.000Z"));
        insert_state_extract_attempt_with_assistant(
            &conn, "sea-old-assistant", "c1", "chat-n", "t1", "assistant_old",
            "updated", 1, "", "2026-12-23T09:01:05.000Z",
        );
        insert_state_extract_attempt(&conn, "sea-current-skip", "c1", "chat-n", "t1", "skipped_no_defs", 0, "当前会话没有可用的状态定义", "2026-12-23T10:01:05.000Z");
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "state_updates");
        assert_eq!(c["status"], "watch");
        assert!(c["detail"].as_str().unwrap().contains("没有可用状态变量被跳过"));
    }

    #[test]
    fn regenerated_turn_current_assistant_success_passes() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿土二", 1.0, "初识", 0.0, 1.0);
        insert_chat(&conn, "chat-n", "c1", "normal");
        insert_turn(&conn, "t1", "c1", "chat-n", 1, "done", "2026-12-23T09:00:00.000Z", Some("2026-12-23T09:01:00.000Z"));
        insert_state_extract_attempt_with_assistant(
            &conn, "sea-old-assistant", "c1", "chat-n", "t1", "assistant_old",
            "updated", 1, "", "2026-12-23T09:01:05.000Z",
        );
        insert_state_extract_attempt(&conn, "sea-current-ok", "c1", "chat-n", "t1", "updated", 1, "", "2026-12-23T09:02:05.000Z");
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "state_updates");
        assert_eq!(c["status"], "pass");
    }

    #[test]
    fn empty_attempt_assistant_message_id_is_watch() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿火二", 1.0, "初识", 0.0, 1.0);
        insert_chat(&conn, "chat-n", "c1", "normal");
        insert_turn(&conn, "t1", "c1", "chat-n", 1, "done", "2026-12-23T09:00:00.000Z", Some("2026-12-23T09:01:00.000Z"));
        insert_state_extract_attempt_with_assistant(
            &conn, "sea-empty-assistant", "c1", "chat-n", "t1", "",
            "updated", 1, "", "2026-12-23T09:01:05.000Z",
        );
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "state_updates");
        assert_eq!(c["status"], "watch");
        assert!(c["detail"].as_str().unwrap().contains("当前版本的状态抽取记录"));
    }

    #[test]
    fn turn_without_current_assistant_message_id_is_watch() {
        for assistant in [None, Some("")] {
            let db = TempDb::new();
            let conn = db.conn();
            insert_char(&conn, "c1", "阿金二", 1.0, "初识", 0.0, 1.0);
            insert_chat(&conn, "chat-n", "c1", "normal");
            insert_turn(&conn, "t1", "c1", "chat-n", 1, "done", "2026-12-23T09:00:00.000Z", Some("2026-12-23T09:01:00.000Z"));
            conn.execute("UPDATE turns SET assistant_message_id=? WHERE id='t1'", params![assistant]).unwrap();
            insert_state_extract_attempt(&conn, "sea-orphan", "c1", "chat-n", "t1", "updated", 1, "", "2026-12-23T09:01:05.000Z");
            let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
            let c = check(&v, "state_updates");
            assert_eq!(c["status"], "watch");
            assert!(c["detail"].as_str().unwrap().contains("当前版本的状态抽取记录"));
        }
    }

    #[test]
    fn legacy_attempt_table_without_assistant_column_is_watch() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿水二", 1.0, "初识", 0.0, 1.0);
        insert_chat(&conn, "chat-n", "c1", "normal");
        insert_turn(&conn, "t1", "c1", "chat-n", 1, "done", "2026-12-23T09:00:00.000Z", Some("2026-12-23T09:01:00.000Z"));
        conn.execute("DROP TABLE state_extract_attempts", []).unwrap();
        conn.execute(
            "CREATE TABLE state_extract_attempts (id TEXT PRIMARY KEY, character_id TEXT NOT NULL, chat_id TEXT NOT NULL, turn_id TEXT NOT NULL, status TEXT NOT NULL, ops_count INTEGER NOT NULL DEFAULT 0, error_message TEXT NOT NULL DEFAULT '', created_at TEXT NOT NULL, finished_at TEXT NOT NULL)",
            [],
        ).unwrap();
        conn.execute(
            "INSERT INTO state_extract_attempts(id, character_id, chat_id, turn_id, status, ops_count, error_message, created_at, finished_at) VALUES('legacy-1', 'c1', 'chat-n', 't1', 'updated', 1, '', '2026-12-23T09:01:05.000Z', '2026-12-23T09:01:05.000Z')",
            [],
        ).unwrap();
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "state_updates");
        assert_eq!(c["status"], "watch");
        assert!(c["detail"].as_str().unwrap().contains("当前版本的状态抽取记录"));
    }

    #[test]
    fn historical_state_without_recent_attempts_is_watch() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿庚", 0.0, "初识", 0.0, 0.0);
        insert_chat(&conn, "chat-n", "c1", "normal");
        insert_turn(&conn, "t1", "c1", "chat-n", 1, "done", "2026-12-09T09:00:00.000Z", Some("2026-12-09T09:01:00.000Z"));
        insert_state_change(&conn, "sc-old", "c1", "chat-n", "mood", r#"{"value":"开心"}"#, "2026-12-01T09:00:00.000Z");
        conn.execute(
            "INSERT INTO state_values(chat_id,name,value_json,updated_turn_id,updated_at) VALUES(?,?,?,?,?)",
            params!["chat-n", "mood", r#""开心""#, Option::<String>::None, "2026-12-01T09:00:00.000Z"],
        ).unwrap();
        insert_state_extract_attempt(&conn, "sea-old", "c1", "chat-n", "t1", "updated", 1, "", "2026-12-10T09:01:05.000Z");
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "state_updates");
        assert_eq!(v["stats"]["state_changes_7d"], 0);
        assert_eq!(c["status"], "watch");
        let detail = c["detail"].as_str().unwrap();
        assert!(detail.contains("已超过 7 天"));
    }

    #[test]
    fn missing_state_extract_table_is_treated_as_no_recent_records() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "旧库", 0.0, "初识", 0.0, 0.0);
        insert_chat(&conn, "chat-n", "c1", "normal");
        insert_turn(&conn, "t1", "c1", "chat-n", 1, "done", "2026-12-23T09:00:00.000Z", Some("2026-12-23T09:01:00.000Z"));
        conn.execute("DROP TABLE state_extract_attempts", []).unwrap();
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "state_updates");
        assert_eq!(c["status"], "watch");
        assert!(c["detail"].as_str().unwrap().contains("最新一轮聊天还没有当前版本的状态抽取记录"));
    }

    #[test]
    fn no_change_attempt_with_zero_state_changes_passes() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿子", 2.0, "初识", 0.0, 1.0);
        insert_state_def(&conn, "sd1", "c1", None, "mood");
        insert_chat(&conn, "chat-n", "c1", "normal");
        insert_turn(&conn, "t1", "c1", "chat-n", 1, "done", "2026-12-23T09:00:00.000Z", Some("2026-12-23T09:01:00.000Z"));
        insert_state_extract_attempt(&conn, "sea-no-change", "c1", "chat-n", "t1", "no_change", 0, "", "2026-12-23T09:01:05.000Z");
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "state_updates");
        assert_eq!(v["stats"]["state_changes_7d"], 0);
        assert_eq!(c["status"], "pass");
        assert_eq!(c["detail"], "近 7 天状态抽取成功 1 次、有变化 0 次，最近一次为正常无变化。");
    }

    #[test]
    fn skipped_no_defs_attempt_is_watch_and_guides_state_variables() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿丑", 0.0, "初识", 0.0, 1.0);
        insert_chat(&conn, "chat-n", "c1", "normal");
        insert_turn(&conn, "t1", "c1", "chat-n", 1, "done", "2026-12-23T09:00:00.000Z", Some("2026-12-23T09:01:00.000Z"));
        insert_state_extract_attempt(&conn, "sea-skip", "c1", "chat-n", "t1", "skipped_no_defs", 0, "当前会话没有可用的状态定义", "2026-12-23T09:01:05.000Z");
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "state_updates");
        assert_eq!(c["status"], "watch");
        assert!(c["detail"].as_str().unwrap().contains("没有可用状态变量被跳过"));
        assert!(c["advice"].as_str().unwrap().contains("状态变量"));
    }

    #[test]
    fn latest_failed_attempt_is_watch_with_reason_and_counts() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿寅", 0.0, "初识", 0.0, 1.0);
        insert_chat(&conn, "chat-n", "c1", "normal");
        insert_turn(&conn, "t1", "c1", "chat-n", 1, "done", "2026-12-23T09:00:00.000Z", Some("2026-12-23T09:01:00.000Z"));
        insert_state_extract_attempt(&conn, "sea-fail", "c1", "chat-n", "t1", "failed_parse", 0, "返回内容不是有效 JSON", "2026-12-23T09:01:05.000Z");
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "state_updates");
        assert_eq!(c["status"], "watch");
        let detail = c["detail"].as_str().unwrap();
        assert!(detail.contains("最近一次状态抽取失败"));
        assert!(detail.contains("返回内容不是有效 JSON"));
        assert!(detail.contains("近7天成功0次、失败1次、跳过0次"));
        assert!(c["advice"].as_str().unwrap().contains("设置"));
    }

    #[test]
    fn latest_turn_newer_failure_overrides_older_success() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿申", 1.0, "初识", 0.0, 1.0);
        insert_chat(&conn, "chat-n", "c1", "normal");
        insert_turn(&conn, "t1", "c1", "chat-n", 1, "done", "2026-12-23T09:00:00.000Z", Some("2026-12-23T09:01:00.000Z"));
        insert_state_extract_attempt(&conn, "sea-ok", "c1", "chat-n", "t1", "updated", 1, "", "2026-12-23T09:01:05.000Z");
        insert_state_extract_attempt(&conn, "sea-fail-new", "c1", "chat-n", "t1", "failed_parse", 0, "返回内容不是有效 JSON", "2026-12-23T10:01:05.000Z");
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "state_updates");
        assert_eq!(c["status"], "watch");
        let detail = c["detail"].as_str().unwrap();
        assert!(detail.contains("最近一次状态抽取失败"));
        assert!(detail.contains("返回内容不是有效 JSON"));
    }

    #[test]
    fn successful_latest_with_earlier_failure_is_watch() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿卯", 1.0, "初识", 0.0, 1.0);
        insert_state_def(&conn, "sd1", "c1", None, "mood");
        insert_chat(&conn, "chat-n", "c1", "normal");
        insert_turn(&conn, "t1", "c1", "chat-n", 1, "done", "2026-12-23T09:00:00.000Z", Some("2026-12-23T09:01:00.000Z"));
        insert_state_extract_attempt(&conn, "sea-fail", "c1", "chat-n", "t1", "failed_extractor", 0, "上游服务失败或超时", "2026-12-23T09:01:05.000Z");
        insert_state_extract_attempt(&conn, "sea-ok", "c1", "chat-n", "t1", "updated", 1, "", "2026-12-23T10:01:05.000Z");
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "state_updates");
        assert_eq!(c["status"], "watch");
        assert_eq!(
            c["detail"],
            "近 7 天状态抽取成功 1 次、失败 1 次、跳过 0 次；最近一次为有变化。",
        );
        assert!(c["advice"].as_str().unwrap().contains("AI服务设置"));
    }

    #[test]
    fn persona_seed_only_does_not_pass_even_with_many_turns_and_memories() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿辛", 5.0, "熟悉", 2.0, 2.0);
        insert_state_def(&conn, "sd1", "c1", None, "mood");
        insert_chat(&conn, "chat-n", "c1", "normal");
        for seq in 1..=10 {
            let ts = format!("2026-12-23T{:02}:00:00.000Z", seq);
            insert_turn(&conn, &format!("t{seq}"), "c1", "chat-n", seq, "done", &ts, Some(&ts));
        }
        insert_state_change(&conn, "sc1", "c1", "chat-n", "mood", r#"{"value":"平静"}"#, "2026-12-23T11:30:00.000Z");
        insert_state_extract_attempt(&conn, "sea-seed", "c1", "chat-n", "t10", "updated", 1, "", "2026-12-23T11:30:05.000Z");
        insert_memory(&conn, "m1", "c1", "记忆一", "证据一", "2026-12-22T09:00:00.000Z");
        insert_memory(&conn, "m2", "c1", "记忆二", "证据二", "2026-12-23T09:00:00.000Z");
        insert_persona_profile(&conn, "pp1", "c1", 1);
        insert_persona_item(&conn, "pi1", "c1", "pp1", "温柔", "observed", "seed");
        insert_persona_item(&conn, "pi2", "c1", "pp1", "冷静", "locked", "seed");
        insert_persona_item(&conn, "pi3", "c1", "pp1", "旧写法", "inferred", "");
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        let c = check(&v, "persona");
        assert_eq!(c["status"], "fail");
        let detail = c["detail"].as_str().unwrap();
        assert!(detail.contains("当前 2 条均为初始设定"));
        assert!(detail.contains("初始设定不计入人格变化"));
        assert_eq!(v["stats"]["persona_items"], 2);
        assert_eq!(v["stats"]["persona_seed_items"], 2);
        assert_eq!(v["stats"]["persona_learned_items"], 0);
        assert_eq!(v["stats"]["persona_confirmed_items"], 0);
    }

    #[test]
    fn persona_trained_inferred_counts_as_change_without_confirmation() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿壬", 0.0, "初识", 0.0, 0.0);
        insert_persona_profile(&conn, "pp1", "c1", 1);
        insert_persona_item(&conn, "pi-seed", "c1", "pp1", "温柔", "observed", "seed");
        insert_persona_item(&conn, "pi-trained", "c1", "pp1", "爱记小事", "inferred", "trained");
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        assert_eq!(check(&v, "persona")["status"], "pass");
        assert_eq!(
            check(&v, "persona")["detail"],
            "最新人格档案有 1 条后天新增/修改的条目（已观察/锁定 0 条）；初始设定 1 条不计入变化。",
        );
        assert_eq!(v["stats"]["persona_items"], 1);
        assert_eq!(v["stats"]["persona_seed_items"], 1);
        assert_eq!(v["stats"]["persona_learned_items"], 1);
        assert_eq!(v["stats"]["persona_confirmed_items"], 0);
    }

    #[test]
    fn persona_trained_observed_is_counted_as_confirmed() {
        let db = TempDb::new();
        let conn = db.conn();
        insert_char(&conn, "c1", "阿癸", 0.0, "初识", 0.0, 0.0);
        insert_persona_profile(&conn, "pp1", "c1", 1);
        insert_persona_item(&conn, "pi-seed", "c1", "pp1", "冷静", "locked", "seed");
        insert_persona_item(&conn, "pi-trained", "c1", "pp1", "爱记小事", "observed", "trained");
        insert_persona_item(&conn, "pi-old", "c1", "pp1", "已废弃变化", "deprecated", "trained");
        let v = build_checkup(&conn, "c1", true, test_now()).unwrap();
        assert_eq!(check(&v, "persona")["status"], "pass");
        assert_eq!(
            check(&v, "persona")["detail"],
            "最新人格档案有 1 条后天新增/修改的条目（已观察/锁定 1 条）；初始设定 1 条不计入变化。",
        );
        assert_eq!(v["stats"]["persona_items"], 2);
        assert_eq!(v["stats"]["persona_seed_items"], 1);
        assert_eq!(v["stats"]["persona_learned_items"], 1);
        assert_eq!(v["stats"]["persona_confirmed_items"], 1);
    }

    #[tokio::test]
    async fn missing_character_returns_404_with_chinese_message() {
        let db = TempDb::new();
        let conn = db.conn();
        let err = build_checkup(&conn, "missing", true, test_now()).unwrap_err();
        assert_eq!(err.status, StatusCode::NOT_FOUND);
        assert_eq!(err.code, "character_not_found");
        assert_eq!(err.message, "角色不存在");

        let state = db.state();
        let headers = auth_headers(&state);
        let err = growth_checkup(State(state.clone()), headers, AxumPath("missing".into())).await.unwrap_err();
        assert_eq!(err.status, StatusCode::NOT_FOUND);
        assert_eq!(err.code, "character_not_found");
        assert_eq!(err.message, "角色不存在");
        let unauth = growth_checkup(State(state), HeaderMap::new(), AxumPath("missing".into())).await.unwrap_err();
        assert_eq!(unauth.status, StatusCode::UNAUTHORIZED);
    }
}
