//! Roleplay server — Rust port, phase 1.
//!
//! Scope: health, login, character list/detail, chat history, message paging,
//! and message search. It intentionally keeps the same HTTP shapes and token
//! format as the current Python server so the existing Android client can be
//! tested against it.

mod chat;
mod prompt;
mod adult_gate;
mod theater_api;
mod state_api;
mod compat;
mod data_api;
mod story_api;
mod growth_api;
mod growth_checkup;
mod extraction;
mod jobs_api;
mod providers;
mod proactive;
mod extras;
mod messages_api;
mod character_api;
mod group_api;
mod tools_api;
mod workers;
mod life_api;
mod relations_api;

mod server_core;
pub(crate) use server_core::*;

use std::collections::HashMap;
use std::env;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::{Body, Bytes};
use axum::extract::{Path as AxumPath, Query, State};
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

use std::sync::atomic::{AtomicBool, Ordering};

static EMBEDDED_STARTED: AtomicBool = AtomicBool::new(false);

fn run_embedded_server(root: String, port: u16, password: String) -> Result<(), String> {
    let root_path = PathBuf::from(&root);
    let data_dir = root_path.join("data");
    let config_dir = root_path.join("config");
    std::fs::create_dir_all(&data_dir).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&config_dir).map_err(|e| e.to_string())?;
    std::env::set_var("AUTH_USERNAME", "admin");
    std::env::set_var("AUTH_PASSWORD", &password);
    std::env::set_var("DB_PATH", data_dir.join("app.db").to_string_lossy().to_string());
    std::env::set_var("PROVIDERS_CONFIG", config_dir.join("providers.json").to_string_lossy().to_string());
    std::env::set_var("PROVIDER_KEYS_FILE", data_dir.join("provider_keys.json").to_string_lossy().to_string());
    std::env::set_var("RETRIEVAL_STOPWORDS", config_dir.join("retrieval_stopwords.json").to_string_lossy().to_string());
    std::env::set_var("EXTRACT_STOPWORDS", config_dir.join("extract_stopwords.json").to_string_lossy().to_string());
    std::env::set_var("PERSONA_SYNONYMS", config_dir.join("persona_synonyms.json").to_string_lossy().to_string());
    // F6：模式提示词配置文件（F6）；Android 侧需把 assets/config/prompt_modes.json 复制到 embedded/config/。
    std::env::set_var("PROMPT_MODES_CONFIG", config_dir.join("prompt_modes.json").to_string_lossy().to_string());
    std::env::set_var("HOST", "127.0.0.1");
    std::env::set_var("PORT", port.to_string());

    let cfg = Config::from_env()?;
    let db_path = PathBuf::from(std::env::var("DB_PATH").unwrap());
    init_db(&db_path)?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async move {
        let addr: SocketAddr = format!("127.0.0.1:{port}").parse().map_err(|e: std::net::AddrParseError| e.to_string())?;
        let state = AppState { db_path, cfg: Arc::new(cfg) };
        if let Ok(conn) = open_conn(&state.db_path) {
            let cutoff = (chrono::Utc::now() - chrono::Duration::seconds(120)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            let _ = conn.execute("UPDATE turns SET status='failed', error_code='stale_streaming', completed_at=? WHERE status='streaming' AND created_at < ?", params![chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true), cutoff]);
        }
        extraction::spawn_worker(state.db_path.clone());
        story_api::spawn_diary_worker(state.db_path.clone());
        workers::spawn_workers(state.db_path.clone());
        let path = state.db_path.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                if let Ok(conn) = open_conn(&path) {
                    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                    let cutoff = (chrono::Utc::now() - chrono::Duration::seconds(120)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                    let _ = conn.execute("UPDATE turns SET status='failed', error_code='stale_streaming', completed_at=? WHERE status='streaming' AND created_at < ?", params![now, cutoff]);
                }
            }
        });
        let listener = tokio::net::TcpListener::bind(addr).await.map_err(|e| e.to_string())?;
        axum::serve(listener, app(state)).await.map_err(|e| e.to_string())
    })
}

pub fn start_embedded_server(port: u16, root: String, password: String) -> Result<(), String> {
    if EMBEDDED_STARTED.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    std::thread::spawn(move || {
        if let Err(error) = run_embedded_server(root, port, password) {
            eprintln!("embedded server error: {error}");
            // 启动失败时复位标志，允许同一进程内再次调用 nativeStart 重试。
            EMBEDDED_STARTED.store(false, Ordering::SeqCst);
        }
    });
    Ok(())
}

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_com_dragon_roleplay_core_LocalServer_nativeStart(
    mut env: jni::JNIEnv,
    _this: jni::objects::JObject,
    port: jni::sys::jint,
    root_dir: jni::objects::JString,
    password: jni::objects::JString,
) -> jni::sys::jint {
    let root: String = match env.get_string(&root_dir) {
        Ok(value) => value.into(),
        Err(_) => return -1,
    };
    let password: String = match env.get_string(&password) {
        Ok(value) => value.into(),
        Err(_) => return -2,
    };
    if port <= 0 || port > 65535 {
        return -3;
    }
    match start_embedded_server(port as u16, root, password) {
        Ok(()) => 0,
        Err(_) => -4,
    }
}

#[cfg(test)]
mod entry_tests {
    use super::*;

    #[test]
    fn lib_entry_re_exports_shared_core_for_embedded_server() {
        let dir = std::env::temp_dir().join(format!("roleplay_lib_entry_test_{}", random_hex(8)));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("entry.db");
        init_db(&path).unwrap();
        assert_eq!(SCHEMA_VERSION, 1, "共享核心的数据库版本通过 lib 入口可见");
        let _conn = open_conn(&path).unwrap();
        let state = AppState {
            db_path: path.clone(),
            cfg: Arc::new(Config {
                auth_username: "admin".to_string(),
                auth_password: "testpass".to_string(),
                auth_token_secret: "test-secret".to_string(),
                token_ttl_hours: 24.0,
            }),
        };
        let _router = app(state);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
