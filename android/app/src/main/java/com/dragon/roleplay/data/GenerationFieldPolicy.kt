package com.dragon.roleplay.data

import java.util.Locale
import kotlin.math.round

/** 回复生成 7 项的输入解析、范围校验、clamp 与格式化纯逻辑。 */
object GenerationFieldPolicy {
    val TEMPERATURE_RANGE = 0f..2f
    val TOP_P_RANGE = 0f..1f
    val PENALTY_RANGE = -2f..2f
    val HISTORY_RANGE = 1..100

    fun floatRangeFor(field: String): ClosedFloatingPointRange<Float> = when (field) {
        "temperature" -> TEMPERATURE_RANGE
        "top_p" -> TOP_P_RANGE
        "frequency_penalty", "presence_penalty" -> PENALTY_RANGE
        else -> 0f..1f
    }

    fun intRangeFor(field: String, promptBudget: Int?): IntRange = when (field) {
        "max_tokens" -> GenerationBudget.MIN_TOKENS..GenerationBudget.maxTokensCeiling(promptBudget)
        "prompt_budget_tokens" -> GenerationBudget.PROMPT_BUDGET_MIN..GenerationBudget.PROMPT_BUDGET_MAX
        "prompt_history_max" -> HISTORY_RANGE
        else -> 1..1
    }

    fun formatFloat(value: Float): String = String.format(Locale.US, "%.2f", value)

    fun round2(value: Float): Float = round(value * 100f) / 100f

    /** 解析并 clamp 浮点输入；非法/NaN/Infinity 返回 null（调用方恢复当前值），合法结果保留两位小数。 */
    fun parseClampedFloat(raw: String, range: ClosedFloatingPointRange<Float>): Float? {
        val v = raw.trim().toFloatOrNull() ?: return null
        if (!v.isFinite()) return null
        return round2(v.coerceIn(range.start, range.endInclusive))
    }

    /** 解析并 clamp 整数输入；非整数/非法返回 null（调用方恢复当前值）。 */
    fun parseClampedInt(raw: String, range: IntRange): Int? {
        val v = raw.trim().toIntOrNull() ?: return null
        return v.coerceIn(range.first, range.last)
    }

    /** 修改上下文预算时同步按 GenerationBudget 规则 clamp 最大回复长度。 */
    fun applyPromptBudgetUpdate(gen: GenerationSettings, newPromptBudget: Int): GenerationSettings {
        val budget = newPromptBudget.coerceIn(GenerationBudget.PROMPT_BUDGET_MIN, GenerationBudget.PROMPT_BUDGET_MAX)
        return gen.copy(
            promptBudgetTokens = budget,
            maxTokens = GenerationBudget.clampMaxTokens(gen.maxTokens, budget),
        )
    }
}
