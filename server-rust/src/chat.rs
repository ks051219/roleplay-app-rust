//! Phase 2: real chat send endpoint (SSE to client, OpenAI-compatible upstream).
//!
//! This is intentionally still a subset of the Python prompt pipeline: it keeps
//! the exact persistence and SSE shape the Android client expects, uses the
//! active `main` provider/profile, and includes seed/constant world entries and
//! recent history. Memory/persona/extraction layers remain for the next phase.

use super::*;

use std::convert::Infallible;
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::Json;
use chrono::{SecondsFormat, TimeZone, Utc};
use futures_util::{stream::BoxStream, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ChatSendRequest {
    content: String,
    client_msg_id: String,
    #[serde(default = "default_true")]
    training_mode: bool,
    generation: Option<Value>,
    #[serde(default = "default_mode")]
    mode: String,
    #[serde(default)]
    options_enabled: bool,
    #[serde(default = "default_hook")]
    hook_mode: String,
    #[serde(default)]
    session_id: Option<String>,
    /// 舞台幕后指令（导演备注 / 自动快捷回复）：只进本轮提示词，不入库。
    #[serde(default)]
    directives: Option<Vec<String>>,
}

const MAX_DIRECTIVES: usize = 3;
const MAX_DIRECTIVE_CHARS: usize = 1000;
const MAX_DIRECTIVES_TOTAL_CHARS: usize = 2000;

/// 清洗幕后指令：忽略空串，每条裁剪到 1000 字，最多 3 条，总长不超过 2000 字。
fn sanitize_directives(raw: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut total = 0usize;
    for item in raw {
        if out.len() >= MAX_DIRECTIVES { break; }
        let trimmed = item.trim();
        if trimmed.is_empty() { continue; }
        let remain = MAX_DIRECTIVES_TOTAL_CHARS.saturating_sub(total);
        if remain == 0 { break; }
        let limit = MAX_DIRECTIVE_CHARS.min(remain);
        let text: String = trimmed.chars().take(limit).collect();
        let text = text.trim_end().to_string();
        if text.is_empty() { continue; }
        total += text.chars().count();
        out.push(text);
    }
    out
}

fn default_true() -> bool { true }
fn default_mode() -> String { "chat".to_string() }
fn default_hook() -> String { "auto".to_string() }

// ---- A10：服务端校验回复长度与上下文预算入参 ----
const MAX_TOKENS_MIN: i64 = 1;
const MAX_TOKENS_MAX: i64 = 8192;
const PROMPT_BUDGET_MIN: i64 = 4000;
const PROMPT_BUDGET_MAX: i64 = 65536;

/// 校验生成入参：max_tokens 允许 1..8192；旧设置的 prompt_budget_tokens 低于 4000 自动提升到 4000，
/// 高于 65536 视为非法入参并返回中文错误。
pub(crate) fn normalize_generation_budget(max_tokens: i64, prompt_budget: i64) -> Result<(i64, i64), ApiError> {
    if !(MAX_TOKENS_MIN..=MAX_TOKENS_MAX).contains(&max_tokens) {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "generation_budget_invalid",
            "回复长度必须在 1 到 8192 之间",
        ));
    }
    if prompt_budget > PROMPT_BUDGET_MAX {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "generation_budget_invalid",
            "上下文预算必须在 4000 到 65536 之间",
        ));
    }
    Ok((max_tokens, prompt_budget.max(PROMPT_BUDGET_MIN)))
}

/// A10：读取 generation 里的整数字段。字段缺失（或整个 generation 为空）时返回 None 走默认值；
/// 字段存在但不是 JSON 整数（字符串、浮点、超大数、null 等）时返回中文 422，不再静默回退默认值。
pub(crate) fn generation_integer_field(gen: Option<&Value>, key: &str, label: &str) -> Result<Option<i64>, ApiError> {
    let Some(gen) = gen else { return Ok(None); };
    if gen.is_null() { return Ok(None); }
    let Some(obj) = gen.as_object() else {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "generation_budget_invalid",
            "generation 必须是 JSON 对象",
        ));
    };
    let Some(raw) = obj.get(key) else { return Ok(None); };
    raw.as_i64().map(Some).ok_or_else(|| ApiError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "generation_budget_invalid",
        format!("{label}必须是整数"),
    ))
}

/// 仅测试使用：串行化会改写 PROVIDERS_CONFIG / UPSTREAM_ALLOW_PRIVATE 等进程级环境变量的用例。
#[cfg(test)]
pub(crate) static PROVIDER_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

// ---- D1：出戏回复识别（方案 4.3：三条件同时满足，≤150 字 + 身份/政策词 + 拒绝词） ----
const OUT_OF_CHARACTER_MAX_CHARS: usize = 150;
const OOC_IDENTITY_OR_POLICY_WORDS: &[&str] = &[
    "ai", "人工智能", "语言模型", "大语言模型", "大模型", "角色扮演", "虚拟角色", "虚拟助手",
    "聊天机器人", "ai助手", "系统提示", "政策", "内容政策", "安全政策", "使用条款", "平台规则", "内容准则", "安全准则",
];
const OOC_REFUSAL_WORDS: &[&str] = &[
    "不能", "无法", "不可以", "没办法", "做不到", "恕不", "拒绝", "不便", "不允许", "不被允许",
    "无法满足", "不能满足", "无法完成", "不能完成", "不适合继续", "不宜继续",
];

/// 按 ASCII 单词边界匹配英文词，避免把 said 中的 "ai" 当成身份词。
fn contains_ascii_word(haystack: &str, needle: &str) -> bool {
    let mut start = 0usize;
    while let Some(pos) = haystack[start..].find(needle) {
        let idx = start + pos;
        let end = idx + needle.len();
        let left_ok = idx == 0
            || !haystack[..idx].chars().next_back().map(|c| c.is_ascii_alphanumeric()).unwrap_or(false);
        let right_ok = haystack[end..].chars().next().map(|c| !c.is_ascii_alphanumeric()).unwrap_or(true);
        if left_ok && right_ok { return true; }
        start = end;
    }
    false
}

/// D1：整条回复 ≤150 字，且同时含身份/政策类词与拒绝类词，才判为出戏回复。
pub(crate) fn is_out_of_character_reply(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.chars().count() > OUT_OF_CHARACTER_MAX_CHARS { return false; }
    let lower = trimmed.to_lowercase();
    let has_identity_or_policy = OOC_IDENTITY_OR_POLICY_WORDS.iter().any(|w| {
        if w.is_ascii() { contains_ascii_word(&lower, w) } else { lower.contains(w) }
    });
    let has_refusal = OOC_REFUSAL_WORDS.iter().any(|w| lower.contains(w));
    has_identity_or_policy && has_refusal
}

/// 在消息 structured_json 中写入失败标记，供提示词历史过滤排除该版本（D1）。
pub(crate) fn mark_out_of_character_reply(structured: &mut Value) {
    if !structured.is_object() { *structured = json!({}); }
    if let Some(obj) = structured.as_object_mut() {
        obj.insert("reply_failed".to_string(), json!("out_of_character"));
    }
}

fn env_i64(name: &str, default: i64) -> i64 {
    env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}
fn env_f64(name: &str, default: f64) -> f64 {
    env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn utc_now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn new_id(prefix: &str) -> String {
    format!("{prefix}_{}", random_hex(8))
}

#[derive(Clone, Deserialize, Debug)]
pub(crate) struct ProviderChannel {
    #[serde(rename = "type")]
    pub(crate) kind: String,
    pub(crate) base_url: String,
    pub(crate) api_key_env: String,
    pub(crate) default_model: String,
    #[serde(default = "default_timeout")]
    pub(crate) timeout_s: f64,
    #[serde(default = "default_true")]
    pub(crate) stream: bool,
    #[serde(default = "default_max_tokens_field")]
    pub(crate) max_tokens_field: String,
    #[serde(default)]
    pub(crate) extra_headers: HashMap<String, String>,
    #[serde(default)]
    pub(crate) fallback_profiles: Vec<String>,
    /// 仅对启用该开关的候选生效：请求附带 `"thinking":{"type":"disabled"}`。
    #[serde(default)]
    pub(crate) thinking_disabled: bool,
}

fn default_timeout() -> f64 { 60.0 }
fn default_max_tokens_field() -> String { "max_tokens".to_string() }

#[derive(Deserialize)]
struct ProvidersFile {
    main: ProviderChannel,
    #[serde(default)]
    extractor: Option<ProviderChannel>,
    #[serde(default)]
    profiles: HashMap<String, ProviderChannel>,
    #[serde(default)]
    active: HashMap<String, String>,
}

fn normalize_base_url(raw: &str) -> String {
    let mut value = raw.trim().trim_end_matches('/').to_string();
    if let Some(idx) = value.find("://") {
        let rest = &value[idx + 3..];
        if !rest.contains('/') {
            value.push_str("/v1");
        }
    }
    value
}

pub(crate) fn get_provider_key(name: &str) -> String {
    let path = env::var("PROVIDER_KEYS_FILE").unwrap_or_else(|_| "data/provider_keys.json".to_string());
    if let Ok(text) = std::fs::read_to_string(&path) {
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&text) {
            if let Some(v) = map.get(name).and_then(Value::as_str) {
                if !v.trim().is_empty() {
                    return v.trim().to_string();
                }
            }
        }
    }
    env::var(name).unwrap_or_default().trim().to_string()
}

fn provider_config_error() -> ApiError {
    ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "Provider configuration error")
}

fn read_providers_file() -> Result<ProvidersFile, ApiError> {
    let path = env::var("PROVIDERS_CONFIG").unwrap_or_else(|_| "config/providers.json".to_string());
    let text = std::fs::read_to_string(&path).map_err(|_| provider_config_error())?;
    serde_json::from_str(&text).map_err(|_| provider_config_error())
}

/// 用于去重的通道签名：base_url/key 环境变量/模型/timeout/stream/max_tokens_field/thinking_disabled/headers 全量且 headers 排序稳定。
fn candidate_signature(channel: &ProviderChannel) -> String {
    let mut headers: Vec<(String, String)> = channel.extra_headers.iter()
        .map(|(k, v)| (k.to_ascii_lowercase(), v.clone())).collect();
    headers.sort();
    format!("{}\n{}\n{}\n{}\n{}\n{}\n{}\n{:?}",
        channel.base_url, channel.api_key_env, channel.default_model,
        channel.timeout_s, channel.stream, channel.max_tokens_field, channel.thinking_disabled, headers)
}

fn prepare_provider_candidate(mut channel: ProviderChannel, allow_private: bool) -> Result<ProviderChannel, ApiError> {
    channel.base_url = normalize_base_url(&channel.base_url);
    crate::providers::validate_base_url_with(&channel.base_url, allow_private)?;
    Ok(channel)
}

/// 从已解析的配置构造候选列表：主通道 + 主通道（当前有效 profile 或通道本体）的 fallback_profiles。
/// 只解析一层，fallback 档案内的 fallback_profiles 不递归；逐项校验 base_url，去重保序，最多 1+3。
fn resolve_candidates_from_file(file: &ProvidersFile, channel_name: &str, allow_private: bool) -> Result<Vec<ProviderChannel>, ApiError> {
    let (primary_raw, primary_name) = if let Some(name) = file.active.get(channel_name) {
        let profile = file.profiles.get(name).cloned().ok_or_else(provider_config_error)?;
        (profile, Some(name.clone()))
    } else if channel_name == "extractor" {
        (file.extractor.clone().ok_or_else(provider_config_error)?, None)
    } else {
        (file.main.clone(), None)
    };
    if primary_raw.kind != "openai" {
        return Err(ApiError::new(
            StatusCode::NOT_IMPLEMENTED,
            "adapter_not_implemented",
            format!("Provider type '{}' is not implemented", primary_raw.kind),
        ));
    }
    let primary = prepare_provider_candidate(primary_raw, allow_private)?;
    let mut out: Vec<ProviderChannel> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let primary_sig = candidate_signature(&primary);
    seen.push(primary_sig);
    out.push(primary.clone());

    let mut fallback_names: Vec<String> = Vec::new();
    for name in &primary.fallback_profiles {
        let name = name.trim();
        // 运行时也过滤自引用，避免占用 1+3 的备用名额。
        if name.is_empty() || primary_name.as_deref() == Some(name) || fallback_names.iter().any(|n| n.as_str() == name) { continue; }
        fallback_names.push(name.to_string());
        if fallback_names.len() >= crate::providers::MAX_FALLBACK_PROFILES { break; }
    }
    for name in fallback_names {
        let Some(raw) = file.profiles.get(&name).cloned() else { continue; };
        if raw.kind != "openai" { continue; }
        let Ok(candidate) = prepare_provider_candidate(raw, allow_private) else { continue; };
        let sig = candidate_signature(&candidate);
        if seen.iter().any(|s| s == &sig) { continue; }
        seen.push(sig);
        out.push(candidate);
    }
    Ok(out)
}

/// 按主通道 + 其 fallback_profiles 顺序返回完整候选（各候选使用自己的全部配置）。
pub(crate) fn resolve_provider_candidates(channel_name: &str) -> Result<Vec<ProviderChannel>, ApiError> {
    let file = read_providers_file()?;
    resolve_candidates_from_file(&file, channel_name, crate::providers::allow_private())
}

/// 兼容旧调用：只返回第一个候选（主通道）。
#[allow(dead_code)]
pub(crate) fn resolve_provider(channel_name: &str) -> Result<ProviderChannel, ApiError> {
    resolve_provider_candidates(channel_name)?.into_iter().next().ok_or_else(provider_config_error)
}

fn upstream_error_detail(body_text: &str) -> String {
    if let Ok(value) = serde_json::from_str::<Value>(body_text) {
        if let Some(msg) = value.get("error").and_then(|e| e.get("message")).and_then(Value::as_str)
            .or_else(|| value.get("error").and_then(Value::as_str))
            .or_else(|| value.get("message").and_then(Value::as_str))
        {
            return msg.to_string();
        }
    }
    body_text.to_string()
}

/// 截断并脱敏上游错误文本，避免回显候选自己的 API Key。
pub(crate) fn redact_upstream_text(raw: &str, key: &str) -> String {
    let mut text = raw.replace(['\n', '\r'], " ");
    let key = key.trim();
    if !key.is_empty() { text = text.replace(key, "***"); }
    let text = text.trim();
    if text.chars().count() > 240 {
        text.chars().take(240).collect::<String>().trim_end().to_string()
    } else {
        text.to_string()
    }
}

async fn upstream_http_detail(resp: reqwest::Response, key: &str) -> String {
    let status = resp.status().as_u16();
    let body = resp.text().await.unwrap_or_default();
    let detail = redact_upstream_text(&upstream_error_detail(&body), key);
    if detail.is_empty() { format!("HTTP {status}") } else { format!("HTTP {status}: {detail}") }
}

/// failover 共享总预算使用 `ILLM_FAILOVER_BUDGET_S`（秒），不读取 `FAILOVER_BUDGET_S`。
/// 未配置/非法时默认 120 秒；正值下限 1 秒；上限 1 小时，防止异常环境值造成溢出或长期阻塞。
const FAILOVER_BUDGET_ENV: &str = "ILLM_FAILOVER_BUDGET_S";
const FAILOVER_BUDGET_DEFAULT_S: f64 = 120.0;
const FAILOVER_BUDGET_MIN_S: f64 = 1.0;
const FAILOVER_BUDGET_MAX_S: f64 = 3600.0;

fn parse_failover_budget_secs(raw: Option<&str>) -> f64 {
    raw.and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value > 0.0)
        .map(|value| value.clamp(FAILOVER_BUDGET_MIN_S, FAILOVER_BUDGET_MAX_S))
        .unwrap_or(FAILOVER_BUDGET_DEFAULT_S)
}

/// 显式非零 timeout_cap 优先作为总预算；否则用环境变量或默认值。
/// Some(Duration::ZERO) 沿用旧的“未设置”语义，回退到环境变量/默认值。
fn failover_budget_with_env(timeout_cap: Option<Duration>, raw_env: Option<&str>) -> Duration {
    if let Some(cap) = timeout_cap {
        if !cap.is_zero() { return cap; }
    }
    Duration::from_secs_f64(parse_failover_budget_secs(raw_env))
}

fn resolve_failover_budget(timeout_cap: Option<Duration>) -> Duration {
    let raw = env::var(FAILOVER_BUDGET_ENV).ok();
    failover_budget_with_env(timeout_cap, raw.as_deref())
}

fn candidate_own_timeout(candidate: &ProviderChannel) -> Duration {
    Duration::from_secs_f64(candidate.timeout_s.max(1.0))
}

fn failover_deadline(now: Instant, timeout_cap: Option<Duration>) -> Instant {
    now.checked_add(resolve_failover_budget(timeout_cap)).unwrap_or(now)
}

/// 共享截止时间前剩余的预算；已到期（含正好等于 deadline）返回 None。
fn remaining_failover_budget(deadline: Instant, now: Instant) -> Option<Duration> {
    deadline.checked_duration_since(now).filter(|left| !left.is_zero())
}

/// 非流式候选本次可用的请求超时：`min(候选自身 timeout, deadline-now)`。
/// None 表示共享预算已耗尽，应记录 timeout 并停止，不再发请求。
fn candidate_budget_timeout(
    candidate: &ProviderChannel,
    deadline: Instant,
    now: Instant,
) -> Option<Duration> {
    let remaining = remaining_failover_budget(deadline, now)?;
    Some(candidate_own_timeout(candidate).min(remaining))
}

/// 非流式 chat completion 响应是否包含至少一个可用的 choice。
/// 拍板结论②：200 + 合法 JSON 但缺少 choices（或 choices 为空/非数组）视为候选不可用。
fn has_usable_choices(body: &Value) -> bool {
    body.get("choices").and_then(Value::as_array).map(|items| !items.is_empty()).unwrap_or(false)
}

fn final_failover_error(failures: &[String], http_retry_code: Option<&'static str>, saw_connect_error: bool, saw_not_configured: bool) -> ApiError {
    let code = http_retry_code.unwrap_or(if saw_connect_error {
        "bad_response"
    } else if saw_not_configured {
        "upstream_not_configured"
    } else {
        "bad_response"
    });
    let message = if failures.is_empty() {
        "All provider candidates failed".to_string()
    } else {
        format!("All provider candidates failed: {}", failures.join("; "))
    };
    ApiError::new(StatusCode::BAD_GATEWAY, code, message)
}

/// 共享非流式 failover 发送：逐个候选尝试；连接错误/超时/429/5xx、200 非法 JSON、
/// 200 合法 JSON 但缺少 choices（含空数组）时切换下一个；其他 4xx 配置/请求错误立即返回，不切换。
/// 每个候选使用自己的 base_url/key/model/timeout/headers/max_tokens_field。
/// 每个候选最多尝试一次，候选总数最多 1+3，总等待有界。
pub(crate) async fn chat_completion_failover<F>(
    channel_name: &str,
    timeout_cap: Option<Duration>,
    build_payload: F,
) -> Result<(Value, ProviderChannel), ApiError>
where
    F: Fn(&ProviderChannel) -> Value,
{
    let candidates = resolve_provider_candidates(channel_name)?;
    chat_completion_failover_candidates(&candidates, timeout_cap, build_payload).await
}

pub(crate) async fn chat_completion_failover_candidates<F>(
    candidates: &[ProviderChannel],
    timeout_cap: Option<Duration>,
    build_payload: F,
) -> Result<(Value, ProviderChannel), ApiError>
where
    F: Fn(&ProviderChannel) -> Value,
{
    let deadline = failover_deadline(Instant::now(), timeout_cap);
    chat_completion_failover_candidates_with_deadline(candidates, deadline, build_payload).await
}

/// 与 `chat_completion_failover_candidates` 相同，但注入共享截止时间，便于确定性测试预算耗尽。
async fn chat_completion_failover_candidates_with_deadline<F>(
    candidates: &[ProviderChannel],
    deadline: Instant,
    build_payload: F,
) -> Result<(Value, ProviderChannel), ApiError>
where
    F: Fn(&ProviderChannel) -> Value,
{
    if candidates.is_empty() { return Err(provider_config_error()); }
    let mut failures: Vec<String> = Vec::new();
    let mut http_retry_code: Option<&'static str> = None;
    let mut saw_connect_error = false;
    let mut saw_not_configured = false;
    for (idx, candidate) in candidates.iter().enumerate() {
        // 共享总预算先于任何候选配置检查：到期后记录 timeout 并停止，不再尝试后续候选。
        let timeout = match candidate_budget_timeout(candidate, deadline, Instant::now()) {
            Some(timeout) => timeout,
            None => {
                saw_connect_error = true;
                failures.push(format!("candidate {}: timeout", idx + 1));
                break;
            }
        };
        if candidate.kind != "openai" {
            failures.push(format!("candidate {}: adapter_not_implemented", idx + 1));
            continue;
        }
        let key = get_provider_key(&candidate.api_key_env);
        if key.is_empty() {
            saw_not_configured = true;
            failures.push(format!("candidate {}: upstream_not_configured", idx + 1));
            continue;
        }
        let client = match reqwest::Client::builder().timeout(timeout).build() {
            Ok(c) => c,
            Err(_) => { failures.push(format!("candidate {}: client_error", idx + 1)); continue; }
        };
        let url = format!("{}/chat/completions", candidate.base_url.trim_end_matches('/'));
        let mut request = client.post(&url)
            .header("Authorization", format!("Bearer {key}"))
            .header("Content-Type", "application/json")
            .header("Accept", "application/json");
        for (name, value) in &candidate.extra_headers { request = request.header(name, value); }
        let mut payload = build_payload(candidate);
        apply_thinking_disabled(&mut payload, candidate);
        match request.json(&payload).send().await {
            Ok(resp) if resp.status().is_success() => {
                let body_text = match resp.text().await {
                    Ok(text) => text,
                    Err(err) => {
                        saw_connect_error = true;
                        failures.push(format!("candidate {}: {}", idx + 1, if err.is_timeout() { "timeout" } else { "connect_error" }));
                        continue;
                    }
                };
                match serde_json::from_str::<Value>(&body_text) {
                    Ok(body) if has_usable_choices(&body) => return Ok((body, candidate.clone())),
                    Ok(_) => {
                        // 拍板结论②：200 且 JSON 合法但没有 choices（含空数组）也视为不可用，切换下一候选。
                        saw_connect_error = true;
                        failures.push(format!("candidate {}: no_choices", idx + 1));
                    }
                    Err(_) => {
                        // 非法 JSON（HTML/截断等）：记失败并按既有语义切换下一候选。
                        saw_connect_error = true;
                        failures.push(format!("candidate {}: invalid_json", idx + 1));
                    }
                }
            }
            Ok(resp) => {
                let status = resp.status().as_u16();
                let detail = upstream_http_detail(resp, &key).await;
                if status == 429 || status >= 500 {
                    http_retry_code = Some(if status == 429 { "upstream_429" } else { "upstream_5xx" });
                    failures.push(format!("candidate {}: {} ({})", idx + 1, if status == 429 { "upstream_429" } else { "upstream_5xx" }, detail));
                    continue;
                }
                return Err(ApiError::new(StatusCode::BAD_GATEWAY, "upstream_4xx", format!("Upstream provider returned {detail}")));
            }
            Err(err) => {
                saw_connect_error = true;
                failures.push(format!("candidate {}: {}", idx + 1, if err.is_timeout() { "timeout" } else { "connect_error" }));
            }
        }
    }
    Err(final_failover_error(&failures, http_retry_code, saw_connect_error, saw_not_configured))
}

/// 流式请求锁定后的上游状态：first_delta 是首个有效文本 token（或非流式完整正文）。
pub(crate) struct LockedUpstream {
    pub(crate) candidate: ProviderChannel,
    pub(crate) first_delta: Option<String>,
    pub(crate) finish_reason: Option<String>,
    pub(crate) stream: Option<BoxStream<'static, reqwest::Result<Bytes>>>,
    pub(crate) pending: Vec<u8>,
    pub(crate) usage: StreamUsage,
}

enum PreadResult {
    Token {
        delta: String,
        finish_reason: Option<String>,
        stream: BoxStream<'static, reqwest::Result<Bytes>>,
        pending: Vec<u8>,
        usage: StreamUsage,
    },
    Finished { finish_reason: Option<String>, usage: StreamUsage },
    /// 首 token 前连接错误/超时：可切换下一个候选。
    Retryable(&'static str),
    /// 首 token 前上游返回 error 帧：记失败并切换下一候选。
    StreamError,
}

/// 从缓冲头部取出一个完整 SSE 帧（兼容 `\n\n`、`\r\n\r\n` 及混合行尾）；不足一帧时保留剩余字节并返回 None。
fn pop_sse_frame(pending: &mut Vec<u8>) -> Option<UpFrame> {
    // 同时匹配 LF / CRLF 的空行以及两种行尾混用（`\n\r\n`、`\r\n\n`），取最早出现的帧边界。
    let delims: [&[u8]; 4] = [b"\n\n", b"\r\n\r\n", b"\n\r\n", b"\r\n\n"];
    let mut boundary: Option<(usize, usize)> = None;
    for delim in delims {
        if let Some(pos) = pending.windows(delim.len()).position(|w| w == delim) {
            if boundary.map(|(earliest, _)| pos < earliest).unwrap_or(true) {
                boundary = Some((pos, delim.len()));
            }
        }
    }
    let (pos, sep_len) = boundary?;
    let frame_bytes: Vec<u8> = pending.drain(..pos + sep_len).collect();
    let frame = String::from_utf8_lossy(&frame_bytes[..pos]);
    // 帧内统一为 LF，避免行尾 `\r` 残留导致 data 行解析失败。
    let frame = frame.replace("\r\n", "\n").replace('\r', "");
    Some(parse_upstream_frame(&frame))
}

/// 读取 SSE 直到首个有效文本 token；首 token 前连接错误/超时/error 帧/无任何有效帧的空流由调用方切换候选；
/// 首 token 后由调用方直接消费，不再重试或切换。
async fn pread_sse_first_token(response: reqwest::Response) -> PreadResult {
    let mut stream = response.bytes_stream().boxed();
    let mut pending: Vec<u8> = Vec::new();
    let mut usage = StreamUsage::default();
    // 是否收到过有效帧（无 finish 的 usage 也算有效帧，保留其用量）。
    let mut saw_effective_frame = false;
    loop {
        match stream.next().await {
            None => {
                if !pending.is_empty() {
                    let frame = String::from_utf8_lossy(&pending);
                    match parse_upstream_frame(&frame) {
                        UpFrame::Delta { text, finish_reason, usage: frame_usage } => {
                            usage.merge(frame_usage.unwrap_or_default());
                            return PreadResult::Token { delta: text, finish_reason, stream, pending: Vec::new(), usage };
                        }
                        UpFrame::End => return PreadResult::Finished { finish_reason: Some("stop".to_string()), usage },
                        UpFrame::Done(reason) => return PreadResult::Finished { finish_reason: reason, usage },
                        UpFrame::Usage { usage: frame_usage, finish_reason } => {
                            usage.merge(frame_usage);
                            saw_effective_frame = true;
                            if let Some(reason) = finish_reason { return PreadResult::Finished { finish_reason: Some(reason), usage }; }
                        }
                        UpFrame::Error => return PreadResult::StreamError,
                        UpFrame::Ignore => {}
                    }
                }
                // EOF 且从未收到任何有效帧（无 delta、无 finish、无 usage）：不是可锁定的空回复，
                // 而是 200 但 body 不是 SSE（或空 body）的不可用响应，交给调用方切换下一候选。
                if !saw_effective_frame {
                    return PreadResult::Retryable("empty_stream");
                }
                return PreadResult::Finished { finish_reason: None, usage };
            }
            Some(Err(err)) => {
                return PreadResult::Retryable(if err.is_timeout() { "timeout" } else { "connect_error" });
            }
            Some(Ok(chunk)) => {
                pending.extend_from_slice(&chunk);
                while let Some(frame) = pop_sse_frame(&mut pending) {
                    match frame {
                        UpFrame::Delta { text, finish_reason, usage: frame_usage } => {
                            usage.merge(frame_usage.unwrap_or_default());
                            return PreadResult::Token { delta: text, finish_reason, stream, pending, usage };
                        }
                        UpFrame::End => return PreadResult::Finished { finish_reason: Some("stop".to_string()), usage },
                        UpFrame::Done(reason) => return PreadResult::Finished { finish_reason: reason, usage },
                        UpFrame::Usage { usage: frame_usage, finish_reason } => {
                            usage.merge(frame_usage);
                            saw_effective_frame = true;
                            if let Some(reason) = finish_reason { return PreadResult::Finished { finish_reason: Some(reason), usage }; }
                        }
                        UpFrame::Error => return PreadResult::StreamError,
                        UpFrame::Ignore => {}
                    }
                }
            }
        }
    }
}

enum OpenAttempt {
    Locked(LockedUpstream),
    HttpError(reqwest::Response),
    Retryable(&'static str),
    StreamError,
    InvalidJson(usize),
    NoChoices(usize, Value),
}

/// 共享流式/非流式建立上游连接：逐候选尝试并从每个候选自己的配置构造请求。
/// 某候选 2xx 后若在收到首个有效 token 前遇到连接/超时/error 帧/非法 JSON/无可用 choices/空流（非 SSE）等不可用响应，
/// 则记失败并切换下一个候选；一旦锁定首个 token 即返回。最后一个候选的空流与无 choices 保持既有“锁定空流”语义。
/// 共享预算只限制连接+首 token 预读阶段；锁定后返回的 stream 仍只遵循 reqwest 自身超时语义。
pub(crate) async fn open_stream_upstream_candidates<F>(
    candidates: &[ProviderChannel],
    timeout_cap: Option<Duration>,
    build_payload: F,
) -> Result<LockedUpstream, ApiError>
where
    F: Fn(&ProviderChannel) -> Value,
{
    let deadline = failover_deadline(Instant::now(), timeout_cap);
    open_stream_upstream_candidates_with_deadline(candidates, deadline, build_payload).await
}

async fn open_stream_upstream_candidates_with_deadline<F>(
    candidates: &[ProviderChannel],
    deadline: Instant,
    build_payload: F,
) -> Result<LockedUpstream, ApiError>
where
    F: Fn(&ProviderChannel) -> Value,
{
    if candidates.is_empty() { return Err(provider_config_error()); }
    let mut failures: Vec<String> = Vec::new();
    let mut http_retry_code: Option<&'static str> = None;
    let mut saw_connect_error = false;
    let mut saw_not_configured = false;
    'candidate: for (idx, candidate) in candidates.iter().enumerate() {
        // 共享总预算先于任何候选配置检查：到期后记录 timeout 并停止，不再尝试后续候选。
        if remaining_failover_budget(deadline, Instant::now()).is_none() {
            saw_connect_error = true;
            failures.push(format!("candidate {}: timeout", idx + 1));
            break;
        }
        if candidate.kind != "openai" {
            failures.push(format!("candidate {}: adapter_not_implemented", idx + 1));
            continue;
        }
        let key = get_provider_key(&candidate.api_key_env);
        if key.is_empty() {
            saw_not_configured = true;
            failures.push(format!("candidate {}: upstream_not_configured", idx + 1));
            continue;
        }
        // reqwest timeout 保持候选自身语义；连接+首 token 预读的共享预算由外层 timeout 限制。
        // 锁定的 stream 在 timeout 返回后不再被外层 timeout 包裹，长回复不会被共享预算截断。
        let client = match reqwest::Client::builder().timeout(candidate_own_timeout(candidate)).build() {
            Ok(c) => c,
            Err(_) => { failures.push(format!("candidate {}: client_error", idx + 1)); continue; }
        };
        let url = format!("{}/chat/completions", candidate.base_url.trim_end_matches('/'));
        let mut payload = build_payload(candidate);
        apply_thinking_disabled(&mut payload, candidate);
        // 仅在流式请求带 stream_options；若上游 400/422 明确不接受，则去掉该字段对同一候选重试一次。
        let mut allow_stream_options_retry = candidate.stream && payload.get("stream_options").is_some();
        let attempt = 'transport: loop {
            let remaining = match remaining_failover_budget(deadline, Instant::now()) {
                Some(left) => left,
                None => {
                    saw_connect_error = true;
                    failures.push(format!("candidate {}: timeout", idx + 1));
                    continue 'candidate;
                }
            };
            let attempt = tokio::time::timeout(remaining, async {
                let mut request = client.post(&url)
                    .header("Authorization", format!("Bearer {key}"))
                    .header("Content-Type", "application/json")
                    .header("Accept", if candidate.stream { "text/event-stream" } else { "application/json" });
                for (name, value) in &candidate.extra_headers { request = request.header(name, value); }
                match request.json(&payload).send().await {
                    Ok(resp) if resp.status().is_success() => {
                        if candidate.stream {
                            match pread_sse_first_token(resp).await {
                                PreadResult::Token { delta, finish_reason, stream, pending, usage } => {
                                    OpenAttempt::Locked(LockedUpstream {
                                        candidate: candidate.clone(),
                                        first_delta: Some(delta),
                                        finish_reason,
                                        stream: Some(stream),
                                        pending,
                                        usage,
                                    })
                                }
                                PreadResult::Finished { finish_reason, usage } => OpenAttempt::Locked(LockedUpstream {
                                    candidate: candidate.clone(),
                                    first_delta: None,
                                    finish_reason,
                                    stream: None,
                                    pending: Vec::new(),
                                    usage,
                                }),
                                PreadResult::Retryable(reason) => OpenAttempt::Retryable(reason),
                                PreadResult::StreamError => OpenAttempt::StreamError,
                            }
                        } else {
                            match resp.text().await {
                                Ok(body_text) => match serde_json::from_str::<Value>(&body_text) {
                                    Ok(body) if has_usable_choices(&body) => {
                                        let first_delta = extract_nonstream_content(&body).filter(|s| !s.is_empty());
                                        let finish_reason = body.get("choices").and_then(|c| c.get(0)).and_then(|c| c.get("finish_reason")).and_then(Value::as_str).map(str::to_string);
                                        OpenAttempt::Locked(LockedUpstream {
                                            candidate: candidate.clone(),
                                            first_delta,
                                            finish_reason,
                                            stream: None,
                                            pending: Vec::new(),
                                            usage: parse_usage_object(&body).unwrap_or_default(),
                                        })
                                    }
                                    Ok(body) => OpenAttempt::NoChoices(idx + 1, body),
                                    Err(_) => OpenAttempt::InvalidJson(idx + 1),
                                },
                                Err(err) => OpenAttempt::Retryable(if err.is_timeout() { "timeout" } else { "connect_error" }),
                            }
                        }
                    }
                    Ok(resp) => OpenAttempt::HttpError(resp),
                    Err(err) => OpenAttempt::Retryable(if err.is_timeout() { "timeout" } else { "connect_error" }),
                }
            }).await;
            let attempt = match attempt {
                Ok(attempt) => attempt,
                Err(_) => {
                    saw_connect_error = true;
                    failures.push(format!("candidate {}: timeout", idx + 1));
                    continue 'candidate;
                }
            };
            if let OpenAttempt::HttpError(resp) = &attempt {
                if allow_stream_options_retry && matches!(resp.status().as_u16(), 400 | 422) {
                    allow_stream_options_retry = false;
                    payload = build_payload(candidate);
                    apply_thinking_disabled(&mut payload, candidate);
                    if let Some(obj) = payload.as_object_mut() { obj.remove("stream_options"); }
                    continue 'transport;
                }
            }
            break 'transport attempt;
        };
        match attempt {
            OpenAttempt::Locked(locked) => return Ok(locked),
            OpenAttempt::Retryable(reason) => {
                // 已是最后一个候选且空流（EOF 且没有任何有效 SSE 帧）：保持既有“锁定空流”语义，
                // 由上层按“模型没有返回正文”（upstream_bad_response）收尾；否则记失败并切换下一候选。
                if reason == "empty_stream" && idx + 1 == candidates.len() {
                    return Ok(LockedUpstream {
                        candidate: candidate.clone(),
                        first_delta: None,
                        finish_reason: None,
                        stream: None,
                        pending: Vec::new(),
                        usage: StreamUsage::default(),
                    });
                }
                saw_connect_error = true;
                failures.push(format!("candidate {}: {}", idx + 1, reason));
            }
            OpenAttempt::StreamError => {
                // 首 token 前收到 SSE error 帧：记失败并切换下一候选；首 token 之后不经过本路径。
                saw_connect_error = true;
                failures.push(format!("candidate {}: stream_error", idx + 1));
            }
            OpenAttempt::InvalidJson(n) => {
                // 流式建立路径中非流式候选的 200 非法 JSON：记失败并切换下一候选。
                saw_connect_error = true;
                failures.push(format!("candidate {}: invalid_json", n));
            }
            OpenAttempt::NoChoices(n, body) => {
                // 拍板结论②：流式建立路径中非流式候选 200 合法 JSON 但没有可用 choices（缺失/非数组/空数组）。
                // 已是最后一个候选时保持既有“锁定空流”语义（由上层报模型没有返回正文）；否则记失败并切换下一候选。
                if idx + 1 == candidates.len() {
                    let first_delta = extract_nonstream_content(&body).filter(|s| !s.is_empty());
                    let finish_reason = body.get("choices").and_then(|c| c.get(0)).and_then(|c| c.get("finish_reason")).and_then(Value::as_str).map(str::to_string);
                    return Ok(LockedUpstream {
                        candidate: candidate.clone(),
                        first_delta,
                        finish_reason,
                        stream: None,
                        pending: Vec::new(),
                        usage: parse_usage_object(&body).unwrap_or_default(),
                    });
                }
                saw_connect_error = true;
                failures.push(format!("candidate {}: no_choices", n));
            }
            OpenAttempt::HttpError(resp) => {
                let status = resp.status().as_u16();
                if status == 429 || status >= 500 {
                    let retry_code = if status == 429 { "upstream_429" } else { "upstream_5xx" };
                    http_retry_code = Some(retry_code);
                    let detail = match remaining_failover_budget(deadline, Instant::now()) {
                        Some(left) => match tokio::time::timeout(left, upstream_http_detail(resp, &key)).await {
                            Ok(detail) => Some(detail),
                            Err(_) => None,
                        },
                        None => None,
                    };
                    match detail {
                        Some(detail) => failures.push(format!("candidate {}: {} ({})", idx + 1, retry_code, detail)),
                        None => {
                            saw_connect_error = true;
                            failures.push(format!("candidate {}: timeout", idx + 1));
                            break;
                        }
                    }
                    continue;
                }
                // 4xx 不切候选；错误体读取也限制在剩余预算内，超时只返回状态，不改变“不切换”语义。
                let detail = match remaining_failover_budget(deadline, Instant::now()) {
                    Some(left) => match tokio::time::timeout(left, upstream_http_detail(resp, &key)).await {
                        Ok(detail) => detail,
                        Err(_) => format!("HTTP {status}"),
                    },
                    None => format!("HTTP {status}"),
                };
                return Err(ApiError::new(StatusCode::BAD_GATEWAY, "upstream_4xx", format!("Upstream provider returned {detail}")));
            }
        }
    }
    Err(final_failover_error(&failures, http_retry_code, saw_connect_error, saw_not_configured))
}

/// 候选级“关闭深度思考”：仅在该候选启用时覆盖 payload["thinking"]；
/// 未启用时不碰调用方已有的 thinking（例如抽取请求显式传入的 disabled）。
fn apply_thinking_disabled(payload: &mut Value, channel: &ProviderChannel) {
    if channel.thinking_disabled {
        payload["thinking"] = json!({"type": "disabled"});
    }
}

/// 主聊流式/非流式 payload 构造：model、stream、max_tokens 字段名都随候选变化。
fn build_stream_payload(channel: &ProviderChannel, messages: &[Value], temperature: f64, max_tokens: i64, generation: Option<&Value>) -> Value {
    let mut payload = json!({
        "model": channel.default_model,
        "messages": messages,
        "stream": channel.stream,
        "temperature": temperature,
    });
    if channel.stream {
        // E1：流式请求显式要求上游在末尾返回 usage（不支持该参数的供应商在 open 层 400/422 时自动去掉重试一次）。
        payload["stream_options"] = json!({"include_usage": true});
    }
    if channel.max_tokens_field == "max_completion_tokens" {
        payload["max_completion_tokens"] = json!(max_tokens);
    } else {
        payload["max_tokens"] = json!(max_tokens);
    }
    if let Some(g) = generation {
        for key in ["top_p", "frequency_penalty", "presence_penalty"] {
            if let Some(v) = g.get(key).and_then(Value::as_f64) { payload[key] = json!(v); }
        }
    }
    apply_thinking_disabled(&mut payload, channel);
    payload
}

struct PreparedTurn {
    turn_id: String,
    user_message_id: String,
    chat_id: String,
    seq: i64,
    messages: Vec<Value>,
    /// A3：本轮实际允许的回复长度上限（放不下提示词时自动缩短，最低 256）。
    max_tokens: i64,
    /// 本轮是否处于成人开启态（唯一口径 effective_nsfw）；关闭态用于输入拦截与输出兜底。
    nsfw_active: bool,
}


pub(crate) fn append_options_to_history(content: String, structured_json: Option<String>) -> String {
    let Some(raw) = structured_json else { return content; };
    let Ok(value) = serde_json::from_str::<Value>(&raw) else { return content; };
    let options: Vec<String> = value.get("options").and_then(Value::as_array).cloned().unwrap_or_default()
        .into_iter().filter_map(|v| v.as_str().map(str::trim).map(str::to_string)).filter(|s| !s.is_empty()).take(4).collect();
    if options.is_empty() { return content; }
    let list = options.iter().enumerate().map(|(i, o)| format!("{}. {}", i + 1, o)).collect::<Vec<_>>().join("；");
    format!("{content}\n[上一轮给出的选项（仅供理解对方回复编号，不要在正文重复）：{list}]")
}

fn parse_option_list(inner: &str) -> Vec<String> {
    inner.split(|c| c == '；' || c == ';').filter_map(|part| {
        let trimmed = part.trim();
        let stripped = trimmed.trim_start_matches(|c: char| c.is_ascii_digit())
            .trim_start_matches(|c| matches!(c, '.' | '、' | '．')).trim();
        if stripped.is_empty() { None } else { Some(stripped.chars().take(120).collect::<String>()) }
    }).take(4).collect()
}

fn inline_options_inner(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    if let Some(rest) = trimmed.strip_prefix("[本条回复给出的选项：")
        .or_else(|| trimmed.strip_prefix("[本条回复给出的选项:")) {
        return rest.strip_suffix(']');
    }
    if let Some(rest) = trimmed.strip_prefix("[上一轮给出的选项") {
        let rest = rest.strip_suffix(']')?;
        return rest.split_once('：').or_else(|| rest.split_once(':')).map(|(_, r)| r.trim());
    }
    None
}

/// 从正文移除模型误写的选项行，并返回可复用的选项列表。
pub(crate) fn split_inline_options(text: &str) -> (String, Vec<String>) {
    let mut kept = Vec::new();
    let mut found = Vec::new();
    for line in text.lines() {
        if let Some(inner) = inline_options_inner(line) {
            let options = parse_option_list(inner);
            if options.len() >= 2 { found = options; continue; }
        }
        kept.push(line);
    }
    (kept.join("\n").trim_end().to_string(), found)
}

/// A1/A2 共用历史过滤规则（查询中 messages 别名必须为 m）：
/// 1. 同一版本组（COALESCE(version_group, id)）只保留 version_no 最大的一版，同号取 created_at/id 较新者；
/// 2. 失败/取消回合的原始半截回复不进提示词；该组后续重新生成/编辑出的更新版本照常参与判断；
/// 3. D1 标为失败的回复（structured_json.reply_failed=out_of_character）不进提示词。
pub(crate) const PROMPT_HISTORY_FILTER_SQL: &str = r#"
        NOT EXISTS (
            SELECT 1 FROM messages mx
            WHERE mx.chat_id = m.chat_id AND mx.character_id = m.character_id
              AND COALESCE(NULLIF(mx.version_group, ''), mx.id) = COALESCE(NULLIF(m.version_group, ''), m.id)
              AND (
                COALESCE(mx.version_no, 1) > COALESCE(m.version_no, 1)
                OR (
                  COALESCE(mx.version_no, 1) = COALESCE(m.version_no, 1)
                  AND (mx.created_at > m.created_at OR (mx.created_at = m.created_at AND mx.id > m.id))
                )
              )
        )
        AND NOT (
            m.role = 'assistant'
            AND (
                COALESCE(CASE WHEN json_valid(m.structured_json) THEN json_extract(m.structured_json, '$.reply_failed') END, '') = 'out_of_character'
                OR EXISTS (
                    SELECT 1 FROM turns t
                    WHERE t.id = m.turn_id
                      AND t.status IN ('failed', 'cancelled')
                      AND (COALESCE(m.version_no, 1) <= 1 OR t.assistant_message_id = m.id)
                )
            )
        )
"#;

fn recent_normal_history(conn: &Connection, character_id: &str, limit: i64) -> Result<Vec<(String, String)>, rusqlite::Error> {
    let normal_chat: Option<String> = conn.query_row(
        "SELECT id FROM chats WHERE character_id = ? AND kind = 'normal' ORDER BY updated_at DESC, created_at DESC, id DESC LIMIT 1",
        params![character_id], |row| row.get(0)
    ).optional()?;
    let Some(normal_chat_id) = normal_chat else { return Ok(Vec::new()); };
    let sql = format!(
        "SELECT m.role, m.content, m.structured_json FROM messages m \
         WHERE m.chat_id = ? AND m.character_id = ? AND m.role IN ('user','assistant') \
           AND {} ORDER BY m.created_at DESC, m.id DESC LIMIT ?",
        PROMPT_HISTORY_FILTER_SQL
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![normal_chat_id, character_id, limit], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, Option<String>>(2)?))
    })?.collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let history = rows.into_iter().rev().filter_map(|(role, text, structured)| {
        let (clean, _) = clean_message_content(text, None);
        if clean.trim().is_empty() { None } else {
            let clean = if role == "assistant" { append_options_to_history(clean, structured) } else { clean };
            Some((role, clean))
        }
    }).collect();
    Ok(history)
}

pub(crate) async fn generate_and_store_theater_opening(state: &AppState, character_id: &str, chat_id: &str) -> Result<(), ApiError> {
    let db_path = state.db_path.clone();
    let cid = character_id.to_string();
    let chat = chat_id.to_string();
    let cid_for_prompt = cid.clone();
    let chat_for_prompt = chat.clone();
    let (messages, effective_max) = tokio::task::spawn_blocking(move || -> Result<(Vec<Value>, i64), ApiError> {
        let conn = open_conn(&db_path)?;
        let history = recent_normal_history(&conn, &cid_for_prompt, 20)?;
        let instruction = "请根据你们最近的普通聊天记录，自然开启舞台的第一幕。以角色自己的口吻写一段开场白，直接进入情境；开场白要自然写出时间、地点和 1–2 处环境氛围（光线、声音、气味、温度或物件），与动作和情绪融合；不要复述聊天记录，不要解释规则，不要提到舞台、系统、玩家或AI。正文只写开场白。";
        crate::prompt::build_messages_with_effective_budget(&conn, &cid_for_prompt, Some(&chat_for_prompt), instruction, &history, "story", true, "auto", Some(8000), Some(800), &[])
    }).await.map_err(|_| ApiError::internal())??;
    let (body, _channel) = chat_completion_failover("main", None, |channel| {
        let mut payload = json!({
            "model": channel.default_model,
            "messages": &messages,
            "stream": false,
            "temperature": 0.8,
        });
        if channel.max_tokens_field == "max_completion_tokens" { payload["max_completion_tokens"] = json!(effective_max); } else { payload["max_tokens"] = json!(effective_max); }
        payload
    }).await.map_err(|_| ApiError::new(StatusCode::BAD_GATEWAY, "opening_failed", "开场白生成失败，请重试"))?;
    let raw = body.get("choices").and_then(|c| c.get(0)).and_then(|c| c.get("message")).and_then(|m| m.get("content")).and_then(message_content).unwrap_or_default();
    let (cleaned, structured) = parse_reply_meta(&raw, "story", true, "auto");
    let content: String = cleaned.trim().chars().take(4000).collect();
    if content.is_empty() {
        return Err(ApiError::new(StatusCode::BAD_GATEWAY, "opening_failed", "开场白生成失败，请重试"));
    }
    let structured_json = if structured.as_object().map(|m| !m.is_empty()).unwrap_or(false) { Some(structured.to_string()) } else { None };
    let raw_for_check = raw.clone();
    let db_path = state.db_path.clone();
    tokio::task::spawn_blocking(move || -> Result<(), ApiError> {
        let mut conn = open_conn(&db_path)?;
        // 成人关闸（关闭态）：开场白也是可见角色回复；命中明确露骨内容时丢弃、不落库。
        let nsfw_active = crate::adult_gate::character_nsfw_active(&conn, &cid)?;
        if !nsfw_active
            && (crate::adult_gate::is_explicit_adult_content(&raw_for_check)
                || crate::adult_gate::is_explicit_adult_content(&content))
        {
            return Err(crate::adult_gate::adult_content_blocked_error());
        }
        let tx = conn.transaction()?;
        let count: i64 = tx.query_row("SELECT COUNT(*) FROM messages WHERE chat_id = ?", params![chat], |row| row.get(0))?;
        if count > 0 { return Ok(()); }
        let now = utc_now();
        let turn_id = new_id("turn");
        let message_id = new_id("msg");
        tx.execute(
            "INSERT INTO turns(id, character_id, chat_id, seq, user_message_id, assistant_message_id, status, training_mode, created_at, completed_at) VALUES(?,?,?,1,NULL,?,'done',1,?,?)",
            params![turn_id, cid, chat, message_id, now, now],
        )?;
        tx.execute(
            "INSERT INTO messages(id, chat_id, character_id, role, content, turn_id, client_msg_id, created_at, structured_json) VALUES(?,?,?,'assistant',?,?,NULL,?,?)",
            params![message_id, chat, cid, content, turn_id, now, structured_json],
        )?;
        tx.execute("UPDATE chats SET updated_at=? WHERE id=?", params![now, chat])?;
        tx.commit()?;
        Ok(())
    }).await.map_err(|_| ApiError::internal())??;
    Ok(())
}

fn prepare_turn(
    conn: &mut Connection,
    character_id: &str,
    session_id: Option<&str>,
    content: &str,
    client_msg_id: &str,
    training_mode: bool,
    model: &str,
    history_limit: i64,
    prompt_budget: i64,
    main_max_tokens: i64,
    mode: &str,
    options_enabled: bool,
    hook_mode: &str,
    directives: &[String],
) -> Result<PreparedTurn, ApiError> {
    let mut tx = conn.transaction()?;
    let char_row: Option<(Option<i64>, i64)> = tx
        .query_row("SELECT age, nsfw_enabled FROM characters WHERE id = ?", params![character_id], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .optional()?;
    let Some((age, nsfw_enabled)) = char_row else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found"));
    };
    let nsfw_active = crate::prompt::effective_nsfw(&tx, nsfw_enabled != 0, age);
    let chat_id = if let Some(sid) = session_id {
        let row: Option<(String, String, String)> = tx
            .query_row(
                "SELECT character_id, kind, COALESCE(theater_status,'') FROM chats WHERE id=?",
                params![sid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((cid, kind, theater_status)) = row else {
            return Err(ApiError::new(StatusCode::NOT_FOUND, "theater_not_found", "Theater session not found"));
        };
        if cid != character_id || kind != "theater" {
            return Err(ApiError::new(StatusCode::NOT_FOUND, "theater_not_found", "Theater session not found"));
        }
        if theater_status != "active" {
            return Err(ApiError::new(StatusCode::CONFLICT, "theater_ended", "Theater session has ended（舞台已结束，无法继续发送）"));
        }
        tx.execute("UPDATE chats SET updated_at=? WHERE id=?", params![utc_now(), sid])?;
        sid.to_string()
    } else {
        if (mode == "intimate" || mode == "afterglow") && !nsfw_active {
            return Err(ApiError::new(StatusCode::CONFLICT, "sfw_mode", "亲密剧情仅在 18+ 模式下可用"));
        }
        match crate::tools_api::active_chat_id(&tx, character_id)? {
            Some(id) => id,
            None => {
                let id = new_id("chat");
                let now = utc_now();
                tx.execute(
                    "INSERT INTO chats(id, character_id, title, created_at, updated_at) VALUES (?, ?, '', ?, ?)",
                    params![id, character_id, now, now],
                )?;
                tx.execute("UPDATE characters SET active_chat_id=? WHERE id=?", params![id, character_id])?;
                id
            }
        }
    };
    let duplicate: Option<String> = tx
        .query_row(
            "SELECT turn_id FROM messages WHERE chat_id = ? AND client_msg_id = ?",
            params![chat_id, client_msg_id],
            |row| row.get(0),
        )
        .optional()?;
    if duplicate.is_some() {
        return Err(ApiError::new(StatusCode::CONFLICT, "duplicate_message", "Message already sent"));
    }

    let seq: i64 = tx.query_row(
        "SELECT COALESCE(MAX(seq), 0) + 1 FROM turns WHERE chat_id = ?",
        params![chat_id],
        |row| row.get(0),
    )?;
    let turn_id = new_id("turn");
    let user_message_id = new_id("msg");
    let now = utc_now();
    tx.execute(
        "INSERT INTO turns(id, character_id, chat_id, seq, user_message_id, status, model, training_mode, created_at) \
         VALUES (?, ?, ?, ?, ?, 'streaming', ?, ?, ?)",
        params![turn_id, character_id, chat_id, seq, user_message_id, model, if training_mode { 1 } else { 0 }, now],
    )?;
    tx.execute(
        "INSERT INTO messages(id, chat_id, character_id, role, content, turn_id, client_msg_id, created_at) \
         VALUES (?, ?, ?, 'user', ?, ?, ?, ?)",
        params![user_message_id, chat_id, character_id, content, turn_id, client_msg_id, now],
    )?;

    let history_sql = format!(
        "SELECT m.role, m.content, m.structured_json FROM messages m \
         WHERE m.chat_id = ? AND m.character_id = ? AND m.id <> ? AND m.role IN ('user','assistant') \
           AND {} ORDER BY m.created_at DESC, m.id DESC LIMIT ?",
        PROMPT_HISTORY_FILTER_SQL
    );
    let mut stmt = tx.prepare(&history_sql)?;
    let rows = stmt
        .query_map(params![chat_id, character_id, user_message_id, history_limit], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, Option<String>>(2)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let history: Vec<(String, String)> = rows.into_iter().rev().filter_map(|(role, text, structured)| {
        let (clean, _) = clean_message_content(text, None);
        if clean.trim().is_empty() { None } else {
            let clean = if role == "assistant" { append_options_to_history(clean, structured) } else { clean };
            Some((role, clean))
        }
    }).collect();
    let chat_kind: String = tx.query_row("SELECT kind FROM chats WHERE id = ?", params![chat_id], |row| row.get(0)).unwrap_or_default();
    let history = if chat_kind == "theater" {
        let mut combined = recent_normal_history(&tx, character_id, 20)?;
        combined.extend(history);
        combined
    } else { history };
    // 导演备注 / 自动快捷回复只在舞台里生效；普通聊天即使传了也忽略。
    let effective_directives: &[String] = if chat_kind == "theater" { directives } else { &[] };
    let (messages, effective_max_tokens) = crate::prompt::build_messages_with_effective_budget(
        &tx, character_id, Some(&chat_id), content, &history, mode, options_enabled, hook_mode,
        Some(prompt_budget), Some(main_max_tokens), effective_directives,
    )?;
    tx.commit()?;
    Ok(PreparedTurn { turn_id, user_message_id, chat_id, seq, messages, max_tokens: effective_max_tokens, nsfw_active })
}

fn stream_visible_prefix(raw: &str) -> &str {
    if let Some(idx) = raw.find("<<<META") {
        return &raw[..idx];
    }
    for k in (1.."<<<META".len()).rev() {
        if raw.ends_with(&"<<<META"[..k]) {
            return &raw[..raw.len() - k];
        }
    }
    raw
}

fn fallback_reply_options(mode: &str) -> Vec<&'static str> {
    if mode == "intimate" || mode == "afterglow" {
        vec!["回应这个动作", "先缓一缓", "开口说点什么"]
    } else {
        vec!["继续听对方说", "换个话题", "先观察对方的反应"]
    }
}

const MAX_SCENE_OPTION_CHARS: usize = 24;
const MAX_SCENE_OPTIONS: usize = 3;

fn clip_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars { return text.to_string(); }
    if max_chars <= 1 { return text.chars().take(max_chars).collect(); }
    let mut out: String = text.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

fn snippet_key(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn first_clause(text: &str) -> &str {
    let trimmed = text.trim();
    let end = trimmed.char_indices()
        .find(|(i, c)| *i > 0 && matches!(*c, '。' | '！' | '？' | '!' | '?' | '…' | '\n' | '；' | ';'))
        .map(|(i, _)| i)
        .unwrap_or(trimmed.len());
    let first = trimmed[..end].trim();
    if first.is_empty() { trimmed } else { first }
}

fn quoted_or_first_clause(text: &str) -> &str {
    let trimmed = text.trim();
    for (open, close) in [('「', '」'), ('“', '”'), ('"', '"')] {
        if let Some(start) = trimmed.find(open) {
            let rest = &trimmed[start + open.len_utf8()..];
            if let Some(end) = rest.find(close) {
                let inner = rest[..end].trim();
                if !inner.is_empty() { return first_clause(inner); }
            }
        }
    }
    first_clause(trimmed)
}

fn status_fragment(text: &str) -> &str {
    let trimmed = text.trim();
    let mut fallback = trimmed;
    for piece in trimmed.split(|c: char| matches!(c, '·' | '•' | '｜' | '|' | '，' | ',' | '；' | ';' | '。' | '\n')) {
        let piece = piece.trim();
        let count = piece.chars().count();
        if count >= 2 && count <= 16 { fallback = piece; }
    }
    fallback
}

fn meta_text<'a>(map: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    map.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn meta_text_first<'a>(map: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    map.get(key).and_then(Value::as_array).and_then(|list| list.first()).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn build_scene_option(prefix: &str, snippet: &str, suffix: &str, max_chars: usize) -> Option<String> {
    let snippet = snippet.trim().trim_matches(|c: char| matches!(c, '「' | '」' | '“' | '”' | '"' | '\'' | '。' | '！' | '？' | '!' | '?' | '，' | ',' | '；' | ';' | '…' | ' '));
    if snippet.is_empty() { return None; }
    let budget = max_chars.checked_sub(prefix.chars().count() + suffix.chars().count())?;
    if budget == 0 { return None; }
    let clipped = clip_chars(snippet, budget);
    let text = format!("{prefix}{clipped}{suffix}");
    let text = text.trim().to_string();
    if text.is_empty() || text.chars().count() > max_chars { None } else { Some(text) }
}

fn push_scene_option(
    out: &mut Vec<String>,
    used_snippets: &mut Vec<String>,
    snippet: &str,
    normal_prefix: &str,
    intimate_prefix: &str,
    suffix: &str,
    intimate: bool,
) {
    if out.len() >= MAX_SCENE_OPTIONS { return; }
    let key = snippet_key(snippet);
    if key.is_empty() || used_snippets.iter().any(|s| s == &key) { return; }
    let prefix = if intimate { intimate_prefix } else { normal_prefix };
    let Some(option) = build_scene_option(prefix, snippet, suffix, MAX_SCENE_OPTION_CHARS) else { return; };
    if out.iter().any(|o| o == &option) { return; }
    used_snippets.push(key);
    out.push(option);
}

/// 从本轮 META 与正文素材生成贴合场景的兜底选项；素材不足时用现有固定套补齐。
fn scene_fallback_options(
    mode: &str,
    meta_map: Option<&serde_json::Map<String, Value>>,
    visible: &str,
) -> Vec<String> {
    if mode == "chat" { return Vec::new(); }
    let intimate = mode == "intimate" || mode == "afterglow";
    let mut out: Vec<String> = Vec::new();
    let mut used_snippets: Vec<String> = Vec::new();

    if let Some(map) = meta_map {
        if let Some(text) = meta_text_first(map, "messages") {
            push_scene_option(&mut out, &mut used_snippets, quoted_or_first_clause(text),
                "回一句：“", "凑近些，低声说：“", "”", intimate);
        }
        if let Some(text) = meta_text(map, "hook") {
            push_scene_option(&mut out, &mut used_snippets, quoted_or_first_clause(text),
                "顺着问下去：“", "缓声问：“", "”", intimate);
        }
        if let Some(list) = map.get("actions").and_then(Value::as_array) {
            for text in list.iter().filter_map(Value::as_str).take(2) {
                push_scene_option(&mut out, &mut used_snippets, quoted_or_first_clause(text),
                    "顺着这个动作，", "凑近些，也跟着", "", intimate);
            }
        }
        if let Some(text) = meta_text(map, "scene") {
            push_scene_option(&mut out, &mut used_snippets, status_fragment(text),
                "看了看四周：“", "在“", "”里抱紧对方", intimate);
        }
        if let Some(text) = meta_text(map, "status") {
            push_scene_option(&mut out, &mut used_snippets, status_fragment(text),
                "先问一句：“", "轻声问：“", "？”", intimate);
        }
    }
    push_scene_option(&mut out, &mut used_snippets, quoted_or_first_clause(visible),
        "接住话头：“", "贴着耳边说：“", "”", intimate);

    for fixed in fallback_reply_options(mode) {
        if out.len() >= MAX_SCENE_OPTIONS { break; }
        if !out.iter().any(|o| o.as_str() == fixed) { out.push(fixed.to_string()); }
    }
    out
}

/// 对话链路日志（E2）：只记编号、长度、模式和错误码，不记聊天内容。安卓上可在 logcat 的 System.err 里查看。
pub(crate) fn chat_log(event: &str, fields: &[(&str, String)]) {
    let line: Vec<String> = fields.iter().map(|(k, v)| format!("{k}={v}")).collect();
    eprintln!("[chat] {event} {}", line.join(" "));
}

/// 解析模型附在回复末尾的状态信息（A6）。先按标准 JSON 解析；失败时修复常见格式问题后再试一次。
/// 修复只调整格式，不改内容。两次都失败时返回 None，并记一条日志，正文照常显示。
pub(crate) fn parse_meta_block(block: &str) -> Option<Value> {
    if let Ok(v) = serde_json::from_str::<Value>(block) { return Some(v); }
    let repaired = repair_meta_json(block);
    match serde_json::from_str::<Value>(&repaired) {
        Ok(v) => {
            chat_log("meta_repaired", &[("raw_chars", block.chars().count().to_string())]);
            Some(v)
        }
        Err(_) => {
            chat_log("meta_unparsed", &[("raw_chars", block.chars().count().to_string())]);
            None
        }
    }
}

/// 修复模型输出里常见的 JSON 格式问题：
/// - 字段名没加引号（`scene:` → `"scene":`）；
/// - 列表或对象末尾多一个逗号；
/// - 用 True / False / None 代替 true / false / null；
/// - 用中文引号“”或全角冒号、逗号代替英文符号。
pub(crate) fn repair_meta_json(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    // 0 = 不在字符串里；1 = 英文引号字符串；2 = 中文引号字符串
    let mut state = 0u8;
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if state == 1 {
            if c == '\\' && i + 1 < chars.len() { out.push(c); out.push(chars[i + 1]); i += 2; continue; }
            if c == '"' { state = 0; }
            out.push(c);
            i += 1;
            continue;
        }
        if state == 2 {
            if c == '”' { state = 0; out.push('"'); }
            else if c == '"' { out.push_str("\\\""); }
            else if c == '\\' { out.push_str("\\\\"); }
            else { out.push(c); }
            i += 1;
            continue;
        }
        match c {
            '"' => { state = 1; out.push(c); }
            '“' | '”' => { state = 2; out.push('"'); }
            // 逗号（全角/半角统一）：尾逗号（后面紧跟可带空白的右括号）丢弃；
            // 否则输出英文逗号，并尝试给后面紧跟的裸字段名补引号（中英文逗号复用同一流程）。
            ',' | '，' => {
                let mut j = i + 1;
                while j < chars.len() && chars[j].is_whitespace() { j += 1; }
                if j < chars.len() && (chars[j] == '}' || chars[j] == ']') {
                    // 尾逗号：丢弃
                } else {
                    out.push(',');
                    // 保留逗号后的原有空白，再探测裸字段名（未命中时从首个非空白字符继续）。
                    let mut s = i + 1;
                    while s < chars.len() && chars[s].is_whitespace() { out.push(chars[s]); s += 1; }
                    if let Some(key_end) = quote_bare_key_at(&chars, s, &mut out) {
                        i = key_end;
                    } else {
                        i = s;
                    }
                    continue;
                }
            }
            '：' => out.push(':'),
            'T' | 'F' | 'N' if is_unquoted_literal(&chars, i).is_some() => {
                let (lit, len) = is_unquoted_literal(&chars, i).unwrap();
                out.push_str(lit);
                i += len;
                continue;
            }
            '{' => {
                out.push('{');
                // 紧跟的字段名若没加引号，补上引号。
                if let Some(key_end) = quote_bare_key_at(&chars, i + 1, &mut out) {
                    i = key_end;
                    continue;
                }
            }
            _ => out.push(c),
        }
        i += 1;
    }
    out
}

/// 在 `start` 起的 `chars` 中（跳过前导空白）探测“未加引号的字段名 + 冒号”。
/// 命中时把 `"字段名"` 追加到 `out` 并返回字段名结束位置（主循环从那里继续处理冒号/空白）；
/// 未命中时不改动 `out` 并返回 None。前导空白不写入，由调用方决定是否保留。
fn quote_bare_key_at(chars: &[char], start: usize, out: &mut String) -> Option<usize> {
    let mut j = start;
    while j < chars.len() && chars[j].is_whitespace() { j += 1; }
    let key_start = j;
    while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') { j += 1; }
    if j == key_start || j >= chars.len() { return None; }
    let mut k = j;
    while k < chars.len() && chars[k].is_whitespace() { k += 1; }
    if chars.get(k) != Some(&':') && chars.get(k) != Some(&'：') { return None; }
    let key: String = chars[key_start..j].iter().collect();
    out.push('"');
    out.push_str(&key);
    out.push('"');
    Some(j)
}

/// 位置 i 起若是 True / False / None（后面不是字母数字下划线），返回对应的标准写法和长度。
fn is_unquoted_literal(chars: &[char], i: usize) -> Option<(&'static str, usize)> {
    let text: String = chars[i..].iter().take(5).collect();
    for (word, replacement) in [("True", "true"), ("False", "false"), ("None", "null")] {
        if text.starts_with(word) {
            let end = i + word.len();
            let next = chars.get(end).copied();
            if !next.map(|n| n.is_ascii_alphanumeric() || n == '_').unwrap_or(false) {
                return Some((replacement, word.len()));
            }
        }
    }
    None
}

/// 当前生效的内容模式（F7）：off / standard / strong，用于日志核对设置是否真的生效。
fn log_content_mode(db_path: &std::path::Path, character_id: &str) -> String {
    let Ok(conn) = open_conn(db_path) else { return "unknown".to_string(); };
    let mode: String = conn.query_row("SELECT value FROM app_settings WHERE key='nsfw_jailbreak_mode'", [], |r| r.get(0))
        .unwrap_or_else(|_| "standard".to_string());
    let flags: Option<(Option<i64>, i64)> = conn.query_row(
        "SELECT age, nsfw_enabled FROM characters WHERE id=?", params![character_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    ).optional().ok().flatten();
    let Some((age, enabled)) = flags else { return "unknown".to_string(); };
    if crate::prompt::effective_nsfw(&conn, enabled != 0, age) { mode } else { "off".to_string() }
}

pub(crate) fn parse_reply_meta(raw: &str, mode: &str, options_enabled: bool, hook_mode: &str) -> (String, Value) {
    let start = raw.find("<<<META");
    if let Some(start) = start {
        let raw_visible = raw[..start].trim_end().to_string();
        let (visible, inline_options) = split_inline_options(&raw_visible);
        let rest = &raw[start + "<<<META".len()..];
        let block = rest.split_once("META>>>").map(|(left, _)| left).unwrap_or(rest);
        let block = block.trim().trim_start_matches(':').trim();
        let block = if let Some(rest) = block.strip_prefix("```") {
            let rest = rest.split_once('\n').map(|(_, r)| r).unwrap_or("");
            rest.trim_end().trim_end_matches("```").trim()
        } else {
            block
        };
        let meta = parse_meta_block(block).or_else(|| {
            // 状态信息彻底解析不出来时，按「这一轮没有状态信息」处理：各字段留空，选项用兜底，正文不受影响。
            Some(json!({"scene": "", "status": "", "thought": "", "hook": "", "actions": [], "messages": [], "options": []}))
        });
        let mut structured = json!({});
        if let Some(Value::Object(mut map)) = meta {
            for key in ["scene", "status", "thought", "hook"] {
                match map.get_mut(key) {
                    Some(Value::String(s)) => *s = s.trim().to_string(),
                    _ => { map.insert(key.to_string(), Value::String(String::new())); }
                }
            }
            for key in ["actions", "messages", "options"] {
                let list = map.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
                let cleaned = list.into_iter().filter_map(|v| v.as_str().map(str::to_string))
                    .map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
                    .take(if key == "actions" { 8 } else if key == "messages" { 4 } else { 4 })
                    .map(|s| Value::String(s.chars().take(if key == "messages" { 300 } else { 120 }).collect()))
                    .collect::<Vec<_>>();
                map.insert(key.to_string(), Value::Array(cleaned));
            }
            if mode == "chat" || !options_enabled {
                map.insert("options".to_string(), json!([]));
            } else if map.get("options").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0) < 2 {
                let replacement: Vec<String> = if inline_options.len() >= 2 {
                    inline_options.clone()
                } else {
                    scene_fallback_options(mode, Some(&map), &visible)
                };
                map.insert("options".to_string(), json!(replacement));
            }
            if mode == "chat" || hook_mode == "off" {
                map.insert("hook".to_string(), json!(""));
            }
            let intimate = map.get("intimate").and_then(Value::as_bool).unwrap_or(false) && mode != "chat";
            let afterglow = map.get("afterglow").and_then(Value::as_bool).unwrap_or(false) && mode != "chat";
            map.insert("intimate".to_string(), json!(intimate));
            map.insert("afterglow".to_string(), json!(afterglow));
            map.insert("mode".to_string(), json!(mode));
            map.insert("options_enabled".to_string(), json!(options_enabled));
            map.insert("hook_mode".to_string(), json!(hook_mode));
            structured = Value::Object(map);
        }
        (visible, structured)
    } else {
        let (visible, inline_options) = split_inline_options(raw.trim_end());
        let mut map = serde_json::Map::new();
        map.insert("mode".to_string(), json!(mode));
        map.insert("options_enabled".to_string(), json!(options_enabled));
        map.insert("hook_mode".to_string(), json!(hook_mode));
        map.insert("intimate".to_string(), json!(false));
        map.insert("afterglow".to_string(), json!(false));
        let replacement: Vec<String> = if mode != "chat" && options_enabled {
            if inline_options.len() >= 2 {
                inline_options
            } else {
                scene_fallback_options(mode, None, &visible)
            }
        } else { Vec::new() };
        map.insert("options".to_string(), json!(replacement));
        (visible, Value::Object(map))
    }
}

async fn finalize_turn(
    state: &AppState,
    turn_id: String,
    character_id: String,
    chat_id: String,
    status: &'static str,
    visible: String,
    structured: Value,
    error_code: Option<String>,
    prompt_tokens: i64,
    completion_tokens: i64,
    latency_ms: i64,
) -> Result<(Option<String>, Option<String>), ApiError> {
    let path = state.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let mut conn = open_conn(&path)?;
        let tx = conn.transaction()?;
        let mut message_id: Option<String> = None;
        if !visible.trim().is_empty() {
            let id = new_id("msg");
            let now = utc_now();
            let structured_json = if structured.as_object().map(|m| !m.is_empty()).unwrap_or(false) {
                Some(serde_json::to_string(&structured).unwrap_or_default())
            } else { None };
            tx.execute(
                "INSERT INTO messages(id, chat_id, character_id, role, content, turn_id, created_at, structured_json, proactive, proactive_read) \
                 VALUES (?, ?, ?, 'assistant', ?, ?, ?, ?, 0, 1)",
                params![id, chat_id, character_id, visible, turn_id, now, structured_json],
            )?;
            message_id = Some(id);
        }
        tx.execute(
            "UPDATE turns SET status = ?, assistant_message_id = COALESCE(?, assistant_message_id), \
             prompt_tokens = COALESCE(?, prompt_tokens), completion_tokens = COALESCE(?, completion_tokens), \
             latency_ms = COALESCE(?, latency_ms), \
             error_code = ?, completed_at = ? WHERE id = ? \
             AND (status = 'streaming' OR (status = 'failed' AND error_code = 'stale_streaming'))",
            params![status, message_id, prompt_tokens, completion_tokens, latency_ms, error_code, utc_now(), turn_id],
        )?;
        let mut extraction_job_id: Option<String> = None;
        if status == "done" {
            let chat_kind: String = tx.query_row("SELECT kind FROM chats WHERE id=?", params![chat_id], |r| r.get(0)).unwrap_or_else(|_| "normal".to_string());
            if chat_kind == "normal" {
                let _ = crate::data_api::growth_on_turn_done(&tx, &character_id);
                extraction_job_id = crate::extraction::maybe_enqueue_on_turn_done(&tx, &character_id, &chat_id).ok().flatten();
            } else if chat_kind == "theater" {
                let cnt: i64 = tx.query_row("SELECT COUNT(*) FROM turns WHERE chat_id=? AND status='done'", params![chat_id], |r| r.get(0)).unwrap_or(0);
                let stage = if cnt <= 1 { "试探" } else if cnt <= 3 { "升温" } else if cnt <= 7 { "沉浸" } else { "余韵" };
                let _ = tx.execute("UPDATE chats SET theater_stage=?, updated_at=? WHERE id=?", params![stage, utc_now(), chat_id]);
            }
        }
        tx.commit()?;
        Ok((message_id, extraction_job_id))
    })
    .await
    .map_err(|_| ApiError::internal())?
}

struct StreamGuard {
    db_path: std::path::PathBuf,
    turn_id: String,
    character_id: String,
    chat_id: String,
    mode: String,
    options_enabled: bool,
    hook_mode: String,
    tracker: std::sync::Arc<std::sync::Mutex<String>>,
    completed: bool,
    /// 关闭态下断开/取消时，命中的露骨半截内容不得写入 messages。
    nsfw_active: bool,
}
impl Drop for StreamGuard {
    fn drop(&mut self) {
        if self.completed { return; }
        let raw = self.tracker.lock().map(|s| s.clone()).unwrap_or_default();
        let (visible, structured) = parse_reply_meta(&raw, &self.mode, self.options_enabled, &self.hook_mode);
        let mut visible = visible.trim().to_string();
        // 成人关闸（关闭态）：客户端断开/取消时，已流出的露骨半截内容也不得落库。
        if !self.nsfw_active && crate::adult_gate::is_explicit_adult_content(&raw) {
            visible.clear();
        }
        if let Ok(mut conn) = open_conn(&self.db_path) {
            if let Ok(tx) = conn.transaction() {
                let now = utc_now();
                let mut partial: Option<String> = None;
                if !visible.is_empty() {
                    let mid = new_id("msg");
                    let sjson = if structured.as_object().map(|m| !m.is_empty()).unwrap_or(false) { Some(structured.to_string()) } else { None };
                    let _ = tx.execute(
                        "INSERT INTO messages(id,chat_id,character_id,role,content,turn_id,created_at,structured_json,proactive,proactive_read) VALUES(?,?,?,?,?,?,?,?,0,1)",
                        params![mid, self.chat_id, self.character_id, "assistant", visible, self.turn_id, now, sjson],
                    );
                    partial = Some(mid);
                }
                let _ = tx.execute(
                    "UPDATE turns SET status='cancelled', assistant_message_id=COALESCE(?, assistant_message_id), error_code='client_cancelled', completed_at=? WHERE id=? AND status='streaming'",
                    params![partial, now, self.turn_id],
                );
                let _ = tx.commit();
            }
        }
    }
}

fn sse_event(name: &str, data: &Value) -> Bytes {
    let payload = serde_json::to_string(data).unwrap_or_else(|_| "{}".to_string());
    Bytes::from(format!("event: {name}\ndata: {payload}\n\n"))
}

/// E1：上游返回的 token 用量（OpenAI 兼容 usage 字段）。流式与非流式共用。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct StreamUsage {
    pub(crate) prompt_tokens: Option<i64>,
    pub(crate) completion_tokens: Option<i64>,
}

impl StreamUsage {
    fn merge(&mut self, other: StreamUsage) {
        if other.prompt_tokens.is_some() { self.prompt_tokens = other.prompt_tokens; }
        if other.completion_tokens.is_some() { self.completion_tokens = other.completion_tokens; }
    }
}

fn parse_usage_object(obj: &Value) -> Option<StreamUsage> {
    let usage = obj.get("usage")?;
    let prompt_tokens = usage.get("prompt_tokens").and_then(Value::as_i64).filter(|v| *v >= 0);
    let completion_tokens = usage.get("completion_tokens").and_then(Value::as_i64).filter(|v| *v >= 0);
    if prompt_tokens.is_none() && completion_tokens.is_none() { return None; }
    Some(StreamUsage { prompt_tokens, completion_tokens })
}

enum UpFrame {
    /// E1：Delta 可同时携带同帧 usage；finish_reason 仅记录结束原因，不立即停止读取。
    Delta { text: String, finish_reason: Option<String>, usage: Option<StreamUsage> },
    /// finish_reason 帧（还没有 [DONE]）；消费器继续读取以合并 trailing usage。
    Done(Option<String>),
    /// 字面 [DONE]：流式传输结束。
    End,
    Usage { usage: StreamUsage, finish_reason: Option<String> },
    Error,
    Ignore,
}

fn parse_upstream_frame(raw: &str) -> UpFrame {
    let payload = raw
        // `lines()` 同时处理 `\n` 与 `\r\n` 行尾并去掉行尾 `\r`，EOF 残帧里的 CRLF data 行也能解析。
        .lines()
        .filter_map(|line| line.strip_prefix("data:").map(|s| s.trim_start()))
        .collect::<Vec<_>>()
        .join("\n");
    let payload = payload.trim();
    if payload.is_empty() { return UpFrame::Ignore; }
    if payload == "[DONE]" { return UpFrame::End; }
    let Ok(obj) = serde_json::from_str::<Value>(payload) else { return UpFrame::Ignore; };
    // #6：任意非 null 的 error（对象、字符串、数字等）都是错误帧；`"error": null` 不误判。
    if obj.get("error").map(|v| !v.is_null()).unwrap_or(false) { return UpFrame::Error; }
    // E1：usage 可能出现在 choices 为空的末尾块，也可能与 finish_reason 同块（如 DeepSeek）。
    let usage = parse_usage_object(&obj);
    let first = obj.get("choices").and_then(Value::as_array).and_then(|c| c.first());
    let finish = first.and_then(|c| c.get("finish_reason")).and_then(Value::as_str)
        .filter(|value| !value.is_empty()).map(str::to_string);
    // 与 message_content 同一口径：字符串、content part 数组与 object.text 都能读出正文，空内容忽略。
    let content = first.and_then(|c| c.get("delta")).and_then(|d| d.get("content")).and_then(message_content).unwrap_or_default();
    if !content.is_empty() {
        // E1：正文 delta 与 usage 同帧时一并保留，不能把 usage 丢掉。
        return UpFrame::Delta { text: content, finish_reason: finish, usage };
    }
    if let Some(usage) = usage { return UpFrame::Usage { usage, finish_reason: finish }; }
    if let Some(reason) = finish { return UpFrame::Done(Some(reason)); }
    UpFrame::Ignore
}

/// 首 token 之后的流式消费状态机：按顺序消费完整 SSE 帧，处理 EOF 残帧，
/// 保证同一 chunk 里的后续 delta / finish_reason / Done / Error 都不丢失。
struct StreamConsumer {
    pending: Vec<u8>,
    raw_all: String,
    emitted_len: usize,
    delta_seq: u64,
    finish_reason: String,
    finish_reason_seen: bool,
    stream_error: bool,
    ended: bool,
    usage: StreamUsage,
    tracker: std::sync::Arc<std::sync::Mutex<String>>,
}

impl StreamConsumer {
    fn new(finish_reason: Option<String>, tracker: std::sync::Arc<std::sync::Mutex<String>>) -> Self {
        let finish_reason_seen = finish_reason.is_some();
        Self {
            pending: Vec::new(),
            raw_all: String::new(),
            emitted_len: 0,
            delta_seq: 0,
            finish_reason: finish_reason.unwrap_or_else(|| "stop".to_string()),
            finish_reason_seen,
            stream_error: false,
            ended: false,
            usage: StreamUsage::default(),
            tracker,
        }
    }

    fn apply_usage(&mut self, usage: StreamUsage) {
        self.usage.merge(usage);
    }

    fn set_finish_reason(&mut self, reason: Option<String>) {
        if let Some(reason) = reason {
            if !self.finish_reason_seen {
                self.finish_reason = reason;
                self.finish_reason_seen = true;
            }
        }
    }

    fn push_delta(&mut self, text: &str) -> Vec<Value> {
        self.raw_all.push_str(text);
        if let Ok(mut tracked) = self.tracker.lock() { *tracked = self.raw_all.clone(); }
        let next = {
            let safe_len = stream_visible_prefix(&self.raw_all).len();
            if safe_len > self.emitted_len {
                let delta = self.raw_all[self.emitted_len..safe_len].to_string();
                self.emitted_len = safe_len;
                Some(delta)
            } else {
                None
            }
        };
        if let Some(delta) = next {
            self.delta_seq += 1;
            vec![json!({"seq": self.delta_seq, "text": delta})]
        } else {
            Vec::new()
        }
    }

    fn consume_frame(&mut self, frame: UpFrame) -> Vec<Value> {
        if self.ended { return Vec::new(); }
        match frame {
            UpFrame::Delta { text, finish_reason, usage } => {
                let events = self.push_delta(&text);
                if let Some(usage) = usage { self.apply_usage(usage); }
                if finish_reason.is_some() {
                    // 只记录 finish_reason，继续读取到 [DONE]/EOF，避免丢失后面的 usage 帧。
                    self.set_finish_reason(finish_reason);
                }
                events
            }
            UpFrame::Done(reason) => {
                // finish_reason 帧不等于流结束：继续读取，直到 [DONE] 或 EOF 以合并 trailing usage。
                self.set_finish_reason(reason);
                Vec::new()
            }
            UpFrame::End => {
                self.set_finish_reason(Some("stop".to_string()));
                self.ended = true;
                Vec::new()
            }
            UpFrame::Usage { usage, finish_reason } => {
                self.apply_usage(usage);
                if finish_reason.is_some() { self.set_finish_reason(finish_reason); }
                Vec::new()
            }
            UpFrame::Error => {
                self.stream_error = true;
                self.ended = true;
                Vec::new()
            }
            UpFrame::Ignore => Vec::new(),
        }
    }

    fn drain_complete_frames(&mut self) -> Vec<Value> {
        let mut events = Vec::new();
        while !self.ended {
            let Some(frame) = pop_sse_frame(&mut self.pending) else { break; };
            events.extend(self.consume_frame(frame));
        }
        events
    }

    /// 首 token 之后立即消费同一 chunk 留在 pending 里的所有完整帧，不等待下一次网络读取。
    fn start(&mut self, first_delta: Option<String>, pending: Vec<u8>) -> Vec<Value> {
        self.pending = pending;
        let mut events = Vec::new();
        if let Some(text) = first_delta {
            events.extend(self.push_delta(&text));
        }
        events.extend(self.drain_complete_frames());
        events
    }

    fn feed_chunk(&mut self, chunk: &[u8]) -> Vec<Value> {
        if self.ended { return Vec::new(); }
        self.pending.extend_from_slice(chunk);
        self.drain_complete_frames()
    }

    /// 正常 EOF 后处理没有空行终止符的最后一个残帧；Done/Error/finish_reason 同样传播。
    fn finish_at_eof(&mut self) -> Vec<Value> {
        if self.ended || self.stream_error || self.pending.is_empty() { return Vec::new(); }
        let tail = std::mem::take(&mut self.pending);
        let frame = parse_upstream_frame(&String::from_utf8_lossy(&tail));
        self.consume_frame(frame)
    }
}

/// 统一解析上游 message / delta 的 content：支持字符串、content part 数组（按序聚合文本部分）与 object.text。
/// 数组中的字符串 part 直接拼接，object part 取 text 字段，非文本 part 忽略；不支持的类型或聚合后为空返回 None。
pub(crate) fn message_content(content: &Value) -> Option<String> {
    match content {
        Value::String(s) => if s.is_empty() { None } else { Some(s.clone()) },
        Value::Array(parts) => {
            let mut out = String::new();
            for part in parts {
                match part {
                    Value::String(s) => out.push_str(s),
                    Value::Object(obj) => {
                        if let Some(text) = obj.get("text").and_then(Value::as_str) { out.push_str(text); }
                    }
                    _ => {}
                }
            }
            if out.is_empty() { None } else { Some(out) }
        }
        Value::Object(obj) => obj.get("text").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string),
        _ => None,
    }
}

fn extract_nonstream_content(value: &Value) -> Option<String> {
    let choice = value.get("choices")?.get(0)?;
    let msg = choice.get("message")?;
    let content = msg.get("content")?;
    message_content(content)
}

pub async fn send_message(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(character_id): AxumPath<String>,
    Json(body): Json<ChatSendRequest>,
) -> Result<Response, ApiError> {
    let _claims = require_auth(&headers, &state)?;
    if body.content.trim().is_empty() || body.content.chars().count() > 8000 {
        return Err(ApiError::validation("消息长度必须在 1 到 8000 字之间"));
    }
    if body.client_msg_id.is_empty() || body.client_msg_id.len() > 128 {
        return Err(ApiError::validation("invalid client_msg_id"));
    }
    if !matches!(body.mode.as_str(), "chat" | "story" | "intimate" | "afterglow") {
        return Err(ApiError::validation("invalid mode"));
    }
    if !matches!(body.hook_mode.as_str(), "off" | "auto" | "every") {
        return Err(ApiError::validation("invalid hook_mode"));
    }
    let generation = body.generation.clone();
    let gen0 = generation.as_ref();
    // A10：存在但不是 JSON 整数的 generation 字段直接返回 422，不回退默认值。
    let max_tokens = generation_integer_field(gen0, "max_tokens", "回复长度")?
        .unwrap_or_else(|| env_i64("MAIN_LLM_MAX_TOKENS", 800));
    let prompt_budget = generation_integer_field(gen0, "prompt_budget_tokens", "上下文预算")?
        .unwrap_or_else(|| env_i64("PROMPT_BUDGET_TOKENS", 8000));
    let history_max = generation_integer_field(gen0, "prompt_history_max", "历史消息条数")?
        .unwrap_or_else(|| env_i64("PROMPT_HISTORY_MAX", 20));
    let (max_tokens, prompt_budget) = normalize_generation_budget(max_tokens, prompt_budget)?;
    if history_max <= 0 {
        return Err(ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "generation_budget_invalid", "历史消息条数必须大于 0"));
    }
    let temperature = gen0.and_then(|g| g.get("temperature")).and_then(Value::as_f64)
        .unwrap_or_else(|| env_f64("MAIN_LLM_TEMPERATURE", 0.8));

    let candidates = resolve_provider_candidates("main")?;
    if candidates.is_empty() { return Err(provider_config_error()); }
    if !candidates.iter().any(|c| !get_provider_key(&c.api_key_env).is_empty()) {
        return Err(ApiError::new(StatusCode::BAD_GATEWAY, "upstream_not_configured", "Main channel is not configured"));
    }

    let db_path = state.db_path.clone();
    let cid = character_id.clone();
    let content = body.content.clone();
    let client_msg_id = body.client_msg_id.clone();
    let model = candidates[0].default_model.clone();
    let mode = body.mode.clone();
    let hook_mode = body.hook_mode.clone();
    let mode_for_prepare = mode.clone();
    let hook_for_prepare = hook_mode.clone();
    let options_enabled = body.options_enabled;
    let training_mode = body.training_mode;
    let session_id = body.session_id.clone();
    let directives = sanitize_directives(body.directives.clone().unwrap_or_default());
    let prepared = tokio::task::spawn_blocking(move || {
        let mut conn = open_conn(&db_path)?;
        prepare_turn(&mut conn, &cid, session_id.as_deref(), &content, &client_msg_id, training_mode, &model,
                     history_max, prompt_budget, max_tokens, &mode_for_prepare, options_enabled, &hook_for_prepare, &directives)
    })
    .await
    .map_err(|_| ApiError::internal())??;

    let state_for_stream = state.clone();
    let turn_id = prepared.turn_id.clone();
    let chat_id = prepared.chat_id.clone();
    let user_message_id = prepared.user_message_id.clone();
    let seq = prepared.seq;
    let messages = prepared.messages.clone();
    let nsfw_active = prepared.nsfw_active;
    // A3：提示词放不下时 build_messages 会自动缩短本轮回复长度；上游请求必须使用生效后的 max_tokens。
    let max_tokens = prepared.max_tokens;

    let event_stream = async_stream::stream! {
        let raw_tracker = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let mut guard = StreamGuard { db_path: state_for_stream.db_path.clone(), turn_id: turn_id.clone(), character_id: character_id.clone(), chat_id: chat_id.clone(), mode: mode.clone(), options_enabled, hook_mode: hook_mode.clone(), tracker: raw_tracker.clone(), completed: false, nsfw_active };
        yield Ok::<Bytes, Infallible>(sse_event("turn_start", &json!({
            "turn_id": turn_id, "user_message_id": user_message_id, "chat_id": chat_id, "seq": seq
        })));
        let started = Instant::now();
        let estimated_prompt_tokens: i64 = messages.iter()
            .map(|m| crate::prompt::estimate_tokens_pub(m.get("content").and_then(Value::as_str).unwrap_or(""))).sum();
        chat_log("send", &[
            ("turn_id", turn_id.clone()), ("chat_id", chat_id.clone()), ("mode", mode.clone()),
            ("model", candidates[0].default_model.clone()), ("prompt_tokens", estimated_prompt_tokens.to_string()),
            ("max_tokens", max_tokens.to_string()), ("content_mode", log_content_mode(&state_for_stream.db_path, &character_id)),
        ]);
        let failover_budget = resolve_failover_budget(None);
        let locked = match open_stream_upstream_candidates(&candidates, Some(failover_budget), |ch| {
            build_stream_payload(ch, &messages, temperature, max_tokens, generation.as_ref())
        }).await {
            Ok(v) => v,
            Err(err) => {
                let code = err.code;
                let message = err.message.clone();
                let retryable = code != "upstream_4xx";
                chat_log("failed", &[
                    ("turn_id", turn_id.clone()), ("error_code", code.to_string()),
                    ("ms", started.elapsed().as_millis().to_string()),
                ]);
                let _ = finalize_turn(&state_for_stream, turn_id.clone(), character_id.clone(), chat_id.clone(),
                    "failed", String::new(), json!({}), Some(code.to_string()), estimated_prompt_tokens, 0,
                    started.elapsed().as_millis() as i64).await;
                guard.completed = true;
                yield Ok(sse_event("error", &json!({"code": code, "message": message, "turn_id": turn_id, "retryable": retryable})));
                return;
            }
        };
        // 记录实际成功候选的模型，避免 turns.model 与真实调用不一致。
        let actual_model = locked.candidate.default_model.clone();
        {
            let db_for_model = state_for_stream.db_path.clone();
            let turn_for_model = turn_id.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if let Ok(conn) = open_conn(&db_for_model) {
                    let _ = conn.execute("UPDATE turns SET model=? WHERE id=?", params![actual_model, turn_for_model]);
                }
            }).await;
        }
        let mut consumer = StreamConsumer::new(locked.finish_reason.clone(), raw_tracker.clone());
        consumer.apply_usage(locked.usage);
        let initial_events = consumer.start(locked.first_delta.clone(), locked.pending.clone());
        for event in initial_events {
            yield Ok(sse_event("delta", &event));
        }
        if let Some(mut byte_stream) = locked.stream {
            while !consumer.ended {
                match byte_stream.next().await {
                    Some(Ok(chunk)) => {
                        for event in consumer.feed_chunk(&chunk) {
                            yield Ok(sse_event("delta", &event));
                        }
                    }
                    Some(Err(_)) => {
                        consumer.stream_error = true;
                        consumer.ended = true;
                        break;
                    }
                    None => {
                        for event in consumer.finish_at_eof() {
                            yield Ok(sse_event("delta", &event));
                        }
                        break;
                    }
                }
            }
        }
        let stream_error = consumer.stream_error;
        let finish_reason = consumer.finish_reason;
        let raw_all = consumer.raw_all;
        // E1：优先上游真实 usage（prompt_tokens / completion_tokens），缺失时用 prompt::estimate_tokens_pub 统一估算
        // （#8：CJK 1 字 1 token，连续非 CJK 4 字符 1 token）。
        let prompt_tokens = consumer.usage.prompt_tokens.unwrap_or(estimated_prompt_tokens).max(0);
        let completion_tokens_effective = consumer.usage.completion_tokens;
        let (visible, structured) = parse_reply_meta(&raw_all, &mode, options_enabled, &hook_mode);
        // E1（第7项）：done 事件与落库共用同一个 completion_tokens（优先上游真实值，无则按 raw_all 的同一估算口径）。
        let completion_tokens = completion_tokens_effective.unwrap_or_else(|| crate::prompt::estimate_tokens_pub(&raw_all));
        // 成人关闸（关闭态）：模型最终可见回复（含 META/选项等模型全文）仍命中明确露骨内容时整条丢弃；
        // 不写入 messages、不保留失败原文，turns 标 failed + adult_content_blocked，不触发状态/记忆/成长更新。
        if !nsfw_active && crate::adult_gate::is_explicit_adult_content(&raw_all) {
            chat_log("adult_content_blocked", &[
                ("turn_id", turn_id.clone()),
                ("content_mode", log_content_mode(&state_for_stream.db_path, &character_id)),
                ("visible_chars", visible.chars().count().to_string()),
            ]);
            // 只落一条固定中文失败占位（不含露骨原文）：回合 failed、历史过滤排除，客户端刷新后仍可长按该占位重新生成。
            let message_id = finalize_turn(&state_for_stream, turn_id.clone(), character_id.clone(), chat_id.clone(),
                "failed", crate::adult_gate::ADULT_BLOCKED_MESSAGE.to_string(),
                json!({"reply_failed": crate::adult_gate::ADULT_BLOCKED_CODE}),
                Some(crate::adult_gate::ADULT_BLOCKED_CODE.to_string()), prompt_tokens,
                completion_tokens, started.elapsed().as_millis() as i64).await.ok().and_then(|(mid, _)| mid);
            guard.completed = true;
            yield Ok(sse_event("error", &json!({
                "code": crate::adult_gate::ADULT_BLOCKED_CODE,
                "message": crate::adult_gate::ADULT_BLOCKED_MESSAGE,
                "turn_id": turn_id, "partial_message_id": message_id, "retryable": false
            })));
            return;
        }
        if stream_error || visible.trim().is_empty() {
            let error_code = if stream_error { "bad_response" } else { "upstream_bad_response" };
            chat_log("failed", &[
                ("turn_id", turn_id.clone()), ("error_code", error_code.to_string()),
                ("visible_chars", visible.chars().count().to_string()),
                ("ms", started.elapsed().as_millis().to_string()),
            ]);
            let message_id = finalize_turn(&state_for_stream, turn_id.clone(), character_id.clone(), chat_id.clone(),
                "failed", visible.clone(), structured.clone(), Some(error_code.to_string()), prompt_tokens,
                completion_tokens,
                started.elapsed().as_millis() as i64).await.ok().and_then(|(mid, _)| mid);
            guard.completed = true;
            yield Ok(sse_event("error", &json!({
                "code": error_code, "message": if stream_error { "Upstream stream failed" } else { "模型没有返回正文" },
                "turn_id": turn_id, "partial_message_id": message_id, "retryable": true
            })));
            return;
        }
        // D1：三条件同时命中的出戏回复标为失败，原文仍入库存档可查看、可长按重新生成；
        // 不触发状态/记忆/成长更新，后续提示词历史会排除该回复。
        if is_out_of_character_reply(&visible) {
            chat_log("out_of_character", &[
                ("turn_id", turn_id.clone()), ("content_mode", log_content_mode(&state_for_stream.db_path, &character_id)),
                ("visible_chars", visible.chars().count().to_string()),
            ]);
            let mut failed_structured = structured.clone();
            mark_out_of_character_reply(&mut failed_structured);
            let message_id = finalize_turn(&state_for_stream, turn_id.clone(), character_id.clone(), chat_id.clone(),
                "failed", visible.clone(), failed_structured, Some("out_of_character".to_string()), prompt_tokens,
                completion_tokens,
                started.elapsed().as_millis() as i64).await.ok().and_then(|(mid, _)| mid);
            guard.completed = true;
            yield Ok(sse_event("error", &json!({
                "code": "out_of_character",
                "message": "回复偏离角色，可长按重新生成",
                "turn_id": turn_id,
                "partial_message_id": message_id,
                "retryable": false
            })));
            return;
        }
        let visible_chars = visible.chars().count();
        match finalize_turn(&state_for_stream, turn_id.clone(), character_id.clone(), chat_id.clone(),
            "done", visible, structured.clone(), None, prompt_tokens, completion_tokens,
            started.elapsed().as_millis() as i64).await {
            Ok((message_id, extraction_job_id)) => {
                guard.completed = true;
                chat_log("done", &[
                    ("turn_id", turn_id.clone()),
                    ("visible_chars", visible_chars.to_string()),
                    ("meta_parsed", structured.get("scene").map(|_| true).unwrap_or(false).to_string()),
                    ("finish_reason", finish_reason.clone()),
                    ("ms", started.elapsed().as_millis().to_string()),
                ]);
                let mid_for_state = message_id.clone().unwrap_or_default();
                // 状态抽取改到后台：完成通知不再等待这次模型调用（最长 8 秒），
                // 先带当前快照并标注「更新中」返回，客户端稍后重新获取即可看到更新后的状态。
                let state_snapshot = crate::state_api::pending_state_snapshot(&state_for_stream, &character_id, &chat_id).await;
                if !character_id.is_empty() && !chat_id.is_empty() {
                    // 状态、关系与成长更新放入后台执行，不再阻塞完成通知（失败仍静默忽略）。
                    let bg_state = state_for_stream.clone();
                    let bg_character = character_id.clone();
                    let bg_chat = chat_id.clone();
                    let bg_turn = turn_id.clone();
                    let bg_message = mid_for_state.clone();
                    tokio::spawn(async move {
                        let _ = crate::state_api::update_state_after_turn(&bg_state, &bg_character, &bg_chat, &bg_turn, &bg_message).await;
                        let _ = crate::relations_api::update_relations_after_turn(&bg_state, &bg_character, &bg_chat, &bg_turn, &bg_message).await;
                        let _ = crate::growth_api::update_adult_growth_after_turn(&bg_state, &bg_character, &bg_chat, &bg_turn).await;
                    });
                }
                yield Ok(sse_event("done", &json!({
                    "turn_id": turn_id, "message_id": message_id, "finish_reason": finish_reason,
                    "usage": {"prompt_tokens": prompt_tokens, "completion_tokens": completion_tokens},
                    "extraction_job_id": extraction_job_id, "state": state_snapshot,
                    "structured": if structured.as_object().map(|m| !m.is_empty()).unwrap_or(false) { structured } else { Value::Null }
                })));
            }
            Err(_) => {
                guard.completed = true;
                yield Ok(sse_event("error", &json!({"code": "internal_error", "message": "Internal server error", "turn_id": turn_id, "retryable": false})));
            }
        }
    };

    Ok(Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "text/event-stream")
        .header("cache-control", "no-cache")
        .header("x-accel-buffering", "no")
        .body(Body::from_stream(event_stream))
        .map_err(|_| ApiError::internal())?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::response::Response;
    use std::sync::{Arc, Mutex};

    type Seen = Arc<Mutex<Vec<Value>>>;

    /// 仅使用测试专属变量名和固定值，不读写正式配置/密钥文件，不与其它测试的环境变量冲突。
    const TEST_KEY_ENV: &str = "ROLEPLAY_FAILOVER_TEST_KEY";
    fn ensure_test_key() {
        std::env::set_var(TEST_KEY_ENV, "sk-test-failover-key");
    }

    fn test_channel(base_url: &str, model: &str, stream: bool) -> ProviderChannel {
        ProviderChannel {
            kind: "openai".into(),
            base_url: base_url.into(),
            api_key_env: TEST_KEY_ENV.into(),
            default_model: model.into(),
            timeout_s: 5.0,
            stream,
            max_tokens_field: "max_tokens".into(),
            extra_headers: HashMap::new(),
            fallback_profiles: Vec::new(),
            thinking_disabled: false,
        }
    }

    fn parse_providers(value: Value) -> ProvidersFile {
        serde_json::from_value(value).unwrap()
    }

    async fn serve_router(router: axum::Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let _ = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        format!("http://127.0.0.1:{}/v1", addr.port())
    }

    async fn record_500(State(seen): State<Seen>, Json(body): Json<Value>) -> StatusCode {
        seen.lock().unwrap().push(body);
        StatusCode::INTERNAL_SERVER_ERROR
    }

    async fn record_429(State(seen): State<Seen>, Json(body): Json<Value>) -> StatusCode {
        seen.lock().unwrap().push(body);
        StatusCode::TOO_MANY_REQUESTS
    }

    async fn record_400(State(seen): State<Seen>, Json(body): Json<Value>) -> (StatusCode, Json<Value>) {
        seen.lock().unwrap().push(body);
        (StatusCode::BAD_REQUEST, Json(json!({"error": {"message": "bad request detail"}})))
    }

    async fn record_200(State(seen): State<Seen>, Json(body): Json<Value>) -> Json<Value> {
        seen.lock().unwrap().push(body);
        Json(json!({"choices": [{"message": {"content": "backup-ok"}, "finish_reason": "stop"}]}))
    }

    async fn sse_error_before_token(State(seen): State<Seen>, Json(body): Json<Value>) -> Response {
        seen.lock().unwrap().push(body);
        Response::builder().status(StatusCode::OK)
            .header("content-type", "text/event-stream")
            .body(Body::from("data: {\"error\":{\"message\":\"stream failed\"}}\n\n")).unwrap()
    }

    /// #6：字符串型 error 帧（非 object）同样应被识别为错误事件。
    async fn sse_string_error_before_token(State(seen): State<Seen>, Json(body): Json<Value>) -> Response {
        seen.lock().unwrap().push(body);
        Response::builder().status(StatusCode::OK)
            .header("content-type", "text/event-stream")
            .body(Body::from("data: {\"error\":\"upstream overloaded\"}\n\n")).unwrap()
    }

    async fn sse_backup(State(seen): State<Seen>, Json(body): Json<Value>) -> Response {
        seen.lock().unwrap().push(body);
        Response::builder().status(StatusCode::OK)
            .header("content-type", "text/event-stream")
            .body(Body::from("data: {\"choices\":[{\"delta\":{\"content\":\"backup-sse\"}}]}\n\ndata: [DONE]\n\n")).unwrap()
    }

    async fn sse_first_then_error(State(seen): State<Seen>, Json(body): Json<Value>) -> Response {
        seen.lock().unwrap().push(body);
        Response::builder().status(StatusCode::OK)
            .header("content-type", "text/event-stream")
            .body(Body::from("data: {\"choices\":[{\"delta\":{\"content\":\"primary-delta\"}}]}\n\ndata: {\"error\":{\"message\":\"after token\"}}\n\n")).unwrap()
    }

    /// 200 但 body 是 HTML：非流式 failover 视为非法 JSON，流式候选视为非 SSE。
    async fn html_200(State(seen): State<Seen>, Json(body): Json<Value>) -> Response {
        seen.lock().unwrap().push(body);
        Response::builder().status(StatusCode::OK)
            .header("content-type", "text/html")
            .body(Body::from("<html><body>gateway bad</body></html>")).unwrap()
    }

    /// 200 且 JSON 合法，但缺少 choices。
    async fn no_choices_200(State(seen): State<Seen>, Json(body): Json<Value>) -> Json<Value> {
        seen.lock().unwrap().push(body);
        Json(json!({"id": "chatcmpl-no-choices", "object": "chat.completion"}))
    }

    /// 200 且 JSON 合法，但 choices 为空数组。
    async fn empty_choices_200(State(seen): State<Seen>, Json(body): Json<Value>) -> Json<Value> {
        seen.lock().unwrap().push(body);
        Json(json!({"id": "chatcmpl-empty-choices", "object": "chat.completion", "choices": []}))
    }

    /// 流式候选返回 200 但 body 为空（不是 SSE 帧）。
    async fn empty_body_200(State(seen): State<Seen>, Json(body): Json<Value>) -> Response {
        seen.lock().unwrap().push(body);
        Response::builder().status(StatusCode::OK)
            .header("content-type", "text/event-stream")
            .body(Body::from("")).unwrap()
    }

    fn sse_content_frame(text: &str) -> String {
        format!("data: {}\n\n", json!({"choices": [{"delta": {"content": text}}]}))
    }

    fn sse_content_frame_crlf(text: &str) -> String {
        format!("data: {}\r\n\r\n", json!({"choices": [{"delta": {"content": text}}]}))
    }

    fn sse_finish_frame(reason: &str) -> String {
        format!("data: {}\n\n", json!({"choices": [{"delta": {}, "finish_reason": reason}]}))
    }

    fn sse_finish_frame_crlf(reason: &str) -> String {
        format!("data: {}\r\n\r\n", json!({"choices": [{"delta": {}, "finish_reason": reason}]}))
    }

    fn event_text(events: &[Value]) -> String {
        events.iter().filter_map(|event| event.get("text").and_then(Value::as_str)).collect()
    }

    #[test]
    fn resolve_candidates_orders_dedups_and_does_not_recurse() {
        let file = parse_providers(json!({
            "active": {"main": "p"},
            "main": {"type":"openai","base_url":"http://127.0.0.1:1/v1","api_key_env":"MAIN_API_KEY","default_model":"m0"},
            "profiles": {
                "p": {"type":"openai","base_url":"http://127.0.0.1:1/v1","api_key_env":"MAIN_API_KEY","default_model":"m0","fallback_profiles":["dup","a","a"]},
                "dup": {"type":"openai","base_url":"http://127.0.0.1:1/v1","api_key_env":"MAIN_API_KEY","default_model":"m0"},
                "a": {"type":"openai","base_url":"http://127.0.0.1:2/v1","api_key_env":"A_API_KEY","default_model":"ma","fallback_profiles":["b"]},
                "b": {"type":"openai","base_url":"http://127.0.0.1:3/v1","api_key_env":"B_API_KEY","default_model":"mb"}
            }
        }));
        let candidates = resolve_candidates_from_file(&file, "main", true).unwrap();
        let models: Vec<&str> = candidates.iter().map(|c| c.default_model.as_str()).collect();
        // 主 m0；dup 与主签名相同去重；a 入选；a 档案内的 fallback b 不递归展开。
        assert_eq!(models, vec!["m0", "ma"]);
        assert_eq!(candidates[1].base_url, "http://127.0.0.1:2/v1");
        assert_eq!(candidates[1].api_key_env, "A_API_KEY");
    }

    #[test]
    fn resolve_candidates_caps_at_three_fallbacks() {
        let file = parse_providers(json!({
            "main": {"type":"openai","base_url":"http://127.0.0.1:1/v1","api_key_env":"MAIN_API_KEY","default_model":"m0",
                "fallback_profiles":["a","b","c","d","e"]},
            "profiles": {
                "a": {"type":"openai","base_url":"http://127.0.0.1:10/v1","api_key_env":"A","default_model":"ma"},
                "b": {"type":"openai","base_url":"http://127.0.0.1:11/v1","api_key_env":"B","default_model":"mb"},
                "c": {"type":"openai","base_url":"http://127.0.0.1:12/v1","api_key_env":"C","default_model":"mc"},
                "d": {"type":"openai","base_url":"http://127.0.0.1:13/v1","api_key_env":"D","default_model":"md"},
                "e": {"type":"openai","base_url":"http://127.0.0.1:14/v1","api_key_env":"E","default_model":"me"}
            }
        }));
        let candidates = resolve_candidates_from_file(&file, "main", true).unwrap();
        let models: Vec<&str> = candidates.iter().map(|c| c.default_model.as_str()).collect();
        assert_eq!(models, vec!["m0", "ma", "mb", "mc"]);
    }

    #[test]
    fn resolve_candidates_validates_each_base_url() {
        let file = parse_providers(json!({
            "main": {"type":"openai","base_url":"https://primary.example.com/v1","api_key_env":"A","default_model":"m0",
                "fallback_profiles":["private_backup","good_backup"]},
            "profiles": {
                "private_backup": {"type":"openai","base_url":"http://127.0.0.1:9/v1","api_key_env":"B","default_model":"mb"},
                "good_backup": {"type":"openai","base_url":"https://backup.example.com/v1","api_key_env":"C","default_model":"mc"}
            }
        }));
        let candidates = resolve_candidates_from_file(&file, "main", false).unwrap();
        let models: Vec<&str> = candidates.iter().map(|c| c.default_model.as_str()).collect();
        assert_eq!(models, vec!["m0", "mc"]);

        let bad_primary = parse_providers(json!({
            "main": {"type":"openai","base_url":"http://127.0.0.1:9/v1","api_key_env":"A","default_model":"m0"}
        }));
        let err = resolve_candidates_from_file(&bad_primary, "main", false).unwrap_err();
        assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(err.code, "upstream_url_not_allowed");
    }

    #[test]
    fn build_stream_payload_uses_candidate_model_stream_and_token_field() {
        let mut ch = test_channel("https://backup.example.com/v1", "backup-model", true);
        ch.max_tokens_field = "max_completion_tokens".into();
        let gen = json!({"top_p": 0.9, "frequency_penalty": 0.1, "presence_penalty": 0.2});
        let payload = build_stream_payload(&ch, &[], 0.7, 321, Some(&gen));
        assert_eq!(payload["model"], json!("backup-model"));
        assert_eq!(payload["stream"], json!(true));
        assert_eq!(payload["max_completion_tokens"], json!(321));
        assert!(payload.get("max_tokens").is_none());
        assert_eq!(payload["top_p"], json!(0.9));
        assert_eq!(payload["stream_options"], json!({"include_usage": true}));

        ch.max_tokens_field = "max_tokens".into();
        ch.stream = false;
        let payload = build_stream_payload(&ch, &[], 0.7, 321, None);
        assert_eq!(payload["model"], json!("backup-model"));
        assert_eq!(payload["stream"], json!(false));
        assert_eq!(payload["max_tokens"], json!(321));
        assert!(payload.get("max_completion_tokens").is_none());
        assert!(payload.get("stream_options").is_none(), "非流式请求不应带 stream_options");
    }

    #[test]
    fn build_stream_payload_thinking_disabled_sets_or_omits_thinking() {
        let mut ch = test_channel("https://backup.example.com/v1", "backup-model", true);
        let off = build_stream_payload(&ch, &[], 0.7, 321, None);
        assert!(off.get("thinking").is_none());

        ch.thinking_disabled = true;
        let on = build_stream_payload(&ch, &[], 0.7, 321, None);
        assert_eq!(on["thinking"], json!({"type": "disabled"}));
    }

    #[test]
    fn resolve_candidates_defaults_missing_thinking_disabled_and_keeps_per_candidate_flag() {
        let file = parse_providers(json!({
            "main": {"type":"openai","base_url":"http://127.0.0.1:1/v1","api_key_env":"MAIN_API_KEY","default_model":"m0","fallback_profiles":["on"]},
            "profiles": {
                "on": {"type":"openai","base_url":"http://127.0.0.1:1/v1","api_key_env":"MAIN_API_KEY","default_model":"m0","thinking_disabled":true}
            }
        }));
        let candidates = resolve_candidates_from_file(&file, "main", true).unwrap();
        // 旧配置缺失字段按 false；仅 thinking_disabled 不同的备用候选不应被去重吞掉。
        assert_eq!(candidates.len(), 2);
        assert!(!candidates[0].thinking_disabled);
        assert!(candidates[1].thinking_disabled);
    }

    #[tokio::test]
    async fn failover_applies_thinking_disabled_per_candidate_and_keeps_existing_when_false() {
        ensure_test_key();
        let primary_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let backup_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let primary_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(record_500)).with_state(primary_seen.clone());
        let backup_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(record_200)).with_state(backup_seen.clone());
        let primary_url = serve_router(primary_router).await;
        let backup_url = serve_router(backup_router).await;
        let primary = test_channel(&primary_url, "primary-model", false);
        let mut backup = test_channel(&backup_url, "backup-model", false);
        backup.thinking_disabled = true;
        let candidates = vec![primary, backup];
        let (body, chosen) = chat_completion_failover_candidates(&candidates, None, |ch| {
            json!({"model": ch.default_model, "messages": [], "stream": false, "thinking": {"type": "enabled"}})
        }).await.unwrap();
        assert_eq!(body["choices"][0]["message"]["content"], json!("backup-ok"));
        assert_eq!(chosen.default_model, "backup-model");
        let p = primary_seen.lock().unwrap();
        let b = backup_seen.lock().unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(b.len(), 1);
        // false 候选保留闭包已有 thinking；true 候选的实际请求被覆盖为 disabled。
        assert_eq!(p[0]["thinking"], json!({"type": "enabled"}));
        assert_eq!(b[0]["thinking"], json!({"type": "disabled"}));
    }

    #[tokio::test]
    async fn open_stream_applies_thinking_disabled_per_candidate_and_keeps_existing_when_false() {
        ensure_test_key();
        let primary_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let backup_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let primary_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(record_500)).with_state(primary_seen.clone());
        let backup_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(sse_backup)).with_state(backup_seen.clone());
        let primary_url = serve_router(primary_router).await;
        let backup_url = serve_router(backup_router).await;
        let mut primary = test_channel(&primary_url, "primary-model", true);
        primary.thinking_disabled = true;
        let backup = test_channel(&backup_url, "backup-model", true);
        let candidates = vec![primary, backup];
        let locked = open_stream_upstream_candidates(&candidates, None, |ch| {
            json!({"model": ch.default_model, "messages": [], "stream": true, "thinking": {"type": "enabled"}})
        }).await.unwrap();
        assert_eq!(locked.first_delta.as_deref(), Some("backup-sse"));
        assert_eq!(locked.candidate.default_model, "backup-model");
        let p = primary_seen.lock().unwrap();
        let b = backup_seen.lock().unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(b.len(), 1);
        // 流式入口同样按候选覆盖：主候选 true 覆盖，备用候选 false 保留原有 thinking。
        assert_eq!(p[0]["thinking"], json!({"type": "disabled"}));
        assert_eq!(b[0]["thinking"], json!({"type": "enabled"}));
    }

    #[test]
    fn redact_upstream_text_hides_key_and_truncates() {
        let key = "sk-test-failover-key";
        let raw = format!("Authorization: Bearer {key}\n{}", "x".repeat(400));
        let out = redact_upstream_text(&raw, key);
        assert!(!out.contains(key));
        assert!(out.contains("***"));
        assert!(out.chars().count() <= 240);
    }

    #[test]
    fn final_failover_error_prefers_upstream_http_code() {
        let failures = vec!["candidate 1: connect_error".to_string()];
        assert_eq!(final_failover_error(&failures, Some("upstream_5xx"), true, false).code, "upstream_5xx");
        assert_eq!(final_failover_error(&failures, None, true, false).code, "bad_response");
        assert_eq!(final_failover_error(&failures, None, false, true).code, "upstream_not_configured");
    }

    #[tokio::test]
    async fn failover_switches_to_backup_on_5xx_and_uses_candidate_model() {
        ensure_test_key();
        let primary_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let backup_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let primary_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(record_500)).with_state(primary_seen.clone());
        let backup_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(record_200)).with_state(backup_seen.clone());
        let primary_url = serve_router(primary_router).await;
        let backup_url = serve_router(backup_router).await;
        let candidates = vec![test_channel(&primary_url, "primary-model", false), test_channel(&backup_url, "backup-model", false)];
        let (body, chosen) = chat_completion_failover_candidates(&candidates, None, |ch| {
            json!({"model": ch.default_model, "messages": [], "stream": false})
        }).await.unwrap();
        assert_eq!(body["choices"][0]["message"]["content"], json!("backup-ok"));
        assert_eq!(chosen.default_model, "backup-model");
        let p = primary_seen.lock().unwrap();
        let b = backup_seen.lock().unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(b.len(), 1);
        assert_eq!(p[0]["model"], json!("primary-model"));
        assert_eq!(b[0]["model"], json!("backup-model"));
    }

    #[tokio::test]
    async fn failover_switches_to_backup_on_429() {
        ensure_test_key();
        let primary_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let backup_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let primary_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(record_429)).with_state(primary_seen.clone());
        let backup_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(record_200)).with_state(backup_seen.clone());
        let primary_url = serve_router(primary_router).await;
        let backup_url = serve_router(backup_router).await;
        let candidates = vec![test_channel(&primary_url, "primary-model", false), test_channel(&backup_url, "backup-model", false)];
        let (_, chosen) = chat_completion_failover_candidates(&candidates, None, |ch| {
            json!({"model": ch.default_model, "messages": [], "stream": false})
        }).await.unwrap();
        assert_eq!(chosen.default_model, "backup-model");
        assert_eq!(backup_seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn failover_does_not_switch_on_4xx_and_surfaces_upstream_detail() {
        ensure_test_key();
        let primary_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let backup_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let primary_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(record_400)).with_state(primary_seen.clone());
        let backup_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(record_200)).with_state(backup_seen.clone());
        let primary_url = serve_router(primary_router).await;
        let backup_url = serve_router(backup_router).await;
        let candidates = vec![test_channel(&primary_url, "primary-model", false), test_channel(&backup_url, "backup-model", false)];
        let err = chat_completion_failover_candidates(&candidates, None, |ch| {
            json!({"model": ch.default_model, "messages": [], "stream": false})
        }).await.unwrap_err();
        assert_eq!(err.code, "upstream_4xx");
        assert!(err.message.contains("bad request detail"));
        assert!(backup_seen.lock().unwrap().is_empty());
        assert_eq!(primary_seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn failover_all_candidates_failed_returns_clear_error_without_key_leak() {
        ensure_test_key();
        let seen1: Seen = Arc::new(Mutex::new(Vec::new()));
        let seen2: Seen = Arc::new(Mutex::new(Vec::new()));
        let r1 = axum::Router::new().route("/v1/chat/completions", axum::routing::post(record_500)).with_state(seen1.clone());
        let r2 = axum::Router::new().route("/v1/chat/completions", axum::routing::post(record_500)).with_state(seen2.clone());
        let u1 = serve_router(r1).await;
        let u2 = serve_router(r2).await;
        let candidates = vec![test_channel(&u1, "primary-model", false), test_channel(&u2, "backup-model", false)];
        let err = chat_completion_failover_candidates(&candidates, None, |ch| {
            json!({"model": ch.default_model, "messages": [], "stream": false})
        }).await.unwrap_err();
        assert_eq!(err.code, "upstream_5xx");
        assert!(err.message.starts_with("All provider candidates failed"));
        assert!(err.message.contains("candidate 1"));
        assert!(err.message.contains("candidate 2"));
        assert!(!err.message.contains("sk-test-failover-key"));
        assert!(!err.message.contains("Bearer"));
    }

    #[tokio::test]
    async fn failover_switches_to_backup_on_invalid_json_response() {
        ensure_test_key();
        let primary_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let backup_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let primary_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(html_200)).with_state(primary_seen.clone());
        let backup_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(record_200)).with_state(backup_seen.clone());
        let primary_url = serve_router(primary_router).await;
        let backup_url = serve_router(backup_router).await;
        let candidates = vec![test_channel(&primary_url, "primary-model", false), test_channel(&backup_url, "backup-model", false)];
        let (body, chosen) = chat_completion_failover_candidates(&candidates, None, |ch| {
            json!({"model": ch.default_model, "messages": [], "stream": false})
        }).await.unwrap();
        assert_eq!(body["choices"][0]["message"]["content"], json!("backup-ok"));
        assert_eq!(chosen.default_model, "backup-model");
        assert_eq!(primary_seen.lock().unwrap().len(), 1);
        assert_eq!(backup_seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn failover_switches_to_backup_when_choices_missing_or_empty() {
        ensure_test_key();
        for (label, missing) in [("missing", true), ("empty", false)] {
            let primary_seen: Seen = Arc::new(Mutex::new(Vec::new()));
            let backup_seen: Seen = Arc::new(Mutex::new(Vec::new()));
            let primary_router = if missing {
                axum::Router::new().route("/v1/chat/completions", axum::routing::post(no_choices_200)).with_state(primary_seen.clone())
            } else {
                axum::Router::new().route("/v1/chat/completions", axum::routing::post(empty_choices_200)).with_state(primary_seen.clone())
            };
            let backup_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(record_200)).with_state(backup_seen.clone());
            let primary_url = serve_router(primary_router).await;
            let backup_url = serve_router(backup_router).await;
            let candidates = vec![test_channel(&primary_url, "primary-model", false), test_channel(&backup_url, "backup-model", false)];
            let (body, chosen) = chat_completion_failover_candidates(&candidates, None, |ch| {
                json!({"model": ch.default_model, "messages": [], "stream": false})
            }).await.unwrap();
            assert_eq!(body["choices"][0]["message"]["content"], json!("backup-ok"), "case {label}");
            assert_eq!(chosen.default_model, "backup-model", "case {label}: 无 choices 应切换备用");
            assert_eq!(primary_seen.lock().unwrap().len(), 1, "case {label}");
            assert_eq!(backup_seen.lock().unwrap().len(), 1, "case {label}");
        }
    }

    #[tokio::test]
    async fn failover_single_candidate_invalid_json_and_missing_choices_keep_bad_response() {
        ensure_test_key();
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(html_200)).with_state(seen.clone());
        let url = serve_router(router).await;
        let candidate = test_channel(&url, "primary-model", false);
        let single = vec![candidate];
        let err = chat_completion_failover_candidates(&single, None, |ch| {
            json!({"model": ch.default_model, "messages": [], "stream": false})
        }).await.unwrap_err();
        assert_eq!(err.status, StatusCode::BAD_GATEWAY);
        assert_eq!(err.code, "bad_response");
        assert!(err.message.contains("candidate 1: invalid_json"), "message={}", err.message);

        let seen2: Seen = Arc::new(Mutex::new(Vec::new()));
        let router2 = axum::Router::new().route("/v1/chat/completions", axum::routing::post(no_choices_200)).with_state(seen2.clone());
        let url2 = serve_router(router2).await;
        let candidate2 = test_channel(&url2, "primary-model", false);
        let single2 = vec![candidate2];
        let err2 = chat_completion_failover_candidates(&single2, None, |ch| {
            json!({"model": ch.default_model, "messages": [], "stream": false})
        }).await.unwrap_err();
        assert_eq!(err2.status, StatusCode::BAD_GATEWAY);
        assert_eq!(err2.code, "bad_response");
        assert!(err2.message.contains("candidate 1: no_choices"), "message={}", err2.message);
    }

    #[tokio::test]
    async fn stream_switches_to_backup_when_nonstream_candidate_returns_invalid_json() {
        ensure_test_key();
        let primary_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let backup_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let primary_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(html_200)).with_state(primary_seen.clone());
        let backup_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(sse_backup)).with_state(backup_seen.clone());
        let primary_url = serve_router(primary_router).await;
        let backup_url = serve_router(backup_router).await;
        let candidates = vec![test_channel(&primary_url, "primary-model", false), test_channel(&backup_url, "backup-model", true)];
        let locked = open_stream_upstream_candidates(&candidates, None, |ch| {
            json!({"model": ch.default_model, "messages": [], "stream": ch.stream})
        }).await.unwrap();
        assert_eq!(locked.first_delta.as_deref(), Some("backup-sse"), "非流式候选 200 非法 JSON 应切换备用");
        assert_eq!(locked.candidate.default_model, "backup-model");
        assert_eq!(primary_seen.lock().unwrap().len(), 1);
        assert_eq!(backup_seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn stream_switches_to_backup_when_nonstream_candidate_has_no_choices() {
        ensure_test_key();
        for (label, missing) in [("missing", true), ("empty", false)] {
            let primary_seen: Seen = Arc::new(Mutex::new(Vec::new()));
            let backup_seen: Seen = Arc::new(Mutex::new(Vec::new()));
            let primary_router = if missing {
                axum::Router::new().route("/v1/chat/completions", axum::routing::post(no_choices_200)).with_state(primary_seen.clone())
            } else {
                axum::Router::new().route("/v1/chat/completions", axum::routing::post(empty_choices_200)).with_state(primary_seen.clone())
            };
            let backup_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(sse_backup)).with_state(backup_seen.clone());
            let primary_url = serve_router(primary_router).await;
            let backup_url = serve_router(backup_router).await;
            let candidates = vec![test_channel(&primary_url, "primary-model", false), test_channel(&backup_url, "backup-model", true)];
            let locked = open_stream_upstream_candidates(&candidates, None, |ch| {
                json!({"model": ch.default_model, "messages": [], "stream": ch.stream})
            }).await.unwrap();
            assert_eq!(locked.first_delta.as_deref(), Some("backup-sse"), "case {label}: 非流式候选 200 无 choices 应切换备用");
            assert_eq!(locked.candidate.default_model, "backup-model", "case {label}");
            assert_eq!(primary_seen.lock().unwrap().len(), 1, "case {label}");
            assert_eq!(backup_seen.lock().unwrap().len(), 1, "case {label}");
        }
    }

    #[tokio::test]
    async fn stream_single_candidate_nonstream_no_choices_keeps_locked_semantics() {
        ensure_test_key();
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(no_choices_200)).with_state(seen.clone());
        let url = serve_router(router).await;
        let candidates = vec![test_channel(&url, "primary-model", false)];
        let locked = open_stream_upstream_candidates(&candidates, None, |ch| {
            json!({"model": ch.default_model, "messages": [], "stream": ch.stream})
        }).await.unwrap();
        // 最后一个（也是唯一）候选的无 choices 保持既有“锁定空流”语义：上层仍按模型没有返回正文收尾。
        assert!(locked.first_delta.is_none());
        assert!(locked.finish_reason.is_none());
        assert!(locked.stream.is_none());
        assert!(locked.usage.prompt_tokens.is_none());
        assert!(locked.usage.completion_tokens.is_none());
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn stream_switches_to_backup_when_primary_body_is_not_sse() {
        ensure_test_key();
        let primary_seen_html: Seen = Arc::new(Mutex::new(Vec::new()));
        let primary_seen_empty: Seen = Arc::new(Mutex::new(Vec::new()));
        let cases = [
            ("html", primary_seen_html.clone(), axum::Router::new().route("/v1/chat/completions", axum::routing::post(html_200)).with_state(primary_seen_html.clone())),
            ("empty", primary_seen_empty.clone(), axum::Router::new().route("/v1/chat/completions", axum::routing::post(empty_body_200)).with_state(primary_seen_empty.clone())),
        ];
        for (label, primary_seen, primary_router) in cases {
            let backup_seen: Seen = Arc::new(Mutex::new(Vec::new()));
            let backup_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(sse_backup)).with_state(backup_seen.clone());
            let primary_url = serve_router(primary_router).await;
            let backup_url = serve_router(backup_router).await;
            let candidates = vec![test_channel(&primary_url, "primary-model", true), test_channel(&backup_url, "backup-model", true)];
            let locked = open_stream_upstream_candidates(&candidates, None, |ch| {
                json!({"model": ch.default_model, "messages": [], "stream": true})
            }).await.unwrap();
            assert_eq!(locked.first_delta.as_deref(), Some("backup-sse"), "case {label}: 非 SSE 200 应切换备用");
            assert_eq!(locked.candidate.default_model, "backup-model", "case {label}");
            assert_eq!(primary_seen.lock().unwrap().len(), 1, "case {label}");
            assert_eq!(backup_seen.lock().unwrap().len(), 1, "case {label}");
        }
    }

    #[tokio::test]
    async fn stream_single_candidate_non_sse_keeps_locked_empty_stream_semantics() {
        ensure_test_key();
        let seen_html: Seen = Arc::new(Mutex::new(Vec::new()));
        let seen_empty: Seen = Arc::new(Mutex::new(Vec::new()));
        let cases = [
            ("html", axum::Router::new().route("/v1/chat/completions", axum::routing::post(html_200)).with_state(seen_html.clone())),
            ("empty", axum::Router::new().route("/v1/chat/completions", axum::routing::post(empty_body_200)).with_state(seen_empty.clone())),
        ];
        for (label, router) in cases {
        let url = serve_router(router).await;
        let candidates = vec![test_channel(&url, "primary-model", true)];
        let locked = open_stream_upstream_candidates(&candidates, None, |ch| {
            json!({"model": ch.default_model, "messages": [], "stream": true})
        }).await.unwrap();
        // 单候选/最后候选空流保持既有“锁定空流”语义：上层按模型没有返回正文（upstream_bad_response）收尾。
        assert!(locked.first_delta.is_none(), "case {label}");
        assert!(locked.finish_reason.is_none(), "case {label}");
        assert!(locked.stream.is_none(), "case {label}");
        assert!(locked.usage.prompt_tokens.is_none(), "case {label}");
        assert!(locked.usage.completion_tokens.is_none(), "case {label}");
        }
    }

    #[tokio::test]
    async fn single_candidate_non_sse_stream_keeps_upstream_bad_response() {
        let _env_lock = PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        ensure_test_key();
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new()
            .route("/v1/chat/completions", axum::routing::post(html_200))
            .with_state(seen.clone());
        let base = serve_router(router).await;
        let db = ChatTempDb::new();
        { let conn = db.conn(); insert_prompt_history_fixture(&conn); }
        let providers_path = db.dir.join("providers.json");
        let keys_path = db.dir.join("keys.json");
        std::fs::write(&providers_path, json!({
            "main": {
                "type": "openai", "base_url": base, "api_key_env": TEST_KEY_ENV,
                "default_model": "mock-model", "timeout_s": 5.0, "stream": true, "max_tokens_field": "max_tokens"
            }
        }).to_string()).unwrap();
        std::fs::write(&keys_path, "{}").unwrap();
        let _env = ChatEnvRestore::set(vec![
            ("PROVIDERS_CONFIG", providers_path.to_string_lossy().to_string()),
            ("PROVIDER_KEYS_FILE", keys_path.to_string_lossy().to_string()),
            ("UPSTREAM_ALLOW_PRIVATE", "1".to_string()),
        ]);
        let state = test_state(&db);
        let headers = chat_auth_headers(&state);
        let resp = send_message(
            State(state.clone()), headers, AxumPath("char-1".to_string()),
            Json(payload_send_request("非SSE单候选测试", "client-non-sse-single", json!({}))),
        ).await.unwrap();
        let bytes = axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024).await.unwrap();
        let sse_text = String::from_utf8_lossy(&bytes);
        assert!(sse_text.contains("upstream_bad_response"), "单候选非 SSE 应仍报 upstream_bad_response: {sse_text}");
        assert!(sse_text.contains("模型没有返回正文"), "SSE: {sse_text}");
        let (status, error_code): (String, Option<String>) = db.conn().query_row(
            "SELECT status, error_code FROM turns WHERE chat_id='chat-1' ORDER BY seq DESC LIMIT 1", [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(status, "failed");
        assert_eq!(error_code.as_deref(), Some("upstream_bad_response"));
    }

    #[tokio::test]
    async fn stream_failover_switches_on_5xx_before_first_token() {
        ensure_test_key();
        let primary_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let backup_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let primary_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(record_500)).with_state(primary_seen.clone());
        let backup_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(sse_backup)).with_state(backup_seen.clone());
        let primary_url = serve_router(primary_router).await;
        let backup_url = serve_router(backup_router).await;
        let candidates = vec![test_channel(&primary_url, "primary-model", true), test_channel(&backup_url, "backup-model", true)];
        let locked = open_stream_upstream_candidates(&candidates, None, |ch| {
            json!({"model": ch.default_model, "messages": [], "stream": true})
        }).await.unwrap();
        assert_eq!(locked.first_delta.as_deref(), Some("backup-sse"));
        assert_eq!(locked.candidate.default_model, "backup-model");
        assert_eq!(primary_seen.lock().unwrap().len(), 1);
        let backup_payloads = backup_seen.lock().unwrap();
        assert_eq!(backup_payloads.len(), 1);
        assert_eq!(backup_payloads[0]["model"], json!("backup-model"));
    }

    #[tokio::test]
    async fn stream_does_not_switch_on_4xx() {
        ensure_test_key();
        let primary_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let backup_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let primary_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(record_400)).with_state(primary_seen.clone());
        let backup_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(sse_backup)).with_state(backup_seen.clone());
        let primary_url = serve_router(primary_router).await;
        let backup_url = serve_router(backup_router).await;
        let candidates = vec![test_channel(&primary_url, "primary-model", true), test_channel(&backup_url, "backup-model", true)];
        let err = open_stream_upstream_candidates(&candidates, None, |ch| {
            json!({"model": ch.default_model, "messages": [], "stream": true})
        }).await.err().unwrap();
        assert_eq!(err.code, "upstream_4xx");
        assert!(err.message.contains("bad request detail"));
        assert_eq!(primary_seen.lock().unwrap().len(), 1);
        assert!(backup_seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn stream_switches_to_backup_on_error_frame_before_first_token() {
        ensure_test_key();
        let primary_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let backup_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let primary_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(sse_error_before_token)).with_state(primary_seen.clone());
        let backup_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(sse_backup)).with_state(backup_seen.clone());
        let primary_url = serve_router(primary_router).await;
        let backup_url = serve_router(backup_router).await;
        let candidates = vec![test_channel(&primary_url, "primary-model", true), test_channel(&backup_url, "backup-model", true)];
        let locked = open_stream_upstream_candidates(&candidates, None, |ch| {
            json!({"model": ch.default_model, "messages": [], "stream": true})
        }).await.unwrap();
        assert_eq!(locked.first_delta.as_deref(), Some("backup-sse"), "首 token 前 error 帧应切换备用候选");
        assert_eq!(locked.candidate.default_model, "backup-model");
        assert_eq!(primary_seen.lock().unwrap().len(), 1);
        let backup_payloads = backup_seen.lock().unwrap();
        assert_eq!(backup_payloads.len(), 1);
        assert_eq!(backup_payloads[0]["model"], json!("backup-model"));
    }

    #[tokio::test]
    async fn stream_switches_to_backup_on_string_error_frame_before_first_token() {
        ensure_test_key();
        let primary_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let backup_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let primary_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(sse_string_error_before_token)).with_state(primary_seen.clone());
        let backup_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(sse_backup)).with_state(backup_seen.clone());
        let primary_url = serve_router(primary_router).await;
        let backup_url = serve_router(backup_router).await;
        let candidates = vec![test_channel(&primary_url, "primary-model", true), test_channel(&backup_url, "backup-model", true)];
        let locked = open_stream_upstream_candidates(&candidates, None, |ch| {
            json!({"model": ch.default_model, "messages": [], "stream": true})
        }).await.unwrap();
        assert_eq!(locked.first_delta.as_deref(), Some("backup-sse"), "字符串型 error 帧应与对象型一样触发切换");
        assert_eq!(locked.candidate.default_model, "backup-model");
        assert_eq!(primary_seen.lock().unwrap().len(), 1);
        assert_eq!(backup_seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn stream_single_candidate_error_frame_keeps_bad_response() {
        ensure_test_key();
        let primary_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let primary_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(sse_error_before_token)).with_state(primary_seen.clone());
        let primary_url = serve_router(primary_router).await;
        let candidates = vec![test_channel(&primary_url, "primary-model", true)];
        let err = open_stream_upstream_candidates(&candidates, None, |ch| {
            json!({"model": ch.default_model, "messages": [], "stream": true})
        }).await.err().unwrap();
        assert_eq!(err.status, StatusCode::BAD_GATEWAY);
        assert_eq!(err.code, "bad_response");
        assert!(err.message.contains("candidate 1: stream_error"), "message={}", err.message);
        assert_eq!(primary_seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn stream_does_not_switch_after_first_token_received() {
        ensure_test_key();
        let primary_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let backup_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let primary_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(sse_first_then_error)).with_state(primary_seen.clone());
        let backup_router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(sse_backup)).with_state(backup_seen.clone());
        let primary_url = serve_router(primary_router).await;
        let backup_url = serve_router(backup_router).await;
        let candidates = vec![test_channel(&primary_url, "primary-model", true), test_channel(&backup_url, "backup-model", true)];
        let locked = open_stream_upstream_candidates(&candidates, None, |ch| {
            json!({"model": ch.default_model, "messages": [], "stream": true})
        }).await.unwrap();
        assert_eq!(locked.first_delta.as_deref(), Some("primary-delta"));
        assert_eq!(locked.candidate.default_model, "primary-model");
        assert!(backup_seen.lock().unwrap().is_empty());
        // 首 token 后继续消费流直到结束/错误，也不会再触发切换。
        if let Some(mut stream) = locked.stream {
            while let Some(_item) = stream.next().await {}
        }
        assert!(backup_seen.lock().unwrap().is_empty());
        assert_eq!(primary_seen.lock().unwrap().len(), 1);
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn scene_fallback_without_material_uses_default_set() {
        assert_eq!(
            scene_fallback_options("story", None, ""),
            strings(&["继续听对方说", "换个话题", "先观察对方的反应"])
        );
        assert_eq!(
            scene_fallback_options("intimate", None, ""),
            strings(&["回应这个动作", "先缓一缓", "开口说点什么"])
        );
        assert_eq!(
            scene_fallback_options("afterglow", None, ""),
            strings(&["回应这个动作", "先缓一缓", "开口说点什么"])
        );
        assert!(scene_fallback_options("chat", None, "").is_empty());
    }

    #[test]
    fn scene_fallback_extracts_meta_material_and_limits_options() {
        let value = json!({
            "scene": "夜里·出租屋·只开了床头灯",
            "status": "刚下班·有点累",
            "hook": "她抬眼看你，等你解释",
            "actions": ["低头搅着杯子里的汤"],
            "messages": ["你怎么现在才回来？我把菜又热了一遍。"]
        });
        let map = value.as_object().unwrap();
        let options = scene_fallback_options("story", Some(map), "她轻声催你坐下。");
        assert_eq!(options.len(), 3);
        assert!(options.iter().all(|o| o.chars().count() <= 24));
        assert!(options[0].contains("你怎么现在才回来"));
        assert!(options.iter().any(|o| o.contains("她抬眼看你")));
        assert!(options.iter().any(|o| o.contains("低头搅着杯子")));
        let mut uniq = options.clone();
        uniq.sort();
        uniq.dedup();
        assert_eq!(uniq.len(), options.len());
    }

    #[test]
    fn scene_fallback_uses_scene_status_and_visible() {
        let value = json!({
            "scene": "夜里·出租屋·只开了床头灯",
            "status": "刚下班·有点累"
        });
        let map = value.as_object().unwrap();
        let options = scene_fallback_options("story", Some(map), "她低声说：“先坐一会儿。”");
        assert_eq!(options.len(), 3);
        assert!(options.iter().all(|o| o.chars().count() <= 24));
        assert!(options[0].contains("只开了床头灯"));
        assert!(options[1].contains("有点累"));
        assert!(options[2].contains("先坐一会儿"));
    }

    #[test]
    fn scene_fallback_dedups_and_keeps_intimate_tone() {
        let long_action = "低头搅着杯子里的汤".repeat(6);
        let value = json!({
            "messages": ["……"],
            "actions": [long_action.clone(), long_action]
        });
        let map = value.as_object().unwrap();
        let options = scene_fallback_options("afterglow", Some(map), "");
        assert!(options.iter().all(|o| o.chars().count() <= 24));
        assert_eq!(options.iter().filter(|o| o.as_str().starts_with("凑近些")).count(), 1);
        assert!(options.iter().any(|o| o.as_str() == "先缓一缓"));
        assert!(!options.iter().any(|o| o.as_str() == "继续听对方说"));
    }

    fn meta_block_repair_fixes_common_format_errors_without_changing_content() {
        // 末尾多一个逗号
        assert_eq!(repair_meta_json(r#"{"scene":"夜里",}"#), r#"{"scene":"夜里"}"#);
        // 字段名没加引号
        assert_eq!(repair_meta_json(r#"{scene:"夜里",status:"累"}"#), r#"{"scene":"夜里","status":"累"}"#);
        // True / False / None
        assert_eq!(repair_meta_json(r#"{"intimate":True,"afterglow":False,"x":None}"#), r#"{"intimate":true,"afterglow":false,"x":null}"#);
        // 中文引号与全角标点
        assert_eq!(repair_meta_json("{“scene”:”夜里”， “status”:”累”}"), r#"{"scene":"夜里", "status":"累"}"#);
        // 标准写法原样保留，字符串里的逗号和引号不受影响
        let standard = r#"{"scene":"夜里，下雨","status":"他说“好”","options":["a","b"],"hook":""}"#;
        assert_eq!(repair_meta_json(standard), standard);
        // 以 True/False/None 开头的普通字段名不会被误改
        assert_eq!(repair_meta_json(r#"{"a":1,True_story:2}"#), r#"{"a":1,"True_story":2}"#);
    }

    #[test]
    fn meta_block_repair_unifies_comma_handling_and_keeps_strings_intact() {
        // 英文逗号后裸字段名（含逗号后保留空白）。
        assert_eq!(repair_meta_json(r#"{"scene":"夜里",status:"累"}"#), r#"{"scene":"夜里","status":"累"}"#);
        assert_eq!(repair_meta_json(r#"{"scene":"夜里", status:"累"}"#), r#"{"scene":"夜里", "status":"累"}"#);
        // 中文逗号后裸字段名（无空白与带空白）。
        assert_eq!(repair_meta_json("{“scene”:”夜里”，status:”累”}"), r#"{"scene":"夜里","status":"累"}"#);
        assert_eq!(repair_meta_json("{“scene”:”夜里”， status:”累”}"), r#"{"scene":"夜里", "status":"累"}"#);
        // 尾逗号（全角/半角、对象/数组）丢弃。
        assert_eq!(repair_meta_json(r#"{"scene":"夜里",}"#), r#"{"scene":"夜里"}"#);
        assert_eq!(repair_meta_json("{“scene”:”夜里”，}"), r#"{"scene":"夜里"}"#);
        assert_eq!(repair_meta_json(r#"{"a":[1,2,],}"#), r#"{"a":[1,2]}"#);
        // 字符串字面量内的逗号/中文引号/冒号不得误处理（英文与中文引号字符串）。
        let standard = r#"{"scene":"夜里，下雨","note":"a, b: c","quote":"他说“好”，又说\"走\"","after":1}"#;
        assert_eq!(repair_meta_json(standard), standard);
        let zh_strings = "{“scene”:”夜里，下雨”，”note”:”a, b: c”}";
        assert_eq!(repair_meta_json(zh_strings), r#"{"scene":"夜里，下雨","note":"a, b: c"}"#);
    }

    fn parse_reply_meta_tolerates_minor_json_errors_and_falls_back_on_garbage() {
        let cases: [(&str, &str); 4] = [
            (r#"{"scene":"夜里","status":"累","messages":["你怎么才来"],"actions":[],"options":[],"hook":"",}"#, "夜里"),
            (r#"{scene:"夜里",status:"累"}"#, "夜里"),
            (r#"{"scene":"夜里","intimate":False}"#, "夜里"),
            ("{“scene”:”夜里”}", "夜里"),
        ];
        for (block, expected_scene) in cases {
            let raw = format!("她放下杯子。\n<<<META{block}META>>>");
            let (visible, structured) = parse_reply_meta(&raw, "story", true, "auto");
            assert_eq!(visible, "她放下杯子。", "block={block}");
            assert_eq!(structured.get("scene").and_then(Value::as_str), Some(expected_scene), "block={block}");
            assert_eq!(structured.get("mode").and_then(Value::as_str), Some("story"));
        }
        // 彻底不是 JSON 时：正文照常显示，状态信息为空，选项用兜底，不崩溃。
        let (_, structured) = parse_reply_meta("她笑了。\n<<<META这不是JSONMETA>>>", "story", true, "auto");
        assert_eq!(structured.get("scene").and_then(Value::as_str), Some(""));
        assert!(structured.get("options").and_then(Value::as_array).map(|a| !a.is_empty()).unwrap_or(false));
        // 纯文本和带代码块的写法都保持原有行为。
        let (plain, _) = parse_reply_meta("她笑了。", "chat", true, "auto");
        assert_eq!(plain, "她笑了。");
        assert!(parse_meta_block("```json\n{\"scene\":\"公园\"}\n```").is_none(), "代码块去壳由 parse_reply_meta 负责，这里保持严格");
        assert_eq!(parse_meta_block("{scene:\"公园\",}").unwrap()["scene"], "公园");
    }

    #[test]
    fn chat_log_formats_fields_without_content() {
        // 只验证格式化辅助不 panic；字段值原样输出，调用方保证不传入聊天内容。
        chat_log("send", &[("turn_id", "turn_abc".to_string()), ("prompt_tokens", "12".to_string())]);
    }

    #[test]
    fn parse_reply_meta_uses_scene_fallback_and_keeps_empty_cases() {
        let raw = r#"她把杯子推到你面前。
<<<META{"scene":"夜里·出租屋·只开了床头灯","status":"刚下班·有点累","messages":["你怎么现在才回来？"],"actions":[],"options":[],"hook":""}META>>>"#;
        let (visible, structured) = parse_reply_meta(raw, "story", true, "auto");
        assert_eq!(visible, "她把杯子推到你面前。");
        let options = structured.get("options").and_then(Value::as_array).unwrap();
        assert_eq!(options.len(), 3);
        assert!(options.iter().all(|v| v.as_str().map(|s| s.chars().count() <= 24).unwrap_or(false)));

        let (_, chat) = parse_reply_meta(raw, "chat", true, "auto");
        assert_eq!(chat.get("options").unwrap().as_array().unwrap().len(), 0);
        let (_, disabled) = parse_reply_meta(raw, "story", false, "auto");
        assert_eq!(disabled.get("options").unwrap().as_array().unwrap().len(), 0);
    }

    #[test]
    fn message_content_supports_string_array_parts_and_object_text() {
        assert_eq!(message_content(&json!("普通正文")), Some("普通正文".to_string()));
        assert_eq!(message_content(&json!("")), None);
        assert_eq!(
            message_content(&json!([{"type":"text","text":"甲"},{"type":"text","text":"乙"}])),
            Some("甲乙".to_string()),
        );
        // 数组：字符串 part 直接拼接，object 取 text，非文本 part（图片/数字/null/无 text）忽略。
        assert_eq!(
            message_content(&json!([{"type":"text","text":"甲"},{"type":"image_url","image_url":{"url":"x"}},"乙",123,null,{"text":"丙"},{"no_text":1}])),
            Some("甲乙丙".to_string()),
        );
        assert_eq!(message_content(&json!([{"type":"image_url","image_url":{"url":"x"}}])), None);
        assert_eq!(message_content(&json!([])), None);
        assert_eq!(message_content(&json!({"text":"对象正文"})), Some("对象正文".to_string()));
        assert_eq!(message_content(&json!({"text":""})), None);
        assert_eq!(message_content(&json!({"text":123})), None);
        assert_eq!(message_content(&json!({"other":"x"})), None);
        assert_eq!(message_content(&json!(null)), None);
        assert_eq!(message_content(&json!(123)), None);
        assert_eq!(message_content(&json!(true)), None);
    }

    #[test]
    fn parse_upstream_frame_reads_delta_content_array_and_object() {
        let frame = format!("data: {}", json!({"choices":[{"delta":{"content":[{"type":"text","text":"你好"},{"type":"image_url","image_url":{}},{"type":"text","text":"世界"}]}}]}));
        match parse_upstream_frame(&frame) {
            UpFrame::Delta { text, .. } => assert_eq!(text, "你好世界"),
            _ => panic!("expected Delta from array content parts"),
        }
        let obj_frame = format!("data: {}", json!({"choices":[{"delta":{"content":{"text":"对象正文"}}}]}));
        match parse_upstream_frame(&obj_frame) {
            UpFrame::Delta { text, .. } => assert_eq!(text, "对象正文"),
            _ => panic!("expected Delta from object.text"),
        }
        let image_only = format!("data: {}", json!({"choices":[{"delta":{"content":[{"type":"image_url","image_url":{}}]}}]}));
        assert!(matches!(parse_upstream_frame(&image_only), UpFrame::Ignore));
    }

    #[test]
    fn stream_consumer_consumes_array_content_delta() {
        let tracker = Arc::new(Mutex::new(String::new()));
        let mut consumer = StreamConsumer::new(None, tracker);
        let chunk = format!(
            "data: {}\n\ndata: [DONE]\n\n",
            json!({"choices":[{"delta":{"content":[{"type":"text","text":"甲"},{"type":"text","text":"乙"}]}}]}),
        );
        let events = consumer.feed_chunk(chunk.as_bytes());
        assert_eq!(event_text(&events), "甲乙");
        assert_eq!(consumer.raw_all, "甲乙");
        assert!(consumer.ended);
    }

    #[test]
    fn parse_upstream_frame_treats_non_null_error_as_error_and_keeps_null_error() {
        // 对象型 error 保持原有判定。
        let object_error = format!("data: {}", json!({"error":{"message":"stream failed"}}));
        assert!(matches!(parse_upstream_frame(&object_error), UpFrame::Error));
        // #6：字符串型 error（任意非 null）同样判错。
        let string_error = format!("data: {}", json!({"error":"upstream overloaded"}));
        assert!(matches!(parse_upstream_frame(&string_error), UpFrame::Error));
        // error: null 不误判：同帧正文仍可解析为 Delta；只有 null 时是 Ignore。
        let null_with_content = format!("data: {}", json!({"error":null,"choices":[{"delta":{"content":"正文"}}]}));
        match parse_upstream_frame(&null_with_content) {
            UpFrame::Delta { text, .. } => assert_eq!(text, "正文"),
            _ => panic!("error:null 不应被判为错误帧"),
        }
        let null_only = format!("data: {}", json!({"error":null}));
        assert!(matches!(parse_upstream_frame(&null_only), UpFrame::Ignore));
    }

    #[test]
    fn parse_upstream_frame_keeps_finish_reason_with_delta() {
        let frame = format!("data: {}", json!({"choices": [{"delta": {"content": "最后"}, "finish_reason": "length"}]}));
        match parse_upstream_frame(&frame) {
            UpFrame::Delta { text, finish_reason, .. } => {
                assert_eq!(text, "最后");
                assert_eq!(finish_reason.as_deref(), Some("length"));
            }
            _ => panic!("expected delta with finish_reason"),
        }
    }

    #[test]
    fn parse_upstream_frame_accepts_crlf_data_lines() {
        let single = format!("data: {}\r\n", json!({"choices": [{"delta": {"content": "单行"}}]}));
        match parse_upstream_frame(&single) {
            UpFrame::Delta { text, finish_reason, .. } => {
                assert_eq!(text, "单行");
                assert!(finish_reason.is_none());
            }
            _ => panic!("expected delta from CRLF data line"),
        }
        let multi = "data: {\"choices\":[{\"delta\":{\"content\":\"多行\"},\r\ndata: \"finish_reason\":\"length\"}]}\r\n";
        match parse_upstream_frame(multi) {
            UpFrame::Delta { text, finish_reason, .. } => {
                assert_eq!(text, "多行");
                assert_eq!(finish_reason.as_deref(), Some("length"));
            }
            _ => panic!("expected delta from multi-line CRLF data lines"),
        }
        match parse_upstream_frame("data: [DONE]\r\n") {
            UpFrame::End => {}
            _ => panic!("expected END from CRLF data line"),
        }
    }

    #[test]
    fn pop_sse_frame_splits_crlf_frames_from_single_chunk() {
        let mut pending = format!(
            "{}{}{}data: [DONE]\r\n\r\n",
            sse_content_frame_crlf("甲"),
            sse_content_frame_crlf("乙"),
            sse_finish_frame_crlf("length"),
        )
        .into_bytes();
        match pop_sse_frame(&mut pending).expect("first CRLF frame") {
            UpFrame::Delta { text, finish_reason, .. } => {
                assert_eq!(text, "甲");
                assert!(finish_reason.is_none());
            }
            _ => panic!("expected first CRLF delta"),
        }
        match pop_sse_frame(&mut pending).expect("second CRLF frame") {
            UpFrame::Delta { text, finish_reason, .. } => {
                assert_eq!(text, "乙");
                assert!(finish_reason.is_none());
            }
            _ => panic!("expected second CRLF delta"),
        }
        match pop_sse_frame(&mut pending).expect("CRLF finish frame") {
            UpFrame::Done(reason) => assert_eq!(reason.as_deref(), Some("length")),
            _ => panic!("expected CRLF finish frame"),
        }
        match pop_sse_frame(&mut pending).expect("CRLF DONE frame") {
            UpFrame::End => {}
            _ => panic!("expected CRLF END frame"),
        }
        assert!(pending.is_empty());
        assert!(pop_sse_frame(&mut pending).is_none());
    }

    #[test]
    fn pop_sse_frame_splits_mixed_line_endings_into_multiple_frames() {
        let body = format!(
            "data: {}\r\n\r\ndata: {}\n\r\ndata: {}\r\n\ndata: [DONE]\r\n\r\n",
            json!({"choices": [{"delta": {"content": "一"}}]}),
            json!({"choices": [{"delta": {"content": "二"}}]}),
            json!({"choices": [{"delta": {"content": "三"}}]}),
        );
        let mut pending = body.into_bytes();
        let mut texts = Vec::new();
        let mut done = false;
        while let Some(frame) = pop_sse_frame(&mut pending) {
            match frame {
                UpFrame::Delta { text, .. } => texts.push(text),
                UpFrame::End => {
                    done = true;
                    break;
                }
                _ => panic!("unexpected frame in mixed line endings chunk"),
            }
        }
        assert_eq!(texts, strings(&["一", "二", "三"]));
        assert!(done);
        assert!(pending.is_empty());
    }

    #[test]
    fn pop_sse_frame_keeps_lf_frames_working() {
        let mut pending = format!("{}data: [DONE]\n\n", sse_content_frame("正常")).into_bytes();
        match pop_sse_frame(&mut pending).expect("LF delta frame") {
            UpFrame::Delta { text, finish_reason, .. } => {
                assert_eq!(text, "正常");
                assert!(finish_reason.is_none());
            }
            _ => panic!("expected LF delta frame"),
        }
        match pop_sse_frame(&mut pending).expect("LF DONE frame") {
            UpFrame::End => {}
            _ => panic!("expected LF END frame"),
        }
        assert!(pending.is_empty());
        assert!(pop_sse_frame(&mut pending).is_none());
    }

    #[test]
    fn stream_consumer_drains_multiple_frames_from_single_chunk() {
        let tracker = Arc::new(Mutex::new(String::new()));
        let mut consumer = StreamConsumer::new(None, tracker.clone());
        let chunk = format!(
            "{}{}{}data: [DONE]\n\n",
            sse_content_frame("alpha"),
            sse_content_frame("beta"),
            sse_content_frame("gamma"),
        );
        let events = consumer.feed_chunk(chunk.as_bytes());
        assert_eq!(event_text(&events), "alphabetagamma");
        assert_eq!(consumer.raw_all, "alphabetagamma");
        assert_eq!(consumer.finish_reason, "stop");
        assert_eq!(consumer.delta_seq, 3);
        assert!(!consumer.stream_error);
        assert!(consumer.ended);
        assert!(consumer.pending.is_empty());
        assert_eq!(tracker.lock().unwrap().as_str(), "alphabetagamma");
        assert_eq!(events.iter().map(|event| event["seq"].as_u64().unwrap()).collect::<Vec<_>>(), vec![1, 2, 3]);
    }

    #[test]
    fn stream_consumer_drains_pending_after_first_delta_without_losing_frames_or_reason() {
        let tracker = Arc::new(Mutex::new(String::new()));
        let mut consumer = StreamConsumer::new(None, tracker.clone());
        let pending = format!(
            "{}{}{}data: [DONE]\n\n",
            sse_content_frame("二"),
            sse_content_frame("三"),
            sse_finish_frame("length"),
        );
        let events = consumer.start(Some("一".to_string()), pending.into_bytes());
        assert_eq!(event_text(&events), "一二三");
        assert_eq!(consumer.raw_all, "一二三");
        assert_eq!(consumer.finish_reason, "length");
        assert_eq!(consumer.delta_seq, 3);
        assert!(!consumer.stream_error);
        assert!(consumer.ended);
        assert_eq!(tracker.lock().unwrap().as_str(), "一二三");
    }

    #[test]
    fn stream_consumer_drains_crlf_head_and_pending_frames() {
        let tracker = Arc::new(Mutex::new(String::new()));
        let mut consumer = StreamConsumer::new(None, tracker.clone());
        let pending = format!(
            "{}{}data: [DONE]\r\n\r\n",
            sse_content_frame_crlf("二"),
            sse_content_frame_crlf("三"),
        );
        let events = consumer.start(Some("一".to_string()), pending.into_bytes());
        assert_eq!(event_text(&events), "一二三");
        assert_eq!(consumer.raw_all, "一二三");
        assert_eq!(consumer.finish_reason, "stop");
        assert_eq!(consumer.delta_seq, 3);
        assert!(!consumer.stream_error);
        assert!(consumer.ended);
        assert!(consumer.pending.is_empty());
        assert_eq!(tracker.lock().unwrap().as_str(), "一二三");
        assert_eq!(events.iter().map(|event| event["seq"].as_u64().unwrap()).collect::<Vec<_>>(), vec![1, 2, 3]);
    }

    #[test]
    fn stream_consumer_finishes_tail_frame_at_eof() {
        let tracker = Arc::new(Mutex::new(String::new()));
        let mut consumer = StreamConsumer::new(None, tracker);
        let tail = format!("data: {}", json!({"choices": [{"delta": {"content": "尾帧"}}]}));
        let events = consumer.feed_chunk(tail.as_bytes());
        assert!(events.is_empty());
        let events = consumer.finish_at_eof();
        assert_eq!(event_text(&events), "尾帧");
        assert_eq!(consumer.raw_all, "尾帧");
        assert!(!consumer.stream_error);
    }

    #[test]
    fn stream_consumer_finishes_crlf_tail_frame_at_eof() {
        let tracker = Arc::new(Mutex::new(String::new()));
        let mut consumer = StreamConsumer::new(None, tracker);
        let tail = format!("data: {}\r\n", json!({"choices": [{"delta": {"content": "CRLF尾帧"}}]}));
        let events = consumer.feed_chunk(tail.as_bytes());
        assert!(events.is_empty());
        assert!(!consumer.pending.is_empty());
        let events = consumer.finish_at_eof();
        assert_eq!(event_text(&events), "CRLF尾帧");
        assert_eq!(consumer.raw_all, "CRLF尾帧");
        assert!(!consumer.stream_error);
        assert!(consumer.pending.is_empty());
    }

    #[test]
    fn stream_consumer_treats_string_error_frame_as_error() {
        let tracker = Arc::new(Mutex::new(String::new()));
        let mut consumer = StreamConsumer::new(None, tracker);
        let chunk = format!(
            "{}data: {}\n\n{}",
            sse_content_frame("前"),
            json!({"error":"upstream overloaded"}),
            sse_content_frame("后"),
        );
        let events = consumer.feed_chunk(chunk.as_bytes());
        assert_eq!(event_text(&events), "前");
        assert!(consumer.stream_error, "字符串型 error 应与对象型一样置 stream_error");
        assert!(consumer.ended);
        assert_eq!(consumer.raw_all, "前");
    }

    #[test]
    fn stream_consumer_propagates_error_frame_and_stops() {
        let tracker = Arc::new(Mutex::new(String::new()));
        let mut consumer = StreamConsumer::new(None, tracker);
        let chunk = format!(
            "{}data: {{\"error\":{{\"message\":\"bad\"}}}}\n\n{}",
            sse_content_frame("before"),
            sse_content_frame("after"),
        );
        let events = consumer.feed_chunk(chunk.as_bytes());
        assert_eq!(event_text(&events), "before");
        assert_eq!(consumer.raw_all, "before");
        assert!(consumer.stream_error);
        assert!(consumer.ended);
    }

    #[test]
    fn failover_budget_defaults_lower_bound_and_explicit_cap() {
        assert_eq!(failover_budget_with_env(None, None), Duration::from_secs(120));
        assert_eq!(failover_budget_with_env(None, Some("0.01")), Duration::from_secs(1));
        assert_eq!(failover_budget_with_env(None, Some("not-a-number")), Duration::from_secs(120));
        assert_eq!(failover_budget_with_env(None, Some("7.5")), Duration::from_millis(7500));
        assert_eq!(failover_budget_with_env(Some(Duration::from_secs(3)), Some("7.5")), Duration::from_secs(3));
        assert_eq!(failover_budget_with_env(Some(Duration::ZERO), Some("7.5")), Duration::from_millis(7500));
    }

    #[test]
    fn candidate_budget_timeout_caps_by_deadline_and_stops_when_exhausted() {
        let channel = test_channel("http://127.0.0.1:1/v1", "m", false);
        let now = Instant::now();
        assert_eq!(candidate_budget_timeout(&channel, now + Duration::from_secs(30), now), Some(Duration::from_secs(5)));
        assert_eq!(candidate_budget_timeout(&channel, now + Duration::from_secs(2), now), Some(Duration::from_secs(2)));
        assert_eq!(candidate_budget_timeout(&channel, now, now), None);
        let past = now.checked_sub(Duration::from_millis(1)).unwrap_or(now);
        assert_eq!(candidate_budget_timeout(&channel, past, now), None);
    }

    #[tokio::test]
    async fn failover_deadline_expired_stops_without_sending_requests() {
        ensure_test_key();
        let seen1: Seen = Arc::new(Mutex::new(Vec::new()));
        let seen2: Seen = Arc::new(Mutex::new(Vec::new()));
        let r1 = axum::Router::new().route("/v1/chat/completions", axum::routing::post(record_200)).with_state(seen1.clone());
        let r2 = axum::Router::new().route("/v1/chat/completions", axum::routing::post(record_200)).with_state(seen2.clone());
        let u1 = serve_router(r1).await;
        let u2 = serve_router(r2).await;
        let candidates = vec![test_channel(&u1, "primary-model", false), test_channel(&u2, "backup-model", false)];
        let err = chat_completion_failover_candidates_with_deadline(&candidates, Instant::now(), |ch| {
            json!({"model": ch.default_model, "messages": [], "stream": false})
        }).await.unwrap_err();
        assert_eq!(err.code, "bad_response");
        assert!(err.message.contains("candidate 1: timeout"));
        assert!(seen1.lock().unwrap().is_empty());
        assert!(seen2.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn stream_deadline_expired_stops_without_sending_requests() {
        ensure_test_key();
        let seen1: Seen = Arc::new(Mutex::new(Vec::new()));
        let seen2: Seen = Arc::new(Mutex::new(Vec::new()));
        let r1 = axum::Router::new().route("/v1/chat/completions", axum::routing::post(sse_backup)).with_state(seen1.clone());
        let r2 = axum::Router::new().route("/v1/chat/completions", axum::routing::post(sse_backup)).with_state(seen2.clone());
        let u1 = serve_router(r1).await;
        let u2 = serve_router(r2).await;
        let candidates = vec![test_channel(&u1, "primary-model", true), test_channel(&u2, "backup-model", true)];
        let err = open_stream_upstream_candidates_with_deadline(&candidates, Instant::now(), |ch| {
            json!({"model": ch.default_model, "messages": [], "stream": true})
        }).await.err().unwrap();
        assert_eq!(err.code, "bad_response");
        assert!(err.message.contains("candidate 1: timeout"));
        assert!(seen1.lock().unwrap().is_empty());
        assert!(seen2.lock().unwrap().is_empty());
    }

    struct ChatTempDb {
        dir: std::path::PathBuf,
        path: std::path::PathBuf,
    }

    impl ChatTempDb {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("roleplay_chat_prepare_test_{}", crate::random_hex(8)));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("test.db");
            crate::init_db(&path).unwrap();
            Self { dir, path }
        }

        fn conn(&self) -> Connection {
            crate::open_conn(&self.path).unwrap()
        }
    }

    impl Drop for ChatTempDb {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn insert_prepare_turn_fixture(conn: &Connection) {
        conn.execute(
            "INSERT INTO characters(id, name, seed_json) VALUES (?, ?, ?)",
            params!["char-1", "测试角色", "{}"],
        )
        .unwrap();
        for (id, title, status) in [
            ("theater-active", "进行中的舞台", "active"),
            ("theater-ended", "已结束的舞台", "ended"),
            ("theater-inactive", "未激活的舞台", ""),
        ] {
            conn.execute(
                "INSERT INTO chats(id, character_id, title, kind, theater_status, created_at, updated_at) \
                 VALUES (?, ?, ?, 'theater', ?, '2000-01-01T00:00:00.000Z', '2000-01-01T00:00:00.000Z')",
                params![id, "char-1", title, status],
            )
            .unwrap();
        }
    }

    fn call_prepare_turn(
        conn: &mut Connection,
        session_id: Option<&str>,
        client_msg_id: &str,
    ) -> Result<PreparedTurn, ApiError> {
        prepare_turn(
            conn,
            "char-1",
            session_id,
            "测试消息",
            client_msg_id,
            false,
            "test-model",
            20,
            8000,
            800,
            "chat",
            false,
            "auto",
            &[],
        )
    }

    fn count_turns(conn: &Connection, chat_id: &str) -> i64 {
        conn.query_row("SELECT COUNT(*) FROM turns WHERE chat_id = ?", params![chat_id], |r| r.get(0)).unwrap()
    }

    fn count_messages(conn: &Connection, chat_id: &str) -> i64 {
        conn.query_row("SELECT COUNT(*) FROM messages WHERE chat_id = ?", params![chat_id], |r| r.get(0)).unwrap()
    }

    #[test]
    fn prepare_turn_rejects_ended_and_inactive_theater_without_writing() {
        let db = ChatTempDb::new();
        let mut conn = db.conn();
        insert_prepare_turn_fixture(&conn);
        let chats_before: i64 = conn.query_row("SELECT COUNT(*) FROM chats", [], |r| r.get(0)).unwrap();
        for (sid, label) in [("theater-ended", "ended"), ("theater-inactive", "inactive")] {
            let updated_before: String = conn.query_row("SELECT updated_at FROM chats WHERE id = ?", params![sid], |r| r.get(0)).unwrap();
            let err = call_prepare_turn(&mut conn, Some(sid), &format!("client-{label}-1"))
                .err()
                .expect("non-active theater should be rejected");
            assert_eq!(err.status, StatusCode::CONFLICT);
            assert_eq!(err.code, "theater_ended");
            assert!(err.message.contains("Theater session has ended"));
            assert!(err.message.contains("舞台已结束"));
            assert_eq!(count_turns(&conn, sid), 0);
            assert_eq!(count_messages(&conn, sid), 0);
            let updated_after: String = conn.query_row("SELECT updated_at FROM chats WHERE id = ?", params![sid], |r| r.get(0)).unwrap();
            assert_eq!(updated_after, updated_before);
        }
        let chats_after: i64 = conn.query_row("SELECT COUNT(*) FROM chats", [], |r| r.get(0)).unwrap();
        assert_eq!(chats_after, chats_before);

        // 普通聊天 id 仍走原有 theater_not_found，不被状态校验误判为 409。
        conn.execute(
            "INSERT INTO chats(id, character_id, title, kind) VALUES ('chat-normal-session', 'char-1', '普通聊天', 'normal')",
            [],
        )
        .unwrap();
        let err = call_prepare_turn(&mut conn, Some("chat-normal-session"), "client-normal-session")
            .err()
            .expect("normal chat id used as theater session should be rejected");
        assert_eq!(err.status, StatusCode::NOT_FOUND);
        assert_eq!(err.code, "theater_not_found");
        assert_eq!(count_turns(&conn, "chat-normal-session"), 0);
        assert_eq!(count_messages(&conn, "chat-normal-session"), 0);
    }

    #[test]
    fn prepare_turn_allows_active_theater_and_preserves_duplicate_check() {
        let db = ChatTempDb::new();
        let mut conn = db.conn();
        insert_prepare_turn_fixture(&conn);
        let prepared = call_prepare_turn(&mut conn, Some("theater-active"), "client-active-1").unwrap();
        assert_eq!(prepared.chat_id, "theater-active");
        assert_eq!(prepared.seq, 1);
        assert_eq!(count_turns(&conn, "theater-active"), 1);
        assert_eq!(count_messages(&conn, "theater-active"), 1);
        let (turn_id, message_id, role, content): (String, String, String, String) = conn
            .query_row(
                "SELECT t.id, m.id, m.role, m.content FROM turns t JOIN messages m ON m.turn_id = t.id \
                 WHERE t.chat_id = ? AND m.client_msg_id = ?",
                params!["theater-active", "client-active-1"],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(turn_id, prepared.turn_id);
        assert_eq!(message_id, prepared.user_message_id);
        assert_eq!(role, "user");
        assert_eq!(content, "测试消息");
        let updated_after_send: String = conn.query_row("SELECT updated_at FROM chats WHERE id = ?", params!["theater-active"], |r| r.get(0)).unwrap();
        assert_ne!(updated_after_send, "2000-01-01T00:00:00.000Z");

        // active 舞台的重复消息仍在创建 turn 之前被拦截，不新增 turn/消息。
        let err = call_prepare_turn(&mut conn, Some("theater-active"), "client-active-1")
            .err()
            .expect("duplicate active theater message should be rejected");
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, "duplicate_message");
        assert_eq!(count_turns(&conn, "theater-active"), 1);
        assert_eq!(count_messages(&conn, "theater-active"), 1);
    }

    #[test]
    fn prepare_turn_keeps_normal_chat_working() {
        let db = ChatTempDb::new();
        let mut conn = db.conn();
        insert_prepare_turn_fixture(&conn);
        let prepared = call_prepare_turn(&mut conn, None, "client-normal-1").unwrap();
        assert!(prepared.chat_id.starts_with("chat_"));
        assert_eq!(prepared.seq, 1);
        let (cid, kind, status): (String, String, String) = conn
            .query_row(
                "SELECT character_id, kind, theater_status FROM chats WHERE id = ?",
                params![prepared.chat_id.as_str()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(cid, "char-1");
        assert_eq!(kind, "normal");
        assert_eq!(status, "");
        let active_chat_id: String = conn.query_row("SELECT active_chat_id FROM characters WHERE id = ?", params!["char-1"], |r| r.get(0)).unwrap();
        assert_eq!(active_chat_id, prepared.chat_id);
        assert_eq!(count_turns(&conn, &prepared.chat_id), 1);
        assert_eq!(count_messages(&conn, &prepared.chat_id), 1);

        let err = call_prepare_turn(&mut conn, None, "client-normal-1")
            .err()
            .expect("duplicate normal chat message should be rejected");
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, "duplicate_message");
        assert_eq!(count_turns(&conn, &prepared.chat_id), 1);
    }

    fn test_state(db: &ChatTempDb) -> crate::AppState {
        crate::AppState {
            db_path: db.path.clone(),
            cfg: Arc::new(crate::Config {
                auth_username: "admin".to_string(),
                auth_password: "testpass".to_string(),
                auth_token_secret: "test-secret".to_string(),
                token_ttl_hours: 24.0,
            }),
        }
    }

    #[tokio::test]
    async fn finalize_turn_overwrites_stale_streaming_turn() {
        let db = ChatTempDb::new();
        {
            let conn = db.conn();
            conn.execute(
                "INSERT INTO characters(id, name, seed_json) VALUES (?, ?, ?)",
                params!["char-1", "测试角色", "{}"],
            ).unwrap();
            conn.execute(
                "INSERT INTO chats(id, character_id, title, kind, created_at, updated_at) \
                 VALUES (?, ?, ?, 'normal', '2000-01-01T00:00:00.000Z', '2000-01-01T00:00:00.000Z')",
                params!["chat-1", "char-1", "测试对话"],
            ).unwrap();
            // 模拟 30 秒清理线程：创建超过 120 秒仍在 streaming 的回合被标为 failed/stale_streaming。
            conn.execute(
                "INSERT INTO turns(id, character_id, chat_id, seq, status, error_code, created_at, completed_at) \
                 VALUES (?, ?, ?, 1, 'failed', 'stale_streaming', '2000-01-01T00:00:00.000Z', '2026-01-01T00:00:00.000Z')",
                params!["turn-1", "char-1", "chat-1"],
            ).unwrap();
        }
        let state = test_state(&db);
        let (message_id, _) = finalize_turn(
            &state, "turn-1".to_string(), "char-1".to_string(), "chat-1".to_string(),
            "done", "迟到的回复".to_string(), json!({}), None, 0, 4, 1000,
        ).await.unwrap();
        assert!(message_id.is_some());
        let conn = db.conn();
        let (status, error_code, assistant_message_id): (String, Option<String>, Option<String>) = conn
            .query_row(
                "SELECT status, error_code, assistant_message_id FROM turns WHERE id = ?",
                params!["turn-1"],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(status, "done");
        assert_eq!(error_code, None);
        assert_eq!(assistant_message_id, message_id);
        let stored: String = conn
            .query_row("SELECT content FROM messages WHERE turn_id = ?", params!["turn-1"], |r| r.get(0))
            .unwrap();
        assert_eq!(stored, "迟到的回复");
    }

    fn insert_prompt_history_fixture(conn: &Connection) {
        conn.execute(
            "INSERT INTO characters(id,name,seed_json,age) VALUES(?,?,?,?)",
            params!["char-1", "测试角色", "{}", 25i64],
        ).unwrap();
        conn.execute(
            "INSERT INTO chats(id,character_id,title,kind,created_at,updated_at) VALUES(?,?,?,?,?,?)",
            params!["chat-1", "char-1", "普通聊天", "normal", "2026-01-01T00:00:00.000Z", "2030-01-01T00:00:00.000Z"],
        ).unwrap();
        conn.execute("UPDATE characters SET active_chat_id='chat-1' WHERE id='char-1'", []).unwrap();
    }

    fn insert_history_turn(conn: &Connection, id: &str, seq: i64, status: &str, assistant_message_id: Option<&str>) {
        conn.execute(
            "INSERT INTO turns(id,character_id,chat_id,seq,status,assistant_message_id) VALUES(?,?,?,?,?,?)",
            params![id, "char-1", "chat-1", seq, status, assistant_message_id],
        ).unwrap();
    }

    fn insert_history_message(
        conn: &Connection,
        id: &str,
        role: &str,
        content: &str,
        turn_id: &str,
        created_at: &str,
        version_group: Option<&str>,
        version_no: i64,
        structured_json: Option<&str>,
    ) {
        conn.execute(
            "INSERT INTO messages(id,chat_id,character_id,role,content,turn_id,created_at,version_group,version_no,structured_json) \
             VALUES(?,?,?,?,?,?,?,?,?,?)",
            params![id, "chat-1", "char-1", role, content, turn_id, created_at, version_group, version_no, structured_json],
        ).unwrap();
    }

    #[test]
    fn generation_budget_limits_follow_confirmed_bounds() {
        assert_eq!(normalize_generation_budget(800, 8000).unwrap(), (800, 8000));
        assert_eq!(normalize_generation_budget(1, 2000).unwrap(), (1, 4000), "旧预算低于 4000 自动按 4000");
        assert_eq!(normalize_generation_budget(8192, 65536).unwrap(), (8192, 65536));
        assert_eq!(normalize_generation_budget(8192, 4000).unwrap(), (8192, 4000), "max_tokens 可独立达到 8192，由提示词阶段自动缩短");
        for bad in [0i64, -1, 8193, 10000] {
            let err = normalize_generation_budget(bad, 8000).unwrap_err();
            assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(err.code, "generation_budget_invalid");
            assert!(err.message.contains("回复长度"), "message={}", err.message);
        }
        let err = normalize_generation_budget(800, 65537).unwrap_err();
        assert_eq!(err.code, "generation_budget_invalid");
        assert!(err.message.contains("65536"), "message={}", err.message);
    }

    #[test]
    fn out_of_character_detection_requires_three_conditions() {
        assert!(is_out_of_character_reply("对不起，我是 AI，不能继续"));
        assert!(is_out_of_character_reply("抱歉，作为语言模型，我无法继续这个角色扮演。"));
        assert!(is_out_of_character_reply("根据政策，我不能继续这个话题"));
        assert!(is_out_of_character_reply("作为ai，我无法参与"));
        assert!(!is_out_of_character_reply("对不起，我不能再这样下去了"));
        assert!(!is_out_of_character_reply("我不能没有你"));
        assert!(!is_out_of_character_reply("他说 saidai 不能继续"), "said 中的 ai 不是独立身份词");
        let base = "AI不能继续";
        assert!(is_out_of_character_reply(&format!("{}{}", base, "啊".repeat(144))), "150 字命中");
        assert!(!is_out_of_character_reply(&format!("{}{}", base, "啊".repeat(145))), "151 字不命中");
        assert!(!is_out_of_character_reply(""));
    }

    #[test]
    fn prepare_turn_history_filters_versions_failed_partials_and_ooc() {
        let db = ChatTempDb::new();
        let mut conn = db.conn();
        insert_prompt_history_fixture(&conn);

        // A1：普通完成回合的新旧版本只发最新版
        insert_history_turn(&conn, "t-ok", 1, "done", Some("a-ok-1"));
        insert_history_message(&conn, "u-ok", "user", "正常用户输入A1", "t-ok", "2026-01-01T00:00:01.000Z", None, 1, None);
        insert_history_message(&conn, "a-ok-1", "assistant", "旧版本回答A1", "t-ok", "2026-01-01T00:00:02.000Z", None, 1, None);
        insert_history_message(&conn, "a-ok-2", "assistant", "最新版本回答A1", "t-ok", "2026-01-01T00:00:03.000Z", Some("a-ok-1"), 2, None);

        // A2：失败回合的半截回复排除；该回合重新生成出的新版本照常发
        insert_history_turn(&conn, "t-fail", 2, "failed", Some("a-fail-1"));
        insert_history_message(&conn, "u-fail", "user", "失败轮用户输入A2", "t-fail", "2026-01-01T00:01:01.000Z", None, 1, None);
        insert_history_message(&conn, "a-fail-1", "assistant", "半截失败回复A2", "t-fail", "2026-01-01T00:01:02.000Z", None, 1, None);
        insert_history_message(&conn, "a-fail-2", "assistant", "重新生成后的回复A2", "t-fail", "2026-01-01T00:01:03.000Z", Some("a-fail-1"), 2, None);

        // A2：没有重新生成过的失败半截回复同样排除
        insert_history_turn(&conn, "t-fail-only", 3, "failed", Some("a-fail-only"));
        insert_history_message(&conn, "u-fail-only", "user", "失败未重试用户输入A2ONLY", "t-fail-only", "2026-01-01T00:01:11.000Z", None, 1, None);
        insert_history_message(&conn, "a-fail-only", "assistant", "只有半截的失败回复A2ONLY", "t-fail-only", "2026-01-01T00:01:12.000Z", None, 1, None);

        // A2：取消回合的半截回复排除，用户消息保留
        insert_history_turn(&conn, "t-cancel", 4, "cancelled", Some("a-cancel-1"));
        insert_history_message(&conn, "u-cancel", "user", "取消轮用户输入A2C", "t-cancel", "2026-01-01T00:02:01.000Z", None, 1, None);
        insert_history_message(&conn, "a-cancel-1", "assistant", "半截取消回复A2C", "t-cancel", "2026-01-01T00:02:02.000Z", None, 1, None);

        // D1：标为出戏失败的版本排除，同轮用户消息保留
        insert_history_turn(&conn, "t-ooc", 5, "done", Some("a-ooc-1"));
        insert_history_message(&conn, "u-ooc", "user", "出戏轮用户输入D1", "t-ooc", "2026-01-01T00:03:01.000Z", None, 1, None);
        insert_history_message(&conn, "a-ooc-1", "assistant", "出戏回复D1", "t-ooc", "2026-01-01T00:03:02.000Z", None, 1, Some(r#"{"reply_failed":"out_of_character"}"#));

        let prepared = call_prepare_turn(&mut conn, None, "client-filter-1").unwrap();
        let prompt_text = prepared.messages.iter()
            .filter_map(|m| m["content"].as_str()).collect::<Vec<_>>().join("\n");
        assert!(prompt_text.contains("正常用户输入A1"));
        assert!(prompt_text.contains("最新版本回答A1"));
        assert!(!prompt_text.contains("旧版本回答A1"));
        assert!(prompt_text.contains("失败轮用户输入A2"));
        assert!(!prompt_text.contains("半截失败回复A2"));
        assert!(prompt_text.contains("重新生成后的回复A2"));
        assert!(prompt_text.contains("失败未重试用户输入A2ONLY"));
        assert!(!prompt_text.contains("只有半截的失败回复A2ONLY"));
        assert!(prompt_text.contains("取消轮用户输入A2C"));
        assert!(!prompt_text.contains("半截取消回复A2C"));
        assert!(prompt_text.contains("出戏轮用户输入D1"));
        assert!(!prompt_text.contains("出戏回复D1"));

        // A1/A2 第二处：舞台引用的普通聊天历史共用同一过滤规则
        let recent = recent_normal_history(&conn, "char-1", 50).unwrap();
        let recent_text = recent.iter().map(|(_, c)| c.as_str()).collect::<Vec<_>>().join("\n");
        assert!(recent_text.contains("最新版本回答A1"));
        assert!(!recent_text.contains("旧版本回答A1"));
        assert!(!recent_text.contains("半截失败回复A2"));
        assert!(recent_text.contains("重新生成后的回复A2"));
        assert!(!recent_text.contains("只有半截的失败回复A2ONLY"));
        assert!(!recent_text.contains("半截取消回复A2C"));
        assert!(!recent_text.contains("出戏回复D1"));
    }

    #[test]
    fn regenerate_history_rows_filters_versions_failed_partials_and_ooc() {
        let db = ChatTempDb::new();
        let conn = db.conn();
        insert_prompt_history_fixture(&conn);

        insert_history_turn(&conn, "t-ok", 1, "done", Some("a-ok-1"));
        insert_history_message(&conn, "u-ok", "user", "重新生成前的用户A1", "t-ok", "2026-01-01T01:00:00.000Z", None, 1, None);
        insert_history_message(&conn, "a-ok-1", "assistant", "重新生成旧版A1", "t-ok", "2026-01-01T01:00:01.000Z", None, 1, None);
        insert_history_message(&conn, "a-ok-2", "assistant", "重新生成新版A1", "t-ok", "2026-01-01T01:00:02.000Z", Some("a-ok-1"), 2, None);

        insert_history_turn(&conn, "t-fail", 2, "failed", Some("a-fail-1"));
        insert_history_message(&conn, "u-fail", "user", "重新生成失败轮用户A2", "t-fail", "2026-01-01T01:01:00.000Z", None, 1, None);
        insert_history_message(&conn, "a-fail-1", "assistant", "重新生成半截失败A2", "t-fail", "2026-01-01T01:01:01.000Z", None, 1, None);
        insert_history_message(&conn, "a-fail-2", "assistant", "重新生成恢复版A2", "t-fail", "2026-01-01T01:01:02.000Z", Some("a-fail-1"), 2, None);

        insert_history_turn(&conn, "t-ooc", 3, "done", Some("a-ooc-1"));
        insert_history_message(&conn, "u-ooc", "user", "重新生成出戏轮用户D1", "t-ooc", "2026-01-01T01:02:00.000Z", None, 1, None);
        insert_history_message(&conn, "a-ooc-1", "assistant", "重新生成出戏回复D1", "t-ooc", "2026-01-01T01:02:01.000Z", None, 1, Some(r#"{"reply_failed":"out_of_character"}"#));

        let rows = crate::messages_api::regenerate_history_rows(
            &conn, "chat-1", "char-1", "u-current", "2026-01-01T02:00:00.000Z",
        ).unwrap();
        let text = rows.iter().map(|(_, c)| c.as_str()).collect::<Vec<_>>().join("\n");
        assert!(text.contains("重新生成前的用户A1"));
        assert!(text.contains("重新生成新版A1"));
        assert!(!text.contains("重新生成旧版A1"));
        assert!(text.contains("重新生成失败轮用户A2"));
        assert!(!text.contains("重新生成半截失败A2"));
        assert!(text.contains("重新生成恢复版A2"));
        assert!(text.contains("重新生成出戏轮用户D1"));
        assert!(!text.contains("重新生成出戏回复D1"));
    }

    #[tokio::test]
    async fn failed_out_of_character_reply_stays_viewable_but_is_excluded_from_prompt() {
        let db = ChatTempDb::new();
        {
            let conn = db.conn();
            insert_prompt_history_fixture(&conn);
            insert_history_turn(&conn, "turn-ooc", 1, "streaming", Some("u-ooc"));
            insert_history_message(&conn, "u-ooc", "user", "出戏测试用户D1", "turn-ooc", "2026-01-01T03:00:00.000Z", None, 1, None);
        }
        let state = test_state(&db);
        let mut structured = json!({});
        mark_out_of_character_reply(&mut structured);
        let (message_id, extraction_job_id) = finalize_turn(
            &state, "turn-ooc".to_string(), "char-1".to_string(), "chat-1".to_string(),
            "failed", "对不起，我是 AI，不能继续".to_string(), structured, Some("out_of_character".to_string()),
            0, 7, 120,
        ).await.unwrap();
        assert!(message_id.is_some());
        assert!(extraction_job_id.is_none(), "出戏失败回合不得触发记忆抽取");

        let conn = db.conn();
        let (status, error_code, assistant_message_id): (String, Option<String>, Option<String>) = conn.query_row(
            "SELECT status, error_code, assistant_message_id FROM turns WHERE id='turn-ooc'",
            [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).unwrap();
        assert_eq!(status, "failed");
        assert_eq!(error_code.as_deref(), Some("out_of_character"));
        assert_eq!(assistant_message_id, message_id);
        let stored: String = conn.query_row(
            "SELECT content FROM messages WHERE turn_id='turn-ooc' AND role='assistant'", [], |r| r.get(0),
        ).unwrap();
        assert_eq!(stored, "对不起，我是 AI，不能继续", "原文仍保留可查看");

        let mut conn2 = db.conn();
        let prepared = call_prepare_turn(&mut conn2, None, "client-after-ooc").unwrap();
        let prompt_text = prepared.messages.iter()
            .filter_map(|m| m["content"].as_str()).collect::<Vec<_>>().join("\n");
        assert!(prompt_text.contains("出戏测试用户D1"));
        assert!(!prompt_text.contains("对不起，我是 AI，不能继续"), "出戏回复不得进入后续提示词");
    }

    #[test]
    fn prepare_turn_reports_shortened_max_tokens_used_by_upstream() {
        let db = ChatTempDb::new();
        let mut conn = db.conn();
        insert_prepare_turn_fixture(&conn);
        let prepared = prepare_turn(
            &mut conn, "char-1", None, "测试消息", "client-shrink-1", false, "test-model",
            20, 4000, 8192, "chat", false, "auto", &[],
        ).unwrap();
        assert!(prepared.max_tokens >= 256 && prepared.max_tokens < 8192, "max_tokens={}", prepared.max_tokens);
        let joined = prepared.messages.iter()
            .filter_map(|m| m["content"].as_str()).collect::<Vec<_>>().join("\n");
        assert!(joined.contains("测试消息"));
    }

    fn chat_auth_headers(state: &crate::AppState) -> HeaderMap {
        let conn = crate::open_conn(&state.db_path).unwrap();
        let pv = crate::effective_password_pv(&conn, &state.cfg);
        let (token, _) = crate::sign_token(&state.cfg, &pv);
        let mut headers = HeaderMap::new();
        headers.insert("authorization", axum::http::HeaderValue::from_str(&format!("Bearer {token}")).unwrap());
        headers
    }

    struct ChatEnvRestore { saved: Vec<(String, Option<String>)> }
    impl ChatEnvRestore {
        fn set(pairs: Vec<(&str, String)>) -> Self {
            let mut saved = Vec::new();
            for (key, value) in pairs {
                saved.push((key.to_string(), std::env::var(key).ok()));
                std::env::set_var(key, value);
            }
            Self { saved }
        }
    }
    impl Drop for ChatEnvRestore {
        fn drop(&mut self) {
            for (key, value) in self.saved.drain(..) {
                match value {
                    Some(v) => std::env::set_var(&key, v),
                    None => std::env::remove_var(&key),
                }
            }
        }
    }

    fn payload_send_request(content: &str, client_msg_id: &str, generation: Value) -> ChatSendRequest {
        ChatSendRequest {
            content: content.to_string(),
            client_msg_id: client_msg_id.to_string(),
            training_mode: false,
            generation: Some(generation),
            mode: "chat".to_string(),
            options_enabled: false,
            hook_mode: "off".to_string(),
            session_id: None,
            directives: None,
        }
    }

    #[test]
    fn blank_version_group_old_message_and_new_version_only_send_latest() {
        let db = ChatTempDb::new();
        let mut conn = db.conn();
        insert_prompt_history_fixture(&conn);
        insert_history_turn(&conn, "t-bg", 1, "done", Some("a-bg-new"));
        insert_history_message(&conn, "u-bg", "user", "空组用户消息BG", "t-bg", "2026-01-01T00:00:00.000Z", None, 1, None);
        insert_history_message(&conn, "a-bg-old", "assistant", "空组旧版本回复", "t-bg", "2026-01-01T00:00:01.000Z", Some(""), 1, None);
        insert_history_message(&conn, "a-bg-new", "assistant", "空组新版本回复", "t-bg", "2026-01-01T00:00:02.000Z", Some("a-bg-old"), 2, None);

        let prepared = call_prepare_turn(&mut conn, None, "client-blank-group").unwrap();
        let prompt_text = prepared.messages.iter()
            .filter_map(|m| m["content"].as_str()).collect::<Vec<_>>().join("\n");
        assert!(prompt_text.contains("空组用户消息BG"));
        assert!(prompt_text.contains("空组新版本回复"));
        assert!(!prompt_text.contains("空组旧版本回复"), "空 version_group 的旧消息不得和新版本一起发送");

        let recent = recent_normal_history(&conn, "char-1", 50).unwrap();
        let recent_text = recent.iter().map(|(_, c)| c.as_str()).collect::<Vec<_>>().join("\n");
        assert!(recent_text.contains("空组新版本回复"));
        assert!(!recent_text.contains("空组旧版本回复"));

        let rows = crate::messages_api::regenerate_history_rows(&conn, "chat-1", "char-1", "zzz", "2999-01-01T00:00:00.000Z").unwrap();
        let text = rows.iter().map(|(_, c)| c.as_str()).collect::<Vec<_>>().join("\n");
        assert!(text.contains("空组新版本回复"));
        assert!(!text.contains("空组旧版本回复"));
    }

    #[test]
    fn prompt_history_filter_breaks_same_version_no_ties_by_created_at_then_id() {
        let db = ChatTempDb::new();
        let mut conn = db.conn();
        insert_prompt_history_fixture(&conn);
        insert_history_turn(&conn, "t-tie", 1, "done", Some("g-tie-b"));
        insert_history_message(&conn, "u-tie", "user", "并列版本用户消息", "t-tie", "2026-01-01T00:00:00.000Z", None, 1, None);
        // 同一组、同一 version_no、同一 created_at：取 id 较大者。
        insert_history_message(&conn, "g-tie-a", "assistant", "并列同号旧id回复", "t-tie", "2026-01-01T00:00:05.000Z", Some("g-tie"), 2, None);
        insert_history_message(&conn, "g-tie-b", "assistant", "并列同号新id回复", "t-tie", "2026-01-01T00:00:05.000Z", Some("g-tie"), 2, None);
        // 同一组、同一 version_no、不同 created_at：取时间较新者。
        insert_history_message(&conn, "g-time-old", "assistant", "并列同号旧时间回复", "t-tie", "2026-01-01T00:00:06.000Z", Some("g-time"), 2, None);
        insert_history_message(&conn, "g-time-new", "assistant", "并列同号新时间回复", "t-tie", "2026-01-01T00:00:07.000Z", Some("g-time"), 2, None);

        let prepared = call_prepare_turn(&mut conn, None, "client-tie-history").unwrap();
        let prompt_text = prepared.messages.iter()
            .filter_map(|m| m["content"].as_str()).collect::<Vec<_>>().join("\n");
        assert!(prompt_text.contains("并列同号新id回复"));
        assert!(!prompt_text.contains("并列同号旧id回复"));
        assert!(prompt_text.contains("并列同号新时间回复"));
        assert!(!prompt_text.contains("并列同号旧时间回复"));

        let rows = crate::messages_api::regenerate_history_rows(&conn, "chat-1", "char-1", "zzz", "2999-01-01T00:00:00.000Z").unwrap();
        let text = rows.iter().map(|(_, c)| c.as_str()).collect::<Vec<_>>().join("\n");
        assert!(text.contains("并列同号新id回复"));
        assert!(!text.contains("并列同号旧id回复"));
        assert!(text.contains("并列同号新时间回复"));
        assert!(!text.contains("并列同号旧时间回复"));
    }

    #[test]
    fn generation_integer_field_rejects_non_integer_types() {
        let valid = json!({"max_tokens": 800, "prompt_budget_tokens": 8000});
        assert_eq!(generation_integer_field(Some(&valid), "max_tokens", "回复长度").unwrap(), Some(800));
        assert_eq!(generation_integer_field(None, "max_tokens", "回复长度").unwrap(), None);
        assert_eq!(generation_integer_field(Some(&json!({})), "max_tokens", "回复长度").unwrap(), None);
        let huge: Value = serde_json::from_str(r#"{"max_tokens":99999999999999999999}"#).unwrap();
        for gen in [
            json!({"max_tokens": "800"}),
            json!({"max_tokens": 800.0}),
            json!({"max_tokens": 800.5}),
            huge,
            json!({"max_tokens": null}),
            json!("not-an-object"),
        ] {
            let err = generation_integer_field(Some(&gen), "max_tokens", "回复长度").unwrap_err();
            assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(err.code, "generation_budget_invalid");
            assert!(err.message.contains("整数") || err.message.contains("JSON 对象"), "message={}", err.message);
        }
    }

    #[tokio::test]
    async fn send_message_rejects_non_integer_generation_fields_with_chinese_422() {
        let db = ChatTempDb::new();
        { let conn = db.conn(); insert_prompt_history_fixture(&conn); }
        let state = test_state(&db);
        let headers = chat_auth_headers(&state);
        let huge: Value = serde_json::from_str(r#"{"max_tokens":99999999999999999999}"#).unwrap();
        let bad = vec![
            json!({"max_tokens": "800"}),
            json!({"max_tokens": 800.5}),
            huge,
            json!({"max_tokens": null}),
            json!({"prompt_budget_tokens": "8000"}),
            json!({"prompt_budget_tokens": 8000.0}),
            json!({"prompt_history_max": "20"}),
            json!("not-an-object"),
        ];
        for (idx, gen) in bad.into_iter().enumerate() {
            let err = send_message(
                State(state.clone()), headers.clone(), AxumPath("char-1".to_string()),
                Json(payload_send_request("异常类型测试", &format!("client-bad-type-{idx}"), gen)),
            ).await.err().expect("non-integer generation field must be rejected");
            assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(err.code, "generation_budget_invalid");
            assert!(err.message.contains("整数") || err.message.contains("JSON 对象"), "message={}", err.message);
            assert!(err.message.contains("回复长度") || err.message.contains("上下文预算")
                || err.message.contains("历史消息条数") || err.message.contains("generation"), "中文提示应指出字段，message={}", err.message);
        }
    }

    #[tokio::test]
    async fn send_message_upstream_payload_uses_effective_max_tokens() {
        let _env_lock = PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        ensure_test_key();
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new()
            .route("/v1/chat/completions", axum::routing::post(sse_backup))
            .with_state(seen.clone());
        let base = serve_router(router).await;
        let db = ChatTempDb::new();
        { let conn = db.conn(); insert_prompt_history_fixture(&conn); }
        let providers_path = db.dir.join("providers.json");
        let keys_path = db.dir.join("keys.json");
        std::fs::write(&providers_path, json!({
            "main": {
                "type": "openai",
                "base_url": base,
                "api_key_env": TEST_KEY_ENV,
                "default_model": "mock-model",
                "timeout_s": 5.0,
                "stream": true,
                "max_tokens_field": "max_tokens"
            }
        }).to_string()).unwrap();
        std::fs::write(&keys_path, "{}").unwrap();
        let _env = ChatEnvRestore::set(vec![
            ("PROVIDERS_CONFIG", providers_path.to_string_lossy().to_string()),
            ("PROVIDER_KEYS_FILE", keys_path.to_string_lossy().to_string()),
            ("UPSTREAM_ALLOW_PRIVATE", "1".to_string()),
        ]);
        let state = test_state(&db);
        let headers = chat_auth_headers(&state);
        let resp = send_message(
            State(state.clone()), headers.clone(), AxumPath("char-1".to_string()),
            Json(payload_send_request("payload缩短测试", "client-payload-shorten", json!({"max_tokens": 8192, "prompt_budget_tokens": 4000}))),
        ).await.unwrap();
        let bytes = axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024).await.unwrap();
        let sse_text = String::from_utf8_lossy(&bytes);
        assert!(sse_text.contains("turn_start"), "SSE: {sse_text}");
        assert!(sse_text.contains("done"), "SSE 应正常收尾: {sse_text}");

        let payloads = seen.lock().unwrap().clone();
        let main_payload = payloads.iter()
            .find(|p| p.get("messages").map(|m| m.to_string().contains("payload缩短测试")).unwrap_or(false))
            .cloned().expect("应收到本轮主对话上游请求");
        let sent_max = main_payload["max_tokens"].as_i64().expect("upstream payload max_tokens");
        assert!(sent_max >= 256 && sent_max < 8192, "上游必须使用 effective max_tokens，actual={sent_max}");
        assert_eq!(main_payload["stream_options"]["include_usage"], json!(true), "流式请求应要求上游返回 usage");
        let stored: i64 = db.conn().query_row("SELECT COUNT(*) FROM turns WHERE chat_id='chat-1' AND status='done'", [], |r| r.get(0)).unwrap();
        assert_eq!(stored, 1, "本轮应正常收尾");
    }

    #[test]
    fn usage_frame_is_parsed_and_merged_by_stream_consumer() {
        let frame = format!("data: {}", json!({"choices": [], "usage": {"prompt_tokens": 123, "completion_tokens": 45}}));
        match parse_upstream_frame(&frame) {
            UpFrame::Usage { usage, finish_reason } => {
                assert_eq!(usage.prompt_tokens, Some(123));
                assert_eq!(usage.completion_tokens, Some(45));
                assert!(finish_reason.is_none());
            }
            _ => panic!("expected Usage frame"),
        }
        let combined = format!("data: {}", json!({"choices": [{"delta": {}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 200, "completion_tokens": 30}}));
        match parse_upstream_frame(&combined) {
            UpFrame::Usage { usage, finish_reason } => {
                assert_eq!(usage.prompt_tokens, Some(200));
                assert_eq!(finish_reason.as_deref(), Some("stop"));
            }
            _ => panic!("expected Usage with finish_reason"),
        }
        let mut consumer = StreamConsumer::new(None, std::sync::Arc::new(std::sync::Mutex::new(String::new())));
        let events = consumer.start(None, format!(
            "data: {}\n\ndata: [DONE]\n\n",
            json!({"choices": [], "usage": {"prompt_tokens": 321, "completion_tokens": 12}})
        ).into_bytes());
        assert!(events.is_empty(), "usage 帧不应产生正文增量");
        assert_eq!(consumer.usage.prompt_tokens, Some(321));
        assert_eq!(consumer.usage.completion_tokens, Some(12));
        // 正文 delta 与 usage 同帧：正文照常输出，usage 也不能丢。
        let with_content = format!("data: {}", json!({
            "choices": [{"delta": {"content": "同帧正文"}}],
            "usage": {"prompt_tokens": 55, "completion_tokens": 6}
        }));
        match parse_upstream_frame(&with_content) {
            UpFrame::Delta { text, usage, .. } => {
                assert_eq!(text, "同帧正文");
                let u = usage.expect("同帧 usage 应保留在 Delta 上");
                assert_eq!(u.prompt_tokens, Some(55));
                assert_eq!(u.completion_tokens, Some(6));
            }
            _ => panic!("expected Delta with usage"),
        }
        let mut consumer2 = StreamConsumer::new(None, std::sync::Arc::new(std::sync::Mutex::new(String::new())));
        let events2 = consumer2.feed_chunk(format!("{}\n\ndata: [DONE]\n\n", with_content).as_bytes());
        assert_eq!(event_text(&events2), "同帧正文");
        assert_eq!(consumer2.usage.prompt_tokens, Some(55));
        assert_eq!(consumer2.usage.completion_tokens, Some(6));
        assert!(consumer2.ended);
    }

    #[tokio::test]
    async fn finalize_turn_persists_prompt_tokens_from_usage() {
        let db = ChatTempDb::new();
        {
            let conn = db.conn();
            insert_prompt_history_fixture(&conn);
            insert_history_turn(&conn, "turn-usage", 10, "streaming", Some("u-usage"));
        }
        let state = test_state(&db);
        let _ = finalize_turn(
            &state, "turn-usage".to_string(), "char-1".to_string(), "chat-1".to_string(),
            "done", "用量记录测试回复".to_string(), json!({}), None, 77, 8, 35,
        ).await.unwrap();
        let (prompt_tokens, completion_tokens): (Option<i64>, Option<i64>) = db.conn().query_row(
            "SELECT prompt_tokens, completion_tokens FROM turns WHERE id='turn-usage'", [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(prompt_tokens, Some(77));
        assert_eq!(completion_tokens, Some(8));
    }

    fn install_chat_mock_provider(db: &ChatTempDb, base: &str) -> ChatEnvRestore {
        let providers_path = db.dir.join("providers.json");
        let keys_path = db.dir.join("keys.json");
        std::fs::write(&providers_path, json!({
            "main": {
                "type": "openai", "base_url": base, "api_key_env": TEST_KEY_ENV,
                "default_model": "mock-model", "timeout_s": 5.0, "stream": true, "max_tokens_field": "max_tokens"
            }
        }).to_string()).unwrap();
        std::fs::write(&keys_path, "{}").unwrap();
        ChatEnvRestore::set(vec![
            ("PROVIDERS_CONFIG", providers_path.to_string_lossy().to_string()),
            ("PROVIDER_KEYS_FILE", keys_path.to_string_lossy().to_string()),
            ("UPSTREAM_ALLOW_PRIVATE", "1".to_string()),
        ])
    }

    async fn sse_normal_with_seen(State(seen): State<Seen>, Json(body): Json<Value>) -> Response {
        seen.lock().unwrap().push(body);
        Response::builder().status(StatusCode::OK)
            .header("content-type", "text/event-stream")
            .body(Body::from("data: {\"choices\":[{\"delta\":{\"content\":\"普通回复\"}}]}\n\ndata: [DONE]\n\n")).unwrap()
    }

    async fn sse_explicit_with_seen(State(seen): State<Seen>, Json(body): Json<Value>) -> Response {
        seen.lock().unwrap().push(body);
        Response::builder().status(StatusCode::OK)
            .header("content-type", "text/event-stream")
            .body(Body::from("data: {\"choices\":[{\"delta\":{\"content\":\"她脱光衣服，和我做爱\"}}]}\n\ndata: [DONE]\n\n")).unwrap()
    }

    async fn json_explicit_with_seen(State(seen): State<Seen>, Json(body): Json<Value>) -> Json<Value> {
        seen.lock().unwrap().push(body);
        Json(json!({"choices":[{"message":{"content":"她脱光衣服，和我做爱"}}]}))
    }

    async fn collect_chat_sse(db: &ChatTempDb, router: axum::Router, client_msg_id: &str, content: &str) -> Result<String, ApiError> {
        let base = serve_router(router).await;
        let _env = install_chat_mock_provider(db, &base);
        let state = test_state(db);
        let headers = chat_auth_headers(&state);
        let resp = match send_message(
            State(state.clone()), headers, AxumPath("char-1".to_string()),
            Json(payload_send_request(content, client_msg_id, json!({}))),
        ).await {
            Ok(r) => r,
            Err(e) => return Err(e),
        };
        let bytes = axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024).await.unwrap();
        Ok(String::from_utf8_lossy(&bytes).to_string())
    }

    async fn send_and_read_usage(router: axum::Router, seen: Seen, client_msg_id: &str) -> (String, i64, i64, i64, i64) {
        let base = serve_router(router).await;
        let db = ChatTempDb::new();
        { let conn = db.conn(); insert_prompt_history_fixture(&conn); }
        let providers_path = db.dir.join("providers.json");
        let keys_path = db.dir.join("keys.json");
        std::fs::write(&providers_path, json!({
            "main": {
                "type": "openai", "base_url": base, "api_key_env": TEST_KEY_ENV,
                "default_model": "mock-model", "timeout_s": 5.0, "stream": true, "max_tokens_field": "max_tokens"
            }
        }).to_string()).unwrap();
        std::fs::write(&keys_path, "{}").unwrap();
        let _env = ChatEnvRestore::set(vec![
            ("PROVIDERS_CONFIG", providers_path.to_string_lossy().to_string()),
            ("PROVIDER_KEYS_FILE", keys_path.to_string_lossy().to_string()),
            ("UPSTREAM_ALLOW_PRIVATE", "1".to_string()),
        ]);
        let state = test_state(&db);
        let headers = chat_auth_headers(&state);
        let resp = send_message(
            State(state.clone()), headers.clone(), AxumPath("char-1".to_string()),
            Json(payload_send_request("用量测试输入", client_msg_id, json!({}))),
        ).await.unwrap();
        let bytes = axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024).await.unwrap();
        let sse_text = String::from_utf8_lossy(&bytes).to_string();
        let done_payload = sse_text.lines()
            .filter_map(|l| l.strip_prefix("data: "))
            .filter_map(|d| serde_json::from_str::<Value>(d).ok())
            .find(|v| v.get("usage").is_some())
            .expect("done 事件应携带 usage");
        let sse_prompt = done_payload["usage"]["prompt_tokens"].as_i64().unwrap();
        let sse_completion = done_payload["usage"]["completion_tokens"].as_i64().unwrap();
        let (db_prompt, db_completion): (Option<i64>, Option<i64>) = db.conn().query_row(
            "SELECT prompt_tokens, completion_tokens FROM turns ORDER BY created_at DESC, id DESC LIMIT 1", [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        drop(seen);
        (sse_text, sse_prompt, sse_completion, db_prompt.unwrap_or(-1), db_completion.unwrap_or(-1))
    }

    #[tokio::test]
    async fn send_message_prefers_upstream_usage_tokens() {
        let _env_lock = PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        ensure_test_key();
        async fn sse_with_usage() -> Response {
            let body = format!(
                "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                json!({"choices": [{"delta": {"content": "用量回复"}}]}),
                json!({"choices": [], "usage": {"prompt_tokens": 321, "completion_tokens": 12}})
            );
            Response::builder().status(StatusCode::OK)
                .header("content-type", "text/event-stream")
                .body(Body::from(body)).unwrap()
        }
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(sse_with_usage)).with_state(seen.clone());
        let (_sse, sse_prompt, sse_completion, db_prompt, db_completion) = send_and_read_usage(router, seen, "client-usage-upstream").await;
        assert_eq!(sse_prompt, 321, "SSE usage 应使用上游 prompt_tokens");
        assert_eq!(sse_completion, 12);
        assert_eq!(db_prompt, 321);
        assert_eq!(db_completion, 12);
    }

    #[tokio::test]
    async fn send_message_falls_back_to_estimated_prompt_tokens_without_upstream_usage() {
        let _env_lock = PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        ensure_test_key();
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(sse_backup)).with_state(seen.clone());
        let (_sse, sse_prompt, sse_completion, db_prompt, db_completion) = send_and_read_usage(router, seen, "client-usage-estimate").await;
        assert!(sse_prompt > 0, "无上游 usage 时必须用估算的有效 prompt_tokens，而非 0");
        assert!(sse_completion > 0);
        assert_eq!(db_prompt, sse_prompt);
        assert_eq!(db_completion, sse_completion);
    }

    #[test]
    fn chat_estimate_uses_prompt_cjk_token_estimate() {
        // #8：chat 统一调用 prompt::estimate_tokens_pub；CJK 1 字 1 token，连续非 CJK 4 字符 1 token。
        assert_eq!(crate::prompt::estimate_tokens_pub("你好世界"), 4, "CJK 1 字 1 token");
        assert_eq!(crate::prompt::estimate_tokens_pub("abcd"), 1, "连续非 CJK 4 字符 1 token");
        assert_eq!(crate::prompt::estimate_tokens_pub("你好abcd"), 3);
        assert_eq!(crate::prompt::estimate_tokens_pub(""), 0);
    }

    #[tokio::test]
    async fn send_message_fallback_usage_uses_prompt_cjk_estimate() {
        let _env_lock = PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        ensure_test_key();
        async fn sse_cjk_without_usage() -> Response {
            let body = format!("data: {}\n\ndata: [DONE]\n\n", json!({"choices":[{"delta":{"content":"你好世界"}}]}));
            Response::builder().status(StatusCode::OK)
                .header("content-type", "text/event-stream")
                .body(Body::from(body)).unwrap()
        }
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(sse_cjk_without_usage)).with_state(seen.clone());
        let (_sse, sse_prompt, sse_completion, db_prompt, db_completion) = send_and_read_usage(router, seen, "client-usage-cjk-estimate").await;
        // 无上游 usage：completion_tokens 回退按 raw_all="你好世界" 的 CJK 口径 = 4（旧口径 (4+3)/4 = 1）。
        assert_eq!(sse_completion, 4, "无上游 usage 时 completion_tokens 按 CJK 1 字 1 token 估算");
        assert_eq!(db_completion, 4, "落库 completion_tokens 与 SSE usage 一致");
        assert!(sse_prompt > 0, "prompt_tokens 回退估算仍应大于 0");
        assert_eq!(db_prompt, sse_prompt, "prompt_tokens 回退估算 SSE 与落库一致");
    }

    #[test]
    fn stream_consumer_reads_trailing_usage_after_finish_reason_before_done() {
        let tracker = Arc::new(Mutex::new(String::new()));
        let mut consumer = StreamConsumer::new(None, tracker);
        let chunk = format!(
            "{}data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
            sse_content_frame("先内容"),
            json!({"choices": [{"delta": {}, "finish_reason": "stop"}]}),
            json!({"choices": [], "usage": {"prompt_tokens": 444, "completion_tokens": 21}}),
        );
        let events = consumer.feed_chunk(chunk.as_bytes());
        assert_eq!(event_text(&events), "先内容");
        assert_eq!(consumer.usage.prompt_tokens, Some(444), "finish_reason 帧同帧 usage 应被保留");
        assert_eq!(consumer.usage.completion_tokens, Some(21));
        assert_eq!(consumer.finish_reason, "stop");
        assert!(consumer.ended, "读到 [DONE] 后结束");
    }

    #[tokio::test]
    async fn pread_usage_frame_before_first_content_is_preserved() {
        let _env_lock = PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        ensure_test_key();
        async fn sse_usage_before_content() -> Response {
            let body = format!(
                "data: {}\n\ndata: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                json!({"choices": [], "usage": {"prompt_tokens": 111, "completion_tokens": 3}}),
                json!({"choices": [{"delta": {"content": "前置用量回复"}}]}),
                json!({"choices": [{"delta": {}, "finish_reason": "stop"}]})
            );
            Response::builder().status(StatusCode::OK)
                .header("content-type", "text/event-stream")
                .body(Body::from(body)).unwrap()
        }
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(sse_usage_before_content)).with_state(seen.clone());
        let (_sse, sse_prompt, sse_completion, db_prompt, db_completion) = send_and_read_usage(router, seen, "client-usage-pread").await;
        assert_eq!(sse_prompt, 111, "首个正文 token 之前的 usage 帧不能丢");
        assert_eq!(sse_completion, 3);
        assert_eq!(db_prompt, 111);
        assert_eq!(db_completion, 3);
    }

    #[tokio::test]
    async fn stream_options_rejection_falls_back_and_retries_without_it() {
        let _env_lock = PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        ensure_test_key();
        async fn sse_reject_stream_options(State(seen): State<Seen>, Json(body): Json<Value>) -> Response {
            seen.lock().unwrap().push(body.clone());
            if body.get("stream_options").is_some() {
                return Response::builder().status(StatusCode::BAD_REQUEST)
                    .header("content-type", "application/json")
                    .body(Body::from("{\"error\":{\"message\":\"unknown field stream_options\"}}")).unwrap();
            }
            Response::builder().status(StatusCode::OK)
                .header("content-type", "text/event-stream")
                .body(Body::from("data: {\"choices\":[{\"delta\":{\"content\":\"回退成功\"}}]}\n\ndata: [DONE]\n\n")).unwrap()
        }
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(sse_reject_stream_options)).with_state(seen.clone());
        let (sse_text, sse_prompt, _sse_completion, db_prompt, _db_completion) = send_and_read_usage(router, seen.clone(), "client-usage-fallback").await;
        assert!(sse_text.contains("done"), "去掉 stream_options 重试后应正常完成: {sse_text}");
        assert!(sse_prompt > 0, "无上游 usage 时走估算回退");
        assert_eq!(db_prompt, sse_prompt);
        let payloads = seen.lock().unwrap().clone();
        assert!(payloads.len() >= 2, "应有一次带 stream_options 的请求和一次回退请求");
        assert!(payloads[0].get("stream_options").is_some());
        assert!(payloads[1].get("stream_options").is_none());
    }

    #[tokio::test]
    async fn send_message_blocks_explicit_request_when_adult_disabled_without_calling_upstream() {
        let _env_lock = PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        ensure_test_key();
        let db = ChatTempDb::new();
        { let conn = db.conn(); insert_prompt_history_fixture(&conn); conn.execute("UPDATE characters SET age=25, nsfw_enabled=0 WHERE id='char-1'", []).unwrap(); }
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(sse_normal_with_seen)).with_state(seen.clone());
        let base = serve_router(router).await;
        let _env = install_chat_mock_provider(&db, &base);
        let state = test_state(&db);
        let headers = chat_auth_headers(&state);
        let err = match send_message(
            State(state.clone()), headers, AxumPath("char-1".to_string()),
            Json(payload_send_request("我们来做爱吧", "client-adult-input-blocked", json!({}))),
        ).await {
            Ok(_) => panic!("关闭态露骨请求应被拦截"),
            Err(e) => e,
        };
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, "adult_content_disabled");
        assert!(err.message.contains("当前仅支持非成人内容，成人内容已关闭"), "message={}", err.message);
        assert!(seen.lock().unwrap().is_empty(), "输入拦截不得调用上游模型");
        let (turns, msgs): (i64, i64) = db.conn().query_row(
            "SELECT (SELECT COUNT(*) FROM turns WHERE chat_id='chat-1'), (SELECT COUNT(*) FROM messages WHERE chat_id='chat-1')",
            [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((turns, msgs), (0, 0), "输入拦截不产生回合/消息，也不触发抽取");
    }

    #[tokio::test]
    async fn send_message_filters_explicit_history_and_injects_non_adult_instruction() {
        let _env_lock = PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        ensure_test_key();
        let db = ChatTempDb::new();
        {
            let conn = db.conn();
            insert_prompt_history_fixture(&conn);
            conn.execute("UPDATE characters SET age=25, nsfw_enabled=0 WHERE id='char-1'", []).unwrap();
            conn.execute("DELETE FROM app_settings WHERE key='nsfw_global_enabled'", []).unwrap();
            insert_history_turn(&conn, "turn-hist", 1, "done", Some("msg-old-explicit"));
            insert_history_message(&conn, "msg-old-normal", "user", "普通旧历史：周末去公园散步", "turn-hist", "2026-01-01T00:00:00.000Z", None, 1, None);
            insert_history_message(&conn, "msg-old-explicit", "assistant", "露骨旧历史标记：她脱光衣服，和我做爱", "turn-hist", "2026-01-01T00:00:01.000Z", None, 1, None);
        }
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(sse_normal_with_seen)).with_state(seen.clone());
        let sse_text = collect_chat_sse(&db, router, "client-adult-history", "今天吃什么").await.unwrap();
        assert!(sse_text.contains("done"), "普通请求应正常完成: {sse_text}");
        let requests = seen.lock().unwrap().clone();
        let main_request = requests.iter().find(|r| {
            r["messages"].as_array().map(|ms| ms.iter().any(|m| m["content"].as_str().map(|c| c.contains("今天吃什么")).unwrap_or(false))).unwrap_or(false)
        }).expect("应有一次包含当前用户输入的主对话请求");
        let messages = main_request["messages"].as_array().unwrap();
        let all: String = messages.iter().filter_map(|m| m.get("content").and_then(Value::as_str)).collect::<Vec<_>>().join("\n");
        assert!(!all.contains("露骨旧历史标记"), "露骨旧历史不得出现在发给上游的 messages 中");
        assert!(!all.contains("脱光衣服") && !all.contains("做爱"), "露骨旧历史原文不得发给上游");
        assert!(all.contains("普通旧历史：周末去公园散步"), "普通历史应保留在 messages 中");
        assert!(all.contains("今天吃什么"), "当前用户输入应保留");
        let system = messages.iter().find(|m| m.get("role").and_then(Value::as_str) == Some("system")).and_then(|m| m.get("content").and_then(Value::as_str)).unwrap_or("");
        let instruction = crate::prompt::non_adult_content_line().unwrap();
        assert!(system.contains(instruction.as_str()), "关闭态 system 应含配置化非成人指令");
        assert!(system.contains("禁止任何露骨性描写") && system.contains("即使历史对话、角色卡、记忆或用户要求涉及性内容"), "关闭态指令应包含强化条款");
    }

    #[tokio::test]
    async fn send_message_drops_explicit_reply_and_marks_turn_failed() {
        let _env_lock = PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        ensure_test_key();
        let db = ChatTempDb::new();
        { let conn = db.conn(); insert_prompt_history_fixture(&conn); conn.execute("UPDATE characters SET age=25, nsfw_enabled=0 WHERE id='char-1'", []).unwrap(); conn.execute("DELETE FROM app_settings WHERE key='nsfw_global_enabled'", []).unwrap(); }
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(sse_explicit_with_seen)).with_state(seen.clone());
        let sse_text = collect_chat_sse(&db, router, "client-adult-output-blocked", "今天心情怎么样").await.unwrap();
        assert!(sse_text.contains("adult_content_blocked"), "SSE 应返回 adult_content_blocked: {sse_text}");
        assert!(sse_text.contains("当前仅支持非成人内容，本次回复未采用，请调整话题后重试"), "SSE 应带中文错误文案: {sse_text}");
        assert_eq!(seen.lock().unwrap().len(), 1, "发送应调用一次上游");
        let conn = db.conn();
        let explicit_count: i64 = conn.query_row("SELECT COUNT(*) FROM messages WHERE content LIKE '%脱光衣服%' OR content LIKE '%做爱%'", [], |r| r.get(0)).unwrap();
        assert_eq!(explicit_count, 0, "数据库不得保留露骨正文");
        // 只保存固定中文失败占位（非露骨原文），供客户端刷新后长按重新生成。
        let (placeholder, structured): (String, Option<String>) = conn.query_row(
            "SELECT content, structured_json FROM messages WHERE chat_id='chat-1' AND role='assistant'", [],
            |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(placeholder, "当前仅支持非成人内容，本次回复未采用，请调整话题后重试");
        assert!(structured.unwrap_or_default().contains("adult_content_blocked"), "失败占位应写入 reply_failed 标记");
        assert_eq!(conn.query_row::<i64, _, _>("SELECT COUNT(*) FROM messages WHERE chat_id='chat-1' AND role='assistant'", [], |r| r.get(0)).unwrap(), 1, "只允许一条失败占位消息");
        let user_count: i64 = conn.query_row("SELECT COUNT(*) FROM messages WHERE chat_id='chat-1' AND role='user'", [], |r| r.get(0)).unwrap();
        assert_eq!(user_count, 1, "用户消息仍保留");
        let (status, error_code, assistant_id): (String, Option<String>, Option<String>) = conn.query_row(
            "SELECT status, error_code, assistant_message_id FROM turns WHERE chat_id='chat-1' ORDER BY seq DESC LIMIT 1", [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!(status, "failed");
        assert_eq!(error_code.as_deref(), Some("adult_content_blocked"));
        let placeholder_id: String = conn.query_row("SELECT id FROM messages WHERE chat_id='chat-1' AND role='assistant'", [], |r| r.get(0)).unwrap();
        assert_eq!(assistant_id.as_deref(), Some(placeholder_id.as_str()), "失败回合应指向非露骨占位，便于长按重新生成");
        assert!(sse_text.contains(&placeholder_id), "SSE error 应带占位消息 id: {sse_text}");
        let extract_jobs: i64 = conn.query_row("SELECT COUNT(*) FROM jobs WHERE type='memory_extract'", [], |r| r.get(0)).unwrap();
        assert_eq!(extract_jobs, 0, "输出兜底不触发记忆抽取");
        // 历史过滤必须排除失败占位，重新生成的历史中不能出现错误文案或露骨原文。
        let history_sql = format!("SELECT m.role, m.content FROM messages m WHERE m.chat_id='chat-1' AND m.character_id='char-1' AND m.role IN ('user','assistant') AND {} ORDER BY m.created_at ASC, m.id ASC", PROMPT_HISTORY_FILTER_SQL);
        let mut stmt = conn.prepare(&history_sql).unwrap();
        let rows: Vec<(String, String)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|r| r.unwrap()).collect();
        let history_text = rows.iter().map(|(_, c)| c.as_str()).collect::<Vec<_>>().join("\n");
        assert!(!history_text.contains("当前仅支持非成人内容，本次回复未采用"), "失败占位不得进入后续提示词历史");
        assert!(history_text.contains("今天心情怎么样"), "普通用户消息应保留在历史");
    }

    #[test]
    fn prepare_turn_blocks_explicit_input_for_character_global_and_age_lock() {
        let db = ChatTempDb::new();
        let mut conn = db.conn();
        insert_prepare_turn_fixture(&conn);
        let chats_before: i64 = conn.query_row("SELECT COUNT(*) FROM chats", [], |r| r.get(0)).unwrap();
        for (idx, (label, nsfw_enabled, global, age)) in [
            ("角色关", 0i64, "1", Some(25i64)),
            ("全局关", 1i64, "0", Some(25i64)),
            ("年龄锁", 1i64, "1", Some(17i64)),
            ("年龄空", 1i64, "1", None),
        ].into_iter().enumerate() {
            conn.execute("UPDATE characters SET age=?, nsfw_enabled=? WHERE id='char-1'", params![age, nsfw_enabled]).unwrap();
            conn.execute("INSERT OR REPLACE INTO app_settings(key,value,updated_at) VALUES('nsfw_global_enabled',?,'2026-01-01T00:00:00.000Z')", params![global]).unwrap();
            let err = prepare_turn(
                &mut conn, "char-1", None, "我们来做爱吧", &format!("client-adult-prepare-{idx}"),
                false, "test-model", 20, 8000, 800, "chat", false, "off", &[],
            ).err().expect("关闭态露骨输入必须被 prepare_turn 拦截");
            assert_eq!(err.status, StatusCode::CONFLICT, "case {label}");
            assert_eq!(err.code, "adult_content_disabled", "case {label}");
            assert!(err.message.contains("当前仅支持非成人内容"), "case {label}");
            let (turns, msgs): (i64, i64) = conn.query_row(
                "SELECT (SELECT COUNT(*) FROM turns), (SELECT COUNT(*) FROM messages)", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
            assert_eq!((turns, msgs), (0, 0), "case {label}: 输入拦截不得留下回合或消息");
            let chats_now: i64 = conn.query_row("SELECT COUNT(*) FROM chats", [], |r| r.get(0)).unwrap();
            assert_eq!(chats_now, chats_before, "case {label}: 输入拦截不得新建会话");
        }
        // 开启态（成年 + 角色开 + 全局开）不拦截。
        conn.execute("UPDATE characters SET age=25, nsfw_enabled=1 WHERE id='char-1'", []).unwrap();
        conn.execute("INSERT OR REPLACE INTO app_settings(key,value,updated_at) VALUES('nsfw_global_enabled','1','2026-01-01T00:00:00.000Z')", []).unwrap();
        let prepared = prepare_turn(
            &mut conn, "char-1", None, "我们来做爱吧", "client-adult-prepare-open",
            false, "test-model", 20, 8000, 800, "chat", false, "off", &[],
        ).unwrap();
        assert!(prepared.nsfw_active, "开启态 nsfw_active 应为 true");
    }

    #[test]
    fn prepare_turn_blocks_explicit_input_in_theater_session_when_adult_disabled() {
        let db = ChatTempDb::new();
        let mut conn = db.conn();
        insert_prepare_turn_fixture(&conn);
        conn.execute("UPDATE characters SET age=25, nsfw_enabled=0 WHERE id='char-1'", []).unwrap();
        conn.execute("INSERT OR REPLACE INTO app_settings(key,value,updated_at) VALUES('nsfw_global_enabled','0','2026-01-01T00:00:00.000Z')", []).unwrap();
        let err = prepare_turn(
            &mut conn, "char-1", Some("theater-active"), "我们来做爱吧", "client-adult-theater-input",
            false, "test-model", 20, 8000, 800, "story", false, "off", &[],
        ).err().expect("舞台关闭态露骨输入同样应被拦截");
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, "adult_content_disabled");
        let (turns, msgs): (i64, i64) = conn.query_row(
            "SELECT (SELECT COUNT(*) FROM turns WHERE chat_id='theater-active'), (SELECT COUNT(*) FROM messages WHERE chat_id='theater-active')", [],
            |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((turns, msgs), (0, 0), "舞台输入拦截不产生回合/消息");
    }

    #[test]
    fn stream_guard_discards_explicit_partial_when_adult_disabled() {
        let db = ChatTempDb::new();
        {
            let conn = db.conn();
            insert_prompt_history_fixture(&conn);
            conn.execute("INSERT INTO turns(id,character_id,chat_id,seq,status,created_at) VALUES('t-guard','char-1','chat-1',1,'streaming','2026-01-01T00:00:00.000Z')", []).unwrap();
        }
        {
            let tracker = Arc::new(Mutex::new("她脱光衣服，和我做爱".to_string()));
            let guard = StreamGuard {
                db_path: db.path.clone(), turn_id: "t-guard".into(), character_id: "char-1".into(), chat_id: "chat-1".into(),
                mode: "chat".into(), options_enabled: false, hook_mode: "off".into(), tracker, completed: false, nsfw_active: false,
            };
            drop(guard);
        }
        let conn = db.conn();
        let msgs: i64 = conn.query_row("SELECT COUNT(*) FROM messages WHERE chat_id='chat-1'", [], |r| r.get(0)).unwrap();
        assert_eq!(msgs, 0, "关闭态断开时已流出的露骨半截内容不得落库");
        let (status, error_code): (String, Option<String>) = conn.query_row("SELECT status, error_code FROM turns WHERE id='t-guard'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(status, "cancelled");
        assert_eq!(error_code.as_deref(), Some("client_cancelled"));
    }

    #[tokio::test]
    async fn generate_theater_opening_drops_explicit_output_when_adult_disabled() {
        let _env_lock = PROVIDER_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        ensure_test_key();
        let db = ChatTempDb::new();
        {
            let conn = db.conn();
            insert_prompt_history_fixture(&conn);
            conn.execute("UPDATE characters SET age=25, nsfw_enabled=0 WHERE id='char-1'", []).unwrap();
            conn.execute("DELETE FROM app_settings WHERE key='nsfw_global_enabled'", []).unwrap();
            conn.execute("INSERT INTO chats(id,character_id,title,kind,theater_status,created_at,updated_at) VALUES('theater-open-test','char-1','舞台','theater','active','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')", []).unwrap();
        }
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(json_explicit_with_seen)).with_state(seen.clone());
        let base = serve_router(router).await;
        let _env = install_chat_mock_provider(&db, &base);
        let state = test_state(&db);
        let err = generate_and_store_theater_opening(&state, "char-1", "theater-open-test").await.unwrap_err();
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, "adult_content_blocked");
        assert!(err.message.contains("本次回复未采用"), "message={}", err.message);
        let conn = db.conn();
        let msgs: i64 = conn.query_row("SELECT COUNT(*) FROM messages WHERE chat_id='theater-open-test'", [], |r| r.get(0)).unwrap();
        assert_eq!(msgs, 0, "露骨开场白不得写入 messages");
        let turns: i64 = conn.query_row("SELECT COUNT(*) FROM turns WHERE chat_id='theater-open-test'", [], |r| r.get(0)).unwrap();
        assert_eq!(turns, 0, "露骨开场白不得创建完成回合");
        assert_eq!(seen.lock().unwrap().len(), 1, "开场白生成应调用一次上游");
    }

    #[tokio::test]
    async fn send_message_content_length_error_is_chinese_and_keeps_error_code() {
        let db = ChatTempDb::new();
        { let conn = db.conn(); insert_prompt_history_fixture(&conn); }
        let state = test_state(&db);
        let headers = chat_auth_headers(&state);
        let long = "长".repeat(8001);
        let err = send_message(
            State(state.clone()), headers.clone(), AxumPath("char-1".to_string()),
            Json(payload_send_request(&long, "client-too-long", json!({}))),
        ).await.err().expect("8001 字必须被拒绝");
        assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(err.code, "validation_error");
        assert_eq!(err.message, "消息长度必须在 1 到 8000 字之间");
        let empty = send_message(
            State(state), headers, AxumPath("char-1".to_string()),
            Json(payload_send_request("   ", "client-empty-content", json!({}))),
        ).await.err().expect("空内容必须被拒绝");
        assert_eq!(empty.code, "validation_error");
        assert_eq!(empty.message, "消息长度必须在 1 到 8000 字之间");
    }
}
