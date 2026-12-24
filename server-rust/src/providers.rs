//! Provider configuration and key management API (file-backed, no key echo).

use super::*;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use std::collections::HashMap;
use std::env;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;
use std::os::unix::fs::PermissionsExt;
use reqwest::Url;
use serde_json::{json, Map, Value};

fn config_path() -> PathBuf {
    PathBuf::from(env::var("PROVIDERS_CONFIG").unwrap_or_else(|_| "config/providers.json".to_string()))
}
fn keys_path() -> PathBuf {
    PathBuf::from(env::var("PROVIDER_KEYS_FILE").unwrap_or_else(|_| "data/provider_keys.json".to_string()))
}
pub(crate) fn allow_private() -> bool {
    env::var("UPSTREAM_ALLOW_PRIVATE").ok().map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1"|"true"|"yes"|"on")).unwrap_or(false)
}
fn key_allowed(name: &str) -> bool {
    if name == "MAIN_API_KEY" || name == "EXTRACTOR_API_KEY" { return true; }
    env::var("PROVIDER_KEY_ENVS").ok().map(|v| v.split(',').any(|x| x.trim() == name)).unwrap_or(false)
}
pub(crate) fn validate_base_url(raw: &str) -> Result<String, ApiError> {
    validate_base_url_with(raw, allow_private())
}

fn upstream_url_not_allowed() -> ApiError {
    ApiError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "upstream_url_not_allowed",
        "base_url must use https/public address (set UPSTREAM_ALLOW_PRIVATE=true for local relays)",
    )
}

fn ipv4_mapped_from_ipv6(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    let s = ip.segments();
    if s[0] == 0 && s[1] == 0 && s[2] == 0 && s[3] == 0 && s[4] == 0 && s[5] == 0xffff {
        return Some(Ipv4Addr::new(
            (s[6] >> 8) as u8, (s[6] & 0xff) as u8,
            (s[7] >> 8) as u8, (s[7] & 0xff) as u8,
        ));
    }
    None
}

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    if a == 0 || a == 10 || a == 127 || a >= 224 { return false; }
    if a == 100 && (b & 0xc0) == 64 { return false; } // 100.64.0.0/10 CGNAT
    if a == 169 && b == 254 { return false; } // 169.254.0.0/16 link-local
    if a == 172 && (16..=31).contains(&b) { return false; } // 172.16.0.0/12 private
    if a == 192 && b == 168 { return false; } // 192.168.0.0/16 private
    if a == 192 && b == 0 && (c == 0 || c == 2) { return false; } // 192.0.0.0/24 + 192.0.2.0/24
    if a == 192 && b == 88 && c == 99 { return false; } // deprecated 6to4 relay
    if a == 198 && (b == 18 || b == 19) { return false; } // benchmarking
    if a == 198 && b == 51 && c == 100 { return false; } // documentation
    if a == 203 && b == 0 && c == 113 { return false; } // documentation
    true
}

fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(mapped) = ipv4_mapped_from_ipv6(ip) {
        return is_public_ipv4(mapped);
    }
    let s = ip.segments();
    // 仅接受 2000::/3 全球单播；其余（::、::1、fc00::/7、fe80::/10、ff00::/8 等）一律拒绝。
    if (s[0] & 0xe000) != 0x2000 { return false; }
    if s[0] == 0x2001 && s[1] == 0x0000 { return false; } // Teredo 2001::/32
    if s[0] == 0x2002 { return false; } // 6to4 2002::/16
    if s[0] == 0x2001
        && (s[1] == 0x0db8 || (s[1] & 0xfff0) == 0x0010 || (s[1] & 0xfff0) == 0x0020 || s[1] == 0x0002)
    {
        return false; // documentation / ORCHID / benchmarking 等保留段
    }
    if s[0] == 0x3fff && (s[1] & 0xf000) == 0 { return false; } // 3fff::/20 documentation
    true
}

/// 纯公共地址判定：私网、回环、链路本地、未指定、多播、CGNAT、文档/保留段及 IPv4-mapped 均正确处理。
pub(crate) fn is_public_upstream_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

/// 仅 DNS 解析结果可使用代理/TUN 的 fake-IP 段 198.18.0.0/15；直填 IP 字面量仍走严格公共地址判定。
fn is_fake_proxy_ipv4(ip: Ipv4Addr) -> bool {
    let a = ip.octets();
    a[0] == 198 && (a[1] == 18 || a[1] == 19)
}

fn dns_resolved_addr_allowed(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4) || is_fake_proxy_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

/// DNS 多地址必须全部为公共地址或 fake-IP，并固定首个通过校验的地址；任一其它私网/保留地址即整体拒绝。
fn resolved_addr_to_pin(addrs: &[SocketAddr]) -> Option<SocketAddr> {
    if addrs.is_empty() || addrs.iter().any(|addr| !dns_resolved_addr_allowed(addr.ip())) {
        return None;
    }
    addrs.first().copied()
}

/// 纯校验版本：测试可直接传入 allow_private，避免改全局环境变量。
pub(crate) fn validate_base_url_with(raw: &str, allow_private: bool) -> Result<String, ApiError> {
    let value = raw.trim().trim_end_matches('/');
    let mut url = Url::parse(value).map_err(|_| ApiError::validation("invalid base_url"))?;
    let scheme = url.scheme();
    if !matches!(scheme, "http" | "https") {
        return Err(ApiError::validation("base_url must start with http:// or https://"));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(ApiError::validation("invalid base_url"));
    }
    let authority = value.split_once("://").map(|(_, rest)| rest.split('/').next().unwrap_or("")).unwrap_or("");
    if authority.contains('@') || !url.username().is_empty() || url.password().is_some() {
        return Err(ApiError::validation("invalid base_url"));
    }
    let host = url.host_str().ok_or_else(|| ApiError::validation("invalid base_url"))?;
    let host_trim = host.strip_prefix('[').and_then(|s| s.strip_suffix(']')).unwrap_or(host);
    // 域名尾点会让请求 URL host 与 DNS 固定键不一致，统一在此拒绝（任何 allow_private 模式）。
    if host_trim.parse::<IpAddr>().is_err() && host_trim.ends_with('.') {
        return Err(ApiError::validation("invalid base_url"));
    }
    if !allow_private {
        if scheme != "https" { return Err(upstream_url_not_allowed()); }
        if let Ok(ip) = host_trim.parse::<IpAddr>() {
            if !is_public_upstream_ip(ip) { return Err(upstream_url_not_allowed()); }
        } else {
            let domain = host_trim.to_ascii_lowercase();
            if domain == "localhost" || domain.ends_with(".localhost") {
                return Err(upstream_url_not_allowed());
            }
        }
    }
    let mut out = value.to_string();
    if url.path() == "/" { out.push_str("/v1"); }
    Ok(out)
}

/// 请求前异步构建上游客户端：同步策略校验 + 公共域名 DNS 全部结果为公共地址并固定首个地址，禁用重定向。
pub(crate) async fn build_upstream_client(
    base_url: &str,
    allow_private: bool,
    timeout: Duration,
) -> Result<reqwest::Client, ApiError> {
    let normalized = validate_base_url_with(base_url, allow_private)?;
    let url = Url::parse(&normalized).map_err(|_| ApiError::validation("invalid base_url"))?;
    let host = url.host_str().ok_or_else(|| ApiError::validation("invalid base_url"))?;
    let mut builder = reqwest::Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none());
    if !allow_private {
        let host_trim = host.strip_prefix('[').and_then(|s| s.strip_suffix(']')).unwrap_or(host);
        if host_trim.parse::<IpAddr>().is_err() {
            // 与 validate_base_url_with 保持同一 host 键：不 trim、不改写，直接使用 URL 中的 host。
            let domain = host;
            let port = url.port_or_known_default().ok_or_else(|| ApiError::validation("invalid base_url"))?;
            let addrs = tokio::time::timeout(timeout, tokio::net::lookup_host((domain, port))).await
                .map_err(|_| upstream_url_not_allowed())?
                .map_err(|_| upstream_url_not_allowed())?
                .collect::<Vec<SocketAddr>>();
            let pinned = resolved_addr_to_pin(&addrs).ok_or_else(upstream_url_not_allowed)?;
            // 固定到已验证地址，避免解析与请求之间的 DNS 重绑定；多地址时固定第一个已验证地址。
            builder = builder.resolve(domain, pinned);
        }
    }
    builder.build().map_err(|_| ApiError::internal())
}
fn read_config() -> Result<Value, ApiError> {
    let raw = fs::read_to_string(config_path()).map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "Provider configuration error"))?;
    let mut data: Value = serde_json::from_str(&raw).map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "Provider configuration error"))?;
    if !data.is_object() { data = json!({}); }
    if !data.get("profiles").map(Value::is_object).unwrap_or(false) { data["profiles"] = json!({}); }
    if !data.get("active").map(Value::is_object).unwrap_or(false) { data["active"] = json!({}); }
    fn migrate(v: &mut Value) {
        let base = v.get("base_url").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
        let model = v.get("default_model").and_then(Value::as_str).unwrap_or("");
        if base.contains("api.deepseek.com") && model == "deepseek-chat" {
            v["default_model"] = json!("deepseek-flash");
        }
    }
    migrate(&mut data);
    if let Some(obj) = data.get_mut("main") { migrate(obj); }
    if let Some(obj) = data.get_mut("extractor") { migrate(obj); }
    if let Some(profiles) = data.get_mut("profiles").and_then(Value::as_object_mut) {
        for (_, v) in profiles.iter_mut() { migrate(v); }
    }
    Ok(data)
}
fn write_config(data: &Value) -> Result<(), ApiError> {
    let path = config_path();
    if let Some(parent) = path.parent() { let _ = fs::create_dir_all(parent); }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(data).unwrap_or_else(|_| "{}".into()))
        .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "Cannot write provider configuration"))?;
    let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    fs::rename(&tmp, &path).map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "Cannot write provider configuration"))?;
    Ok(())
}
fn read_keys() -> HashMap<String, String> {
    let mut out = HashMap::new();
    if let Ok(raw) = fs::read_to_string(keys_path()) {
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
            for (k, v) in map { if let Some(s) = v.as_str() { out.insert(k, s.to_string()); } }
        }
    }
    out
}
fn write_keys(keys: &HashMap<String, String>) -> Result<(), ApiError> {
    let path = keys_path();
    if let Some(parent) = path.parent() { let _ = fs::create_dir_all(parent); }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string(keys).unwrap_or_else(|_| "{}".into()))
        .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "Cannot write provider keys"))?;
    let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    fs::rename(&tmp, &path).map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "Cannot write provider keys"))?;
    Ok(())
}
fn key_configured(env_name: &str) -> bool {
    !chat::get_provider_key(env_name).is_empty()
}
fn channel_config<'a>(data: &'a Value, channel: &str) -> Option<&'a Value> {
    if let Some(name) = data.get("active").and_then(|a| a.get(channel)).and_then(Value::as_str) {
        if let Some(p) = data.get("profiles").and_then(|p| p.get(name)) { return Some(p); }
    }
    data.get(channel)
}
/// 读取配置里的备用档案名列表（输出/运行时用）：过滤非字符串、空白并去重保序，最多 3 个。
pub(crate) fn fallback_names_from(value: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(items) = value.get("fallback_profiles").and_then(Value::as_array) {
        for item in items {
            if let Some(name) = item.as_str() {
                let name = name.trim();
                if !name.is_empty() && !out.iter().any(|n| n.as_str() == name) {
                    out.push(name.to_string());
                }
                if out.len() >= MAX_FALLBACK_PROFILES { break; }
            }
        }
    }
    out
}

fn channel_json(name: &str, ch: &Value, profile: Option<&str>) -> Value {
    let env_name = ch.get("api_key_env").and_then(Value::as_str).unwrap_or("");
    json!({
        "channel": name,
        "type": ch.get("type").and_then(Value::as_str).unwrap_or("openai"),
        "base_url": ch.get("base_url").and_then(Value::as_str).unwrap_or(""),
        "api_key_env": env_name,
        "api_key_configured": key_configured(env_name),
        "default_model": ch.get("default_model").and_then(Value::as_str).unwrap_or(""),
        "timeout_s": ch.get("timeout_s").and_then(Value::as_f64).unwrap_or(60.0),
        "supports_json_schema": ch.get("supports_json_schema").and_then(Value::as_bool).unwrap_or(false),
        "stream": ch.get("stream").and_then(Value::as_bool).unwrap_or(true),
        "max_tokens_field": ch.get("max_tokens_field").and_then(Value::as_str).unwrap_or("max_tokens"),
        "reasoning_passthrough": ch.get("reasoning_passthrough").and_then(Value::as_bool).unwrap_or(false),
        "thinking_disabled": ch.get("thinking_disabled").and_then(Value::as_bool).unwrap_or(false),
        "extra_headers": ch.get("extra_headers").cloned().unwrap_or_else(|| json!({})),
        "fallback_profiles": fallback_names_from(ch),
        "profile": profile
    })
}
fn profile_json(name: &str, p: &Value) -> Value {
    let env_name = p.get("api_key_env").and_then(Value::as_str).unwrap_or("");
    json!({
        "name": name, "type": p.get("type").and_then(Value::as_str).unwrap_or("openai"),
        "base_url": p.get("base_url").and_then(Value::as_str).unwrap_or(""), "api_key_env": env_name,
        "api_key_configured": key_configured(env_name),
        "default_model": p.get("default_model").and_then(Value::as_str).unwrap_or(""),
        "timeout_s": p.get("timeout_s").and_then(Value::as_f64).unwrap_or(60.0),
        "supports_json_schema": p.get("supports_json_schema").and_then(Value::as_bool).unwrap_or(false),
        "stream": p.get("stream").and_then(Value::as_bool).unwrap_or(true),
        "max_tokens_field": p.get("max_tokens_field").and_then(Value::as_str).unwrap_or("max_tokens"),
        "reasoning_passthrough": p.get("reasoning_passthrough").and_then(Value::as_bool).unwrap_or(false),
        "thinking_disabled": p.get("thinking_disabled").and_then(Value::as_bool).unwrap_or(false),
        "extra_headers": p.get("extra_headers").cloned().unwrap_or_else(|| json!({})),
        "fallback_profiles": fallback_names_from(p)
    })
}

pub(crate) const MAX_FALLBACK_PROFILES: usize = 3;

/// 校验 fallback_profiles 的输入形状：非空字符串数组、去重保序、最多 3 个。
fn validate_fallback_list(v: &Value) -> Result<Vec<String>, ApiError> {
    let arr = v.as_array().ok_or_else(|| ApiError::validation("fallback_profiles must be an array"))?;
    let mut out: Vec<String> = Vec::new();
    for item in arr {
        let raw = item.as_str().ok_or_else(|| ApiError::validation("fallback_profiles items must be non-empty strings"))?;
        let name = raw.trim();
        if name.is_empty() { return Err(ApiError::validation("fallback_profiles items must be non-empty strings")); }
        if !out.iter().any(|n| n.as_str() == name) { out.push(name.to_string()); }
    }
    if out.len() > MAX_FALLBACK_PROFILES { return Err(ApiError::validation("fallback_profiles allows at most 3 entries")); }
    Ok(out)
}

/// 校验已解析出的备用档案引用：不得指向 owner 自身，且必须存在于 profiles。
/// owner 为当前有效档案（active profile）或 profile 本体名；通道本体直配时为 None。
fn validate_fallback_refs(data: &Value, fallback: &[String], owner: Option<&str>) -> Result<(), ApiError> {
    if let Some(owner) = owner {
        if fallback.iter().any(|name| name.as_str() == owner) {
            return Err(ApiError::validation("fallback_profiles cannot reference itself"));
        }
    }
    for name in fallback {
        let exists = data.get("profiles").and_then(|p| p.get(name.as_str())).is_some();
        if !exists {
            return Err(ApiError::validation(format!("fallback_profiles references unknown profile: {name}")));
        }
    }
    Ok(())
}

/// 列出引用了 name 的档案/通道（用于删除保护，避免悬挂引用）。
fn fallback_referrers(data: &Value, name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(profiles) = data.get("profiles").and_then(Value::as_object) {
        for (other, profile) in profiles {
            if other == name { continue; }
            if fallback_names_from(profile).iter().any(|n| n.as_str() == name) {
                out.push(other.clone());
            }
        }
    }
    for ch in ["main", "extractor"] {
        let Some(cfg) = data.get(ch) else { continue; };
        if !fallback_names_from(cfg).iter().any(|n| n.as_str() == name) { continue; }
        let active = data.get("active").and_then(|a| a.get(ch)).and_then(Value::as_str);
        if active == Some(name) { continue; }
        // active profile 与通道本体通常同步；已被 profile 名覆盖时不重复列出。
        if let Some(active) = active {
            if out.iter().any(|r| r == active) { continue; }
        }
        out.push(format!("{ch} channel"));
    }
    out
}

/// 删除保护：被 main/extractor 选用或被任何档案的 fallback_profiles 引用时返回 409。
fn delete_profile_guard(data: &Value, name: &str) -> Result<(), ApiError> {
    let active = data.get("active").and_then(Value::as_object).map(|m| m.values().any(|v| v.as_str() == Some(name))).unwrap_or(false);
    if active { return Err(ApiError::new(StatusCode::CONFLICT, "conflict", "profile is in use")); }
    let referrers = fallback_referrers(data, name);
    if !referrers.is_empty() {
        return Err(ApiError::new(StatusCode::CONFLICT, "conflict", format!("profile is referenced by fallback_profiles of: {}", referrers.join(", "))));
    }
    Ok(())
}

fn validate_patch(patch: &Map<String, Value>) -> Result<Map<String, Value>, ApiError> {
    let allowed = ["type","base_url","api_key_env","default_model","timeout_s","supports_json_schema","stream","max_tokens_field","reasoning_passthrough","thinking_disabled","extra_headers","fallback_profiles"];
    if patch.keys().any(|k| !allowed.contains(&k.as_str())) { return Err(ApiError::validation("unsupported provider fields")); }
    let mut out = Map::new();
    for (k, v) in patch {
        let clean = match k.as_str() {
            "type" => { let s = v.as_str().unwrap_or(""); if !["openai","anthropic"].contains(&s) { return Err(ApiError::validation("invalid provider type")); } json!(s) }
            "base_url" => json!(validate_base_url(v.as_str().unwrap_or(""))?),
            "api_key_env" => { let s = v.as_str().unwrap_or("").trim(); if !key_allowed(s) { return Err(ApiError::validation("api_key_env is not allowed")); } json!(s) }
            "default_model" => { let s = v.as_str().unwrap_or("").trim(); if s.is_empty() { return Err(ApiError::validation("default_model is required")); } json!(s) }
            "timeout_s" => { let n = v.as_f64().unwrap_or(-1.0); if n <= 0.0 { return Err(ApiError::validation("timeout_s must be positive")); } json!(n) }
            "supports_json_schema" | "stream" | "reasoning_passthrough" | "thinking_disabled" => { if !v.is_boolean() { return Err(ApiError::validation("invalid boolean field")); } v.clone() }
            "max_tokens_field" => { let s = v.as_str().unwrap_or(""); if !["max_tokens","max_completion_tokens"].contains(&s) { return Err(ApiError::validation("invalid max_tokens_field")); } json!(s) }
            "fallback_profiles" => json!(validate_fallback_list(v)?),
            "extra_headers" => {
                let obj = v.as_object().ok_or_else(|| ApiError::validation("extra_headers must be an object"))?;
                if obj.len() > 20 { return Err(ApiError::validation("extra_headers allows at most 20 entries")); }
                let forbidden = ["authorization","cookie","host","content-length","content-type","accept","connection","transfer-encoding"];
                for (name, val) in obj {
                    if !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-'|'_')) || forbidden.contains(&name.to_ascii_lowercase().as_str()) { return Err(ApiError::validation("invalid extra header")); }
                    if val.as_str().map(|s| s.contains('\n') || s.contains('\r') || s.len() > 500).unwrap_or(true) { return Err(ApiError::validation("invalid extra header value")); }
                }
                v.clone()
            }
            _ => v.clone(),
        };
        out.insert(k.clone(), clean);
    }
    Ok(out)
}

fn list_providers_payload(data: &Value) -> Value {
    let mut items = Vec::new();
    for ch in ["main","extractor"] {
        if let Some(cfg) = channel_config(data, ch) {
            let profile = data.get("active").and_then(|a| a.get(ch)).and_then(Value::as_str);
            items.push(channel_json(ch, cfg, profile));
        }
    }
    let profiles = data.get("profiles").and_then(Value::as_object).map(|m| m.iter().map(|(n,p)| profile_json(n,p)).collect::<Vec<_>>()).unwrap_or_default();
    json!({"items": items, "profiles": profiles, "active": data.get("active").cloned().unwrap_or_else(|| json!({}))})
}

pub async fn list_providers(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let data = read_config()?;
    Ok(Json(list_providers_payload(&data)))
}

pub async fn patch_provider(State(state): State<AppState>, headers: HeaderMap, AxumPath(channel): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    if !["main","extractor"].contains(&channel.as_str()) { return Err(ApiError::new(StatusCode::NOT_FOUND, "not_found", "Not found")); }
    let obj = body.as_object().ok_or_else(|| ApiError::validation("invalid provider patch"))?;
    let patch = validate_patch(obj)?;
    let mut data = read_config()?;
    let profile_name = data.get("active").and_then(|a| a.get(&channel)).and_then(Value::as_str).map(str::to_string);
    if let Some(fb) = patch.get("fallback_profiles").and_then(Value::as_array) {
        let names: Vec<String> = fb.iter().filter_map(Value::as_str).map(str::to_string).collect();
        validate_fallback_refs(&data, &names, profile_name.as_deref())?;
    }
    if let Some(pn) = &profile_name {
        if let Some(p) = data.get_mut("profiles").and_then(|v| v.get_mut(pn)).and_then(Value::as_object_mut) {
            for (k,v) in &patch { p.insert(k.clone(), v.clone()); }
        }
    }
    if let Some(ch) = data.get_mut(&channel).and_then(Value::as_object_mut) {
        for (k,v) in &patch { ch.insert(k.clone(), v.clone()); }
    } else { return Err(ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "Provider configuration error")); }
    write_config(&data)?;
    let cfg = channel_config(&data, &channel).cloned().unwrap_or_else(|| json!({}));
    Ok(Json(json!({"channel": channel_json(&channel, &cfg, profile_name.as_deref())})))
}

pub async fn select_profile(State(state): State<AppState>, headers: HeaderMap, AxumPath(channel): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    if !["main","extractor"].contains(&channel.as_str()) { return Err(ApiError::new(StatusCode::NOT_FOUND, "not_found", "Not found")); }
    let name = body.get("name").and_then(Value::as_str).unwrap_or("").to_string();
    let mut data = read_config()?;
    let Some(profile) = data.get("profiles").and_then(|p| p.get(&name)).cloned() else { return Err(ApiError::new(StatusCode::NOT_FOUND, "not_found", "Not found")); };
    let fallback = fallback_names_from(&profile);
    validate_fallback_refs(&data, &fallback, Some(&name))?;
    data["active"][&channel] = json!(name);
    data[&channel] = profile.clone();
    write_config(&data)?;
    Ok(Json(json!({"channel": channel_json(&channel, &profile, Some(&name))})))
}

pub async fn create_profile(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let obj = body.as_object().ok_or_else(|| ApiError::validation("invalid profile"))?;
    let name = obj.get("name").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if name.is_empty() || name.chars().count() > 64 || name.contains('/') { return Err(ApiError::validation("invalid profile name")); }
    let mut fields = obj.clone(); fields.remove("name");
    let patch = validate_patch(&fields)?;
    let mut data = read_config()?;
    if data["profiles"].get(&name).is_some() { return Err(ApiError::new(StatusCode::CONFLICT, "conflict", "profile already exists")); }
    if let Some(fb) = patch.get("fallback_profiles").and_then(Value::as_array) {
        let names: Vec<String> = fb.iter().filter_map(Value::as_str).map(str::to_string).collect();
        validate_fallback_refs(&data, &names, Some(&name))?;
    }
    let mut p = Map::new();
    p.insert("type".into(), json!("openai")); p.insert("timeout_s".into(), json!(60.0)); p.insert("supports_json_schema".into(), json!(false));
    p.insert("stream".into(), json!(true)); p.insert("max_tokens_field".into(), json!("max_tokens")); p.insert("reasoning_passthrough".into(), json!(false));
    p.insert("thinking_disabled".into(), json!(false));
    p.insert("extra_headers".into(), json!({})); p.insert("fallback_profiles".into(), json!([]));
    for (k,v) in patch { p.insert(k,v); }
    for req in ["base_url","api_key_env","default_model"] { if p.get(req).and_then(Value::as_str).unwrap_or("").is_empty() { return Err(ApiError::validation("missing required provider field")); } }
    data["profiles"][&name] = Value::Object(p.clone());
    write_config(&data)?;
    Ok(Json(json!({"profile": profile_json(&name, &Value::Object(p))})))
}

pub async fn update_profile(State(state): State<AppState>, headers: HeaderMap, AxumPath(name): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let obj = body.as_object().ok_or_else(|| ApiError::validation("invalid profile patch"))?;
    let patch = validate_patch(obj)?;
    let mut data = read_config()?;
    if data["profiles"].get(&name).is_none() { return Err(ApiError::new(StatusCode::NOT_FOUND, "not_found", "Not found")); }
    if let Some(fb) = patch.get("fallback_profiles").and_then(Value::as_array) {
        let names: Vec<String> = fb.iter().filter_map(Value::as_str).map(str::to_string).collect();
        validate_fallback_refs(&data, &names, Some(&name))?;
    }
    if let Some(p) = data["profiles"].get_mut(&name).and_then(Value::as_object_mut) { for (k,v) in &patch { p.insert(k.clone(), v.clone()); } }
    for ch in ["main","extractor"] { if data["active"].get(ch).and_then(Value::as_str) == Some(name.as_str()) { data[ch] = data["profiles"][&name].clone(); } }
    write_config(&data)?;
    Ok(Json(json!({"profile": profile_json(&name, &data["profiles"][&name])})))
}

pub async fn delete_profile(State(state): State<AppState>, headers: HeaderMap, AxumPath(name): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let mut data = read_config()?;
    if data["profiles"].get(&name).is_none() { return Err(ApiError::new(StatusCode::NOT_FOUND, "not_found", "Not found")); }
    delete_profile_guard(&data, &name)?;
    if let Some(obj) = data.get_mut("profiles").and_then(Value::as_object_mut) { obj.remove(&name); }
    write_config(&data)?;
    Ok(Json(json!({"deleted": true, "name": name})))
}

fn effective_env_for_channel(data: &Value, channel: &str) -> Option<String> {
    channel_config(data, channel).and_then(|c| c.get("api_key_env")).and_then(Value::as_str).map(str::to_string)
}
pub async fn set_channel_key(State(state): State<AppState>, headers: HeaderMap, AxumPath(channel): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    if !["main","extractor"].contains(&channel.as_str()) { return Err(ApiError::new(StatusCode::NOT_FOUND, "not_found", "Not found")); }
    let key = body.get("api_key").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if key.is_empty() || key.len() > 2000 || key.contains('\n') || key.contains('\r') { return Err(ApiError::validation("invalid api key")); }
    let data = read_config()?;
    let env_name = effective_env_for_channel(&data, &channel).ok_or_else(|| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "Provider configuration error"))?;
    if !key_allowed(&env_name) { return Err(ApiError::validation("api_key_env is not allowed")); }
    let mut keys = read_keys(); keys.insert(env_name.clone(), key); write_keys(&keys)?;
    Ok(Json(json!({"channel": channel, "api_key_env": env_name, "api_key_configured": true})))
}
pub async fn clear_channel_key(State(state): State<AppState>, headers: HeaderMap, AxumPath(channel): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    if !["main","extractor"].contains(&channel.as_str()) { return Err(ApiError::new(StatusCode::NOT_FOUND, "not_found", "Not found")); }
    let data = read_config()?;
    let env_name = effective_env_for_channel(&data, &channel).ok_or_else(|| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "Provider configuration error"))?;
    let mut keys = read_keys(); keys.remove(&env_name); write_keys(&keys)?;
    Ok(Json(json!({"channel": channel, "api_key_env": env_name, "api_key_configured": false})))
}
pub async fn set_profile_key(State(state): State<AppState>, headers: HeaderMap, AxumPath(name): AxumPath<String>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let data = read_config()?;
    let env_name = data.get("profiles").and_then(|p| p.get(&name)).and_then(|p| p.get("api_key_env")).and_then(Value::as_str).map(str::to_string)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "not_found", "Not found"))?;
    let key = body.get("api_key").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if key.is_empty() || key.len() > 2000 || key.contains('\n') || key.contains('\r') { return Err(ApiError::validation("invalid api key")); }
    if !key_allowed(&env_name) { return Err(ApiError::validation("api_key_env is not allowed")); }
    let mut keys = read_keys(); keys.insert(env_name.clone(), key); write_keys(&keys)?;
    Ok(Json(json!({"profile": name, "api_key_env": env_name, "api_key_configured": true})))
}
pub async fn clear_profile_key(State(state): State<AppState>, headers: HeaderMap, AxumPath(name): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let data = read_config()?;
    let env_name = data.get("profiles").and_then(|p| p.get(&name)).and_then(|p| p.get("api_key_env")).and_then(Value::as_str).map(str::to_string)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "not_found", "Not found"))?;
    let mut keys = read_keys(); keys.remove(&env_name); write_keys(&keys)?;
    Ok(Json(json!({"profile": name, "api_key_env": env_name, "api_key_configured": false})))
}

async fn probe_models(config: &Value) -> Result<Value, ApiError> {
    let allow_private = allow_private();
    let base = validate_base_url_with(config.get("base_url").and_then(Value::as_str).unwrap_or(""), allow_private)?;
    let env_name = config.get("api_key_env").and_then(Value::as_str).unwrap_or("");
    let key = chat::get_provider_key(env_name);
    let client = build_upstream_client(&base, allow_private, Duration::from_secs(5)).await?;
    let mut req = client.get(format!("{base}/models"));
    if !key.is_empty() { req = req.header("Authorization", format!("Bearer {key}")); }
    if let Some(h) = config.get("extra_headers").and_then(Value::as_object) { for (k,v) in h { if let Some(s) = v.as_str() { req = req.header(k, s); } } }
    let started = std::time::Instant::now();
    match req.send().await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let ok = resp.status().is_success();
            let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
            let mut models = Vec::new();
            if let Some(arr) = body.get("data").and_then(Value::as_array) { for m in arr { if let Some(id) = m.get("id").and_then(Value::as_str) { models.push(id.to_string()); } } }
            if let Some(arr) = body.get("models").and_then(Value::as_array) { for m in arr { if let Some(id) = m.get("name").or_else(|| m.get("id")).and_then(Value::as_str) { models.push(id.to_string()); } } }
            Ok(json!({"ok": ok, "status_code": status, "error_code": if ok { Value::Null } else { json!(format!("http_{status}")) }, "latency_ms": started.elapsed().as_millis(), "models": models}))
        }
        Err(_) => Ok(json!({"ok": false, "status_code": 0, "error_code": "connect_error", "latency_ms": started.elapsed().as_millis(), "models": []}))
    }
}
pub async fn channel_models(State(state): State<AppState>, headers: HeaderMap, AxumPath(channel): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    if !["main","extractor"].contains(&channel.as_str()) { return Err(ApiError::new(StatusCode::NOT_FOUND, "not_found", "Not found")); }
    let data = read_config()?;
    let cfg = channel_config(&data, &channel).cloned().ok_or_else(|| ApiError::validation("provider not configured"))?;
    Ok(Json(probe_models(&cfg).await?))
}
pub async fn profile_models(State(state): State<AppState>, headers: HeaderMap, AxumPath(name): AxumPath<String>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let data = read_config()?;
    let cfg = data.get("profiles").and_then(|p| p.get(&name)).cloned().ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "not_found", "Not found"))?;
    Ok(Json(probe_models(&cfg).await?))
}
/// 测试请求的 payload 构造；thinking_disabled 仅在该配置明确为 true 时附带。
fn probe_chat_payload(config: &Value) -> Value {
    let model = config.get("default_model").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let field = config.get("max_tokens_field").and_then(Value::as_str).unwrap_or("max_tokens");
    let mut payload = json!({"model": model, "messages": [{"role":"user","content":"ping"}], "stream": false, "temperature": 0.0});
    payload[field] = json!(8);
    if config.get("thinking_disabled").and_then(Value::as_bool).unwrap_or(false) {
        payload["thinking"] = json!({"type":"disabled"});
    }
    payload
}
async fn probe_chat(config: &Value) -> Result<Value, ApiError> {
    let allow_private = allow_private();
    let base = validate_base_url_with(config.get("base_url").and_then(Value::as_str).unwrap_or(""), allow_private)?;
    let env_name = config.get("api_key_env").and_then(Value::as_str).unwrap_or("");
    let key = chat::get_provider_key(env_name);
    let model = config.get("default_model").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if model.is_empty() {
        return Ok(json!({"ok": false, "status_code": 0, "error_code": "model_not_configured", "latency_ms": 0, "probe": "chat"}));
    }
    let mut payload = probe_chat_payload(config);
    let timeout_s = config.get("timeout_s").and_then(Value::as_f64).unwrap_or(15.0).clamp(1.0, 30.0);
    let client = build_upstream_client(&base, allow_private, std::time::Duration::from_secs_f64(timeout_s)).await?;
    let mut req = client.post(format!("{base}/chat/completions"))
        .header("Content-Type", "application/json");
    if !key.is_empty() { req = req.header("Authorization", format!("Bearer {key}")); }
    if let Some(h) = config.get("extra_headers").and_then(Value::as_object) { for (k,v) in h { if let Some(s) = v.as_str() { req = req.header(k, s); } } }
    let started = std::time::Instant::now();
    match req.json(&payload).send().await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            if !resp.status().is_success() {
                return Ok(json!({"ok": false, "status_code": status, "error_code": format!("http_{status}"), "latency_ms": started.elapsed().as_millis(), "probe": "chat"}));
            }
            let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
            let choices = body.get("choices").and_then(Value::as_array);
            let message = choices.and_then(|a| a.first()).and_then(|c| c.get("message"));
            let has_message = message.map(Value::is_object).unwrap_or(false);
            let has_content = message.and_then(|m| m.get("content")).map(|content| match content {
                Value::String(s) => !s.trim().is_empty(),
                Value::Array(parts) => parts.iter().any(|p| {
                    p.as_object().map(|o| {
                        o.get("type").and_then(Value::as_str) == Some("text")
                            && o.get("text").and_then(Value::as_str).map(|s| !s.trim().is_empty()).unwrap_or(false)
                    }).unwrap_or(false)
                }),
                _ => false,
            }).unwrap_or(false);
            let ok = has_message && has_content;
            Ok(json!({"ok": ok, "status_code": status, "error_code": if ok { Value::Null } else { json!("bad_response") }, "latency_ms": started.elapsed().as_millis(), "probe": "chat", "model": model}))
        }
        Err(_) => Ok(json!({"ok": false, "status_code": 0, "error_code": "connect_error", "latency_ms": started.elapsed().as_millis(), "probe": "chat"})),
    }
}

pub async fn channel_test(State(state): State<AppState>, headers: HeaderMap, AxumPath(channel): AxumPath<String>, Query(q): Query<HashMap<String,String>>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    if !["main","extractor"].contains(&channel.as_str()) { return Err(ApiError::new(StatusCode::NOT_FOUND, "not_found", "Not found")); }
    let data = read_config()?;
    let cfg = channel_config(&data, &channel).cloned().ok_or_else(|| ApiError::validation("provider not configured"))?;
    let r = if q.get("probe").map(|s| s.as_str()) == Some("chat") { probe_chat(&cfg).await? } else { probe_models(&cfg).await? };
    Ok(Json(r))
}
pub async fn profile_test(State(state): State<AppState>, headers: HeaderMap, AxumPath(name): AxumPath<String>, Query(q): Query<HashMap<String,String>>) -> Result<Json<Value>, ApiError> {
    let _ = require_auth(&headers, &state)?;
    let data = read_config()?;
    let cfg = data.get("profiles").and_then(|p| p.get(&name)).cloned().ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "not_found", "Not found"))?;
    let r = if q.get("probe").map(|s| s.as_str()) == Some("chat") { probe_chat(&cfg).await? } else { probe_models(&cfg).await? };
    Ok(Json(r))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_data() -> Value {
        json!({
            "active": {"main": "p1"},
            "main": {"type":"openai","base_url":"https://p1.example.com/v1","api_key_env":"TEST_ENV_NONE","default_model":"m1","fallback_profiles":["a"]},
            "profiles": {
                "p1": {"type":"openai","base_url":"https://p1.example.com/v1","api_key_env":"TEST_ENV_NONE","default_model":"m1","fallback_profiles":["a","a","b"],"extra_headers":{"X-Test":"1"}},
                "a": {"type":"openai","base_url":"https://a.example.com/v1","api_key_env":"TEST_ENV_NONE","default_model":"ma"},
                "b": {"type":"openai","base_url":"https://b.example.com/v1","api_key_env":"TEST_ENV_NONE","default_model":"mb"},
                "c": {"type":"openai","base_url":"https://c.example.com/v1","api_key_env":"TEST_ENV_NONE","default_model":"mc"}
            }
        })
    }

    #[test]
    fn fallback_profiles_exposed_and_default_empty() {
        let data = sample_data();
        let p1 = &data["profiles"]["p1"];
        let ch = channel_json("main", p1, Some("p1"));
        assert_eq!(ch["fallback_profiles"], json!(["a", "b"]));
        let ch_raw = channel_json("main", &data["main"], None);
        assert_eq!(ch_raw["fallback_profiles"], json!(["a"]));
        let a = profile_json("a", &data["profiles"]["a"]);
        assert_eq!(a["fallback_profiles"], json!([]));
    }

    #[test]
    fn validate_patch_thinking_disabled_accepts_only_bool() {
        for value in [true, false] {
            let patch = json!({"thinking_disabled": value});
            let out = validate_patch(patch.as_object().unwrap()).unwrap();
            assert_eq!(out.get("thinking_disabled").and_then(Value::as_bool), Some(value));
        }
        for bad in [json!(1), json!(0), json!("true"), json!(null), json!([]), json!({})] {
            let patch = json!({"thinking_disabled": bad});
            let err = validate_patch(patch.as_object().unwrap()).unwrap_err();
            assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
        }
    }

    #[test]
    fn channel_and_profile_json_include_thinking_disabled_default_false_and_true() {
        let data = sample_data();
        assert!(data["main"].get("thinking_disabled").is_none());
        let legacy_ch = channel_json("main", &data["main"], None);
        let legacy_p = profile_json("a", &data["profiles"]["a"]);
        assert_eq!(legacy_ch["thinking_disabled"], json!(false));
        assert_eq!(legacy_p["thinking_disabled"], json!(false));

        let mut with_flag = data["profiles"]["a"].clone();
        with_flag["thinking_disabled"] = json!(true);
        assert_eq!(channel_json("main", &with_flag, Some("a"))["thinking_disabled"], json!(true));
        assert_eq!(profile_json("a", &with_flag)["thinking_disabled"], json!(true));

        with_flag["thinking_disabled"] = json!(false);
        assert_eq!(channel_json("main", &with_flag, Some("a"))["thinking_disabled"], json!(false));
        assert_eq!(profile_json("a", &with_flag)["thinking_disabled"], json!(false));
    }

    #[test]
    fn legacy_config_without_thinking_disabled_lists_false_without_key() {
        let mut data = sample_data();
        data["profiles"]["p1"]["api_key"] = json!("sk-legacy-secret");
        let out = list_providers_payload(&data);
        assert_eq!(out["items"][0]["thinking_disabled"], json!(false));
        for p in out["profiles"].as_array().unwrap() {
            assert_eq!(p["thinking_disabled"], json!(false));
        }
        assert!(!out.to_string().contains("sk-legacy-secret"));
    }

    #[test]
    fn probe_chat_payload_appends_thinking_disabled_only_when_true() {
        let legacy = json!({"default_model": "m1"});
        let payload = probe_chat_payload(&legacy);
        assert!(payload.get("thinking").is_none());
        assert_eq!(payload["max_tokens"], json!(8));

        let off = json!({"default_model": "m1", "thinking_disabled": false});
        assert!(probe_chat_payload(&off).get("thinking").is_none());

        let on = json!({"default_model": "m1", "thinking_disabled": true, "max_tokens_field": "max_completion_tokens"});
        let payload = probe_chat_payload(&on);
        assert_eq!(payload["thinking"], json!({"type": "disabled"}));
        assert_eq!(payload["max_completion_tokens"], json!(8));
        assert!(payload.get("max_tokens").is_none());
    }

    #[test]
    fn channel_and_profile_json_never_echo_api_key_secret() {
        let mut p = sample_data()["profiles"]["p1"].clone();
        p["api_key"] = json!("sk-should-not-appear-123");
        p["api_key_env"] = json!("TEST_ENV_NONE");
        let pj = profile_json("p1", &p);
        let cj = channel_json("main", &p, Some("p1"));
        for out in [pj, cj] {
            let text = out.to_string();
            assert!(!text.contains("sk-should-not-appear-123"));
            assert!(!text.contains("\"api_key\":"));
            assert!(text.contains("api_key_configured"));
            assert_eq!(out["api_key_env"], json!("TEST_ENV_NONE"));
        }
    }

    #[test]
    fn list_payload_includes_fallback_without_api_key_secret() {
        let mut data = sample_data();
        data["profiles"]["p1"]["api_key"] = json!("sk-list-secret-999");
        data["main"]["api_key"] = json!("sk-list-secret-999");
        let out = list_providers_payload(&data);
        let text = out.to_string();
        assert!(!text.contains("sk-list-secret-999"));
        assert!(!text.contains("\"api_key\":"));
        assert_eq!(out["items"][0]["fallback_profiles"], json!(["a", "b"]));
        let profiles = out["profiles"].as_array().unwrap();
        assert!(profiles.iter().any(|p| p["name"] == json!("p1") && p["fallback_profiles"] == json!(["a", "b"])));
        assert!(profiles.iter().any(|p| p["name"] == json!("a") && p["fallback_profiles"] == json!([])));
    }

    #[test]
    fn fallback_names_trim_dedup_and_cap_at_three() {
        let v = json!({"fallback_profiles": [" a ", "a", "", 3, "b", "c", "d"]});
        assert_eq!(fallback_names_from(&v), vec!["a".to_string(), "b".to_string(), "c".to_string()]);
        assert!(fallback_names_from(&json!({})).is_empty());
    }

    #[test]
    fn validate_patch_fallback_shapes_dedup_limit_and_extra_fields() {
        let ok = json!({"fallback_profiles": ["a", "a", "b"]});
        let out = validate_patch(ok.as_object().unwrap()).unwrap();
        assert_eq!(out.get("fallback_profiles").cloned(), Some(json!(["a", "b"])));

        for bad in [
            json!({"fallback_profiles": "a"}),
            json!({"fallback_profiles": ["a", ""]}),
            json!({"fallback_profiles": ["a", 1]}),
            json!({"fallback_profiles": ["a", "b", "c", "d"]}),
            json!({"fallback_profiles": [], "unexpected_field": true}),
        ] {
            let err = validate_patch(bad.as_object().unwrap()).unwrap_err();
            assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
        }
    }

    #[test]
    fn fallback_refs_reject_self_and_unknown_profile() {
        let data = sample_data();
        let self_err = validate_fallback_refs(&data, &["a".to_string()], Some("a")).unwrap_err();
        assert_eq!(self_err.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(self_err.message.contains("itself"));

        let unknown = validate_fallback_refs(&data, &["missing".to_string()], Some("p1")).unwrap_err();
        assert_eq!(unknown.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(unknown.message.contains("missing"));

        assert!(validate_fallback_refs(&data, &["a".to_string(), "b".to_string()], Some("p1")).is_ok());
        assert!(validate_fallback_refs(&data, &["a".to_string()], None).is_ok());
    }

    #[test]
    fn delete_guard_rejects_referenced_or_active_profile_with_409() {
        let data = sample_data();
        let referenced = delete_profile_guard(&data, "a").unwrap_err();
        assert_eq!(referenced.status, StatusCode::CONFLICT);
        assert!(referenced.message.contains("p1"));
        let active = delete_profile_guard(&data, "p1").unwrap_err();
        assert_eq!(active.status, StatusCode::CONFLICT);
        assert!(active.message.contains("in use"));
        assert!(delete_profile_guard(&data, "c").is_ok());
    }

    #[test]
    fn delete_guard_reports_profiles_and_channel_referrers() {
        let data = sample_data();
        assert_eq!(fallback_referrers(&data, "a"), vec!["p1".to_string()]);
        // p1 引用 b；main 本体（active=p1 同步副本）也引用 b，只列 profile 不重复列 channel。
        assert_eq!(fallback_referrers(&data, "b"), vec!["p1".to_string()]);
        assert!(fallback_referrers(&data, "c").is_empty());

        let direct = json!({
            "active": {},
            "main": {"fallback_profiles": ["target"]},
            "extractor": {"fallback_profiles": ["target"]},
            "profiles": {
                "other": {"fallback_profiles": ["target"]},
                "target": {}
            }
        });
        let refs = fallback_referrers(&direct, "target");
        assert!(refs.contains(&"other".to_string()));
        assert!(refs.contains(&"main channel".to_string()));
        assert!(refs.contains(&"extractor channel".to_string()));
    }

    #[test]
    fn public_upstream_ip_rejects_private_reserved_and_mapped_addresses() {
        for raw in [
            "127.0.0.1", "10.0.0.1", "172.16.0.1", "192.168.1.1", "169.254.169.254",
            "100.64.0.1", "0.0.0.0", "224.0.0.1", "240.0.0.1", "255.255.255.255",
            "192.0.2.1", "198.18.0.1",
        ] {
            assert!(!is_public_upstream_ip(raw.parse().unwrap()), "IPv4 should be blocked: {raw}");
        }
        for raw in ["8.8.8.8", "1.1.1.1", "93.184.216.34"] {
            assert!(is_public_upstream_ip(raw.parse().unwrap()), "IPv4 should be public: {raw}");
        }
        for raw in [
            "::1", "::", "fe80::1", "fc00::1", "fd00::1", "ff02::1",
            "::ffff:127.0.0.1", "::ffff:10.0.0.1", "2001:db8::1",
            "2001::1", "2002:7f00:1::", "2002:0a00:1::",
        ] {
            assert!(!is_public_upstream_ip(raw.parse().unwrap()), "IPv6 should be blocked: {raw}");
        }
        for raw in ["2606:4700:4700::1111", "2001:4860:4860::8888", "::ffff:8.8.8.8"] {
            assert!(is_public_upstream_ip(raw.parse().unwrap()), "IPv6 should be public: {raw}");
        }
    }

    #[test]
    fn validate_base_url_parses_hosts_and_rejects_credentials_query_fragment_and_private_hosts() {
        assert_eq!(validate_base_url_with("https://8.8.8.8", false).unwrap(), "https://8.8.8.8/v1");
        assert_eq!(validate_base_url_with("https://8.8.8.8/v1/", false).unwrap(), "https://8.8.8.8/v1");
        assert_eq!(
            validate_base_url_with("https://[2606:4700:4700::1111]", false).unwrap(),
            "https://[2606:4700:4700::1111]/v1",
        );
        assert!(validate_base_url_with("https://[::ffff:8.8.8.8]/v1", false).is_ok());
        assert_eq!(validate_base_url_with("http://127.0.0.1:9", true).unwrap(), "http://127.0.0.1:9/v1");
        assert_eq!(validate_base_url_with("http://[::1]:9/v1", true).unwrap(), "http://[::1]:9/v1");

        for bad in [
            "https://user:pass@8.8.8.8/v1", "https://user@8.8.8.8/v1",
            "https://8.8.8.8/v1?x=1", "https://8.8.8.8/v1#frag", "ftp://8.8.8.8/v1",
            "not-a-url",
        ] {
            let err = validate_base_url_with(bad, false).unwrap_err();
            assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY, "invalid URL: {bad}");
        }
        for blocked in [
            "http://8.8.8.8/v1", "https://127.0.0.1/v1", "https://10.0.0.1/v1",
            "https://172.16.0.1/v1", "https://192.168.1.1/v1", "https://169.254.169.254/v1",
            "https://100.64.0.1/v1", "https://[::1]/v1", "https://[::ffff:127.0.0.1]/v1",
            "https://localhost/v1", "https://foo.localhost/v1", "https://2130706433/v1",
            "https://0x7f000001/v1",
        ] {
            let err = validate_base_url_with(blocked, false).unwrap_err();
            assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY, "blocked URL: {blocked}");
            assert_eq!(err.code, "upstream_url_not_allowed", "blocked URL code: {blocked}");
        }
    }

    #[test]
    fn trailing_dot_domains_are_rejected_in_all_modes() {
        for bad in ["https://example.com./v1", "https://sub.example.com.:8443/v1"] {
            let err = validate_base_url_with(bad, false).unwrap_err();
            assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY, "trailing dot: {bad}");
            let err_private = validate_base_url_with(bad, true).unwrap_err();
            assert_eq!(err_private.status, StatusCode::UNPROCESSABLE_ENTITY, "trailing dot private: {bad}");
        }
        let err = validate_base_url_with("http://localhost.:8080/v1", true).unwrap_err();
        assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[test]
    fn dns_fake_ip_policy_only_allows_resolved_198_18_addresses() {
        let fake: IpAddr = "198.18.0.13".parse().unwrap();
        let fake19: IpAddr = "198.19.255.254".parse().unwrap();
        let public: IpAddr = "8.8.8.8".parse().unwrap();
        let private: IpAddr = "10.0.0.1".parse().unwrap();
        let loopback: IpAddr = "127.0.0.1".parse().unwrap();

        assert!(!is_public_upstream_ip(fake));
        assert!(dns_resolved_addr_allowed(fake));
        assert!(dns_resolved_addr_allowed(fake19));
        for denied in [private, loopback, "169.254.1.1".parse().unwrap(), "100.64.0.1".parse().unwrap(),
                       "224.0.0.1".parse().unwrap(), "192.0.2.1".parse().unwrap(), "::1".parse().unwrap()] {
            assert!(!dns_resolved_addr_allowed(denied), "denied={denied}");
        }
        let err = validate_base_url_with("https://198.18.0.13/v1", false).unwrap_err();
        assert_eq!(err.code, "upstream_url_not_allowed");
        let err_http = validate_base_url_with("http://8.8.8.8/v1", false).unwrap_err();
        assert_eq!(err_http.code, "upstream_url_not_allowed");

        let addr = |raw: &str| SocketAddr::new(raw.parse::<IpAddr>().unwrap(), 443);
        assert_eq!(resolved_addr_to_pin(&[addr("8.8.8.8"), addr("198.18.0.13")]), Some(addr("8.8.8.8")));
        assert_eq!(resolved_addr_to_pin(&[addr("198.18.0.13"), addr("8.8.8.8")]), Some(addr("198.18.0.13")));
        assert_eq!(resolved_addr_to_pin(&[addr("8.8.8.8"), addr("10.0.0.1")]), None);
        assert_eq!(resolved_addr_to_pin(&[addr("198.18.0.13"), addr("10.0.0.1")]), None);
        assert_eq!(resolved_addr_to_pin(&[]), None);
    }

    #[tokio::test]
    async fn build_upstream_client_rejects_trailing_dot_before_dns() {
        let err = build_upstream_client("https://example.com./v1", false, Duration::from_millis(50)).await
            .err().expect("trailing dot domain must be rejected before lookup");
        assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
        let err_private = build_upstream_client("http://example.com./v1", true, Duration::from_millis(50)).await
            .err().expect("trailing dot domain must be rejected in private mode");
        assert_eq!(err_private.status, StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn build_upstream_client_handles_local_and_public_literals_without_network() {
        let local = build_upstream_client("http://127.0.0.1:9/v1", true, Duration::from_millis(500)).await;
        assert!(local.is_ok(), "allow_private local relay should build");
        let public_literal = build_upstream_client("https://8.8.8.8/v1", false, Duration::from_millis(500)).await;
        assert!(public_literal.is_ok(), "public IP literal should build without DNS");
        let blocked = build_upstream_client("https://127.0.0.1/v1", false, Duration::from_millis(500)).await
            .err().expect("private IP must be blocked");
        assert_eq!(blocked.code, "upstream_url_not_allowed");
        let blocked_http = build_upstream_client("http://127.0.0.1:9/v1", false, Duration::from_millis(500)).await
            .err().expect("http must be blocked");
        assert_eq!(blocked_http.code, "upstream_url_not_allowed");
    }
}
