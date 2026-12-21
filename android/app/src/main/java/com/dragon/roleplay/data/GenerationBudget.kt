package com.dragon.roleplay.data

/**
 * 生成参数的预算约束（纯函数，便于 JVM 单测）。
 * 服务端校验：max_tokens 允许 1..8192；prompt_budget_tokens 低于 4000 自动按 4000（旧设置迁移），上限 65536。
 * 未设置上下文预算时跟随服务端默认 8000；界面显示默认值也使用 8000（保持 null，不强行发送）。
 * 最大回复长度与上下文预算解耦：提示词放不下时由服务端自动缩短本轮回复长度（最低 256）。
 */
object GenerationBudget {
    const val MAX_TOKENS_CAP = 8192
    const val MIN_TOKENS = 1
    const val PROMPT_BUDGET_MIN = 4000
    const val PROMPT_BUDGET_MAX = 65536
    const val DEFAULT_PROMPT_BUDGET_UI = 8000

    /** 回复长度允许的最大值：固定为服务端上限 8192，由服务端在提示词过长时自动缩短本轮长度。 */
    @Suppress("UNUSED_PARAMETER")
    fun maxTokensCeiling(promptBudget: Int?): Int = MAX_TOKENS_CAP

    /** 把已设置的回复长度收敛到 1..8192；未设置（跟随服务端默认）时保持 null。 */
    @Suppress("UNUSED_PARAMETER")
    fun clampMaxTokens(maxTokens: Int?, promptBudget: Int?): Int? =
        maxTokens?.coerceIn(MIN_TOKENS, MAX_TOKENS_CAP)

    /** 上下文预算收敛到 4000..65536；旧设置低于 4000 自动按 4000，未设置保持 null。 */
    fun normalizePromptBudget(promptBudget: Int?): Int? =
        promptBudget?.coerceIn(PROMPT_BUDGET_MIN, PROMPT_BUDGET_MAX)
}
