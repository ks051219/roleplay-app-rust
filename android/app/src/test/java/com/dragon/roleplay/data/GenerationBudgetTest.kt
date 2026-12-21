package com.dragon.roleplay.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/**
 * 生成参数预算约束的纯 JVM 测试。
 * 对应服务端校验：max_tokens 允许 1..8192；prompt_budget_tokens 低于 4000 按 4000，上限 65536。
 * 提示词放不下时服务端自动缩短本轮回复长度（最低 256）。
 */
class GenerationBudgetTest {

    @Test
    fun ceiling_isIndependentOfPromptBudget() {
        assertEquals(8192, GenerationBudget.maxTokensCeiling(3000))
        assertEquals(8192, GenerationBudget.maxTokensCeiling(GenerationBudget.DEFAULT_PROMPT_BUDGET_UI))
        assertEquals(8192, GenerationBudget.maxTokensCeiling(8192))
        assertEquals(8192, GenerationBudget.maxTokensCeiling(65536))
    }

    @Test
    fun defaultPromptBudgetUiMatchesServerDefault() {
        assertEquals(8000, GenerationBudget.DEFAULT_PROMPT_BUDGET_UI)
    }

    @Test
    fun ceiling_fallsBackToCapWhenBudgetUnset() {
        assertEquals(8192, GenerationBudget.maxTokensCeiling(null))
    }

    @Test
    fun clamp_keepsMaxTokensWithinServerRange() {
        assertEquals(1, GenerationBudget.clampMaxTokens(0, 4000))
        assertEquals(1, GenerationBudget.clampMaxTokens(-5, 4000))
        assertEquals(8192, GenerationBudget.clampMaxTokens(9000, 4000))
        assertEquals(800, GenerationBudget.clampMaxTokens(800, 4000))
        assertNull(GenerationBudget.clampMaxTokens(null, 4000))
    }

    @Test
    fun normalizePromptBudget_liftsOldValuesAndClampsUpperBound() {
        assertNull(GenerationBudget.normalizePromptBudget(null))
        assertEquals(4000, GenerationBudget.normalizePromptBudget(2000))
        assertEquals(4000, GenerationBudget.normalizePromptBudget(3999))
        assertEquals(4000, GenerationBudget.normalizePromptBudget(4000))
        assertEquals(6000, GenerationBudget.normalizePromptBudget(6000))
        assertEquals(65536, GenerationBudget.normalizePromptBudget(65536))
        assertEquals(65536, GenerationBudget.normalizePromptBudget(70000))
    }
}
