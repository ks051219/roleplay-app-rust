package com.dragon.roleplay.ui

/** 聊天空消息终态的处理计划（纯数据，便于 JVM 单测）。 */
internal data class ChatStreamErrorPlan(
    val displayMessage: String,
    val outOfCharacter: Boolean,
    val validationFailure: Boolean,
    val showToast: Boolean,
    val showErrorBar: Boolean,
    val markDisconnected: Boolean,
    val refreshHistory: Boolean,
    val clearBusy: Boolean,
    val clearPartial: Boolean,
    val clearLocalPlaceholder: Boolean,
)

/**
 * 聊天错误提示与重新生成策略（纯 Kotlin，不依赖 Android/Compose）。
 * 规则：
 * - 服务端 message 优先；仅 message 为空时用 code 兜底。
 * - 出戏响应是内容终态，不是网络断开：只提示一次（toast），不置 disconnected，仍刷新历史展示原文。
 * - 422/已知校验码错误只保留常驻错误条（不重复 toast），且不自动重连，中文原因保持可见。
 * - 其他流错误沿用断线处理：错误条 + toast + 自动 reconnect。
 */
internal object ChatFailurePolicy {
    const val OUT_OF_CHARACTER_CODE = "out_of_character"
    const val OUT_OF_CHARACTER_FALLBACK = "回复偏离角色，可长按重新生成"
    const val ADULT_CONTENT_BLOCKED_CODE = "adult_content_blocked"
    const val ADULT_CONTENT_DISABLED_CODE = "adult_content_disabled"
    const val RESPONSE_TRUNCATED_CODE = "response_truncated"
    const val ADULT_CONTENT_BLOCKED_FALLBACK = "当前仅支持非深度内容，本次回复未采用，请调整话题后重试"
    const val ADULT_CONTENT_DISABLED_FALLBACK = "当前仅支持非深度内容，深度内容已关闭，请调整消息后重试"
    const val RESPONSE_TRUNCATED_FALLBACK = "回复达到长度上限，内容未写完，请重新生成或调大最大回复长度"
    private val VALIDATION_CODES = setOf(
        "validation_error",
        "generation_budget_invalid",
        "message_too_long",
        "prompt_budget_exceeded",
    )

    /** 服务端中文原因优先；无 message 时才回落到 code。 */
    fun errorMessage(code: String, message: String?): String {
        val text = message?.trim().orEmpty()
        if (text.isNotEmpty()) return text
        val cleanedCode = code.trim()
        // 深度内容错误：服务端 message 缺省时给固定中文兜底，SSE 与 409 JSON（群聊/重新生成/动作失败）路径共用。
        return when (cleanedCode) {
            ADULT_CONTENT_BLOCKED_CODE -> ADULT_CONTENT_BLOCKED_FALLBACK
            ADULT_CONTENT_DISABLED_CODE -> ADULT_CONTENT_DISABLED_FALLBACK
            RESPONSE_TRUNCATED_CODE -> RESPONSE_TRUNCATED_FALLBACK
            "" -> "请求失败"
            else -> "请求失败：$cleanedCode"
        }
    }

    /** 出戏提示优先使用服务端返回的 message，缺省回落固定中文文案。 */
    fun outOfCharacterMessage(message: String?): String {
        val text = message?.trim().orEmpty()
        return text.ifEmpty { OUT_OF_CHARACTER_FALLBACK }
    }

    /**
     * 422 或已知校验码视为校验失败。
     * prompt_budget_exceeded 由服务端预算不足返回 500，同样按校验类处理，避免误判为断线并自动重连。
     */
    fun isValidationFailure(code: String, status: Int? = null): Boolean =
        status == 422 || code.trim() in VALIDATION_CODES

    /** 主对话 SSE Error 事件的统一处理计划。 */
    fun planStreamError(code: String, message: String?): ChatStreamErrorPlan {
        val cleanedCode = code.trim()
        return when {
            cleanedCode == OUT_OF_CHARACTER_CODE -> ChatStreamErrorPlan(
                displayMessage = outOfCharacterMessage(message),
                outOfCharacter = true,
                validationFailure = false,
                showToast = true,
                showErrorBar = false,
                markDisconnected = false,
                refreshHistory = true,
                clearBusy = true,
                clearPartial = true,
                clearLocalPlaceholder = true,
            )
            cleanedCode == ADULT_CONTENT_BLOCKED_CODE || cleanedCode == ADULT_CONTENT_DISABLED_CODE || cleanedCode == RESPONSE_TRUNCATED_CODE -> ChatStreamErrorPlan(
                displayMessage = errorMessage(cleanedCode, message),
                outOfCharacter = false,
                validationFailure = false,
                showToast = true,
                showErrorBar = false,
                markDisconnected = false,
                refreshHistory = true,
                clearBusy = true,
                clearPartial = true,
                clearLocalPlaceholder = true,
            )
            isValidationFailure(cleanedCode) -> ChatStreamErrorPlan(
                displayMessage = errorMessage(cleanedCode, message),
                outOfCharacter = false,
                validationFailure = true,
                showToast = false,
                showErrorBar = true,
                markDisconnected = false,
                refreshHistory = false,
                clearBusy = true,
                clearPartial = true,
                clearLocalPlaceholder = true,
            )
            else -> ChatStreamErrorPlan(
                displayMessage = errorMessage(cleanedCode, message),
                outOfCharacter = false,
                validationFailure = false,
                showToast = true,
                showErrorBar = true,
                markDisconnected = true,
                refreshHistory = true,
                clearBusy = true,
                clearPartial = true,
                clearLocalPlaceholder = true,
            )
        }
    }

    /** 校验类错误条需要跨 reconnect 保留；其他错误可由 reconnect 成功清除。 */
    fun preserveErrorBarOnReconnect(plan: ChatStreamErrorPlan): Boolean =
        plan.validationFailure && plan.showErrorBar

    /** 重新生成期间禁用重复发起（发送生成中或已有重新生成请求时跳过）。 */
    fun canStartRegenerate(isBusy: Boolean, isRegenerating: Boolean): Boolean =
        !isBusy && !isRegenerating

    /**
     * 重新生成入口门禁（保持原拦截优先级）：
     * 只读窗口/已结束舞台 → 非 assistant 消息 → 正在重新生成 → 正在发送。
     * 返回 START 时，调用方必须先 cancelLocate()，否则在途 locate 成功切到只读窗口后，
     * regenerate 成功触发的 reconnect 会被只读检查跳过，新版本不会刷新显示。
     */
    fun regenerateGate(
        canWrite: Boolean,
        isAssistant: Boolean,
        isBusy: Boolean,
        isRegenerating: Boolean,
    ): RegenerateGate = when {
        !canWrite -> RegenerateGate.READ_ONLY
        !isAssistant -> RegenerateGate.IGNORE
        isRegenerating -> RegenerateGate.REGENERATING
        isBusy -> RegenerateGate.BUSY
        else -> RegenerateGate.START
    }

    /** 重新生成成功时的出戏提示：仅服务端标记 out_of_character 才提示，并优先用响应 message。 */
    fun regenerateSuccessToast(outOfCharacter: Boolean, message: String?): String? =
        if (outOfCharacter) outOfCharacterMessage(message) else null
}

/** 重新生成入口门禁结果。 */
internal enum class RegenerateGate {
    /** 可以开始：调用方必须先 cancelLocate() 作废在途窗口请求，再置重新生成状态。 */
    START,
    READ_ONLY,
    IGNORE,
    BUSY,
    REGENERATING,
}
