//! Roleplay server — Rust port, phase 1.
//!
//! Scope: health, login, character list/detail, chat history, message paging,
//! and message search. It intentionally keeps the same HTTP shapes and token
//! format as the current Python server so the existing Android client can be
//! tested against it.

use std::collections::HashMap;
use std::env;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path as AxumPath, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::{SecondsFormat, TimeZone, Utc};
use futures_util::StreamExt;
use hmac::{Hmac, Mac};
use pbkdf2::pbkdf2_hmac;
use rand::RngCore;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, Row};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use crate::{character_api, chat, compat, data_api, extras, group_api, growth_api, growth_checkup, jobs_api, life_api, messages_api, proactive, providers, relations_api, state_api, story_api, theater_api, tools_api, workers};


pub(crate) type HmacSha256 = Hmac<Sha256>;

#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) db_path: PathBuf,
    pub(crate) cfg: Arc<Config>,
}

pub(crate) struct Config {
    pub(crate) auth_username: String,
    pub(crate) auth_password: String,
    pub(crate) auth_token_secret: String,
    pub(crate) token_ttl_hours: f64,
}

#[derive(Debug)]
pub(crate) struct ApiError {
    pub(crate) status: StatusCode,
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

impl ApiError {
    pub(crate) fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self { status, code, message: message.into() }
    }
    pub(crate) fn validation(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, "validation_error", message)
    }
    pub(crate) fn unauthorized() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "unauthorized", "Missing or invalid token")
    }
    pub(crate) fn internal() -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "Internal server error")
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let request_id = random_hex(16);
        let body = json!({
            "error": { "code": self.code, "message": self.message },
            "request_id": request_id
        });
        let mut response = (self.status, Json(body)).into_response();
        if let Ok(value) = HeaderValue::from_str(&request_id) {
            response.headers_mut().insert("x-request-id", value);
        }
        response
    }
}

impl From<rusqlite::Error> for ApiError {
    fn from(error: rusqlite::Error) -> Self {
        eprintln!("sqlite error: {error}");
        match error {
            rusqlite::Error::SqliteFailure(err, _)
                if matches!(err.code, rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) =>
                ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "db_unavailable", "Database is unavailable or locked"),
            rusqlite::Error::SqliteFailure(err, _)
                if err.code == rusqlite::ErrorCode::ConstraintViolation =>
                ApiError::new(StatusCode::CONFLICT, "db_constraint", "Database constraint failed"),
            rusqlite::Error::SqliteFailure(_, _) =>
                ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "db_error", "Database error"),
            _ => ApiError::internal(),
        }
    }
}

impl Config {
    pub(crate) fn from_env() -> Result<Self, String> {
        let auth_username = env::var("AUTH_USERNAME").unwrap_or_else(|_| "admin".to_string());
        let auth_password = env::var("AUTH_PASSWORD").unwrap_or_default();
        if auth_password.is_empty() {
            return Err("AUTH_PASSWORD is required".to_string());
        }
        let token_secret = env::var("AUTH_TOKEN_SECRET")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| {
                let mut hasher = Sha256::new();
                hasher.update(format!("roleplay-proxy:{auth_password}").as_bytes());
                hex(&hasher.finalize())
            });
        let token_ttl_hours = env::var("TOKEN_TTL_HOURS")
            .ok()
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(24.0);
        Ok(Self { auth_username, auth_password, auth_token_secret: token_secret, token_ttl_hours })
    }
}

pub(crate) fn hex(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len() * 2);
    for byte in data {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub(crate) fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut buf);
    hex(&buf)
}

pub(crate) fn password_fingerprint(password: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("roleplay-password:{password}").as_bytes());
    hex(&hasher.finalize())[..16].to_string()
}

pub(crate) fn b64(data: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(data)
}

pub(crate) fn format_utc(ts: f64) -> String {
    Utc.timestamp_opt(ts as i64, 0)
        .single()
        .map(|dt| dt.to_rfc3339_opts(SecondsFormat::Millis, true))
        .unwrap_or_default()
}

pub(crate) fn open_conn(path: &Path) -> Result<Connection, ApiError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            eprintln!("mkdir db dir failed: {e}");
            ApiError::internal()
        })?;
    }
    let conn = Connection::open(path).map_err(|e| {
        eprintln!("open db failed: {e}");
        ApiError::internal()
    })?;
    conn.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=30000;",
    )?;
    Ok(conn)
}

/// E4：当前数据库结构版本，与 schema.sql 末尾的 PRAGMA user_version 保持一致。
pub(crate) const SCHEMA_VERSION: i64 = 1;

/// 一次性迁移旧版导入把角色卡 post_history_instructions 拆分成的绿灯世界书块：
/// - 用 app_settings 独立迁移标记（`migration_legacy_post_history_v1`）保证只执行一次；
///   标记写入后不再运行，因此用户之后清空 PHI 不会被旧块回填；
/// - 只处理未禁用（disabled=0）的旧块：按 character_id、world_entries.uid、created_at、id 顺序拼接旧块原文
///   （不 trim 块内文本；上一块长度==800 视为长行硬切直接相连，否则按旧拆分的行边界补一个换行）；
///   仅当新字段为空时写入；
/// - 这些旧块统一 disabled=1，不删除/不改动其它世界书条目；UPDATE 失败返回错误并回滚（不写标记、不吞错）。
/// 注意：旧拆分逻辑已经丢弃行间空行/缩进，并把超长行按 800 字硬切；旧块边界无法逐字恢复，自动拼回只能尽量保真，
/// 需要逐字原文的旧角色请重新导入原角色卡（新导入直接保存原文）。
const POST_HISTORY_MIGRATION_KEY: &str = "migration_legacy_post_history_v1";

fn migrate_legacy_post_history(conn: &Connection) -> Result<(), String> {
    let tx = conn.unchecked_transaction().map_err(|e| format!("post_history migration tx failed: {e}"))?;
    // 极旧库没有 world_entries 表：直接跳过，不写迁移标记、不兼容建任何表（app_settings 也不补建）。
    let has_world_entries: Option<i64> = tx.query_row(
        "SELECT 1 FROM sqlite_master WHERE type='table' AND name='world_entries'", [], |r| r.get(0),
    ).optional().map_err(|e| format!("post_history migration check failed: {e}"))?;
    if has_world_entries.is_none() {
        tx.commit().map_err(|e| format!("post_history migration commit failed: {e}"))?;
        return Ok(());
    }
    // 迁移标记存放在既有 app_settings；若极旧库没有该表，不兼容建表，直接跳过（不写标记）。
    let has_app_settings: Option<i64> = tx.query_row(
        "SELECT 1 FROM sqlite_master WHERE type='table' AND name='app_settings'", [], |r| r.get(0),
    ).optional().map_err(|e| format!("post_history migration check failed: {e}"))?;
    if has_app_settings.is_none() {
        tx.commit().map_err(|e| format!("post_history migration commit failed: {e}"))?;
        return Ok(());
    }
    let done: Option<String> = tx.query_row("SELECT value FROM app_settings WHERE key=?", params![POST_HISTORY_MIGRATION_KEY], |r| r.get(0))
        .optional().map_err(|e| format!("post_history migration marker read failed: {e}"))?;
    if done.as_deref() == Some("1") {
        tx.commit().map_err(|e| format!("post_history migration commit failed: {e}"))?;
        return Ok(());
    }
    if has_world_entries.is_some() {
        // init_db 已保证 comment 列存在；这里再确认一次，缺列时直接报错而不是静默跳过。
        let has_comment: bool = {
            let mut found = false;
            if let Ok(mut st) = tx.prepare("PRAGMA table_info(world_entries)") {
                if let Ok(rows) = st.query_map([], |r| r.get::<_, String>(1)) {
                    for name in rows.flatten() { if name == "comment" { found = true; } }
                }
            }
            found
        };
        if !has_comment { return Err("post_history migration failed: world_entries.comment column missing".to_string()); }
        let cids: Vec<String> = {
            let mut stmt = tx.prepare("SELECT DISTINCT character_id FROM world_entries WHERE comment='角色卡设定 · 历史后置指令' AND disabled=0 ORDER BY character_id ASC")
                .map_err(|e| format!("post_history migration scan failed: {e}"))?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(|e| format!("post_history migration scan failed: {e}"))?;
            rows.flatten().collect()
        };
        for cid in cids {
            let entries: Vec<(String, String)> = {
                let mut stmt = tx.prepare("SELECT id, content FROM world_entries WHERE character_id=? AND comment='角色卡设定 · 历史后置指令' AND disabled=0 ORDER BY uid ASC, created_at ASC, id ASC")
                    .map_err(|e| format!("post_history migration read failed: {e}"))?;
                let rows = stmt.query_map(params![cid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                    .map_err(|e| format!("post_history migration read failed: {e}"))?;
                rows.flatten().collect()
            };
            if entries.is_empty() { continue; }
            // 按旧 split_card_set_chunks 行为做换行启发式：上一块长度==800 多为长行硬切，直接连接；
            // 否则旧块多结束于行边界，补回换行。块内原文不 trim；空行/缩进及 800 字断行仍无法逐字保证。
            let mut joined = String::new();
            for (i, (_, c)) in entries.iter().enumerate() {
                if i > 0 {
                    let prev_len = entries[i - 1].1.chars().count();
                    if prev_len != 800 { joined.push('\n'); }
                }
                joined.push_str(c);
            }
            let current: String = tx.query_row("SELECT COALESCE(post_history_instructions,'') FROM characters WHERE id=?", params![cid], |r| r.get(0))
                .optional().map_err(|e| format!("post_history migration character read failed: {e}"))?.unwrap_or_default();
            if current.trim().is_empty() && !joined.trim().is_empty() {
                tx.execute("UPDATE characters SET post_history_instructions=? WHERE id=?", params![joined, cid])
                    .map_err(|e| format!("post_history migration write failed: {e}"))?;
            }
            for (wid, _) in &entries {
                tx.execute("UPDATE world_entries SET disabled=1 WHERE id=? AND disabled=0", params![wid])
                    .map_err(|e| format!("post_history migration disable failed: {e}"))?;
            }
        }
    }
    tx.execute("INSERT INTO app_settings(key,value,updated_at) VALUES(?, '1', strftime('%Y-%m-%dT%H:%M:%fZ','now')) ON CONFLICT(key) DO UPDATE SET value='1', updated_at=excluded.updated_at", params![POST_HISTORY_MIGRATION_KEY])
        .map_err(|e| format!("post_history migration marker write failed: {e}"))?;
    tx.commit().map_err(|e| format!("post_history migration commit failed: {e}"))?;
    Ok(())
}

pub(crate) fn init_db(path: &Path) -> Result<(), String> {
    let conn = open_conn(path).map_err(|e| format!("{}", e.message))?;
    let initialized: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='characters'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| format!("check schema failed: {e}"))?;
    if initialized.is_none() {
        conn.execute_batch(include_str!("../schema.sql"))
            .map_err(|e| format!("schema init failed: {e}"))?;
    }
    // E4：读取数据库结构版本；旧库（user_version=0）走下面的兼容升级并保留现有数据。
    let current_version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|e| format!("read schema version failed: {e}"))?;
    if current_version > SCHEMA_VERSION {
        return Err(format!(
            "数据库结构版本为 {current_version}，高于当前程序支持的版本 {SCHEMA_VERSION}；请升级程序后再打开该数据库"
        ));
    }
    let _ = conn.execute("ALTER TABLE characters ADD COLUMN gender TEXT NOT NULL DEFAULT '女'", []);
    let _ = conn.execute("ALTER TABLE characters ADD COLUMN heart_defense_stage TEXT NOT NULL DEFAULT '戒备'", []);
    // 角色卡后置指令独立字段（旧库平滑补列）；旧版导入拆分的「角色卡设定 · 历史后置指令」绿灯条目由下方幂等迁移收拢。
    let _ = conn.execute("ALTER TABLE characters ADD COLUMN post_history_instructions TEXT NOT NULL DEFAULT ''", []);
    // 角色卡导入资料：作者、版本、全部标签、作者备注；旧库平滑补列，旧角色取默认空值。
    let _ = conn.execute("ALTER TABLE characters ADD COLUMN creator TEXT NOT NULL DEFAULT ''", []);
    let _ = conn.execute("ALTER TABLE characters ADD COLUMN character_version TEXT NOT NULL DEFAULT ''", []);
    let _ = conn.execute("ALTER TABLE characters ADD COLUMN tags_json TEXT NOT NULL DEFAULT '[]'", []);
    let _ = conn.execute("ALTER TABLE characters ADD COLUMN creator_notes TEXT NOT NULL DEFAULT ''", []);
    let _ = conn.execute("ALTER TABLE character_diaries ADD COLUMN auto_generated INTEGER NOT NULL DEFAULT 0", []);
    let _ = conn.execute("ALTER TABLE character_diaries ADD COLUMN diary_day TEXT NOT NULL DEFAULT ''", []);
    let _ = conn.execute("ALTER TABLE character_states ADD COLUMN emotion TEXT NOT NULL DEFAULT ''", []);
    let _ = conn.execute("ALTER TABLE character_states ADD COLUMN life_status TEXT NOT NULL DEFAULT ''", []);
    let _ = conn.execute("ALTER TABLE character_states ADD COLUMN status_source TEXT NOT NULL DEFAULT 'manual'", []);
    let _ = conn.execute("ALTER TABLE character_states ADD COLUMN location TEXT NOT NULL DEFAULT ''", []);
    let _ = conn.execute("ALTER TABLE character_states ADD COLUMN activity TEXT NOT NULL DEFAULT ''", []);
    let _ = conn.execute("ALTER TABLE character_states ADD COLUMN energy INTEGER NOT NULL DEFAULT 60", []);
    let _ = conn.execute("ALTER TABLE character_states ADD COLUMN availability TEXT NOT NULL DEFAULT 'free'", []);
    let _ = conn.execute("ALTER TABLE character_states ADD COLUMN activity_updated_at TEXT", []);
    let _ = conn.execute("ALTER TABLE character_states ADD COLUMN status_updated_at TEXT", []);
    let _ = conn.execute("ALTER TABLE character_diary_settings ADD COLUMN readback_enabled INTEGER NOT NULL DEFAULT 1", []);
    let _ = conn.execute("ALTER TABLE characters ADD COLUMN active_chat_id TEXT NOT NULL DEFAULT ''", []);
    let _ = conn.execute("ALTER TABLE training_events ADD COLUMN target_item_id TEXT", []);
    let _ = conn.execute("ALTER TABLE training_events ADD COLUMN evidence_memory_ids TEXT NOT NULL DEFAULT '[]'", []);
    let _ = conn.execute("ALTER TABLE chats ADD COLUMN kind TEXT NOT NULL DEFAULT 'normal'", []);
    let _ = conn.execute("ALTER TABLE chats ADD COLUMN theater_style TEXT NOT NULL DEFAULT ''", []);
    let _ = conn.execute("ALTER TABLE chats ADD COLUMN theater_stage TEXT NOT NULL DEFAULT '试探'", []);
    let _ = conn.execute("ALTER TABLE chats ADD COLUMN theater_status TEXT NOT NULL DEFAULT ''", []);
    let _ = conn.execute("ALTER TABLE chats ADD COLUMN ended_at TEXT", []);
    // 状态初始化标记：每个 chat 首次迁移/读取后 state_values 即成为权威，旧 character_states 只作初始化来源。
    let _ = conn.execute("ALTER TABLE chats ADD COLUMN state_initialized INTEGER NOT NULL DEFAULT 0", []);
    // 小剧场回顾类型：新记录写 short（简短事件标签），旧长原文摘要保持 '' 视为 legacy。
    let _ = conn.execute("ALTER TABLE theater_recaps ADD COLUMN recap_kind TEXT NOT NULL DEFAULT ''", []);
    let _ = conn.execute("ALTER TABLE world_entries ADD COLUMN disabled INTEGER NOT NULL DEFAULT 0 CHECK (disabled IN (0, 1))", []);
    let _ = conn.execute("ALTER TABLE world_entries ADD COLUMN keysecondary_json TEXT NOT NULL DEFAULT '[]'", []);
    let _ = conn.execute("ALTER TABLE world_entries ADD COLUMN selective INTEGER NOT NULL DEFAULT 0 CHECK (selective IN (0, 1))", []);
    let _ = conn.execute("ALTER TABLE world_entries ADD COLUMN selective_logic INTEGER NOT NULL DEFAULT 0 CHECK (selective_logic BETWEEN 0 AND 3)", []);
    let _ = conn.execute("ALTER TABLE world_entries ADD COLUMN probability INTEGER NOT NULL DEFAULT 100 CHECK (probability BETWEEN 0 AND 100)", []);
    let _ = conn.execute("ALTER TABLE world_entries ADD COLUMN insert_depth INTEGER NOT NULL DEFAULT 4 CHECK (insert_depth BETWEEN 0 AND 100)", []);
    let _ = conn.execute("ALTER TABLE world_entries ADD COLUMN insert_position INTEGER NOT NULL DEFAULT 0 CHECK (insert_position BETWEEN 0 AND 7)", []);
    // 世界书深度插入角色（system/user/assistant）：卡面 extensions.depth_prompt.role 映射保存。
    let _ = conn.execute("ALTER TABLE world_entries ADD COLUMN insert_role TEXT NOT NULL DEFAULT 'system'", []);
    let _ = conn.execute("ALTER TABLE world_entries ADD COLUMN group_name TEXT NOT NULL DEFAULT ''", []);
    let _ = conn.execute("ALTER TABLE world_entries ADD COLUMN group_weight INTEGER NOT NULL DEFAULT 100 CHECK (group_weight BETWEEN 1 AND 10000)", []);
    // 极旧库可能缺 comment 列：兼容补列，避免迁移与提示词世界书查询因缺列失效。
    let _ = conn.execute("ALTER TABLE world_entries ADD COLUMN comment TEXT NOT NULL DEFAULT ''", []);
    // v1（C9）：用户主动遗忘标记 + 提醒类型；旧库通过兼容 ALTER 补齐，已有数据全部保留（默认 memory / 未遗忘）。
    let _ = conn.execute("ALTER TABLE memories ADD COLUMN forgotten_at TEXT", []);
    let _ = conn.execute("ALTER TABLE memories ADD COLUMN kind TEXT NOT NULL DEFAULT 'memory' CHECK (kind IN ('memory', 'reminder'))", []);
    conn.execute_batch("
        CREATE TABLE IF NOT EXISTS story_saves(id TEXT PRIMARY KEY, character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE CASCADE, name TEXT NOT NULL, note TEXT NOT NULL DEFAULT '', snapshot_json TEXT NOT NULL CHECK(json_valid(snapshot_json)), created_at TEXT NOT NULL, updated_at TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS idx_story_saves_char ON story_saves(character_id, created_at DESC);
        CREATE TABLE IF NOT EXISTS character_diary_settings(character_id TEXT PRIMARY KEY REFERENCES characters(id) ON DELETE CASCADE, auto_enabled INTEGER NOT NULL DEFAULT 1, last_diary_day TEXT NOT NULL DEFAULT '', updated_at TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS chat_groups(id TEXT PRIMARY KEY, name TEXT NOT NULL, reply_mode TEXT NOT NULL DEFAULT 'round_robin', last_speaker TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS chat_group_members(group_id TEXT NOT NULL REFERENCES chat_groups(id) ON DELETE CASCADE, character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE CASCADE, position INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(group_id, character_id));
        CREATE TABLE IF NOT EXISTS group_messages(id TEXT PRIMARY KEY, group_id TEXT NOT NULL REFERENCES chat_groups(id) ON DELETE CASCADE, role TEXT NOT NULL, character_id TEXT, character_name TEXT, content TEXT NOT NULL, created_at TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS idx_group_messages_gid ON group_messages(group_id, created_at, id);
        CREATE TABLE IF NOT EXISTS state_defs (id TEXT PRIMARY KEY, character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE CASCADE, chat_id TEXT, name TEXT NOT NULL, label TEXT NOT NULL DEFAULT '', kind TEXT NOT NULL DEFAULT 'string', options_json TEXT NOT NULL DEFAULT '[]', min_value REAL, max_value REAL, initial_json TEXT NOT NULL DEFAULT 'null', allow_remove INTEGER NOT NULL DEFAULT 0, enabled INTEGER NOT NULL DEFAULT 1, sort_order INTEGER NOT NULL DEFAULT 0, created_at TEXT NOT NULL, updated_at TEXT NOT NULL);
        CREATE UNIQUE INDEX IF NOT EXISTS idx_state_defs_scope ON state_defs(character_id, COALESCE(chat_id,''), name);
        CREATE TABLE IF NOT EXISTS state_changes (id TEXT PRIMARY KEY, character_id TEXT NOT NULL, chat_id TEXT NOT NULL, turn_id TEXT, assistant_message_id TEXT, version_group TEXT, version_no INTEGER NOT NULL DEFAULT 1, op TEXT NOT NULL CHECK (op IN ('set','add','remove')), name TEXT NOT NULL, payload_json TEXT NOT NULL, created_at TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS idx_state_changes_chat ON state_changes(chat_id, created_at, id);
        CREATE TABLE IF NOT EXISTS state_values (chat_id TEXT NOT NULL, name TEXT NOT NULL, value_json TEXT NOT NULL, updated_turn_id TEXT, updated_at TEXT NOT NULL, PRIMARY KEY (chat_id, name));
        CREATE TABLE IF NOT EXISTS state_extract_attempts (id TEXT PRIMARY KEY, character_id TEXT NOT NULL, chat_id TEXT NOT NULL, turn_id TEXT NOT NULL, assistant_message_id TEXT NOT NULL DEFAULT '', status TEXT NOT NULL CHECK (status IN ('updated','no_change','skipped_no_defs','failed_extractor','failed_parse','failed_rejected','error')), ops_count INTEGER NOT NULL DEFAULT 0, error_message TEXT NOT NULL DEFAULT '', created_at TEXT NOT NULL, finished_at TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS idx_state_extract_attempts_char_finished ON state_extract_attempts(character_id, finished_at DESC, id DESC);
        CREATE INDEX IF NOT EXISTS idx_state_extract_attempts_turn ON state_extract_attempts(turn_id, finished_at DESC, id DESC);
        CREATE TABLE IF NOT EXISTS character_life_schedule(id TEXT PRIMARY KEY, character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE CASCADE, weekday INTEGER NOT NULL, start_time TEXT NOT NULL, end_time TEXT NOT NULL, activity TEXT NOT NULL, availability TEXT NOT NULL DEFAULT 'free', allow_proactive INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL, updated_at TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS idx_life_schedule_char ON character_life_schedule(character_id, weekday, start_time);
        CREATE TABLE IF NOT EXISTS character_life_overrides(character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE CASCADE, date TEXT NOT NULL, activity TEXT NOT NULL DEFAULT '', availability TEXT NOT NULL DEFAULT 'free', allow_proactive INTEGER NOT NULL DEFAULT 1, note TEXT NOT NULL DEFAULT '', updated_at TEXT NOT NULL, PRIMARY KEY(character_id,date));
        CREATE TABLE IF NOT EXISTS character_relations(id TEXT PRIMARY KEY, character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE CASCADE, target_character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE CASCADE, target_name TEXT NOT NULL DEFAULT '', relation_type TEXT NOT NULL DEFAULT '认识', familiarity REAL NOT NULL DEFAULT 0, trust REAL NOT NULL DEFAULT 0, closeness REAL NOT NULL DEFAULT 0, tension REAL NOT NULL DEFAULT 0, summary TEXT NOT NULL DEFAULT '', last_event_at TEXT, last_source_message_id TEXT, updated_at TEXT NOT NULL, UNIQUE(character_id,target_character_id));
        CREATE TABLE IF NOT EXISTS character_relation_events(id TEXT PRIMARY KEY, character_id TEXT NOT NULL, target_character_id TEXT NOT NULL, target_name TEXT NOT NULL DEFAULT '', kind TEXT NOT NULL DEFAULT 'update', relation_type TEXT NOT NULL DEFAULT '', familiarity REAL, trust REAL, closeness REAL, tension REAL, summary TEXT NOT NULL DEFAULT '', source_message_id TEXT, created_at TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS idx_relation_events_char ON character_relation_events(character_id, created_at DESC);
        CREATE TABLE IF NOT EXISTS theater_recaps(id TEXT PRIMARY KEY, character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE CASCADE, chat_id TEXT NOT NULL, content TEXT NOT NULL, ended_at TEXT NOT NULL, created_at TEXT NOT NULL, recap_kind TEXT NOT NULL DEFAULT '');
        CREATE INDEX IF NOT EXISTS idx_theater_recaps_char ON theater_recaps(character_id, ended_at DESC);
        CREATE TABLE IF NOT EXISTS character_openings(id TEXT PRIMARY KEY, character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT, title TEXT NOT NULL DEFAULT '', content TEXT NOT NULL CHECK(length(trim(content))>0), sort_order INTEGER NOT NULL DEFAULT 0, source TEXT NOT NULL DEFAULT 'manual', created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')), updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')));
        CREATE INDEX IF NOT EXISTS idx_character_openings_char ON character_openings(character_id, sort_order, created_at);
        CREATE TABLE IF NOT EXISTS character_examples(id TEXT PRIMARY KEY, character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT, title TEXT NOT NULL DEFAULT '', content TEXT NOT NULL CHECK(length(trim(content))>0), sort_order INTEGER NOT NULL DEFAULT 0, enabled INTEGER NOT NULL DEFAULT 1, source TEXT NOT NULL DEFAULT 'manual', created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')), updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')));
        CREATE INDEX IF NOT EXISTS idx_character_examples_char ON character_examples(character_id, sort_order, created_at);
    ").map_err(|e| format!("group schema migration failed: {e}"))?;
    // 旧库兼容：同一 chat 可能已有历史重复 short 回顾（旧版未建唯一索引）；创建唯一索引前幂等保留最新一条 short，
    // 其余降级为 legacy recap_kind='' 保留原文与历史，不删除任何回顾数据。
    conn.execute(
        r#"UPDATE theater_recaps SET recap_kind='' WHERE recap_kind='short' AND EXISTS (
             SELECT 1 FROM theater_recaps r2 WHERE r2.chat_id=theater_recaps.chat_id AND r2.recap_kind='short' AND (
                 r2.ended_at > theater_recaps.ended_at
                 OR (r2.ended_at = theater_recaps.ended_at AND r2.created_at > theater_recaps.created_at)
                 OR (r2.ended_at = theater_recaps.ended_at AND r2.created_at = theater_recaps.created_at AND r2.id > theater_recaps.id)))"#,
        [],
    ).map_err(|e| format!("cleanup duplicate theater short recaps failed: {e}"))?;
    conn.execute("CREATE UNIQUE INDEX IF NOT EXISTS idx_theater_recaps_short_chat_unique ON theater_recaps(chat_id) WHERE recap_kind='short'", [])
        .map_err(|e| format!("create theater recaps unique index failed: {e}"))?;
    // 幂等迁移旧小剧场标题前缀：“亲密剧场 · …” → “小剧场 · …”，不以前缀开头的其它标题保持原样。
    // 极简旧库可能没有 chats 表：安全跳过、不建表、不写标记、不报错。
    let has_chats: i64 = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='chats')", [], |r| r.get(0),
    ).map_err(|e| format!("migrate legacy theater titles check failed: {e}"))?;
    if has_chats != 0 {
        conn.execute(
            "UPDATE chats SET title = '小剧场' || substr(title, 5) WHERE kind = 'theater' AND (title = '亲密剧场' OR title LIKE '亲密剧场 · %')",
            [],
        ).map_err(|e| format!("migrate legacy theater titles failed: {e}"))?;
    }
    // v1（C9）：视图统一排除用户已遗忘的记忆与提醒（提醒只在 L4 固定注入）；旧库视图在此重建为最新定义。
    conn.execute_batch(
        "DROP VIEW IF EXISTS v_memories_active;
         CREATE VIEW v_memories_active AS
         SELECT * FROM memories
         WHERE status <> 'deprecated' AND archived_at IS NULL AND forgotten_at IS NULL AND kind = 'memory';
         DROP VIEW IF EXISTS v_memories_retrievable;
         CREATE VIEW v_memories_retrievable AS
         SELECT * FROM memories
         WHERE status <> 'deprecated' AND forgotten_at IS NULL AND kind = 'memory';"
    ).map_err(|e| format!("memories view migration failed: {e}"))?;
    migrate_legacy_post_history(&conn)?;
    // 极旧库若没有 world_entries 表，init_db 按当前结构补建空表（不写 PHI 迁移标记），保证后续世界书查询可用。
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS world_entries (
          id           TEXT PRIMARY KEY,
          character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
          uid          TEXT NOT NULL CHECK (length(trim(uid)) BETWEEN 1 AND 64),
          keys_json    TEXT NOT NULL DEFAULT '[]',
          content      TEXT NOT NULL CHECK (length(trim(content)) > 0),
          constant     INTEGER NOT NULL DEFAULT 0 CHECK (constant IN (0, 1)),
          disabled     INTEGER NOT NULL DEFAULT 0 CHECK (disabled IN (0, 1)),
          position     INTEGER NOT NULL DEFAULT 100 CHECK (position BETWEEN -100000 AND 100000),
          scan_depth   INTEGER NOT NULL DEFAULT 4 CHECK (scan_depth BETWEEN 1 AND 50),
          comment      TEXT NOT NULL DEFAULT '',
          raw_json     TEXT,
          created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
          updated_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
          keysecondary_json TEXT NOT NULL DEFAULT '[]',
          selective         INTEGER NOT NULL DEFAULT 0 CHECK (selective IN (0, 1)),
          selective_logic   INTEGER NOT NULL DEFAULT 0 CHECK (selective_logic BETWEEN 0 AND 3),
          probability       INTEGER NOT NULL DEFAULT 100 CHECK (probability BETWEEN 0 AND 100),
          insert_depth      INTEGER NOT NULL DEFAULT 4 CHECK (insert_depth BETWEEN 0 AND 100),
          insert_position   INTEGER NOT NULL DEFAULT 0 CHECK (insert_position BETWEEN 0 AND 7),
          group_name        TEXT NOT NULL DEFAULT '',
          group_weight      INTEGER NOT NULL DEFAULT 100 CHECK (group_weight BETWEEN 1 AND 10000),
          UNIQUE (character_id, uid)
        );"
    ).map_err(|e| format!("world_entries schema migration failed: {e}"))?;
    if current_version < SCHEMA_VERSION {
        conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};"))
            .map_err(|e| format!("write schema version failed: {e}"))?;
    }
    Ok(())
}

pub(crate) async fn db_task<T, F>(state: &AppState, f: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce(Connection) -> Result<T, ApiError> + Send + 'static,
{
    let path = state.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = open_conn(&path)?;
        f(conn)
    })
    .await
    .map_err(|e| {
        eprintln!("db task failed: {e}");
        ApiError::internal()
    })?
}

// ---------------------------------------------------------------------------
// Auth / token
// ---------------------------------------------------------------------------

pub(crate) struct Claims {
    pub(crate) sub: String,
    pub(crate) exp: i64,
    pub(crate) jti: String,
}

pub(crate) fn get_stored_hash(conn: &Connection) -> Option<String> {
    conn.query_row(
        "SELECT value FROM app_settings WHERE key = 'auth_password_hash'",
        [],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .filter(|v| !v.is_empty())
}

pub(crate) fn effective_password_pv(conn: &Connection, cfg: &Config) -> String {
    if let Some(stored) = get_stored_hash(conn) {
        password_fingerprint(&stored)
    } else {
        password_fingerprint(&cfg.auth_password)
    }
}

pub(crate) fn verify_password(password: &str, stored: &str) -> bool {
    let parts: Vec<&str> = stored.split('$').collect();
    if parts.len() != 4 || parts[0] != "pbkdf2_sha256" {
        return false;
    }
    let iterations = match parts[1].parse::<u32>() {
        Ok(v) => v,
        Err(_) => return false,
    };
    let salt = match URL_SAFE_NO_PAD.decode(parts[2]) {
        Ok(v) => v,
        Err(_) => return false,
    };
    let expected = match URL_SAFE_NO_PAD.decode(parts[3]) {
        Ok(v) => v,
        Err(_) => return false,
    };
    let mut actual = vec![0u8; expected.len()];
    pbkdf2_hmac::<Sha256>(password.as_bytes(), &salt, iterations, &mut actual);
    actual == expected
}

pub(crate) fn verify_login(conn: &Connection, username: &str, password: &str, cfg: &Config) -> Result<bool, ApiError> {
    let user_ok = username == cfg.auth_username;
    let pass_ok = if let Some(stored) = get_stored_hash(conn) {
        verify_password(password, &stored)
    } else {
        password == cfg.auth_password
    };
    Ok(user_ok && pass_ok)
}

pub(crate) fn sign_token(cfg: &Config, pv: &str) -> (String, Claims) {
    let now = Utc::now().timestamp();
    let exp = (now as f64 + cfg.token_ttl_hours * 3600.0) as i64;
    let claims = Claims { sub: cfg.auth_username.clone(), exp, jti: random_hex(12) };
    let payload = json!({
        "sub": claims.sub,
        "iat": now,
        "exp": claims.exp,
        "jti": claims.jti,
        "pv": pv,
    });
    let payload_b64 = b64(&serde_json::to_vec(&payload).unwrap_or_default());
    let signing_input = format!("v1.{payload_b64}");
    let mut mac = HmacSha256::new_from_slice(cfg.auth_token_secret.as_bytes()).expect("hmac key");
    mac.update(signing_input.as_bytes());
    let sig = b64(&mac.finalize().into_bytes());
    (format!("{signing_input}.{sig}"), claims)
}

pub(crate) fn verify_token(token: &str, cfg: &Config, expected_pv: &str) -> Option<Claims> {
    let mut parts = token.split('.');
    let version = parts.next()?;
    let payload_b64 = parts.next()?;
    let sig_b64 = parts.next()?;
    if parts.next().is_some() || version != "v1" {
        return None;
    }
    let mut mac = HmacSha256::new_from_slice(cfg.auth_token_secret.as_bytes()).ok()?;
    mac.update(format!("{version}.{payload_b64}").as_bytes());
    let provided = URL_SAFE_NO_PAD.decode(sig_b64).ok()?;
    mac.verify_slice(&provided).ok()?;
    let payload = URL_SAFE_NO_PAD.decode(payload_b64).ok()?;
    let claims: Value = serde_json::from_slice(&payload).ok()?;
    let sub = claims.get("sub")?.as_str()?.to_string();
    let exp = claims.get("exp")?.as_f64()? as i64;
    let jti = claims.get("jti")?.as_str()?.to_string();
    let pv = claims.get("pv")?.as_str()?;
    if pv != expected_pv || sub.is_empty() || jti.is_empty() || Utc::now().timestamp() >= exp {
        return None;
    }
    Some(Claims { sub, exp, jti })
}

pub(crate) fn parse_bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get("authorization")?.to_str().ok()?;
    let (scheme, rest) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = rest.trim();
    (!token.is_empty()).then_some(token)
}

pub(crate) fn require_auth(headers: &HeaderMap, state: &AppState) -> Result<Claims, ApiError> {
    let token = parse_bearer(headers).ok_or_else(ApiError::unauthorized)?;
    let conn = open_conn(&state.db_path)?;
    let pv = effective_password_pv(&conn, &state.cfg);
    verify_token(token, &state.cfg, &pv).ok_or_else(ApiError::unauthorized)
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

pub(crate) async fn health() -> Json<Value> {
    let mut body = json!({"status": "ok", "service": "roleplay-proxy", "version": "0.1.0"});
    if let Ok(id) = std::env::var("INSTANCE_ID") {
        if !id.is_empty() { body["instance_id"] = json!(id); }
    }
    Json(body)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LoginRequest {
    pub(crate) username: String,
    pub(crate) password: String,
}

const LOGIN_FAILURE_WINDOW: Duration = Duration::from_secs(60);
const LOGIN_FAILURE_LIMIT: usize = 5;
const LOGIN_FAILURE_MAX_ENTRIES: usize = 1024;
const MAX_REQUEST_BODY_BYTES: usize = 16 * 1024 * 1024;

#[derive(Default)]
struct LoginFailureStore {
    entries: HashMap<String, Vec<Instant>>,
}

static LOGIN_FAILURES: OnceLock<Mutex<LoginFailureStore>> = OnceLock::new();

fn login_failure_store() -> &'static Mutex<LoginFailureStore> {
    LOGIN_FAILURES.get_or_init(|| Mutex::new(LoginFailureStore::default()))
}

fn login_failure_key(username: &str) -> String {
    username.trim().to_ascii_lowercase()
}

fn prune_login_failures(store: &mut LoginFailureStore, now: Instant) {
    store.entries.retain(|_, attempts| {
        attempts.retain(|at| now.saturating_duration_since(*at) < LOGIN_FAILURE_WINDOW);
        !attempts.is_empty()
    });
}

fn login_is_limited(store: &mut LoginFailureStore, key: &str, now: Instant) -> bool {
    prune_login_failures(store, now);
    store.entries.get(key).map(|attempts| attempts.len() >= LOGIN_FAILURE_LIMIT).unwrap_or(false)
}

fn record_login_failure(store: &mut LoginFailureStore, key: &str, now: Instant) {
    prune_login_failures(store, now);
    if !store.entries.contains_key(key) && store.entries.len() >= LOGIN_FAILURE_MAX_ENTRIES {
        let oldest = store.entries.iter()
            .min_by_key(|(_, attempts)| attempts.first().copied())
            .map(|(key, _)| key.clone());
        if let Some(oldest) = oldest { store.entries.remove(&oldest); }
    }
    store.entries.entry(key.to_string()).or_default().push(now);
}

fn clear_login_failures(store: &mut LoginFailureStore, key: &str) {
    store.entries.remove(key);
}

pub(crate) async fn login(State(state): State<AppState>, Json(body): Json<LoginRequest>) -> Result<Json<Value>, ApiError> {
    if body.username.is_empty() || body.username.len() > 128 || body.password.is_empty() || body.password.len() > 512 {
        return Err(ApiError::validation("Request validation failed"));
    }
    let failure_key = login_failure_key(&body.username);
    {
        let mut store = login_failure_store().lock().unwrap_or_else(|e| e.into_inner());
        if login_is_limited(&mut store, &failure_key, Instant::now()) {
            return Err(ApiError::new(StatusCode::TOO_MANY_REQUESTS, "too_many_attempts", "登录尝试过于频繁，请稍后再试。"));
        }
    }
    let username = body.username;
    let password = body.password;
    let cfg = state.cfg.clone();
    let db_path = state.db_path.clone();
    let ok = tokio::task::spawn_blocking(move || {
        let conn = open_conn(&db_path)?;
        verify_login(&conn, &username, &password, &cfg)
    })
    .await
    .map_err(|_| ApiError::internal())??;
    if !ok {
        let mut store = login_failure_store().lock().unwrap_or_else(|e| e.into_inner());
        record_login_failure(&mut store, &failure_key, Instant::now());
        return Err(ApiError::new(StatusCode::UNAUTHORIZED, "invalid_credentials", "Invalid username or password"));
    }
    {
        let mut store = login_failure_store().lock().unwrap_or_else(|e| e.into_inner());
        clear_login_failures(&mut store, &failure_key);
    }
    let (token, claims) = sign_token(&state.cfg, &password_fingerprint(
        &get_stored_hash(&open_conn(&state.db_path)?).unwrap_or_else(|| state.cfg.auth_password.clone()),
    ));
    Ok(Json(json!({
        "token": token,
        "token_type": "bearer",
        "expires_at": format_utc(claims.exp as f64),
    })))
}

pub(crate) fn row_basic_character(row: &Row<'_>) -> Result<(String, String, String, String), rusqlite::Error> {
    Ok((
        row.get("id")?,
        row.get("name")?,
        row.get("created_at")?,
        row.get("updated_at")?,
    ))
}

pub(crate) fn unread_and_last(conn: &Connection, character_id: &str) -> (i64, Option<String>) {
    let last_read: String = conn
        .query_row(
            "SELECT last_read_at FROM proactive_read_state WHERE character_id = ?",
            params![character_id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()
        .unwrap_or_default();
    let unread: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM messages WHERE character_id = ? AND proactive = 1 AND created_at > ?",
            params![character_id, last_read],
            |row| row.get(0),
        )
        .unwrap_or(0);
    let last_id: Option<String> = conn
        .query_row(
            "SELECT id FROM messages WHERE character_id = ? AND proactive = 1 ORDER BY created_at DESC, id DESC LIMIT 1",
            params![character_id],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();
    (unread, last_id)
}

pub(crate) fn character_json(conn: &Connection, id: String, name: String, created_at: String, updated_at: String) -> Value {
    let (unread, last_id) = unread_and_last(conn, &id);
    let gender: String = conn
        .query_row("SELECT COALESCE(gender, '女') FROM characters WHERE id = ?", params![id], |row| row.get(0))
        .unwrap_or_else(|_| "女".to_string());
    let has_chat: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE character_id = ?)", params![id], |row| row.get(0)).unwrap_or(false);
    let last_chat_at: Option<String> = conn.query_row(
        "SELECT m.created_at FROM messages m JOIN chats c ON c.id = m.chat_id WHERE c.character_id = ? AND c.kind = 'normal' ORDER BY m.created_at DESC, m.id DESC LIMIT 1",
        params![id],
        |row| row.get(0),
    ).optional().unwrap_or(None);
    let (age, nsfw_enabled): (Option<i64>, i64) = conn
        .query_row("SELECT age, COALESCE(nsfw_enabled,0) FROM characters WHERE id = ?", params![id], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap_or((None, 0));
    // 角色卡导入资料（旧库/旧角色缺列或空值时保持空默认，兼容旧数据）。
    let (creator, character_version, tags_json, creator_notes): (String, String, String, String) = conn
        .query_row(
            "SELECT COALESCE(creator,''), COALESCE(character_version,''), COALESCE(tags_json,'[]'), COALESCE(creator_notes,'') FROM characters WHERE id = ?",
            params![id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap_or_else(|_| (String::new(), String::new(), "[]".to_string(), String::new()));
    let tags: Value = serde_json::from_str::<Value>(&tags_json).ok()
        .filter(|v| v.is_array()).unwrap_or_else(|| json!([]));
    json!({
        "id": id,
        "name": name,
        "gender": gender,
        "created_at": created_at,
        "updated_at": updated_at,
        "age": age,
        "nsfw_enabled": nsfw_enabled != 0,
        "nsfw_locked": crate::prompt::nsfw_age_locked(age),
        "creator": creator,
        "character_version": character_version,
        "tags": tags,
        "creator_notes": creator_notes,
        "unread": unread,
        "last_proactive_id": last_id,
        "has_chat": has_chat,
        "last_chat_at": last_chat_at,
    })
}

pub(crate) fn decode_cursor(cursor: &str) -> Result<(String, String), ApiError> {
    let raw = URL_SAFE_NO_PAD
        .decode(cursor)
        .map_err(|_| ApiError::validation("Invalid cursor"))?;
    let value: Value = serde_json::from_slice(&raw).map_err(|_| ApiError::validation("Invalid cursor"))?;
    let updated_at = value.get("updated_at").and_then(Value::as_str).unwrap_or_default().to_string();
    let id = value.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
    if updated_at.is_empty() || id.is_empty() {
        return Err(ApiError::validation("Invalid cursor"));
    }
    Ok((updated_at, id))
}

pub(crate) fn encode_cursor(updated_at: &str, id: &str) -> String {
    b64(serde_json::to_string(&json!({"updated_at": updated_at, "id": id})).unwrap_or_default().as_bytes())
}

pub(crate) fn parse_limit(params: &HashMap<String, String>, default: i64, max: i64) -> Result<i64, ApiError> {
    match params.get("limit") {
        None => Ok(default),
        Some(raw) => {
            let value = raw.parse::<i64>().map_err(|_| ApiError::validation("Invalid limit"))?;
            if value < 1 || value > max {
                return Err(ApiError::validation("Invalid limit"));
            }
            Ok(value)
        }
    }
}

pub(crate) async fn list_characters(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let _claims = require_auth(&headers, &state)?;
    let limit = parse_limit(&params, 50, 200)?;
    let cursor = match params.get("cursor") {
        Some(value) if !value.is_empty() => Some(decode_cursor(value)?),
        _ => None,
    };
    let result = db_task(&state, move |conn| {
        let mut sql = String::from("SELECT id, name, created_at, updated_at FROM characters");
        let mut sql_params: Vec<rusqlite::types::Value> = Vec::new();
        if let Some((updated_at, id)) = &cursor {
            sql.push_str(" WHERE (updated_at < ? OR (updated_at = ? AND id < ?))");
            sql_params.push(updated_at.clone().into());
            sql_params.push(updated_at.clone().into());
            sql_params.push(id.clone().into());
        }
        sql.push_str(" ORDER BY updated_at DESC, id DESC LIMIT ?");
        sql_params.push((limit + 1).into());
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params_from_iter(sql_params), |row| row_basic_character(row))?
            .collect::<Result<Vec<_>, _>>()?;
        let has_more = rows.len() as i64 > limit;
        let page = rows.into_iter().take(limit as usize).collect::<Vec<_>>();
        let next_cursor = if has_more {
            page.last().map(|last| encode_cursor(&last.3, &last.0))
        } else {
            None
        };
        let items = page
            .into_iter()
            .map(|(id, name, created_at, updated_at)| character_json(&conn, id, name, created_at, updated_at))
            .collect::<Vec<_>>();
        Ok(json!({"items": items, "next_cursor": next_cursor}))
    })
    .await?;
    Ok(Json(result))
}

pub(crate) async fn get_character(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(character_id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let _claims = require_auth(&headers, &state)?;
    let result = db_task(&state, move |conn| {
        let row = conn
            .query_row(
                "SELECT id, name, created_at, updated_at FROM characters WHERE id = ?",
                params![character_id],
                row_basic_character,
            )
            .optional()?
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found"))?;
        Ok(character_json(&conn, row.0, row.1, row.2, row.3))
    })
    .await?;
    Ok(Json(result))
}

pub(crate) fn structured_from_json(raw: Option<String>) -> Option<Value> {
    raw.and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .filter(Value::is_object)
}

pub(crate) fn clean_message_content(content: String, existing: Option<Value>) -> (String, Option<Value>) {
    if let Some(start) = content.find("<<<META") {
        let visible = crate::chat::split_inline_options(content[..start].trim_end()).0;
        let mut structured = existing;
        if structured.is_none() {
            let rest = &content[start + "<<<META".len()..];
            let block = rest.split_once("META>>>").map(|(left, _)| left).unwrap_or(rest);
            let block = block.trim().trim_start_matches(':').trim();
            if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(block) {
                structured = Some(Value::Object(map));
            }
        }
        (visible, structured)
    } else {
        (crate::chat::split_inline_options(&content).0, existing)
    }
}

pub(crate) fn message_json(row: &Row<'_>, last_read: Option<&str>) -> Result<Value, rusqlite::Error> {
    let content: String = row.get("content")?;
    let structured = structured_from_json(row.get::<_, Option<String>>("structured_json")?);
    let (content, structured) = clean_message_content(content, structured);
    let proactive: bool = row.get::<_, Option<i64>>("proactive")?.unwrap_or(0) != 0;
    let created_at: String = row.get("created_at")?;
    let proactive_read = if proactive {
        matches!(last_read, Some(read) if created_at.as_str() <= read)
    } else {
        true
    };
    Ok(json!({
        "id": row.get::<_, String>("id")?,
        "chat_id": row.get::<_, Option<String>>("chat_id")?,
        "character_id": row.get::<_, String>("character_id")?,
        "role": row.get::<_, String>("role")?,
        "content": content,
        "turn_id": row.get::<_, Option<String>>("turn_id")?,
        "client_msg_id": row.get::<_, Option<String>>("client_msg_id")?,
        "created_at": created_at,
        "supersedes": row.get::<_, Option<String>>("supersedes")?,
        "version_group": row.get::<_, Option<String>>("version_group")?,
        "version_no": row.get::<_, Option<i64>>("version_no")?.unwrap_or(1),
        "structured": structured,
        "proactive": proactive,
        "proactive_read": proactive_read,
    }))
}

pub(crate) struct ChatState {
    pub(crate) chat_id: String,
    pub(crate) last_read: Option<String>,
}

pub(crate) fn chat_state(conn: &Connection, character_id: &str, session_id: Option<&str>) -> Result<Option<ChatState>, ApiError> {
    let chat_id = if let Some(sid) = session_id {
        let found: Option<String> = conn.query_row(
            "SELECT id FROM chats WHERE id=? AND character_id=? AND kind='theater'",
            params![sid, character_id], |r| r.get(0)).optional()?;
        match found {
            Some(id) => id,
            None => return Err(ApiError::new(StatusCode::NOT_FOUND, "theater_not_found", "Theater session not found")),
        }
    } else {
        match tools_api::active_chat_id(conn, character_id)? {
            Some(id) => id,
            None => return Ok(None),
        }
    };
    let last_read: Option<String> = if session_id.is_some() { None } else {
        conn.query_row(
            "SELECT last_read_at FROM proactive_read_state WHERE character_id = ?",
            params![character_id], |row| row.get(0),
        ).optional()?
    };
    Ok(Some(ChatState { chat_id, last_read }))
}

/// 显式指定 chat_id 时按角色归属精确解析（普通旧会话或舞台场次均可）；
/// 未指定时沿用 active_chat_id / session_id 的原有逻辑。
pub(crate) fn chat_state_explicit(
    conn: &Connection,
    character_id: &str,
    session_id: Option<&str>,
    chat_id: Option<&str>,
) -> Result<Option<ChatState>, ApiError> {
    let Some(cid) = chat_id else {
        return chat_state(conn, character_id, session_id);
    };
    let found: Option<(String, String)> = conn
        .query_row(
            "SELECT id, COALESCE(kind,'normal') FROM chats WHERE id=? AND character_id=?",
            params![cid, character_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((id, kind)) = found else {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "chat_not_found",
            "Chat not found for this character",
        ));
    };
    let last_read: Option<String> = if kind == "theater" {
        None
    } else {
        conn.query_row(
            "SELECT last_read_at FROM proactive_read_state WHERE character_id = ?",
            params![character_id],
            |row| row.get(0),
        )
        .optional()?
    };
    Ok(Some(ChatState { chat_id: id, last_read }))
}

pub(crate) fn require_character_exists(conn: &Connection, character_id: &str) -> Result<(), ApiError> {
    let exists: Option<i64> = conn
        .query_row("SELECT 1 FROM characters WHERE id = ?", params![character_id], |row| row.get(0))
        .optional()?;
    if exists.is_none() {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found"));
    }
    Ok(())
}

pub(crate) async fn get_history(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(character_id): AxumPath<String>,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let _claims = require_auth(&headers, &state)?;
    let limit = parse_limit(&params, 20, 100)?;
    let session_id = params.get("session_id").filter(|v| !v.is_empty()).cloned();
    // chat_id（兼容别名 chat）用于精确定位非当前普通旧会话或舞台场次；不传时行为不变。
    let chat_id = params
        .get("chat_id")
        .or_else(|| params.get("chat"))
        .filter(|v| !v.is_empty())
        .cloned();
    let around = params.get("around").filter(|v| !v.is_empty()).cloned();
    if session_id.is_some() && chat_id.is_some() {
        return Err(ApiError::validation("session_id 与 chat_id 只能提供一个"));
    }
    let result = db_task(&state, move |conn| {
        require_character_exists(&conn, &character_id)?;
        let Some(chat) = chat_state_explicit(&conn, &character_id, session_id.as_deref(), chat_id.as_deref())? else {
            return Ok(json!({"character_id": character_id, "chat_id": null, "items": [], "has_more": false}));
        };
        if let Some(target_id) = around.as_deref() {
            // 校验目标消息属于当前认证用户下的该角色与当前会话（普通聊天 active_chat 或指定舞台场次）。
            let target: Option<(String, String)> = conn
                .query_row(
                    "SELECT created_at, id FROM messages WHERE id = ? AND chat_id = ? AND character_id = ?",
                    params![target_id, chat.chat_id, character_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let (created_at, id) = target.ok_or_else(|| {
                ApiError::new(
                    StatusCode::NOT_FOUND,
                    "message_not_found",
                    "Message not found in this chat; pass chat_id or session_id for another chat",
                )
            })?;
            let before_limit = limit / 2;
            let after_limit = (limit - before_limit).max(1);
            let before_rows = {
                let mut stmt = conn.prepare(
                    "SELECT id FROM messages WHERE chat_id = ? AND (created_at < ? OR (created_at = ? AND id < ?)) ORDER BY created_at DESC, id DESC LIMIT ?",
                )?;
                let rows = stmt.query_map(
                    params![chat.chat_id, created_at, created_at, id, before_limit + 1],
                    |row| row.get::<_, String>(0),
                )?
                .collect::<Result<Vec<_>, _>>()?;
                rows
            };
            let has_before = before_rows.len() as i64 > before_limit;
            let before_ids = before_rows.into_iter().take(before_limit as usize).collect::<Vec<_>>();
            let after_rows = {
                let mut stmt = conn.prepare(
                    "SELECT id FROM messages WHERE chat_id = ? AND (created_at > ? OR (created_at = ? AND id >= ?)) ORDER BY created_at ASC, id ASC LIMIT ?",
                )?;
                let rows = stmt.query_map(
                    params![chat.chat_id, created_at, created_at, id, after_limit + 1],
                    |row| row.get::<_, String>(0),
                )?
                .collect::<Result<Vec<_>, _>>()?;
                rows
            };
            let has_after = after_rows.len() as i64 > after_limit;
            let mut page = before_ids.into_iter().rev().collect::<Vec<_>>();
            page.extend(after_rows.into_iter().take(after_limit as usize));
            let mut items = Vec::new();
            if !page.is_empty() {
                let placeholders = std::iter::repeat("?").take(page.len()).collect::<Vec<_>>().join(",");
                let sql = format!(
                    "SELECT * FROM messages WHERE id IN ({placeholders}) ORDER BY created_at ASC, id ASC"
                );
                let mut stmt = conn.prepare(&sql)?;
                let mapped = stmt.query_map(params_from_iter(page.iter()), |row| message_json(row, chat.last_read.as_deref()))?;
                for item in mapped {
                    items.push(item?);
                }
            }
            return Ok(json!({
                "character_id": character_id,
                "chat_id": chat.chat_id,
                "items": items,
                "has_more": has_before || has_after,
                "around_id": id,
            }));
        }
        let rows = {
            let mut stmt = conn.prepare(
                "SELECT * FROM messages WHERE chat_id = ? ORDER BY created_at DESC, id DESC LIMIT ?",
            )?;
            stmt.query_map(params![chat.chat_id, limit + 1], |row| Ok(row.get::<_, String>("id")?))
                .and_then(|iter| iter.collect::<Result<Vec<_>, _>>())?
        };
        let has_more = rows.len() as i64 > limit;
        let mut page = rows.into_iter().take(limit as usize).collect::<Vec<_>>();
        page.reverse();
        let mut items = Vec::new();
        if !page.is_empty() {
            let placeholders = std::iter::repeat("?").take(page.len()).collect::<Vec<_>>().join(",");
            let sql = format!(
                "SELECT * FROM messages WHERE id IN ({placeholders}) ORDER BY created_at ASC, id ASC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let mapped = stmt.query_map(params_from_iter(page.iter()), |row| message_json(row, chat.last_read.as_deref()))?;
            for item in mapped {
                items.push(item?);
            }
        }
        Ok(json!({
            "character_id": character_id,
            "chat_id": chat.chat_id,
            "items": items,
            "has_more": has_more,
        }))
    })
    .await?;
    Ok(Json(result))
}

pub(crate) async fn get_messages(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(character_id): AxumPath<String>,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let _claims = require_auth(&headers, &state)?;
    let limit = parse_limit(&params, 50, 200)?;
    let before = params.get("before").filter(|v| !v.is_empty()).cloned();
    let session_id = params.get("session_id").filter(|v| !v.is_empty()).cloned();
    let result = db_task(&state, move |conn| {
        require_character_exists(&conn, &character_id)?;
        let Some(chat) = chat_state(&conn, &character_id, session_id.as_deref())? else {
            return Ok(json!({"chat_id": null, "items": [], "next_cursor": null}));
        };
        let mut sql_params: Vec<rusqlite::types::Value> = vec![chat.chat_id.clone().into()];
        let mut where_extra = String::new();
        if let Some(before_id) = &before {
            let reference: Option<(String, String)> = conn
                .query_row(
                    "SELECT created_at, id FROM messages WHERE id = ? AND chat_id = ?",
                    params![before_id, chat.chat_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let (created_at, id) = reference.ok_or_else(|| ApiError::validation("before message not found in this chat"))?;
            where_extra.push_str(" AND (created_at < ? OR (created_at = ? AND id < ?))");
            sql_params.push(created_at.clone().into());
            sql_params.push(created_at.into());
            sql_params.push(id.into());
        }
        let sql = format!(
            "SELECT * FROM messages WHERE chat_id = ?{where_extra} ORDER BY created_at DESC, id DESC LIMIT ?"
        );
        sql_params.push((limit + 1).into());
        let mut stmt = conn.prepare(&sql)?;
        let mut reversed: Vec<Value> = Vec::new();
        let mapped = stmt.query_map(params_from_iter(sql_params), |row| message_json(row, chat.last_read.as_deref()))?;
        for item in mapped {
            reversed.push(item?);
        }
        reversed.reverse();
        let has_more = reversed.len() as i64 > limit;
        let page = if has_more {
            reversed[reversed.len() - limit as usize..].to_vec()
        } else {
            reversed
        };
        let next_cursor = if has_more {
            page.first().and_then(|v| v.get("id")).and_then(Value::as_str).map(str::to_string)
        } else {
            None
        };
        Ok(json!({"chat_id": chat.chat_id, "items": page, "next_cursor": next_cursor}))
    })
    .await?;
    Ok(Json(result))
}

pub(crate) async fn search_messages(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(character_id): AxumPath<String>,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let _claims = require_auth(&headers, &state)?;
    let query = params.get("q").cloned().unwrap_or_default();
    let char_count = query.chars().count();
    if char_count < 1 || char_count > 100 {
        return Err(ApiError::validation("Invalid query"));
    }
    let limit = parse_limit(&params, 50, 100)?;
    let result = db_task(&state, move |conn| {
        require_character_exists(&conn, &character_id)?;
        let escaped = query.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        let pattern = format!("%{escaped}%");
        let mut stmt = conn.prepare(
            "SELECT m.id, COALESCE(ch.kind,'normal') AS chat_kind, COALESCE(ch.title,'') AS chat_title \
             FROM messages m LEFT JOIN chats ch ON ch.id=m.chat_id \
             WHERE m.character_id = ? AND m.content LIKE ? ESCAPE '\\' \
             ORDER BY m.created_at DESC, m.id DESC LIMIT ?",
        )?;
        let rows = stmt.query_map(params![character_id, pattern, limit], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        let metas = rows.collect::<Result<Vec<_>, _>>()?;
        let ids = metas.iter().map(|m| m.0.clone()).collect::<Vec<_>>();
        let mut items = Vec::new();
        if !ids.is_empty() {
            let placeholders = std::iter::repeat("?").take(ids.len()).collect::<Vec<_>>().join(",");
            let sql = format!("SELECT * FROM messages WHERE id IN ({placeholders}) ORDER BY created_at DESC, id DESC");
            let mut stmt = conn.prepare(&sql)?;
            let mapped = stmt.query_map(params_from_iter(ids.iter()), |row| message_json(row, None))?;
            let mut by_id: HashMap<String, Value> = HashMap::new();
            for item in mapped {
                let item = item?;
                if let Some(id) = item.get("id").and_then(Value::as_str) {
                    by_id.insert(id.to_string(), item);
                }
            }
            for (id, chat_kind, chat_title) in metas {
                if let Some(mut item) = by_id.remove(&id) {
                    if let Some(obj) = item.as_object_mut() {
                        obj.insert("chat_kind".to_string(), json!(chat_kind));
                        obj.insert("chat_title".to_string(), json!(chat_title));
                    }
                    items.push(item);
                }
            }
        }
        Ok(json!({"items": items}))
    })
    .await?;
    Ok(Json(result))
}

pub(crate) fn app(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/api/auth/login", post(login))
        .route("/api/characters", get(list_characters).post(character_api::create_character))
        .route("/api/characters/:character_id", get(get_character).patch(character_api::patch_character).delete(character_api::delete_character))
        .route("/api/characters/seed-draft", post(character_api::seed_draft))
        .route("/api/characters/seed-name", post(character_api::seed_name))
        .route("/api/characters/seed-inspirations", post(character_api::seed_inspirations))
        .route("/api/characters/seed-regenerate", post(character_api::seed_regenerate))
        .route("/api/characters/import", post(character_api::import_tavern_card))
        .route("/api/characters/:character_id/chat", delete(character_api::clear_chat))
        .route("/api/characters/:character_id/post-history", get(character_api::get_post_history).patch(character_api::patch_post_history))
        .route("/api/auth/change-password", post(character_api::change_password))
        .route("/api/characters/:character_id/world-entries", get(data_api::list_world_entries).post(data_api::create_world_entry))
        .route("/api/characters/:character_id/world-entries/preview", post(data_api::preview_world_entries))
        .route("/api/characters/:character_id/world-entries/import", post(data_api::import_world_entries))
        .route("/api/characters/:character_id/world-entries/export", get(data_api::export_world_entries))
        .route("/api/characters/:character_id/world-entries/:entry_id", get(data_api::get_world_entry).patch(data_api::patch_world_entry).delete(data_api::delete_world_entry))
        .route("/api/characters/:character_id/memories", get(data_api::list_memories).post(data_api::create_memory))
        .route("/api/characters/:character_id/memories/review", get(data_api::memory_review))
        .route("/api/memories/:memory_id/lock", post(data_api::lock_memory))
        .route("/api/memories/:memory_id/versions", get(story_api::list_memory_versions))
        .route("/api/memories/:memory_id", get(data_api::get_memory).patch(story_api::edit_memory))
        .route("/api/memories/:memory_id/rollback", post(story_api::rollback_memory))
        .route("/api/memories/:memory_id/forget", post(data_api::forget_memory))
        .route("/api/memories/:memory_id/restore", post(data_api::restore_memory))
        .route("/api/characters/:character_id/reminders", get(data_api::list_reminders).post(data_api::create_reminder))
        .route("/api/characters/:character_id/summaries", get(story_api::list_summaries).post(story_api::create_summary))
        .route("/api/characters/:character_id/summaries/:summary_id", patch(story_api::update_summary).delete(story_api::delete_summary))
        .route("/api/characters/:character_id/summaries/generate", post(story_api::generate_summary))
        .route("/api/characters/:character_id/diaries", get(story_api::list_diaries).post(story_api::create_diary))
        .route("/api/characters/:character_id/diaries/:diary_id", patch(story_api::update_diary).delete(story_api::delete_diary))
        .route("/api/characters/:character_id/diaries/generate", post(story_api::generate_diary))
        .route("/api/characters/:character_id/milestones", get(story_api::list_milestones).post(story_api::create_milestone))
        .route("/api/characters/:character_id/milestones/:milestone_id", patch(story_api::update_milestone).delete(story_api::delete_milestone))


        .route("/api/groups", get(group_api::list_groups).post(group_api::create_group))
        .route("/api/groups/:group_id", get(group_api::get_group).patch(group_api::patch_group).delete(group_api::delete_group))
        .route("/api/groups/:group_id/messages", get(group_api::list_group_messages).post(group_api::send_group_message))
        .route("/api/settings", get(compat::get_settings).patch(compat::patch_settings))
        .route("/api/jobs", get(jobs_api::list_jobs))
        .route("/api/providers", get(providers::list_providers))
        .route("/api/providers/profiles", post(providers::create_profile))
        .route("/api/providers/profiles/:name", patch(providers::update_profile).delete(providers::delete_profile))
        .route("/api/providers/profiles/:name/key", post(providers::set_profile_key).delete(providers::clear_profile_key))
        .route("/api/providers/profiles/:name/models", post(providers::profile_models))
        .route("/api/providers/profiles/:name/test", post(providers::profile_test))
        .route("/api/providers/:channel", patch(providers::patch_provider))
        .route("/api/providers/:channel/select", post(providers::select_profile))
        .route("/api/providers/:channel/key", post(providers::set_channel_key).delete(providers::clear_channel_key))
        .route("/api/providers/:channel/models", post(providers::channel_models))
        .route("/api/providers/:channel/test", post(providers::channel_test))

        .route("/api/jobs/:job_id", get(jobs_api::get_job))

        .route("/api/settings/about-me", get(compat::get_about_me).put(compat::put_about_me))
        .route("/api/characters/:character_id/growth/addresses", get(growth_api::get_addresses).put(growth_api::set_addresses))
        .route("/api/characters/:character_id/growth/relation", post(growth_api::set_relation))
        .route("/api/characters/:character_id/growth/heart-defense", post(growth_api::set_heart_defense))
        .route("/api/characters/:character_id/growth/guide", post(growth_api::set_guide_progress))
        .route("/api/characters/:character_id/growth/axes", get(growth_api::get_growth_axes).post(growth_api::set_growth_axes))
        .route("/api/characters/:character_id/diary-settings", get(story_api::get_diary_settings).patch(story_api::set_diary_settings))
        .route("/api/characters/:character_id/growth/story-time", post(growth_api::advance_story_time))
        .route("/api/characters/:character_id/growth/goals", get(growth_api::list_goals).post(growth_api::create_goal))
        .route("/api/characters/:character_id/growth/goals/:goal_id", patch(growth_api::update_goal).delete(growth_api::delete_goal))
        .route("/api/characters/:character_id/growth/events", get(growth_api::list_events).post(growth_api::create_event))
        .route("/api/characters/:character_id/growth/anchors", post(growth_api::set_anchor))
        .route("/api/characters/:character_id/growth/reset", post(growth_api::reset_personality))
        .route("/api/characters/:character_id/growth/branch", post(growth_api::branch_personality))
        .route("/api/characters/:character_id/growth/training-events", get(growth_api::list_training_events).post(growth_api::create_training_event))
        .route("/api/characters/:character_id/growth/unlocks", get(growth_api::get_unlocks))
        .route("/api/characters/:character_id/growth/weekly-report", get(growth_api::weekly_report))
        .route("/api/characters/:character_id/growth/checkup", get(growth_checkup::growth_checkup))

        .route("/api/characters/:character_id/growth", get(compat::get_growth))
        .route("/api/characters/:character_id/state", get(compat::get_character_state).put(compat::set_character_state))
        .route("/api/characters/:character_id/album", get(extras::list_album).post(extras::create_album))
        .route("/api/characters/:character_id/album/:album_id", delete(extras::delete_album))
        .route("/api/characters/:character_id/conflicts", get(extras::list_conflicts).post(extras::create_conflict))
        .route("/api/characters/:character_id/conflicts/:conflict_id", patch(extras::update_conflict).delete(extras::delete_conflict))
        .route("/api/characters/:character_id/invitations", get(extras::list_invitations).post(extras::create_invitation))
        .route("/api/characters/:character_id/invitations/:invitation_id", patch(extras::update_invitation).delete(extras::delete_invitation))

        .route("/api/user-personas", get(compat::list_user_personas).post(compat::create_user_persona))
        .route("/api/user-personas/:persona_id", patch(compat::update_user_persona).delete(compat::delete_user_persona))
        .route("/api/characters/:character_id/user-persona", get(compat::get_character_user_persona).put(compat::set_character_user_persona))
        .route("/api/characters/:character_id/persona", get(compat::get_character_persona))
        .route("/api/characters/:character_id/persona/profiles", get(compat::list_persona_profiles))
        .route("/api/characters/:character_id/persona/rebuild", post(compat::rebuild_persona))
        .route("/api/characters/:character_id/persona/rollback", post(compat::rollback_persona))
        .route("/api/persona-profiles/:profile_id", get(compat::get_persona_profile))


        .route("/api/chat/:character_id/history", get(get_history))
        .route("/api/characters/:character_id/proactive", get(proactive::get_settings).patch(proactive::patch_settings))
        .route("/api/chat/:character_id/proactive/read", post(proactive::mark_read))
        .route("/api/proactive/unread", get(proactive::all_unread))

        .route("/api/chat/:character_id/messages", get(get_messages).post(chat::send_message))
        .route("/api/characters/:character_id/theater/sessions", get(theater_api::list_sessions).post(theater_api::create_session))
        .route("/api/theater/sessions/:session_id/end", post(theater_api::end_session))
        .route("/api/characters/:character_id/openings", get(theater_api::list_openings).post(theater_api::create_opening))
        .route("/api/characters/:character_id/openings/generate", post(theater_api::generate_opening))
        .route("/api/characters/:character_id/openings/:opening_id", patch(theater_api::update_opening).delete(theater_api::delete_opening))
        .route("/api/characters/:character_id/examples", get(theater_api::list_examples).post(theater_api::create_example))
        .route("/api/characters/:character_id/examples/:example_id", patch(theater_api::update_example).delete(theater_api::delete_example))
        .route("/api/characters/:character_id/state-defs", get(state_api::list_defs).post(state_api::upsert_def))
        .route("/api/characters/:character_id/state-defs/:def_id", delete(state_api::delete_def))
        .route("/api/characters/:character_id/state-snapshot", get(state_api::get_state))
        .route("/api/characters/:character_id/state-snapshot/changes", get(state_api::list_changes))
        .route("/api/characters/:character_id/state-snapshot/template", post(state_api::install_template))
        .route("/api/characters/:character_id/life", get(life_api::get_life))
        .route("/api/characters/:character_id/life/schedule", put(life_api::put_schedule))
        .route("/api/characters/:character_id/life/preset", post(life_api::apply_preset))
        .route("/api/characters/:character_id/life/override", put(life_api::put_override))
        .route("/api/characters/:character_id/relations", get(relations_api::list_relations).post(relations_api::upsert_relation))
        .route("/api/characters/:character_id/relations/:rid", delete(relations_api::delete_relation))
        .route("/api/chat/:character_id/messages/search", get(search_messages))
        .route("/api/chat/:character_id/messages/:message_id/versions", get(messages_api::list_versions).post(messages_api::add_version))
        .route("/api/chat/:character_id/messages/:message_id/regenerate", post(messages_api::regenerate))
        .route("/api/characters/:character_id/export", get(tools_api::export_character))
        .route("/api/groups/:group_id/export", get(tools_api::export_group))
        .route("/api/backup", get(tools_api::backup))
        .route("/api/backup/restore", post(tools_api::restore))
        .route("/api/search", get(tools_api::global_search))
        .route("/api/characters/:character_id/story-saves", get(tools_api::list_story_saves).post(tools_api::create_story_save))
        .route("/api/characters/:character_id/story-saves/:save_id", delete(tools_api::delete_story_save))
        .route("/api/characters/:character_id/story-saves/:save_id/restore", post(tools_api::restore_story_save))
        .route("/api/characters/:character_id/proactive/trigger", post(workers::trigger_now))
        .layer(DefaultBodyLimit::max(MAX_REQUEST_BODY_BYTES))
        .with_state(state)
}



#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::{Path as AxumPath, Query, State};
    use axum::http::{HeaderMap, HeaderValue, StatusCode};
    use rusqlite::{params, Connection};
    use serde_json::{json, Value};
    use std::path::PathBuf;
    use std::sync::Arc;

    struct TempDb { dir: PathBuf, path: PathBuf }
    impl TempDb {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("roleplay_route_test_{}", random_hex(8)));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("test.db");
            init_db(&path).unwrap();
            Self { dir, path }
        }
        fn conn(&self) -> Connection { open_conn(&self.path).unwrap() }
        fn state(&self) -> AppState {
            AppState {
                db_path: self.path.clone(),
                cfg: Arc::new(Config {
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

    fn state_with_auth(db: &TempDb, username: &str, password: &str) -> AppState {
        AppState {
            db_path: db.path.clone(),
            cfg: Arc::new(Config {
                auth_username: username.to_string(),
                auth_password: password.to_string(),
                auth_token_secret: "test-secret".to_string(),
                token_ttl_hours: 24.0,
            }),
        }
    }

    fn auth_headers(state: &AppState) -> HeaderMap {
        let conn = open_conn(&state.db_path).unwrap();
        let pv = effective_password_pv(&conn, &state.cfg);
        let (token, _) = sign_token(&state.cfg, &pv);
        let mut headers = HeaderMap::new();
        headers.insert("authorization", HeaderValue::from_str(&format!("Bearer {token}")).unwrap());
        headers
    }

    fn insert_char(conn: &Connection, id: &str, name: &str, updated_at: &str) {
        conn.execute(
            "INSERT INTO characters(id,name,created_at,updated_at,seed_json) VALUES(?,?,?,?,?)",
            params![id, name, updated_at, updated_at, "{}"],
        ).unwrap();
    }

    fn insert_message(conn: &Connection, id: &str, chat_id: &str, cid: &str, role: &str, content: &str, created_at: &str) {
        conn.execute(
            "INSERT INTO messages(id,chat_id,character_id,role,content,turn_id,created_at) VALUES(?,?,?,?,?,?,?)",
            params![id, chat_id, cid, role, content, format!("turn_{id}"), created_at],
        ).unwrap();
    }

    fn query(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[tokio::test]
    async fn auth_and_login_cover_success_validation_and_failure() {
        let db = TempDb::new();
        let state = db.state();
        let Json(ok) = login(State(state.clone()), Json(LoginRequest {
            username: "admin".to_string(), password: "testpass".to_string(),
        })).await.unwrap();
        let token = ok["token"].as_str().unwrap().to_string();
        assert_eq!(ok["token_type"].as_str(), Some("bearer"));
        assert!(!ok["expires_at"].as_str().unwrap().is_empty());

        let mut headers = HeaderMap::new();
        headers.insert("authorization", HeaderValue::from_str(&format!("Bearer {token}")).unwrap());
        assert_eq!(require_auth(&headers, &state).unwrap().sub, "admin");
        assert_eq!(parse_bearer(&headers), Some(token.as_str()));

        let wrong = login(State(state.clone()), Json(LoginRequest {
            username: "admin".to_string(), password: "wrong".to_string(),
        })).await.unwrap_err();
        assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
        assert_eq!(wrong.code, "invalid_credentials");
        let invalid = login(State(state.clone()), Json(LoginRequest {
            username: "".to_string(), password: "x".to_string(),
        })).await.unwrap_err();
        assert_eq!(invalid.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(invalid.code, "validation_error");

        match require_auth(&HeaderMap::new(), &state) {
            Ok(_) => panic!("require_auth should reject missing authorization header"),
            Err(err) => assert_eq!(err.status, StatusCode::UNAUTHORIZED),
        }
        let mut bad_scheme = HeaderMap::new();
        bad_scheme.insert("authorization", HeaderValue::from_static("Basic abc"));
        assert_eq!(parse_bearer(&bad_scheme), None);
        let mut bad_token = HeaderMap::new();
        bad_token.insert("authorization", HeaderValue::from_static("Bearer broken.token.value"));
        match require_auth(&bad_token, &state) {
            Ok(_) => panic!("require_auth should reject malformed bearer token"),
            Err(err) => assert_eq!(err.status, StatusCode::UNAUTHORIZED),
        }
        let unauthorized = list_characters(State(state.clone()), HeaderMap::new(), Query(HashMap::new())).await.unwrap_err();
        assert_eq!(unauthorized.status, StatusCode::UNAUTHORIZED);
        assert_eq!(unauthorized.code, "unauthorized");
    }

    #[tokio::test]
    async fn login_rate_limit_blocks_after_five_failures_with_429() {
        let db = TempDb::new();
        let username = format!("limit_{}", random_hex(8));
        let state = state_with_auth(&db, &username, "testpass");
        // 请求体校验失败不计入失败次数。
        for _ in 0..6 {
            let err = login(State(state.clone()), Json(LoginRequest {
                username: username.clone(), password: String::new(),
            })).await.unwrap_err();
            assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(err.code, "validation_error");
        }
        for attempt in 0..LOGIN_FAILURE_LIMIT {
            let err = login(State(state.clone()), Json(LoginRequest {
                username: username.clone(), password: "wrong".to_string(),
            })).await.unwrap_err();
            assert_eq!(err.status, StatusCode::UNAUTHORIZED, "wrong attempt {attempt}");
            assert_eq!(err.code, "invalid_credentials");
        }
        let blocked = login(State(state.clone()), Json(LoginRequest {
            username: username.clone(), password: "testpass".to_string(),
        })).await.unwrap_err();
        assert_eq!(blocked.status, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(blocked.code, "too_many_attempts");
        assert_eq!(blocked.message, "登录尝试过于频繁，请稍后再试。");
    }

    #[tokio::test]
    async fn login_rate_limit_resets_on_success_and_isolates_usernames() {
        let db = TempDb::new();
        let user_a = format!("limit_a_{}", random_hex(8));
        let user_b = format!("limit_b_{}", random_hex(8));
        let state_a = state_with_auth(&db, &user_a, "testpass");
        let state_b = state_with_auth(&db, &user_b, "testpass");

        for attempt in 0..4 {
            let attempted = if attempt % 2 == 0 { format!("  {}  ", user_a.to_uppercase()) } else { user_a.clone() };
            let err = login(State(state_a.clone()), Json(LoginRequest {
                username: attempted, password: "wrong".to_string(),
            })).await.unwrap_err();
            assert_eq!(err.status, StatusCode::UNAUTHORIZED, "wrong attempt {attempt}");
        }
        let Json(ok) = login(State(state_a.clone()), Json(LoginRequest {
            username: user_a.clone(), password: "testpass".to_string(),
        })).await.unwrap();
        assert!(!ok["token"].as_str().unwrap().is_empty());
        // 成功后计数清零：再次 4 次错误仍都返回 401，而不是触发 429。
        for attempt in 0..4 {
            let err = login(State(state_a.clone()), Json(LoginRequest {
                username: user_a.clone(), password: "wrong".to_string(),
            })).await.unwrap_err();
            assert_eq!(err.status, StatusCode::UNAUTHORIZED, "post-clear wrong attempt {attempt}");
        }
        assert!(login(State(state_a.clone()), Json(LoginRequest {
            username: user_a.clone(), password: "testpass".to_string(),
        })).await.is_ok());

        for _ in 0..LOGIN_FAILURE_LIMIT {
            let err = login(State(state_a.clone()), Json(LoginRequest {
                username: user_a.clone(), password: "wrong".to_string(),
            })).await.unwrap_err();
            assert_eq!(err.status, StatusCode::UNAUTHORIZED);
        }
        let blocked = login(State(state_a.clone()), Json(LoginRequest {
            username: user_a.clone(), password: "testpass".to_string(),
        })).await.unwrap_err();
        assert_eq!(blocked.status, StatusCode::TOO_MANY_REQUESTS);

        let Json(ok_b) = login(State(state_b.clone()), Json(LoginRequest {
            username: user_b.clone(), password: "testpass".to_string(),
        })).await.unwrap();
        assert!(!ok_b["token"].as_str().unwrap().is_empty());
    }

    #[test]
    fn login_rate_limit_window_expiry_key_normalization_and_store_cap() {
        assert_eq!(login_failure_key("  Admin  "), "admin");
        let base = Instant::now();
        let mut store = LoginFailureStore::default();
        for _ in 0..LOGIN_FAILURE_LIMIT {
            record_login_failure(&mut store, "admin", base);
        }
        assert!(login_is_limited(&mut store, "admin", base));
        assert!(login_is_limited(&mut store, "admin", base + Duration::from_secs(59)));
        assert!(!login_is_limited(&mut store, "admin", base + LOGIN_FAILURE_WINDOW));
        for i in 0..(LOGIN_FAILURE_MAX_ENTRIES + 8) {
            record_login_failure(&mut store, &format!("user-{i}"), base);
        }
        assert!(store.entries.len() <= LOGIN_FAILURE_MAX_ENTRIES);
    }

    #[test]
    fn request_body_limit_constant_is_16_mib() {
        assert_eq!(MAX_REQUEST_BODY_BYTES, 16 * 1024 * 1024);
    }

    #[tokio::test]
    async fn character_list_paginates_and_detail_reports_missing() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            insert_char(&conn, "c1", "甲", "2026-01-01T00:00:01.000Z");
            insert_char(&conn, "c2", "乙", "2026-01-01T00:00:02.000Z");
            insert_char(&conn, "c3", "丙", "2026-01-01T00:00:03.000Z");
        }
        let mut q = query(&[("limit", "2")]);
        let Json(first) = list_characters(State(state.clone()), headers.clone(), Query(q.clone())).await.unwrap();
        assert_eq!(first["items"].as_array().unwrap().len(), 2);
        assert_eq!(first["items"][0]["id"].as_str(), Some("c3"));
        assert_eq!(first["items"][1]["id"].as_str(), Some("c2"));
        let cursor = first["next_cursor"].as_str().unwrap().to_string();
        q.insert("cursor".to_string(), cursor);
        let Json(second) = list_characters(State(state.clone()), headers.clone(), Query(q.clone())).await.unwrap();
        assert_eq!(second["items"].as_array().unwrap().len(), 1);
        assert_eq!(second["items"][0]["id"].as_str(), Some("c1"));
        assert!(second["next_cursor"].is_null());

        let invalid_limit = list_characters(State(state.clone()), headers.clone(), Query(query(&[("limit", "0")]))).await.unwrap_err();
        assert_eq!(invalid_limit.status, StatusCode::UNPROCESSABLE_ENTITY);
        let bad_limit = list_characters(State(state.clone()), headers.clone(), Query(query(&[("limit", "abc")]))).await.unwrap_err();
        assert_eq!(bad_limit.status, StatusCode::UNPROCESSABLE_ENTITY);
        let bad_cursor_value = b64(b"{}");
        let bad_cursor = list_characters(State(state.clone()), headers.clone(), Query(query(&[("cursor", bad_cursor_value.as_str())]))).await.unwrap_err();
        assert_eq!(bad_cursor.status, StatusCode::UNPROCESSABLE_ENTITY);

        let Json(detail) = get_character(State(state.clone()), headers.clone(), AxumPath("c2".to_string())).await.unwrap();
        assert_eq!(detail["name"].as_str(), Some("乙"));
        assert_eq!(detail["has_chat"].as_bool(), Some(false));
        assert_eq!(detail["unread"].as_i64(), Some(0));
        assert!(detail["last_chat_at"].is_null());
        let missing = get_character(State(state.clone()), headers.clone(), AxumPath("nope".to_string())).await.unwrap_err();
        assert_eq!(missing.status, StatusCode::NOT_FOUND);
        assert_eq!(missing.code, "character_not_found");
    }

    #[tokio::test]
    async fn history_message_paging_and_search_cover_around_and_error_branches() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            insert_char(&conn, "c1", "甲", "2026-01-01T00:00:00.000Z");
            insert_char(&conn, "c2", "乙", "2026-01-01T00:00:00.000Z");
            conn.execute("INSERT INTO chats(id,character_id,title,kind,created_at,updated_at) VALUES('ch1','c1','普通聊天','normal','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')", []).unwrap();
            conn.execute("INSERT INTO chats(id,character_id,title,kind,created_at,updated_at) VALUES('ch2','c2','普通聊天','normal','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')", []).unwrap();
            for i in 1..=5 {
                let role = if i % 2 == 0 { "assistant" } else { "user" };
                insert_message(&conn, &format!("m{i}"), "ch1", "c1", role, &format!("消息{i}"), &format!("2026-01-01T00:00:0{i}.000Z"));
            }
            insert_message(&conn, "m_other", "ch2", "c2", "assistant", "别的角色消息", "2026-01-01T00:00:09.000Z");
        }
        let ids = |v: &Value| -> Vec<String> {
            v["items"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap().to_string()).collect()
        };
        let Json(hist) = get_history(State(state.clone()), headers.clone(), AxumPath("c1".to_string()), Query(query(&[("limit", "2")]))).await.unwrap();
        assert_eq!(ids(&hist), vec!["m4".to_string(), "m5".to_string()]);
        assert_eq!(hist["chat_id"].as_str(), Some("ch1"));
        assert_eq!(hist["has_more"].as_bool(), Some(true));

        let Json(around) = get_history(State(state.clone()), headers.clone(), AxumPath("c1".to_string()), Query(query(&[("limit", "4"), ("around", "m3")]))).await.unwrap();
        assert_eq!(ids(&around), vec!["m1".to_string(), "m2".to_string(), "m3".to_string(), "m4".to_string()]);
        assert_eq!(around["around_id"].as_str(), Some("m3"));
        assert_eq!(around["has_more"].as_bool(), Some(true));

        let missing_around = get_history(State(state.clone()), headers.clone(), AxumPath("c1".to_string()), Query(query(&[("around", "m_other")]))).await.unwrap_err();
        assert_eq!(missing_around.status, StatusCode::NOT_FOUND);
        assert_eq!(missing_around.code, "message_not_found");
        let unknown_char = get_history(State(state.clone()), headers.clone(), AxumPath("ghost".to_string()), Query(HashMap::new())).await.unwrap_err();
        assert_eq!(unknown_char.status, StatusCode::NOT_FOUND);
        let missing_theater = get_history(State(state.clone()), headers.clone(), AxumPath("c1".to_string()), Query(query(&[("session_id", "missing")]))).await.unwrap_err();
        assert_eq!(missing_theater.status, StatusCode::NOT_FOUND);
        assert_eq!(missing_theater.code, "theater_not_found");

        let Json(page) = get_messages(State(state.clone()), headers.clone(), AxumPath("c1".to_string()), Query(query(&[("limit", "2")]))).await.unwrap();
        assert_eq!(ids(&page), vec!["m4".to_string(), "m5".to_string()]);
        assert_eq!(page["next_cursor"].as_str(), Some("m4"));
        let Json(older) = get_messages(State(state.clone()), headers.clone(), AxumPath("c1".to_string()), Query(query(&[("limit", "2"), ("before", "m4")]))).await.unwrap();
        assert_eq!(ids(&older), vec!["m2".to_string(), "m3".to_string()]);
        assert_eq!(older["next_cursor"].as_str(), Some("m2"));
        let missing_before = get_messages(State(state.clone()), headers.clone(), AxumPath("c1".to_string()), Query(query(&[("before", "ghost")]))).await.unwrap_err();
        assert_eq!(missing_before.status, StatusCode::UNPROCESSABLE_ENTITY);

        {
            let conn = db.conn();
            insert_message(&conn, "m6", "ch1", "c1", "assistant", "进度 100%", "2026-01-01T00:00:06.000Z");
            insert_message(&conn, "m7", "ch2", "c2", "assistant", "别的角色 100%", "2026-01-01T00:00:07.000Z");
        }
        let Json(found) = search_messages(State(state.clone()), headers.clone(), AxumPath("c1".to_string()), Query(query(&[("q", "%"), ("limit", "10")]))).await.unwrap();
        assert_eq!(ids(&found), vec!["m6".to_string()]);
        assert_eq!(found["items"][0]["chat_kind"].as_str(), Some("normal"));
        assert_eq!(found["items"][0]["chat_id"].as_str(), Some("ch1"));
        assert_eq!(search_messages(State(state.clone()), headers.clone(), AxumPath("c1".to_string()), Query(query(&[("q", "")]))).await.unwrap_err().status, StatusCode::UNPROCESSABLE_ENTITY);
        let long_query = "字".repeat(101);
        assert_eq!(search_messages(State(state.clone()), headers.clone(), AxumPath("c1".to_string()), Query(query(&[("q", long_query.as_str())]))).await.unwrap_err().status, StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn history_around_locates_explicit_old_chat_and_stage_chat() {
        let db = TempDb::new();
        let state = db.state();
        let headers = auth_headers(&state);
        {
            let conn = db.conn();
            insert_char(&conn, "c1", "甲", "2026-01-01T00:00:00.000Z");
            insert_char(&conn, "c2", "乙", "2026-01-01T00:00:00.000Z");
            conn.execute(
                "INSERT INTO chats(id,character_id,title,kind,created_at,updated_at) VALUES('ch_old','c1','旧普通聊天','normal','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')",
                [],
            ).unwrap();
            conn.execute(
                "INSERT INTO chats(id,character_id,title,kind,created_at,updated_at) VALUES('ch_new','c1','当前普通聊天','normal','2026-01-02T00:00:00.000Z','2026-01-02T00:00:00.000Z')",
                [],
            ).unwrap();
            conn.execute(
                "INSERT INTO chats(id,character_id,title,kind,created_at,updated_at) VALUES('st_stage','c1','旧舞台','theater','2026-01-03T00:00:00.000Z','2026-01-03T00:00:00.000Z')",
                [],
            ).unwrap();
            conn.execute(
                "INSERT INTO chats(id,character_id,title,kind,created_at,updated_at) VALUES('ch_other','c2','乙的聊天','normal','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')",
                [],
            ).unwrap();
            conn.execute("UPDATE characters SET active_chat_id='ch_new' WHERE id='c1'", []).unwrap();
            insert_message(&conn, "m_new", "ch_new", "c1", "assistant", "搜索词当前会话", "2026-01-02T00:00:01.000Z");
            for i in 1..=3 {
                insert_message(
                    &conn,
                    &format!("m_old{i}"),
                    "ch_old",
                    "c1",
                    "assistant",
                    &format!("搜索词旧会话{i}"),
                    &format!("2026-01-01T00:00:0{i}.000Z"),
                );
            }
            insert_message(&conn, "m_stage", "st_stage", "c1", "assistant", "搜索词舞台", "2026-01-03T00:00:01.000Z");
            insert_message(&conn, "m_other", "ch_other", "c2", "assistant", "搜索词别人的会话", "2026-01-01T00:00:09.000Z");
        }
        let ids = |v: &Value| -> Vec<String> {
            v["items"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap().to_string()).collect()
        };
        let call_state = state.clone();
        let call_headers = headers.clone();
        let call = move |pairs: Vec<(&'static str, &'static str)>| {
            let state = call_state.clone();
            let headers = call_headers.clone();
            async move {
                get_history(State(state), headers, AxumPath("c1".to_string()), Query(query(&pairs))).await
            }
        };

        // 旧普通会话的消息不属于当前 active_chat：不指定 chat 时保持原有 404。
        let missing = call(vec![("around", "m_old2")]).await.unwrap_err();
        assert_eq!(missing.status, StatusCode::NOT_FOUND);
        assert_eq!(missing.code, "message_not_found");

        // 指定 chat_id（或别名 chat）可精确取到旧普通会话的 around 窗口。
        let Json(old) = call(vec![("limit", "4"), ("around", "m_old2"), ("chat_id", "ch_old")]).await.unwrap();
        assert_eq!(old["chat_id"].as_str(), Some("ch_old"));
        assert_eq!(old["around_id"].as_str(), Some("m_old2"));
        assert_eq!(ids(&old), vec!["m_old1".to_string(), "m_old2".to_string(), "m_old3".to_string()]);
        let Json(old_alias) = call(vec![("around", "m_old2"), ("chat", "ch_old")]).await.unwrap();
        assert_eq!(ids(&old_alias), vec!["m_old1".to_string(), "m_old2".to_string(), "m_old3".to_string()]);

        // 舞台场次既可用 session_id，也可用 chat_id 精确查找。
        let Json(stage_session) = call(vec![("around", "m_stage"), ("session_id", "st_stage")]).await.unwrap();
        assert_eq!(stage_session["chat_id"].as_str(), Some("st_stage"));
        assert_eq!(ids(&stage_session), vec!["m_stage".to_string()]);
        let Json(stage_chat) = call(vec![("around", "m_stage"), ("chat_id", "st_stage")]).await.unwrap();
        assert_eq!(stage_chat["chat_id"].as_str(), Some("st_stage"));
        assert_eq!(ids(&stage_chat), vec!["m_stage".to_string()]);

        // 在舞台/普通会话之间串查仍返回 404，且错误码保持 message_not_found。
        let stage_with_old_target = call(vec![("around", "m_old2"), ("session_id", "st_stage")]).await.unwrap_err();
        assert_eq!(stage_with_old_target.status, StatusCode::NOT_FOUND);
        assert_eq!(stage_with_old_target.code, "message_not_found");
        let normal_with_stage_target = call(vec![("around", "m_stage"), ("chat_id", "ch_new")]).await.unwrap_err();
        assert_eq!(normal_with_stage_target.status, StatusCode::NOT_FOUND);
        assert_eq!(normal_with_stage_target.code, "message_not_found");
        let missing_target = call(vec![("around", "ghost"), ("chat_id", "ch_old")]).await.unwrap_err();
        assert_eq!(missing_target.status, StatusCode::NOT_FOUND);
        assert_eq!(missing_target.code, "message_not_found");

        // 不存在的 chat、属于其他角色的 chat、以及普通会话误作 session_id 都有明确错误。
        let missing_chat = call(vec![("around", "m_old2"), ("chat_id", "ghost")]).await.unwrap_err();
        assert_eq!(missing_chat.status, StatusCode::NOT_FOUND);
        assert_eq!(missing_chat.code, "chat_not_found");
        let other_char_chat = call(vec![("around", "m_other"), ("chat_id", "ch_other")]).await.unwrap_err();
        assert_eq!(other_char_chat.status, StatusCode::NOT_FOUND);
        assert_eq!(other_char_chat.code, "chat_not_found");
        let normal_as_session = call(vec![("around", "m_old2"), ("session_id", "ch_old")]).await.unwrap_err();
        assert_eq!(normal_as_session.status, StatusCode::NOT_FOUND);
        assert_eq!(normal_as_session.code, "theater_not_found");
        let both_params = call(vec![("around", "m_old2"), ("session_id", "st_stage"), ("chat_id", "ch_old")]).await.unwrap_err();
        assert_eq!(both_params.status, StatusCode::UNPROCESSABLE_ENTITY);

        // 搜索接口返回 chat_id 与 chat_kind，供客户端区分舞台/普通聊天。
        let Json(global) = tools_api::global_search(
            State(state.clone()), headers.clone(), Query(query(&[("q", "搜索词"), ("kind", "message"), ("limit", "20")])),
        ).await.unwrap();
        let global_items = global["items"].as_array().unwrap();
        let find_item = |id: &str| global_items.iter().find(|v| v["id"].as_str() == Some(id)).cloned().unwrap();
        assert_eq!(find_item("m_old2")["chat_id"].as_str(), Some("ch_old"));
        assert_eq!(find_item("m_old2")["chat_kind"].as_str(), Some("normal"));
        assert_eq!(find_item("m_stage")["chat_kind"].as_str(), Some("theater"));
        assert_eq!(find_item("m_stage")["chat_id"].as_str(), Some("st_stage"));

        let Json(searched) = search_messages(
            State(state.clone()), headers.clone(), AxumPath("c1".to_string()), Query(query(&[("q", "搜索词"), ("limit", "20")])),
        ).await.unwrap();
        let search_items = searched["items"].as_array().unwrap();
        let search_item = |id: &str| search_items.iter().find(|v| v["id"].as_str() == Some(id)).cloned().unwrap();
        assert_eq!(search_item("m_old2")["chat_kind"].as_str(), Some("normal"));
        assert_eq!(search_item("m_old2")["chat_id"].as_str(), Some("ch_old"));
        assert_eq!(search_item("m_stage")["chat_kind"].as_str(), Some("theater"));
    }

    #[test]
    fn clean_message_content_strips_meta_and_inline_options_without_losing_existing_structured() {
        let raw = "她把伞递过来。\n[本条回复给出的选项：1. 接过伞；2. 道谢]\n<<<META{\"hook\":\"等你回应\"}META>>>";
        let (visible, structured) = clean_message_content(raw.to_string(), None);
        assert_eq!(visible, "她把伞递过来。");
        assert_eq!(structured.as_ref().and_then(|v| v.get("hook")).and_then(Value::as_str), Some("等你回应"));

        let (visible2, structured2) = clean_message_content("正文<<<META{\"hook\":\"覆盖\"}META>>>".to_string(), Some(json!({"scene":"雨夜"})));
        assert_eq!(visible2, "正文");
        assert_eq!(structured2.as_ref().and_then(|v| v.get("scene")).and_then(Value::as_str), Some("雨夜"));
        assert_eq!(structured2.as_ref().and_then(|v| v.get("hook")), None);

        let (visible3, structured3) = clean_message_content("只有正文\n[本条回复给出的选项：1. 甲；2. 乙]".to_string(), None);
        assert_eq!(visible3, "只有正文");
        assert!(structured3.is_none());
    }


    #[test]
    fn init_db_upgrades_old_database_preserves_data_and_filters_forgotten_memories() {
        let dir = std::env::temp_dir().join(format!("roleplay_old_db_upgrade_{}", random_hex(8)));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("old.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE characters(id TEXT PRIMARY KEY, name TEXT NOT NULL, seed_json TEXT NOT NULL DEFAULT '{}', created_at TEXT NOT NULL, updated_at TEXT NOT NULL);
                 CREATE TABLE memories(id TEXT PRIMARY KEY, character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE RESTRICT, type TEXT NOT NULL CHECK (type IN ('self','cognition','experience','resonance')), content TEXT NOT NULL, keywords TEXT NOT NULL DEFAULT '[]', aliases TEXT NOT NULL DEFAULT '[]', evidence TEXT NOT NULL DEFAULT '', confidence REAL NOT NULL DEFAULT 0.5, status TEXT NOT NULL DEFAULT 'inferred', importance REAL NOT NULL DEFAULT 0.5, source_turns TEXT NOT NULL DEFAULT '[]', supersedes TEXT, conflict TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, last_used_at TEXT, archived_at TEXT, strength REAL NOT NULL DEFAULT 1.0, perspective TEXT NOT NULL DEFAULT 'fact', decay_story REAL NOT NULL DEFAULT 0, decay_active REAL NOT NULL DEFAULT 0);
                 CREATE VIEW v_memories_active AS SELECT * FROM memories WHERE status <> 'deprecated' AND archived_at IS NULL;
                 CREATE VIEW v_memories_retrievable AS SELECT * FROM memories WHERE status <> 'deprecated';
                 INSERT INTO characters(id,name,created_at,updated_at) VALUES('c-old','旧角色','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z');
                 INSERT INTO memories(id,character_id,type,content,status,confidence,importance,created_at,updated_at) VALUES('m-old','c-old','cognition','旧库保留的记忆','inferred',0.7,0.6,'2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z');
                 PRAGMA user_version = 0;",
            ).unwrap();
        }
        init_db(&path).unwrap();
        let conn = open_conn(&path).unwrap();
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(version, SCHEMA_VERSION, "旧库升级后 user_version 应推进到当前版本");
        let (content, kind, forgotten): (String, String, Option<String>) = conn.query_row(
            "SELECT content, kind, forgotten_at FROM memories WHERE id='m-old'", [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).unwrap();
        assert_eq!(content, "旧库保留的记忆", "升级不得破坏旧数据");
        assert_eq!(kind, "memory", "旧记忆默认 kind=memory");
        assert_eq!(forgotten, None, "旧记忆默认未遗忘");
        let active: i64 = conn.query_row("SELECT COUNT(*) FROM v_memories_active WHERE id='m-old'", [], |r| r.get(0)).unwrap();
        assert_eq!(active, 1);
        conn.execute("UPDATE memories SET forgotten_at='2026-02-01T00:00:00.000Z' WHERE id='m-old'", []).unwrap();
        let active: i64 = conn.query_row("SELECT COUNT(*) FROM v_memories_active WHERE id='m-old'", [], |r| r.get(0)).unwrap();
        assert_eq!(active, 0, "升级后的视图必须排除已遗忘记忆");
        let retrievable: i64 = conn.query_row("SELECT COUNT(*) FROM v_memories_retrievable WHERE id='m-old'", [], |r| r.get(0)).unwrap();
        assert_eq!(retrievable, 0);
        let total: i64 = conn.query_row("SELECT COUNT(*) FROM memories WHERE id='m-old'", [], |r| r.get(0)).unwrap();
        assert_eq!(total, 1, "遗忘只是标记，不物理删除");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn c9_reminder_is_injected_then_forgotten_and_restored_with_history() {
        let db = TempDb::new();
        db.conn().execute("INSERT INTO characters(id,name,seed_json,age) VALUES('c1','测试角色','{}',25)", []).unwrap();
        let st = db.state();
        let h = auth_headers(&st);
        let Json(created) = crate::data_api::create_reminder(
            State(st.clone()), h.clone(), AxumPath("c1".to_string()),
            Json(json!({"content": "明天下午三点要去看牙医"})),
        ).await.unwrap();
        assert_eq!(created["kind"].as_str(), Some("reminder"));
        assert_eq!(created["forgotten"].as_bool(), Some(false));
        let rid = created["id"].as_str().unwrap().to_string();
        let Json(list) = crate::data_api::list_reminders(
            State(st.clone()), h.clone(), AxumPath("c1".to_string()), Query(HashMap::new()),
        ).await.unwrap();
        assert_eq!(list["items"].as_array().unwrap().len(), 1);
        let system_contains = |state: &AppState, needle: &str| {
            let conn = open_conn(&state.db_path).unwrap();
            let msgs = crate::prompt::build_messages(&conn, "c1", None, "你好", &[], "chat", false, "off", Some(8000), Some(500), &[]).unwrap();
            msgs.iter().filter_map(|m| m["content"].as_str()).collect::<Vec<_>>().join("\n").contains(needle)
        };
        assert!(system_contains(&st, "明天下午三点要去看牙医"), "提醒应进入后续对话提示词");
        let Json(forgotten) = crate::data_api::forget_memory(
            State(st.clone()), h.clone(), AxumPath(rid.clone()),
        ).await.unwrap();
        assert_eq!(forgotten["memory"]["forgotten"].as_bool(), Some(true));
        assert!(!system_contains(&st, "明天下午三点要去看牙医"), "遗忘后不再注入提示词");
        let Json(list_all) = crate::data_api::list_reminders(
            State(st.clone()), h.clone(), AxumPath("c1".to_string()), Query(HashMap::new()),
        ).await.unwrap();
        assert_eq!(list_all["items"][0]["id"].as_str(), Some(rid.as_str()), "已遗忘提醒仍在列表可见、可恢复");
        assert_eq!(list_all["items"][0]["forgotten"].as_bool(), Some(true));
        let Json(versions) = crate::story_api::list_memory_versions(
            State(st.clone()), h.clone(), AxumPath(rid.clone()),
        ).await.unwrap();
        assert!(versions["items"].as_array().unwrap().len() >= 2, "遗忘不得删除历史版本");
        let Json(restored) = crate::data_api::restore_memory(
            State(st.clone()), h.clone(), AxumPath(rid.clone()),
        ).await.unwrap();
        assert_eq!(restored["memory"]["forgotten"].as_bool(), Some(false));
        assert!(system_contains(&st, "明天下午三点要去看牙医"), "恢复后重新进入提示词");
        let stored: i64 = db.conn().query_row("SELECT COUNT(*) FROM memories WHERE id=?", params![rid], |r| r.get(0)).unwrap();
        assert_eq!(stored, 1, "提醒数据始终保留");
    }

    #[tokio::test]
    async fn c9_forget_memory_keeps_record_and_versions_and_restore_brings_it_back() {
        let db = TempDb::new();
        db.conn().execute("INSERT INTO characters(id,name,seed_json,age) VALUES('c1','测试角色','{}',25)", []).unwrap();
        let st = db.state();
        let h = auth_headers(&st);
        let Json(mem) = crate::data_api::create_memory(
            State(st.clone()), h.clone(), AxumPath("c1".to_string()),
            Json(json!({"type": "cognition", "content": "普通记忆会被忘记", "keywords": ["普通", "记忆"]})),
        ).await.unwrap();
        let mid = mem["id"].as_str().unwrap().to_string();
        let Json(f) = crate::data_api::forget_memory(State(st.clone()), h.clone(), AxumPath(mid.clone())).await.unwrap();
        assert_eq!(f["memory"]["forgotten"].as_bool(), Some(true));
        assert_eq!(f["memory"]["status"].as_str(), Some("inferred"), "遗忘不改原状态");
        let (count, status, forgotten): (i64, String, Option<String>) = db.conn().query_row(
            "SELECT COUNT(*), status, forgotten_at FROM memories WHERE id=?", params![mid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).unwrap();
        assert_eq!(count, 1, "不物理删除");
        assert_eq!(status, "inferred");
        assert!(forgotten.is_some());
        let active: i64 = db.conn().query_row("SELECT COUNT(*) FROM v_memories_active WHERE id=?", params![mid], |r| r.get(0)).unwrap();
        assert_eq!(active, 0, "已遗忘记忆不参与挑选");
        let versions: i64 = db.conn().query_row("SELECT COUNT(*) FROM memory_versions WHERE memory_id=?", params![mid], |r| r.get(0)).unwrap();
        assert_eq!(versions, 2, "创建 + 遗忘各留一版历史记录");
        let Json(detail) = crate::data_api::get_memory(State(st.clone()), h.clone(), AxumPath(mid.clone()), Query(HashMap::new())).await.unwrap();
        assert_eq!(detail["forgotten"].as_bool(), Some(true), "详情仍可见并可恢复");
        let Json(r) = crate::data_api::restore_memory(State(st.clone()), h.clone(), AxumPath(mid.clone())).await.unwrap();
        assert_eq!(r["memory"]["forgotten"].as_bool(), Some(false));
        let active: i64 = db.conn().query_row("SELECT COUNT(*) FROM v_memories_active WHERE id=?", params![mid], |r| r.get(0)).unwrap();
        assert_eq!(active, 1);
        let versions: i64 = db.conn().query_row("SELECT COUNT(*) FROM memory_versions WHERE memory_id=?", params![mid], |r| r.get(0)).unwrap();
        assert_eq!(versions, 3);
    }


    #[tokio::test]
    async fn edit_memory_preserves_reminder_kind_and_forgotten_state() {
        let db = TempDb::new();
        db.conn().execute("INSERT INTO characters(id,name,seed_json,age) VALUES('c1','测试角色','{}',25)", []).unwrap();
        let st = db.state();
        let h = auth_headers(&st);
        let Json(rem) = crate::data_api::create_reminder(
            State(st.clone()), h.clone(), AxumPath("c1".to_string()), Json(json!({"content": "原始提醒"})),
        ).await.unwrap();
        let rid = rem["id"].as_str().unwrap().to_string();
        let Json(edited) = crate::story_api::edit_memory(
            State(st.clone()), h.clone(), AxumPath(rid.clone()),
            Json(json!({"content": "编辑后的提醒", "source_turns": ["t1", "t2"], "confidence": 0.9})),
        ).await.unwrap();
        assert_eq!(edited["memory"]["kind"].as_str(), Some("reminder"), "编辑提醒后仍必须是 reminder");
        let eid = edited["memory"]["id"].as_str().unwrap().to_string();
        let Json(_) = crate::data_api::forget_memory(State(st.clone()), h.clone(), AxumPath(eid.clone())).await.unwrap();
        let Json(edited_again) = crate::story_api::edit_memory(
            State(st.clone()), h.clone(), AxumPath(eid.clone()), Json(json!({"content": "遗忘后再编辑的提醒"})),
        ).await.unwrap();
        assert_eq!(edited_again["memory"]["kind"].as_str(), Some("reminder"));
        assert_eq!(edited_again["memory"]["forgotten"].as_bool(), Some(true), "编辑已遗忘记忆不得取消遗忘");
        assert!(edited_again["memory"]["forgotten_at"].as_str().is_some());
        let pending = edited_again["memory"]["id"].as_str().unwrap().to_string();
        let (kind, forgotten): (String, Option<String>) = db.conn().query_row(
            "SELECT kind, forgotten_at FROM memories WHERE id=?", params![pending],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(kind, "reminder");
        assert!(forgotten.is_some());
        let Json(list) = crate::data_api::list_reminders(
            State(st.clone()), h.clone(), AxumPath("c1".to_string()), Query(HashMap::new()),
        ).await.unwrap();
        let ids: Vec<&str> = list["items"].as_array().unwrap().iter().filter_map(|it| it["id"].as_str()).collect();
        assert!(ids.contains(&pending.as_str()), "编辑后的新提醒应在列表中");
        assert!(!ids.contains(&rid.as_str()), "被编辑替换的 deprecated 旧提醒不得出现在提醒列表");
        assert!(!ids.contains(&eid.as_str()), "再次编辑替换的 deprecated 旧提醒不得出现在提醒列表");
    }

    #[tokio::test]
    async fn rollback_memory_restores_kind_and_does_not_clear_forgotten() {
        let db = TempDb::new();
        db.conn().execute("INSERT INTO characters(id,name,seed_json,age) VALUES('c1','测试角色','{}',25)", []).unwrap();
        let st = db.state();
        let h = auth_headers(&st);
        let Json(rem) = crate::data_api::create_reminder(
            State(st.clone()), h.clone(), AxumPath("c1".to_string()), Json(json!({"content": "回滚前的提醒"})),
        ).await.unwrap();
        let rid = rem["id"].as_str().unwrap().to_string();
        // 编辑后得到可回滚的快照（2 个不同来源轮次，非 locked），kind 保持 reminder。
        let Json(edited) = crate::story_api::edit_memory(
            State(st.clone()), h.clone(), AxumPath(rid.clone()),
            Json(json!({"content": "回滚前的提醒（带证据）", "source_turns": ["t1", "t2"], "confidence": 0.9})),
        ).await.unwrap();
        let eid = edited["memory"]["id"].as_str().unwrap().to_string();
        // 先遗忘，再回滚到遗忘之前的版本 1：结果仍必须保持遗忘，不能借回滚解除遗忘。
        let Json(_) = crate::data_api::forget_memory(State(st.clone()), h.clone(), AxumPath(eid.clone())).await.unwrap();
        let Json(rolled) = crate::story_api::rollback_memory(
            State(st.clone()), h.clone(), AxumPath(eid.clone()), Json(json!({"version": 1})),
        ).await.unwrap();
        assert_eq!(rolled["memory"]["kind"].as_str(), Some("reminder"), "回滚从快照恢复 kind=reminder");
        assert_eq!(rolled["memory"]["forgotten"].as_bool(), Some(true), "回滚不得悄悄让遗忘失效");
        assert!(rolled["memory"]["forgotten_at"].as_str().is_some());
        let nid = rolled["memory"]["id"].as_str().unwrap().to_string();
        let (kind, forgotten): (String, Option<String>) = db.conn().query_row(
            "SELECT kind, forgotten_at FROM memories WHERE id=?", params![nid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(kind, "reminder");
        assert!(forgotten.is_some());
        // 回滚创建的新记录仍作为提醒保留在提醒列表中（可见，可恢复）；被替换的 deprecated 旧记录不返回。
        let Json(list) = crate::data_api::list_reminders(
            State(st.clone()), h.clone(), AxumPath("c1".to_string()), Query(HashMap::new()),
        ).await.unwrap();
        let ids: Vec<&str> = list["items"].as_array().unwrap().iter().filter_map(|it| it["id"].as_str()).collect();
        assert!(ids.contains(&nid.as_str()), "回滚后的新提醒应在列表中");
        assert!(!ids.contains(&eid.as_str()), "回滚替换掉的 deprecated 提醒不得出现在列表");
        assert!(!ids.contains(&rid.as_str()), "首次编辑已 deprecated 的旧提醒不得出现在列表");
    }

    #[test]
    fn init_db_is_idempotent_and_preserves_data_and_version() {
        let db = TempDb::new();
        db.conn().execute("INSERT INTO characters(id,name,seed_json,age) VALUES('c1','幂等角色','{}',25)", []).unwrap();
        db.conn().execute("INSERT INTO memories(id,character_id,type,content,keywords,aliases,evidence,confidence,status,importance,source_turns,created_at,updated_at,perspective) VALUES('m1','c1','cognition','幂等记忆','[\"幂等\",\"测试\"]','[]','',0.7,'inferred',0.5,'[]','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z','fact')", []).unwrap();
        init_db(&db.path).unwrap();
        init_db(&db.path).unwrap();
        let conn = db.conn();
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        let (name, content): (String, String) = conn.query_row(
            "SELECT c.name, m.content FROM characters c JOIN memories m ON m.character_id=c.id WHERE c.id='c1' AND m.id='m1'", [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(name, "幂等角色");
        assert_eq!(content, "幂等记忆");
        let view_count: i64 = conn.query_row("SELECT COUNT(*) FROM v_memories_active WHERE id='m1'", [], |r| r.get(0)).unwrap();
        assert_eq!(view_count, 1);
    }

    #[test]
    fn init_db_demotes_duplicate_short_recaps_and_keeps_latest() {
        let dir = std::env::temp_dir().join(format!("roleplay_dup_short_recap_{}", random_hex(8)));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("dup.db");
        init_db(&path).unwrap();
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "DROP INDEX idx_theater_recaps_short_chat_unique;
                 INSERT INTO characters(id,name,seed_json,created_at,updated_at) VALUES('c1','角色','{}','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z');
                 INSERT INTO chats(id,character_id,title,kind,created_at,updated_at) VALUES('th1','c1','小剧场','theater','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z');
                 INSERT INTO theater_recaps(id,character_id,chat_id,content,ended_at,created_at,recap_kind) VALUES('r-old1','c1','th1','旧短回顾1','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z','short');
                 INSERT INTO theater_recaps(id,character_id,chat_id,content,ended_at,created_at,recap_kind) VALUES('r-old2','c1','th1','旧短回顾2','2026-01-02T00:00:00.000Z','2026-01-02T00:00:00.000Z','short');
                 INSERT INTO theater_recaps(id,character_id,chat_id,content,ended_at,created_at,recap_kind) VALUES('r-latest','c1','th1','最新短回顾','2026-01-03T00:00:00.000Z','2026-01-03T00:00:00.000Z','short');
                 INSERT INTO theater_recaps(id,character_id,chat_id,content,ended_at,created_at,recap_kind) VALUES('r-legacy','c1','th1','旧长回顾保留','2026-01-01T12:00:00.000Z','2026-01-01T12:00:00.000Z','');",
            ).unwrap();
        }
        init_db(&path).expect("旧库存在重复 short 时 init_db 必须成功（先降级旧记录再建唯一索引）");
        let conn = Connection::open(&path).unwrap();
        let shorts: i64 = conn.query_row("SELECT COUNT(*) FROM theater_recaps WHERE chat_id='th1' AND recap_kind='short'", [], |r| r.get(0)).unwrap();
        assert_eq!(shorts, 1, "每个 chat 只保留一条 short");
        let latest: String = conn.query_row("SELECT content FROM theater_recaps WHERE chat_id='th1' AND recap_kind='short'", [], |r| r.get(0)).unwrap();
        assert_eq!(latest, "最新短回顾", "保留 ended_at/created_at/id 排序最新的 short");
        let total: i64 = conn.query_row("SELECT COUNT(*) FROM theater_recaps WHERE chat_id='th1'", [], |r| r.get(0)).unwrap();
        assert_eq!(total, 4, "所有回顾行保留，仅降级 recap_kind，不删除历史");
        let demoted: i64 = conn.query_row("SELECT COUNT(*) FROM theater_recaps WHERE chat_id='th1' AND recap_kind=''", [], |r| r.get(0)).unwrap();
        assert_eq!(demoted, 3, "两条重复 short 降级为 legacy，原长回顾保持 legacy");
        let old_content: String = conn.query_row("SELECT content FROM theater_recaps WHERE id='r-old1'", [], |r| r.get(0)).unwrap();
        assert_eq!(old_content, "旧短回顾1", "降级保留原文");
        let legacy_keep: String = conn.query_row("SELECT content FROM theater_recaps WHERE id='r-legacy'", [], |r| r.get(0)).unwrap();
        assert_eq!(legacy_keep, "旧长回顾保留");
        let idx: i64 = conn.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='idx_theater_recaps_short_chat_unique'", [], |r| r.get(0)).unwrap();
        assert_eq!(idx, 1, "清理后唯一索引成功创建");
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }


    #[test]
    fn init_db_renames_legacy_intimate_theater_title_prefix_idempotently() {
        let dir = std::env::temp_dir().join(format!("roleplay_legacy_title_{}", random_hex(8)));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("title.db");
        init_db(&path).unwrap();
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute("INSERT INTO characters(id,name,seed_json,created_at,updated_at) VALUES('c1','角色','{}','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')", []).unwrap();
            conn.execute("INSERT INTO chats(id,character_id,title,kind,created_at,updated_at) VALUES('t1','c1','亲密剧场 · 驯服','theater','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')", []).unwrap();
            conn.execute("INSERT INTO chats(id,character_id,title,kind,created_at,updated_at) VALUES('t2','c1','亲密剧场 · 默契','theater','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')", []).unwrap();
            conn.execute("INSERT INTO chats(id,character_id,title,kind,created_at,updated_at) VALUES('t3','c1','亲密剧场','theater','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')", []).unwrap();
            conn.execute("INSERT INTO chats(id,character_id,title,kind,created_at,updated_at) VALUES('t4','c1','普通聊天','normal','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')", []).unwrap();
            conn.execute("INSERT INTO chats(id,character_id,title,kind,created_at,updated_at) VALUES('t5','c1','我的亲密剧场日记','normal','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')", []).unwrap();
            conn.execute("INSERT INTO chats(id,character_id,title,kind,created_at,updated_at) VALUES('t6','c1','亲密剧场日记','normal','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')", []).unwrap();
            conn.execute("INSERT INTO chats(id,character_id,title,kind,created_at,updated_at) VALUES('t7','c1','亲密剧场','normal','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')", []).unwrap();
            conn.execute("INSERT INTO chats(id,character_id,title,kind,created_at,updated_at) VALUES('t8','c1','亲密剧场 · 普通笔记','normal','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')", []).unwrap();
        }
        init_db(&path).unwrap();
        init_db(&path).unwrap();
        let conn = Connection::open(&path).unwrap();
        let title = |id: &str| -> String { conn.query_row("SELECT title FROM chats WHERE id=?", rusqlite::params![id], |r| r.get(0)).unwrap() };
        assert_eq!(title("t1"), "小剧场 · 驯服");
        assert_eq!(title("t2"), "小剧场 · 默契");
        assert_eq!(title("t3"), "小剧场");
        assert_eq!(title("t4"), "普通聊天", "其它标题保持原样");
        assert_eq!(title("t5"), "我的亲密剧场日记", "非前缀出现的词不替换");
        assert_eq!(title("t6"), "亲密剧场日记", "normal 聊天以亲密剧场开头的标题不得改写");
        assert_eq!(title("t7"), "亲密剧场", "normal 聊天的亲密剧场标题不得改写");
        assert_eq!(title("t8"), "亲密剧场 · 普通笔记", "normal 聊天的亲密剧场前缀标题不得改写");
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

}
