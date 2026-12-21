package com.dragon.roleplay.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** C9 提醒内容按 Unicode 码点计数/截断的纯 JVM 测试。 */
class MemoryReminderTextTest {

    @Test
    fun codePointCount_countsEmojiAsOneCharacter() {
        assertEquals(0, reminderCodePointCount(""))
        assertEquals(2, reminderCodePointCount("你好"))
        assertEquals(1, reminderCodePointCount("😀"))
        assertEquals(3, reminderCodePointCount("a😀中"))
    }

    @Test
    fun takeCodePoints_doesNotSplitSurrogatePair() {
        val input = "a" + "😀".repeat(1001)
        val taken = reminderTakeCodePoints(input, 1000)
        assertEquals(1000, reminderCodePointCount(taken))
        assertEquals("a" + "😀".repeat(999), taken)
        assertEquals(1 + 999 * 2, taken.length)
    }

    @Test
    fun takeCodePoints_keepsShorterTextUnchangedAndHandlesZeroLimit() {
        assertEquals("你好😀", reminderTakeCodePoints("你好😀", 10))
        assertEquals("", reminderTakeCodePoints("你好", 0))
        assertEquals("", reminderTakeCodePoints("你好", -1))
    }

    @Test
    fun contentValid_checksTrimmedNonEmptyAndCodePointLimit() {
        assertFalse(reminderContentValid(""))
        assertFalse(reminderContentValid("   \n\t"))
        assertTrue(reminderContentValid("  你好  "))
        assertTrue(reminderContentValid("😀".repeat(1000)))
        assertFalse(reminderContentValid("😀".repeat(1001)))
    }
}
