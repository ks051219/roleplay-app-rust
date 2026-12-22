package com.dragon.roleplay.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AdultCharactersLogicTest {
    @Test
    fun phiLockedForCharacterAge_locksNullAndUnder18_only() {
        assertTrue(phiLockedForCharacterAge(null))
        assertTrue(phiLockedForCharacterAge(17))
        assertTrue(phiLockedForCharacterAge(0))
        assertFalse(phiLockedForCharacterAge(18))
        assertFalse(phiLockedForCharacterAge(25))
    }

    @Test
    fun adultNsfwSwitchChecked_isNeverCheckedWhenLocked() {
        assertFalse(adultNsfwSwitchChecked(nsfwEnabled = true, locked = true))
        assertFalse(adultNsfwSwitchChecked(nsfwEnabled = false, locked = true))
        assertTrue(adultNsfwSwitchChecked(nsfwEnabled = true, locked = false))
        assertFalse(adultNsfwSwitchChecked(nsfwEnabled = false, locked = false))
    }

    @Test
    fun phiDraftToSave_stripsOriginalMacroAndKeepsOtherText() {
        val raw = "  第一行\n第二行 {{original}}  \n"
        assertEquals("  第一行\n第二行   \n", phiDraftToSave(raw))
        assertEquals("\n规则原文\n第二行", stripOriginalMacroForDraft("{{original}}\n规则原文\n第二行"))
        assertEquals("保留 {{unknown}} 与大小写外正文", stripOriginalMacroForDraft("保留 {{unknown}} 与大小写外正文"))
        assertEquals("前文\n后文", stripOriginalMacroForDraft("前文\n{{  ORIGINAL  }}后文"))
        assertEquals("空串保存即清空 PHI", "", phiDraftToSave(""))
        assertEquals(20, phiCharCount("一二三四五六七八九十".repeat(2)))
    }

    @Test
    fun phiCharCount_usesUnicodeCodePointsLikeServerChars() {
        assertEquals(1, phiCharCount("😀"))
        assertEquals(2, phiCharCount("😀😀"))
        assertEquals(3, phiCharCount("a😀中"))
        assertEquals("组合 emoji 按 Unicode 码点计数，与 Rust chars().count 对齐", 7, phiCharCount("👨‍👩‍👧‍👦"))
    }

    @Test
    fun phiOverLimit_trueOnlyAboveMaxCharsCodePoints() {
        assertFalse(phiOverLimit("一二三", 3))
        assertTrue(phiOverLimit("一二三四", 3))
        assertTrue(phiOverLimit("😀😀", 1))
        assertFalse(phiOverLimit("😀😀", 2))
    }
}
