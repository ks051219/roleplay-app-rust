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

#[tokio::main]
async fn main() {
    let cfg = match Config::from_env() {
        Ok(v) => v,
        Err(error) => {
            eprintln!("config error: {error}");
            std::process::exit(2);
        }
    };
    let db_path = PathBuf::from(env::var("DB_PATH").unwrap_or_else(|_| "data/app.db".to_string()));
    if let Err(error) = init_db(&db_path) {
        eprintln!("db init error: {error}");
        std::process::exit(2);
    }
    let host = env::var("HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let port: u16 = env::var("PORT").ok().and_then(|v| v.parse().ok()).unwrap_or(18787);
    let addr: SocketAddr = format!("{host}:{port}").parse().expect("valid bind address");
    let state = AppState { db_path, cfg: Arc::new(cfg) };
    if let Ok(conn) = open_conn(&state.db_path) {
        let cutoff = (chrono::Utc::now() - chrono::Duration::seconds(120)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let _ = conn.execute("UPDATE turns SET status='failed', error_code='stale_streaming', completed_at=? WHERE status='streaming' AND created_at < ?", params![chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true), cutoff]);
    }
    extraction::spawn_worker(state.db_path.clone());
    story_api::spawn_diary_worker(state.db_path.clone());
    workers::spawn_workers(state.db_path.clone());
    {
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
    }
    let listener = tokio::net::TcpListener::bind(addr).await.expect("bind");
    println!("rust roleplay server listening on http://{addr}");
    if let Ok(nonce) = std::env::var("READY_NONCE") {
        if !nonce.is_empty() {
            println!("READY {nonce}");
            let _ = std::io::Write::flush(&mut std::io::stdout());
        }
    }
    axum::serve(listener, app(state)).await.expect("serve");
}
