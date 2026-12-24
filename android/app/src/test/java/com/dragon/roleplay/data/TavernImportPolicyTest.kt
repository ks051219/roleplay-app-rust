package com.dragon.roleplay.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class TavernImportPolicyTest {
    @Test
    fun externalMissingAlwaysFallsBackToCardOnly() {
        assertEquals(TavernImportPolicy.MODE_CARD, TavernImportPolicy.effectiveWorldMode("card", false))
        assertEquals(TavernImportPolicy.MODE_CARD, TavernImportPolicy.effectiveWorldMode("external", false))
        assertEquals(TavernImportPolicy.MODE_CARD, TavernImportPolicy.effectiveWorldMode("merge", false))
        assertEquals(TavernImportPolicy.MODE_EXTERNAL, TavernImportPolicy.effectiveWorldMode("external", true))
        assertEquals(TavernImportPolicy.MODE_MERGE, TavernImportPolicy.effectiveWorldMode("merge", true))
        assertEquals(TavernImportPolicy.MODE_CARD, TavernImportPolicy.effectiveWorldMode("bad", true))
    }

    @Test
    fun worldbookSummaryFollowsEffectiveMode() {
        assertEquals(TavernImportPolicy.WorldbookSummary(2, 1), TavernImportPolicy.worldbookSummary("card", 2, 1, 3, 2, true))
        assertEquals(TavernImportPolicy.WorldbookSummary(3, 2), TavernImportPolicy.worldbookSummary("external", 2, 1, 3, 2, true))
        assertEquals(TavernImportPolicy.WorldbookSummary(5, 3), TavernImportPolicy.worldbookSummary("merge", 2, 1, 3, 2, true))
        assertEquals(TavernImportPolicy.WorldbookSummary(2, 1), TavernImportPolicy.worldbookSummary("merge", 2, 1, 3, 2, false))
    }

    @Test
    fun cardAvatarOptionOnlyVisibleForPngCard() {
        assertTrue(TavernImportPolicy.showCardAvatarOption(true))
        assertFalse(TavernImportPolicy.showCardAvatarOption(false))
    }

    @Test
    fun depthPromptRoleNormalizesToThreeWorldbookRoles() {
        assertEquals("system", TavernImportPolicy.normalizeDepthRole(""))
        assertEquals("system", TavernImportPolicy.normalizeDepthRole("unknown"))
        assertEquals("user", TavernImportPolicy.normalizeDepthRole("USER"))
        assertEquals("assistant", TavernImportPolicy.normalizeDepthRole("Assistant"))
    }

    @Test
    fun modeLabelsAreTheThreeAgreedChoices() {
        assertEquals(listOf("只用卡内", "只用外部", "两者合并"), TavernImportPolicy.modes.map { it.second })
        assertEquals("只用卡内", TavernImportPolicy.worldModeLabel("card"))
        assertEquals("只用外部", TavernImportPolicy.worldModeLabel("external"))
        assertEquals("两者合并", TavernImportPolicy.worldModeLabel("merge"))
    }
}
