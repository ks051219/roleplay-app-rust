package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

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
    const val OUT_OF_CHARACTER_FALLBACK = "这条回复不太像她会说的话，可以长按重新生成。"
    const val ADULT_CONTENT_BLOCKED_CODE = "adult_content_blocked"
    const val ADULT_CONTENT_DISABLED_CODE = "adult_content_disabled"
    const val RESPONSE_TRUNCATED_CODE = "response_truncated"
    const val ADULT_CONTENT_BLOCKED_FALLBACK = "当前只能写普通内容，这次回复没有采用。请换个话题再试。"
    const val ADULT_CONTENT_DISABLED_FALLBACK = "当前只能写普通内容，这次回复没有采用。请换个话题再试。"
    const val RESPONSE_TRUNCATED_FALLBACK = "回复写到最大字数了，没写完。请重新生成，或到「设置 → 回复设置」把“单次回复最多多少字”调大。"
    private val VALIDATION_CODES = setOf(
        "validation_error",
        "generation_budget_invalid",
        "message_too_long",
        "prompt_budget_exceeded",
    )

    /** 统一走用户可读错误映射；深度内容/出戏仍保留服务端中文原因优先的既有规则。 */
    fun errorMessage(code: String, message: String?): String {
        val cleanedCode = code.trim()
        val text = message?.trim().orEmpty()
        return when (cleanedCode) {
            ADULT_CONTENT_BLOCKED_CODE, ADULT_CONTENT_DISABLED_CODE -> {
                if (text.isEmpty() || text.contains("非深度内容") || text.contains("深度内容已关闭")) {
                    ADULT_CONTENT_BLOCKED_FALLBACK
                } else {
                    text
                }
            }
            OUT_OF_CHARACTER_CODE -> outOfCharacterMessage(message)
            else -> userErrorText(cleanedCode, message)
        }
    }

    /** 出戏提示优先使用服务端返回的 message，缺省回落固定中文文案。 */
    fun outOfCharacterMessage(message: String?): String {
        val text = message?.trim().orEmpty()
        return if (text.isEmpty() || text.contains("回复偏离角色")) OUT_OF_CHARACTER_FALLBACK else text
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
