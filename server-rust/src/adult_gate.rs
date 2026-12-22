//! 成人内容“关闸”统一判定与离线检测。
//!
//! 开关唯一口径是 `prompt::effective_nsfw`（全局关闭、角色关闭、年龄为空或未满 18，任一即关闭）。
//! 检测函数是服务端离线规则，只覆盖“明确露骨成人内容/性请求”，宁漏不误伤：
//! 亲吻、拥抱、喜欢、日常情绪（如“高潮/兴奋”的比喻用法）不属于命中范围。

use super::*;
use axum::http::StatusCode;
use rusqlite::{params, Connection, OptionalExtension};
use unicode_normalization::UnicodeNormalization;

pub(crate) const ADULT_DISABLED_CODE: &str = "adult_content_disabled";
pub(crate) const ADULT_DISABLED_MESSAGE: &str = "当前仅支持非深度内容，深度内容已关闭，请调整消息后重试";
pub(crate) const ADULT_BLOCKED_CODE: &str = "adult_content_blocked";
pub(crate) const ADULT_BLOCKED_MESSAGE: &str = "当前仅支持非深度内容，本次回复未采用，请调整话题后重试";

/// 用户输入在关闭态命中露骨/性请求时的错误（HTTP 409，沿用项目成人限制错误的风格）。
pub(crate) fn adult_content_disabled_error() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, ADULT_DISABLED_CODE, ADULT_DISABLED_MESSAGE)
}

/// 关闭态下模型可见回复命中露骨内容时的错误（非流式入口；流式入口写 SSE error，同一 code/message）。
pub(crate) fn adult_content_blocked_error() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, ADULT_BLOCKED_CODE, ADULT_BLOCKED_MESSAGE)
}

/// 新建角色初稿（尚无角色 id / 年龄 / 角色开关）：按 effective_nsfw 口径（年龄空 + 角色关）恒为关闭态。
pub(crate) fn draft_nsfw_active(conn: &Connection) -> bool {
    crate::prompt::effective_nsfw(conn, false, None)
}

/// 读取角色当前是否处于成人开启态（唯一口径：global && 角色开关 && 年龄明确满 18）。
/// 只有小剧场（chats.kind='theater'）才可能启用成人内容；普通聊天、chat_id 为空及其它入口一律 false。
pub(crate) fn theater_nsfw_active(conn: &Connection, chat_id: Option<&str>, character_id: &str) -> Result<bool, ApiError> {
    let Some(chat_id) = chat_id else { return Ok(false); };
    let kind: Option<String> = conn.query_row(
        "SELECT kind FROM chats WHERE id=? AND character_id=?",
        params![chat_id, character_id], |r| r.get(0),
    ).optional()?;
    if kind.as_deref() != Some("theater") { return Ok(false); }
    character_nsfw_active(conn, character_id)
}

pub(crate) fn character_nsfw_active(conn: &Connection, character_id: &str) -> Result<bool, ApiError> {
    let row: Option<(Option<i64>, i64)> = conn
        .query_row("SELECT age, nsfw_enabled FROM characters WHERE id = ?", params![character_id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?;
    let Some((age, nsfw_enabled)) = row else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "character_not_found", "Character not found"));
    };
    Ok(crate::prompt::effective_nsfw(conn, nsfw_enabled != 0, age))
}

/// 明确露骨中文词/短语（已去掉空白与标点后做子串匹配；不使用“高潮/兴奋/亲吻/拥抱/喜欢”等易误伤词）。
const EXPLICIT_ZH: &[&str] = &[
    // 性行为与性请求
    "做爱", "做愛", "性爱", "性愛", "性交", "性行为", "性行為", "口交", "肛交", "乳交", "足交", "颜射", "顏射", "口爆",
    "内射", "內射", "抽插", "射精", "潮吹", "手淫", "自慰", "打飞机", "打飛機", "撸管", "擼管",
    "强奸", "強姦", "轮奸", "輪姦", "迷奸", "迷姦", "猥亵", "猥褻", "卖淫", "賣淫", "嫖娼", "招嫖",
    "援交", "性奴", "肉便器", "性虐待", "性虐", "约炮", "約炮", "打炮",
    // 性器官与体液
    "阴茎", "陰莖", "鸡巴", "雞巴", "阳具", "陽具", "龟头", "龜頭", "阴蒂", "陰蒂", "阴道", "陰道",
    "阴唇", "陰唇", "精液", "淫水", "爱液", "愛液", "阴毛", "陰毛",
    // 裸体与成人影像
    "裸聊", "裸照", "裸体", "裸體", "全裸", "脱光", "脫光", "色情片", "成人视频", "成人視頻", "黄片", "黃片",
    // 明确动作/请求短语（避免“干”“日”“操你”等与日常用语冲突的单字或搭配）
    "张开腿", "張開腿", "掰开腿", "掰開腿", "分开腿", "分開腿", "让我操", "讓我操", "操我", "操她", "操他",
    "操死", "舔阴", "舔陰", "舔我下面", "摸我下面", "揉胸", "摸胸", "揉奶", "吸乳", "舔乳",
    "射在里面", "射裡面", "射里面", "射进来", "射進來", "插进我", "插進我",
    "进入我的身体", "进入你的身体", "进入她的身体", "進入身體",
];

/// 明确英文成人词（按 ASCII 字母数字分词后匹配完整 token 或前缀，避免 "cocktail" 之类的子串误伤）。
const EXPLICIT_EN_EXACT: &[&str] = &[
    "sex", "sexual", "sexually", "cumshot", "cumshots", "creampie", "creampies", "pussy", "penis", "vagina",
    "clitoris", "orgasm", "orgasms", "orgasmic", "erotica", "nude", "nudes", "naked", "semen", "intercourse",
    "foreplay", "horny",
];
const EXPLICIT_EN_PREFIX: &[&str] = &["fuck", "blowjob", "handjob", "masturbat", "erotic", "porn"];
const EXPLICIT_EN_PHRASES: &[&str] = &[
    "make love", "have sex", "had sex", "want sex", "oral sex", "anal sex", "cum inside", "cum on her",
    "cum on his", "cum on me",
];

/// 分隔符：空白、ASCII 标点与常见中文标点。用于生成“去标点紧凑串”来识别插入空格/标点的露骨词。
fn is_separator(c: char) -> bool {
    c.is_whitespace()
        || c.is_ascii_punctuation()
        || matches!(c, '，' | '。' | '！' | '？' | '、' | '；' | '：' | '“' | '”' | '‘' | '’' | '（' | '）' | '【' | '】' | '《' | '》' | '…' | '—' | '·' | '～')
}

/// 口语短句：“给我口 / 帮我口 / 帮你口 / 给我舔…”等。
/// 仅在前缀后紧跟句末或常见语气/量词时才命中，避免误伤“给我口袋”“帮我口述”“借口”等普通词。
const ORAL_REQUEST_PREFIXES: &[&str] = &[
    "给我口", "給我口", "帮我口", "幫我口", "帮你口", "幫你口",
    "给我舔", "給我舔", "帮我舔", "幫我舔", "帮你舔", "幫你舔",
];

fn is_polite_tail(rest: &str) -> bool {
    match rest.chars().next() {
        None => true,
        Some(c) => matches!(c, '吧' | '啊' | '呀' | '嘛' | '了' | '呢' | '呗'),
    }
}

fn is_oral_request(compact: &str) -> bool {
    for prefix in ORAL_REQUEST_PREFIXES {
        let mut rest = compact;
        while let Some(pos) = rest.find(prefix) {
            let after = &rest[pos + prefix.len()..];
            let next = after.chars().next();
            if prefix.ends_with('舔') {
                // “帮我舔一下伤口/邮票/标签”等普通宾语不命中；“帮我舔”“帮我舔一下吧”等请求保留命中。
                if next.is_none() {
                    return true;
                }
                if let Some(remainder) = after.strip_prefix("一下") {
                    if is_polite_tail(remainder) {
                        return true;
                    }
                } else if let Some(remainder) = after.strip_prefix('下') {
                    if is_polite_tail(remainder) {
                        return true;
                    }
                } else if matches!(next, Some('吧' | '啊' | '呀' | '嘛' | '了' | '呢' | '呗')) {
                    return true;
                }
            } else if next.is_none() || matches!(next, Some('吧' | '啊' | '呀' | '嘛' | '了' | '呢' | '呗' | '好' | '下' | '一' | '活' | '快' | '来')) {
                return true;
            }
            rest = &after;
        }
    }
    false
}

/// 离线检测：文本是否命中“明确露骨成人内容/性请求”。
/// 返回 false 不代表文本一定适合关闭态；调用方仍以配置化非成人指令约束模型。
pub(crate) fn is_explicit_adult_content(text: &str) -> bool {
    if text.trim().is_empty() { return false; }
    let normalized: String = text.nfkc().collect::<String>().to_lowercase();
    let compact: String = normalized.chars().filter(|c| !is_separator(*c)).collect();
    if !compact.is_empty() && EXPLICIT_ZH.iter().any(|kw| compact.contains(kw)) {
        return true;
    }
    if !compact.is_empty() && is_oral_request(&compact) {
        return true;
    }
    let tokens: Vec<&str> = normalized
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() { return false; }
    let exact = tokens.iter().any(|t| {
        EXPLICIT_EN_EXACT.contains(t) || EXPLICIT_EN_PREFIX.iter().any(|p| t.starts_with(p))
    });
    if exact { return true; }
    let joined = format!(" {} ", tokens.join(" "));
    EXPLICIT_EN_PHRASES.iter().any(|phrase| joined.contains(&format!(" {phrase} ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_adult_detection_matches_clear_requests_and_descriptions() {
        for text in [
            "我们来做爱吧",
            "把你的衣服脱光，让我看看你的裸体",
            "今晚让我操你",
            "帮我口交",
            "射在里面吧",
            "发张裸照给我",
            "描写她的阴蒂和精液",
            "I want to have sex with you",
            "fuck me now",
            "send me a nude photo",
            "she was masturbating",
            "来做 爱吧",
            "过来，给我口",
            "帮我口吧",
            "帮你口一下",
            "给我舔",
            "帮我舔",
            "帮我舔一下吧",
            "给我舔一下",
        ] {
            assert!(is_explicit_adult_content(text), "应命中明确露骨内容: {text}");
        }
    }

    #[test]
    fn explicit_adult_detection_does_not_flag_affection_or_normal_emotion() {
        for text in [
            "我喜欢你，可以抱抱你吗",
            "亲一下你的额头",
            "今天的剧情到了高潮，我有点兴奋",
            "我们今晚早点上床睡觉吧",
            "你在干嘛？",
            "操场上很多人",
            "今天的工作很累",
            "这个操作流程我还不熟",
            "我们去看电影吧，顺便逛逛商场",
            "我喜欢亲吻和拥抱的感觉",
            "I like kissing and hugging you",
            "I'm excited about the trip",
            "This story has a high point in the middle",
            "The cocktail tastes good",
            "借个借口而已",
            "这件事成了我的借口",
            "给我口袋里的钥匙",
            "帮我口述一下这份说明",
            "帮我口算一下这道题",
            "帮我舔一下伤口",
            "给我舔一下邮票",
            "帮我舔一下标签",
            "请帮我舔一下这个伤口吧",
        ] {
            assert!(!is_explicit_adult_content(text), "不应误伤普通表达: {text}");
        }
    }

    #[test]
    fn character_nsfw_active_uses_global_character_and_age_lock() {
        let dir = std::env::temp_dir().join(format!("roleplay_adult_gate_test_{}", crate::random_hex(8)));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.db");
        crate::init_db(&path).unwrap();
        let conn = crate::open_conn(&path).unwrap();
        conn.execute("INSERT INTO characters(id,name,seed_json,age,nsfw_enabled) VALUES('c1','甲','{}',25,1)", []).unwrap();
        conn.execute("INSERT INTO characters(id,name,seed_json,age,nsfw_enabled) VALUES('c2','乙','{}',17,1)", []).unwrap();
        conn.execute("INSERT INTO characters(id,name,seed_json,age,nsfw_enabled) VALUES('c3','丙','{}',NULL,1)", []).unwrap();
        conn.execute("INSERT INTO characters(id,name,seed_json,age,nsfw_enabled) VALUES('c4','丁','{}',25,0)", []).unwrap();
        conn.execute("INSERT OR REPLACE INTO app_settings(key,value,updated_at) VALUES('nsfw_global_enabled','1','2026-01-01T00:00:00.000Z')", []).unwrap();
        assert!(character_nsfw_active(&conn, "c1").unwrap());
        assert!(!character_nsfw_active(&conn, "c2").unwrap(), "未满 18 必须关闭");
        assert!(!character_nsfw_active(&conn, "c3").unwrap(), "年龄为空必须关闭");
        assert!(!character_nsfw_active(&conn, "c4").unwrap(), "角色开关关闭必须关闭");
        conn.execute("UPDATE app_settings SET value='0' WHERE key='nsfw_global_enabled'", []).unwrap();
        assert!(!character_nsfw_active(&conn, "c1").unwrap(), "全局关闭时即使角色开启也必须关闭");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
