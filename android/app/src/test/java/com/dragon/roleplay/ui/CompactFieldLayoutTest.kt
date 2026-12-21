package com.dragon.roleplay.ui

import org.junit.Assert.assertEquals
import org.junit.Test

/** 统一紧凑表单输入框高度计算的纯 JVM 测试。 */
class CompactFieldLayoutTest {

    @Test
    fun singleLine_is44dp_withOrWithoutLabel() {
        assertEquals(44f, CompactFieldLayout.minHeightDp(true, 1, 20f, false), 0.001f)
        assertEquals(44f, CompactFieldLayout.minHeightDp(true, 1, 20f, true), 0.001f)
        assertEquals(44f, CompactFieldLayout.minHeightDp(false, 1, 20f, false), 0.001f)
        assertEquals(44f, CompactFieldLayout.minHeightDp(false, 1, 20f, true), 0.001f)
    }

    @Test
    fun multiLine_growsProportionallyWithMinLines() {
        assertEquals(56f, CompactFieldLayout.minHeightDp(false, 2, 20f, false), 0.001f)
        assertEquals(76f, CompactFieldLayout.minHeightDp(false, 3, 20f, false), 0.001f)
        assertEquals(96f, CompactFieldLayout.minHeightDp(false, 4, 20f, false), 0.001f)
        assertEquals(116f, CompactFieldLayout.minHeightDp(false, 5, 20f, false), 0.001f)
        assertEquals(136f, CompactFieldLayout.minHeightDp(false, 6, 20f, false), 0.001f)
    }

    @Test
    fun embeddedLabel_addsCompactLabelLine() {
        assertEquals(72f, CompactFieldLayout.minHeightDp(false, 2, 20f, true), 0.001f)
        assertEquals(92f, CompactFieldLayout.minHeightDp(false, 3, 20f, true), 0.001f)
        assertEquals(112f, CompactFieldLayout.minHeightDp(false, 4, 20f, true), 0.001f)
    }

    @Test
    fun invalidMinLines_fallsBackToOneLine() {
        assertEquals(44f, CompactFieldLayout.minHeightDp(false, 0, 20f, false), 0.001f)
        assertEquals(44f, CompactFieldLayout.minHeightDp(false, -2, 20f, false), 0.001f)
    }

    @Test
    fun verticalPadding_matchesCompactRules() {
        assertEquals(4f, CompactFieldLayout.verticalPaddingDp(true, 1, false), 0.001f)
        assertEquals(4f, CompactFieldLayout.verticalPaddingDp(true, 3, true), 0.001f)
        assertEquals(4f, CompactFieldLayout.verticalPaddingDp(false, 1, true), 0.001f)
        assertEquals(12f, CompactFieldLayout.verticalPaddingDp(false, 1, false), 0.001f)
        assertEquals(8f, CompactFieldLayout.verticalPaddingDp(false, 2, false), 0.001f)
        assertEquals(8f, CompactFieldLayout.verticalPaddingDp(false, 3, true), 0.001f)
    }
}
