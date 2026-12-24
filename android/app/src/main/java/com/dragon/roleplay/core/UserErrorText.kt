package com.dragon.roleplay.core

private val CJK_PATTERN = Regex("[\\u4e00-\\u9fff]")
private val TOKEN_COUNT_PATTERN = Regex("(\\d+)\\s*tokens?", RegexOption.IGNORE_CASE)
private val CANDIDATE_PATTERN = Regex("candidate\\s+\\d+", RegexOption.IGNORE_CASE)

/**
 * 把接口错误码与 message 统一转换成用户能看懂的中文提示。
 * 规则：已知错误给“中文原因 + 下一步”，中文 message 优先保留并补下一步；
 * 未知英文/异常类名只给中性中文兜底，不把 code 或 Java 类名展示给用户。
 */
fun userErrorText(code: String, message: String? = null): String {
    val c = code.trim().lowercase()
    val m = message?.trim().orEmpty()
    val lower = m.lowercase()
    val hasChinese = CJK_PATTERN.containsMatchIn(m)

    // 登录凭据与登录态
    if (c == "invalid_credentials" || lower.contains("invalid username or password")) {
        return "用户名或密码不对，请重新输入。"
    }
    if (c == "too_many_attempts") {
        return "登录尝试太频繁，请稍后再试。"
    }
    if (c == "insecure_base_url") {
        return "远程服务器需要使用 HTTPS 地址，请把地址改成 https:// 开头。"
    }
    if (c == "invalid_password" || lower.contains("current password is incorrect")) {
        return "当前密码不对，请重新输入。"
    }
    if (c == "unauthorized" || c == "unauthenticated" || c == "invalid_token" || c == "token_expired" ||
        c == "http_401" || lower.contains("missing or invalid token") || lower.contains("invalid token") ||
        lower == "unauthorized"
    ) {
        return "登录已过期，请重新登录。"
    }

    // 小剧场与开场内容
    if (c == "theater_ended" || lower.contains("theater session has ended")) {
        return "这场小剧场已经结束，请回到普通聊天继续。"
    }
    if (c == "theater_not_found" || lower.contains("theater session not found")) {
        return "找不到这场小剧场，可能已经结束，请回到普通聊天重新开始。"
    }
    if (c == "opening_failed" || m.contains("开场白生成失败")) {
        return "这次没生成出开场内容，请再试一次。"
    }

    // 内部参数错误：不暴露字段名
    if (lower.contains("session_id") || lower.contains("invalid type filter") ||
        lower.contains("invalid memory type")
    ) {
        return "请求出了点问题，请重试；如果反复出现，请导出诊断日志给开发者。"
    }

    // 本机数据库异常：不展示数据库细节
    if (c.startsWith("db_") || lower.contains("database is unavailable") ||
        lower.contains("database constraint failed") || lower.contains("database error")
    ) {
        return "本机数据暂时打不开，请稍后重试；如果一直这样，请重启应用。"
    }

    // 不支持的服务接口类型
    if (c == "adapter_not_implemented" || lower.contains("adapter_not_implemented") ||
        (lower.contains("provider type") && lower.contains("not implemented"))
    ) {
        return "当前暂不支持这种 AI 服务接口，请到「设置 → AI 服务设置」改用 OpenAI 兼容接口。"
    }

    // 系统明文拦截/未知服务异常：统一给出 HTTPS 地址提示，必须先于通用网络错误判断。
    if (lower.contains("cleartext") || lower.contains("unknownserviceexception")) {
        return "远程服务器需要使用 HTTPS 地址，请把地址改成 https:// 开头。"
    }

    // 网络：ConnectException / SocketTimeoutException 等 Java 类名不能直接展示
    val networkFailure = c == "network_error" || c == "connect_error" || c == "connect_timeout" || c == "socket_timeout" ||
        lower.contains("connectexception") || lower.contains("sockettimeoutexception") ||
        lower.contains("connecttimeoutexception") || lower.contains("unknownhostexception") ||
        lower.contains("sslexception") || lower.contains("failed to connect") || lower.contains("connect timed out")
    if (networkFailure) {
        return if (lower.contains("timeout") || lower.contains("timed out") || m.contains("超时")) {
            "服务器迟迟没有回应，请稍后再试。"
        } else {
            "连不上服务器，请检查网络，或确认服务已启动后再试。"
        }
    }

    // 回复内容/长度/预算类（即使后端 message 是旧中文也统一成新说法）
    if (c == "prompt_budget_exceeded" || lower.contains("prompt_budget") || m.contains("上下文预算不足")) {
        return "这次要带的内容太多了，放不下。请把消息说短一点，或到「设置 → 回复设置」把“一次能带多少内容”调大。"
    }
    if (c == "message_too_long" || m.contains("用户消息过长")) {
        val counts = TOKEN_COUNT_PATTERN.findAll(m).mapNotNull { it.groupValues.getOrNull(1)?.toIntOrNull() }.toList()
        return if (counts.size >= 2) {
            "这条消息太长了（大约 ${counts[0]} 字，上限 ${counts[1]} 字），请缩短后再发。"
        } else {
            "这条消息太长了，请缩短后再发。"
        }
    }
    if (c == "generation_budget_invalid") {
        return when {
            m.contains("回复长度") || lower.contains("max_tokens") || lower.contains("max tokens") ->
                "单次回复最多多少字要填 1–8192。"
            m.contains("上下文预算") || lower.contains("prompt_budget") ->
                "一次能带多少内容要填 4000–65536。"
            m.contains("历史消息") || lower.contains("history") ->
                "会参考最近多少条消息要填大于 0 的数。"
            else -> "设置没有保存成功，请重新输入后再试。"
        }
    }
    if (c == "response_truncated" || m.contains("回复达到长度上限")) {
        return "回复写到最大字数了，没写完。请重新生成，或到「设置 → 回复设置」把“单次回复最多多少字”调大。"
    }

    // 角色初稿/表单校验
    if (lower.contains("gender must be one of") || (c == "validation_error" && m.contains("性别只能选"))) {
        return "性别只能选：女、男、其他。"
    }
    if (lower.contains("invalid seed json") || lower.contains("seed json") && lower.contains("invalid")) {
        return "AI 返回的角色初稿不完整，请重新拟一次。"
    }

    // AI 服务地址、引用、重名与写入失败
    if (lower.contains("base_url must use https") || lower.contains("upstream_allow_private")) {
        return "服务地址要用以 https:// 开头的公网网址；如果服务在本机或局域网，请让服务器管理员打开允许内网的设置。"
    }
    if (lower.contains("profile is in use")) {
        return "这套 AI 服务正在使用（或被设为备用），请先取消使用后再删。"
    }
    if (lower.contains("profile is referenced by fallback_profiles of:")) {
        val refs = m.substringAfter("of:", "").trim().trim('{', '}')
        return if (refs.isNotBlank()) {
            "这套 AI 服务已被这些备用设置引用：$refs，请先取消后再操作。"
        } else {
            "这套 AI 服务已被别的备用设置引用，请先取消后再操作。"
        }
    }
    if (lower.contains("profile already exists")) {
        return "已经有同名的 AI 服务，请换个名字。"
    }
    if (lower.contains("cannot write provider configuration") || lower.contains("cannot write provider keys")) {
        return "保存 AI 服务配置失败，请检查服务器上是否可写；或联系维护者。"
    }
    if (c == "profile_not_found" && !lower.contains("persona")) {
        return "找不到这套 AI 服务，可能已经被删除。请返回上一页刷新后再试。"
    }

    // 应用内部/AI 服务配置读取失败
    if (lower.contains("provider configuration error")) {
        return "没读到 AI 服务的配置，请到「设置 → AI 服务设置」检查后再试。"
    }
    if ((c == "internal_error" || c == "http_500" || lower.contains("internal server error")) && !hasChinese) {
        return "应用内部出错了，请重试；如果一直出现，请到「设置 → 诊断日志」导出日志给开发者。"
    }

    // 上游明确的空回复/格式错误，优先于通用的“全部候选失败”汇总
    if (c == "upstream_bad_response" && !hasChinese) {
        return "AI 这次没有返回内容，请重试；如果一直这样，请换一个模型或服务。"
    }

    // AI 服务未配置或全部候选失败
    if (lower.contains("all provider candidates failed")) {
        val candidates = CANDIDATE_PATTERN.findAll(lower).map { it.value }.distinct().count()
        return if (candidates > 1) {
            "AI 服务暂时用不了（可能额度不足、被限流或密钥不对），已试过备用服务仍未成功，请检查设置后再试。"
        } else {
            "AI 服务暂时用不了（可能额度不足、被限流或密钥不对），请检查设置后再试。"
        }
    }
    if (c == "upstream_not_configured" || lower.contains("main channel is not configured")) {
        if (hasChinese) return appendNextStep(m)
        return "还没设置聊天用的 AI：请到「设置 → AI 服务设置」填好服务地址、模型和 API Key。"
    }

    // 上游拒绝请求
    if (c == "upstream_4xx" || lower.contains("upstream provider returned")) {
        if (hasChinese) return appendNextStep(m)
        return when {
            lower.contains("401") || lower.contains("unauthorized") || lower.contains("invalid_api_key") ||
                lower.contains("invalid api key") || lower.contains("incorrect api key") ->
                "AI 服务拒绝了这次请求：API Key 不对或已失效，请检查后重试。"
            lower.contains("403") || lower.contains("forbidden") || lower.contains("permission") ->
                "AI 服务拒绝了这次请求：没有权限使用这个模型或服务，请检查后重试。"
            lower.contains("429") || lower.contains("rate limit") || lower.contains("quota") ||
                lower.contains("insufficient") || lower.contains("超限") || lower.contains("限流") ->
                "AI 服务拒绝了这次请求：额度不足或被限流，请稍后再试或检查额度。"
            lower.contains(" 500") || lower.contains(" 502") || lower.contains(" 503") || lower.contains(" 504") ||
                lower.contains("500") || lower.contains("502") || lower.contains("503") || lower.contains("504") ->
                "AI 服务暂时出了问题，请稍后再试或换一个模型。"
            lower.contains("400") || lower.contains("422") || lower.contains("model") || lower.contains("parameter") ->
                "AI 服务拒绝了这次请求：可能是模型名称或设置不对，请检查后重试。"
            else -> "AI 服务拒绝了这次请求，请检查 API Key、模型名称和额度后重试。"
        }
    }

    // 上游空回复或格式不对
    if (c == "upstream_bad_response" || c == "bad_response" || lower.contains("upstream response content is empty") ||
        lower.contains("upstream returned empty content")
    ) {
        if (hasChinese) return appendNextStep(m)
        return "AI 这次没有返回内容，请重试；如果一直这样，请换一个模型或服务。"
    }

    // 其他内部错误（中文 message 优先保留）
    if (c == "internal_error" || c == "http_500") {
        if (hasChinese) return appendNextStep(m)
        return "应用内部出错了，请重试；如果一直出现，请到「设置 → 诊断日志」导出日志给开发者。"
    }

    // 对象已被删除或不属于当前角色（按对象给出明确说明）
    objectNotFoundText(c, lower)?.let { return it }

    // 通用 404 / 英文坏请求兜底
    if (!hasChinese && (c == "not_found" || c == "http_404" || lower == "not found" || lower == "bad request" ||
            lower.contains("status 404"))
    ) {
        return "没找到对应的内容，请返回上一页再试；若仍出现，请更新到最新版。"
    }

    // 校验类：中文 message 优先，英文未知校验给中性提示
    if (c == "validation_error" || c == "invalid_request" || c == "bad_request") {
        if (hasChinese) return appendNextStep(m)
        return "填写的内容不符合要求，请检查后再试。"
    }

    // 聊天空消息终态（既有固定文案；旧中文提示统一成新说法）
    if (c == "adult_content_blocked" || c == "adult_content_disabled") {
        return if (!hasChinese || m.contains("非深度内容") || m.contains("深度内容已关闭")) {
            "当前只能写普通内容，这次回复没有采用。请换个话题再试。"
        } else {
            appendNextStep(m)
        }
    }
    if (c == "out_of_character") {
        return when {
            !hasChinese || m.contains("回复偏离角色") -> "这条回复不太像她会说的话，可以长按重新生成。"
            m.contains("可以长按重新生成") -> m
            else -> appendNextStep(m)
        }
    }

    // 中文 message 优先保留，并补一句下一步（HTTP 错误也不例外）
    if (hasChinese) return appendNextStep(m)

    // 常见 HTTP 状态码兜底
    if (c.startsWith("http_")) {
        return when {
            c == "http_403" -> "没有权限执行这个操作，请检查登录状态后再试。"
            c == "http_429" -> "操作太频繁或额度不足，请稍后再试。"
            c.startsWith("http_5") -> "服务器暂时出了问题，请稍后再试。"
            else -> "请求没有成功，请稍后再试。"
        }
    }

    return when (c) {
        "not_found", "character_not_found", "message_not_found", "chat_not_found" ->
            "没有找到对应的内容，请刷新后再试。"
        "rate_limited", "too_many_requests" -> "操作太频繁，请稍后再试。"
        "" -> "请求没有成功，请稍后再试。"
        else -> "请求没有成功，请稍后再试。"
    }
}

/** 直接接收接口失败结果的便捷重载。 */
fun userErrorText(result: ApiResult.Failure): String = userErrorText(result.code, result.message)

private val NEXT_STEP_PHRASES = listOf(
    "请稍后", "请重试", "请检查", "请重新", "请返回", "请缩短", "请到",
    "请先", "请再", "请把", "请改", "请选择", "请填写", "请确认", "请使用",
    "请更新", "请打开", "请调整", "请确保", "请刷新", "请重连", "请补充",
    "请减少", "请控制", "请从", "请按", "请核对", "请设置", "请登录",
    "请等待", "请换", "请重试", "请再试",
)
private val NEXT_STEP_ENDINGS = listOf(
    "重试", "再试", "再试一次", "稍后再试", "重新生成", "重新填写", "重新选择",
    "重新登录", "重新打开", "重新连接", "重新整理", "联系客服", "反馈给开发者",
    "重启应用", "更新到最新版", "检查后再试", "检查后重试",
)

private fun appendNextStep(text: String): String {
    val trimmed = text.trim()
    if (trimmed.isEmpty()) return ""
    val tail = trimmed.trimEnd('。', '！', '？', '.', '!', '?', ' ')
    val hasNextStep = NEXT_STEP_PHRASES.any { trimmed.contains(it) } ||
        NEXT_STEP_ENDINGS.any { tail.endsWith(it) }
    if (hasNextStep) return trimmed
    val suffix = if (trimmed.endsWith("。") || trimmed.endsWith("！") || trimmed.endsWith("？") ||
        trimmed.endsWith(".") || trimmed.endsWith("!") || trimmed.endsWith("?")
    ) "" else "。"
    return trimmed + suffix + "请稍后再试。"
}

private fun objectNotFoundText(code: String, lowerMessage: String): String? = when {
    code == "character_not_found" || lowerMessage.contains("character not found") ->
        "找不到这个角色，可能已经被删除。请返回上一页刷新后再试。"
    code == "world_entry_not_found" || lowerMessage.contains("world entry not found") ->
        "找不到这条背景设定，可能已经被删除。请返回上一页刷新后再试。"
    code == "memory_not_found" || lowerMessage.contains("memory not found") ->
        "找不到这条记忆，可能已经被删除。请返回上一页刷新后再试。"
    code == "summary_not_found" || lowerMessage.contains("summary not found") ->
        "找不到这段前情提要，可能已经被删除。请返回上一页刷新后再试。"
    code == "diary_not_found" || lowerMessage.contains("diary entry not found") ->
        "找不到这篇日记，可能已经被删除。请返回上一页刷新后再试。"
    code == "milestone_not_found" || lowerMessage.contains("milestone not found") ->
        "找不到这个纪念日，可能已经被删除。请返回上一页刷新后再试。"
    code == "opening_not_found" || lowerMessage.contains("opening not found") ->
        "找不到这段开场内容，可能已经被删除。请返回上一页刷新后再试。"
    code == "example_not_found" || lowerMessage.contains("example not found") ->
        "找不到这个示例，可能已经被删除。请返回上一页刷新后再试。"
    code == "save_not_found" || code == "story_save_not_found" || lowerMessage.contains("story save not found") ->
        "找不到这份存档，可能已经被删除。请返回上一页刷新后再试。"
    code == "message_not_found" || lowerMessage.contains("message not found") ->
        "找不到这条消息，可能已经被删除。请返回上一页刷新后再试。"
    code == "chat_not_found" || lowerMessage.contains("chat not found") ->
        "找不到这段聊天，可能已经被删除。请返回上一页刷新后再试。"
    code == "worldbook_empty" || lowerMessage.contains("worldbook empty") ||
        lowerMessage.contains("no importable worldbook entries") ->
        "这份背景设定里没有可用的内容。"
    code == "persona_not_found" || lowerMessage.contains("user persona not found") ->
        "找不到这份身份设定，可能已经被删除。请返回上一页刷新后再试。"
    code == "profile_not_found" && lowerMessage.contains("persona") ->
        "找不到这份性格记录，可能已经被删除。请返回上一页刷新后再试。"
    code == "goal_not_found" || lowerMessage.contains("growth goal not found") ->
        "找不到这个目标，可能已经被删除。请返回上一页刷新后再试。"
    code == "state_def_not_found" || lowerMessage.contains("state definition not found") ->
        "找不到这个当前状态项目，可能已经被删除。请返回上一页刷新后再试。"
    code == "album_entry_not_found" || lowerMessage.contains("album entry not found") ->
        "找不到这段回忆，可能已经被删除。请返回上一页刷新后再试。"
    code == "conflict_not_found" || lowerMessage.contains("conflict not found") ->
        "找不到这条记录，可能已经被删除。请返回上一页刷新后再试。"
    code == "invitation_not_found" || lowerMessage.contains("invitation not found") ->
        "找不到这条邀约，可能已经被删除。请返回上一页刷新后再试。"
    else -> null
}
