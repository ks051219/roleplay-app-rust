package com.dragon.roleplay.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class OpeningPickerPolicyTest {
    @Test
    fun customOpeningSubmissionTrimsAndRejectsBlank() {
        assertEquals("自定义开场", openingCustomSubmission("  自定义开场  \n"))
        assertNull(openingCustomSubmission(""))
        assertNull(openingCustomSubmission("   \n\t "))
    }

    @Test
    fun customOpeningSubmissionRejectsOverLimitAndSupportsUnicodeCount() {
        assertEquals(200_000, OPENING_CUSTOM_MAX_CHARS)
        val exact = "字".repeat(200_000)
        assertEquals(exact, openingCustomSubmission("  $exact  "))
        assertNull(openingCustomSubmission(" $exact" + "字 "))
        assertEquals("abcde", openingCustomSubmission("  abcde  ", maxChars = 5))
        assertNull(openingCustomSubmission("abcdef", maxChars = 5))
        assertEquals(2, openingCustomCharCount("😀😀"))
        assertEquals("😀😀", openingCustomSubmission("😀😀", maxChars = 2))
        assertNull(openingCustomSubmission("😀😀😀", maxChars = 2))
    }

    @Test
    fun pickerIntroHasDistinctEmptyStateAndCountState() {
        assertEquals("「林夏」还没有小剧场开场白，可以自己写一段，或让 AI 写一段。", openingPickerIntro("林夏", 0))
        assertEquals("「林夏」有 2 段小剧场开场白，可以选一段直接开场，或让 AI 写一段。", openingPickerIntro("林夏", 2))
    }
}
