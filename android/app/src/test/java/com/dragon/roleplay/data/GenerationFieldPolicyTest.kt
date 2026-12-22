package com.dragon.roleplay.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class GenerationFieldPolicyTest {
    @Test
    fun floatFieldsParseClampAndRejectInvalidInput() {
        assertEquals(0.96f, GenerationFieldPolicy.parseClampedFloat("0.956", GenerationFieldPolicy.TEMPERATURE_RANGE)!!, 0.0001f)
        assertEquals(2.0f, GenerationFieldPolicy.parseClampedFloat("99", GenerationFieldPolicy.TEMPERATURE_RANGE)!!, 0.0001f)
        assertEquals(0.0f, GenerationFieldPolicy.parseClampedFloat("-1", GenerationFieldPolicy.TEMPERATURE_RANGE)!!, 0.0001f)
        assertEquals(0.0f, GenerationFieldPolicy.parseClampedFloat("0", GenerationFieldPolicy.TOP_P_RANGE)!!, 0.0001f)
        assertEquals(1.0f, GenerationFieldPolicy.parseClampedFloat("1.5", GenerationFieldPolicy.TOP_P_RANGE)!!, 0.0001f)
        assertEquals(2.0f, GenerationFieldPolicy.parseClampedFloat("2", GenerationFieldPolicy.PENALTY_RANGE)!!, 0.0001f)
        assertEquals(-2.0f, GenerationFieldPolicy.parseClampedFloat("-3", GenerationFieldPolicy.PENALTY_RANGE)!!, 0.0001f)
        for (bad in listOf("", " ", "abc", "NaN", "Infinity", "-Infinity")) {
            assertNull("非法输入应恢复当前值: $bad", GenerationFieldPolicy.parseClampedFloat(bad, GenerationFieldPolicy.TEMPERATURE_RANGE))
        }
        assertEquals("0.80", GenerationFieldPolicy.formatFloat(0.8f))
    }

    @Test
    fun intFieldsParseClampAndRejectInvalidInput() {
        assertEquals(8192, GenerationFieldPolicy.parseClampedInt("99999", GenerationFieldPolicy.intRangeFor("max_tokens", 8000)))
        assertEquals(1, GenerationFieldPolicy.parseClampedInt("-5", GenerationFieldPolicy.intRangeFor("max_tokens", 8000)))
        assertEquals(4000, GenerationFieldPolicy.parseClampedInt("100", GenerationFieldPolicy.intRangeFor("prompt_budget_tokens", 8000)))
        assertEquals(65536, GenerationFieldPolicy.parseClampedInt("999999", GenerationFieldPolicy.intRangeFor("prompt_budget_tokens", 8000)))
        assertEquals(100, GenerationFieldPolicy.parseClampedInt("101", GenerationFieldPolicy.intRangeFor("prompt_history_max", 8000)))
        assertEquals(1, GenerationFieldPolicy.parseClampedInt("0", GenerationFieldPolicy.intRangeFor("prompt_history_max", 8000)))
        for (bad in listOf("", "abc", "1.5", "NaN", "999999999999999999999")) {
            assertNull("非法输入应恢复当前值: $bad", GenerationFieldPolicy.parseClampedInt(bad, GenerationFieldPolicy.intRangeFor("max_tokens", 8000)))
        }
    }

    @Test
    fun applyingPromptBudgetStillClampsMaxTokens() {
        val old = GenerationSettings(maxTokens = 9000, promptBudgetTokens = 8000, promptHistoryMax = 20)
        val updated = GenerationFieldPolicy.applyPromptBudgetUpdate(old, 65536)
        assertEquals(65536, updated.promptBudgetTokens)
        assertEquals(8192, updated.maxTokens)
        assertEquals(20, updated.promptHistoryMax)
        val lowered = GenerationFieldPolicy.applyPromptBudgetUpdate(old, 1000)
        assertEquals(4000, lowered.promptBudgetTokens)
        assertEquals(8192, lowered.maxTokens)
        assertTrue(lowered.maxTokens!! <= GenerationBudget.MAX_TOKENS_CAP)
    }
}
