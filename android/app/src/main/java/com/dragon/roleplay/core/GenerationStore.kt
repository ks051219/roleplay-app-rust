package com.dragon.roleplay.core

import android.content.Context
import com.dragon.roleplay.data.GenerationBudget
import com.dragon.roleplay.data.GenerationSettings

/** 生成参数（采样、回复长度、上下文预算）只存本机，随每次聊天请求带给服务端；不存密钥。 */
class GenerationStore(context: Context) {
    private val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    private fun optFloat(key: String): Float? =
        if (prefs.contains(key)) prefs.getFloat(key, 0f) else null

    private fun optInt(key: String): Int? =
        if (prefs.contains(key)) prefs.getInt(key, 0) else null

    fun load(): GenerationSettings {
        // 旧设置低于 4000 自动按 4000，高于 65536 收敛到上限；回复长度收敛到服务端允许的 1..8192。
        val budget = GenerationBudget.normalizePromptBudget(optInt(KEY_PROMPT_BUDGET))
        return GenerationSettings(
            temperature = optFloat(KEY_TEMPERATURE),
            topP = optFloat(KEY_TOP_P),
            frequencyPenalty = optFloat(KEY_FREQUENCY_PENALTY),
            presencePenalty = optFloat(KEY_PRESENCE_PENALTY),
            maxTokens = GenerationBudget.clampMaxTokens(optInt(KEY_MAX_TOKENS), budget),
            promptBudgetTokens = budget,
            promptHistoryMax = optInt(KEY_HISTORY_MAX),
        )
    }

    fun save(settings: GenerationSettings) {
        val editor = prefs.edit().clear()
        settings.temperature?.let { editor.putFloat(KEY_TEMPERATURE, it) }
        settings.topP?.let { editor.putFloat(KEY_TOP_P, it) }
        settings.frequencyPenalty?.let { editor.putFloat(KEY_FREQUENCY_PENALTY, it) }
        settings.presencePenalty?.let { editor.putFloat(KEY_PRESENCE_PENALTY, it) }
        GenerationBudget.clampMaxTokens(settings.maxTokens, settings.promptBudgetTokens)?.let { editor.putInt(KEY_MAX_TOKENS, it) }
        GenerationBudget.normalizePromptBudget(settings.promptBudgetTokens)?.let { editor.putInt(KEY_PROMPT_BUDGET, it) }
        settings.promptHistoryMax?.let { editor.putInt(KEY_HISTORY_MAX, it) }
        editor.apply()
    }

    companion object {
        const val PREFS_NAME = "roleplay_generation"
        const val KEY_TEMPERATURE = "temperature"
        const val KEY_TOP_P = "top_p"
        const val KEY_FREQUENCY_PENALTY = "frequency_penalty"
        const val KEY_PRESENCE_PENALTY = "presence_penalty"
        const val KEY_MAX_TOKENS = "max_tokens"
        const val KEY_PROMPT_BUDGET = "prompt_budget_tokens"
        const val KEY_HISTORY_MAX = "prompt_history_max"
    }
}
