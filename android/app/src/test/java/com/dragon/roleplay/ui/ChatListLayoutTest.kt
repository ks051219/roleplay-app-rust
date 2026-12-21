package com.dragon.roleplay.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** B1/B3：倒排聊天列表索引与底部判定的纯 JVM 测试。 */
class ChatListLayoutTest {

    @Test
    fun messageIndex_reversesOrder_andAccountsForStreamingSlot() {
        // visible = [旧, 中, 新]（时间升序）
        assertEquals(2, ChatListLayout.messageIndex(visibleCount = 3, chronologicalIndex = 0, streaming = false))
        assertEquals(1, ChatListLayout.messageIndex(visibleCount = 3, chronologicalIndex = 1, streaming = false))
        assertEquals(0, ChatListLayout.messageIndex(visibleCount = 3, chronologicalIndex = 2, streaming = false))

        assertEquals(3, ChatListLayout.messageIndex(visibleCount = 3, chronologicalIndex = 0, streaming = true))
        assertEquals(2, ChatListLayout.messageIndex(visibleCount = 3, chronologicalIndex = 1, streaming = true))
        assertEquals(1, ChatListLayout.messageIndex(visibleCount = 3, chronologicalIndex = 2, streaming = true))
    }

    @Test
    fun isAtBottom_matchesReverseLayoutSemantics() {
        assertTrue(ChatListLayout.isAtBottom(totalItemsCount = 0, firstVisibleItemIndex = 0, firstVisibleScrollOffset = 0))
        assertTrue(ChatListLayout.isAtBottom(totalItemsCount = 5, firstVisibleItemIndex = 0, firstVisibleScrollOffset = 0))
        assertFalse(ChatListLayout.isAtBottom(totalItemsCount = 5, firstVisibleItemIndex = 0, firstVisibleScrollOffset = 12))
        assertFalse(ChatListLayout.isAtBottom(totalItemsCount = 5, firstVisibleItemIndex = 2, firstVisibleScrollOffset = 0))
    }
}
