package com.dragon.roleplay.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 消息搜索结果分流与路由拼装的纯逻辑测试。
 * 覆盖本地聊天搜索（当前页定位）与全局搜索（跨会话跳转）两条路径共用的决策函数。
 */
class SearchNavigationTest {

    @Test
    fun theaterMessage_opensStageChatWithTargetMessage() {
        val target = messageOpenTarget("c1", "m1", "st_1", "theater")
        assertEquals(MessageOpenTarget.Open("stage-chat/c1/st_1?msg=m1"), target)
    }

    @Test
    fun normalOldChatMessage_carriesChatIdForAroundLookup() {
        val target = messageOpenTarget("c1", "m1", "ch_old", "normal")
        assertEquals(MessageOpenTarget.Open("chat/c1?msg=m1&chat=ch_old"), target)
    }

    @Test
    fun messageInCurrentChat_locatesInPlace() {
        assertEquals(
            MessageOpenTarget.LocateCurrent,
            messageOpenTarget("c1", "m1", "ch1", "normal", currentChatId = "ch1"),
        )
        assertEquals(
            MessageOpenTarget.LocateCurrent,
            messageOpenTarget("c1", "m1", "st1", "theater", currentChatId = "st1"),
        )
    }

    @Test
    fun messageInAnotherTheaterStage_opensThatStageInsteadOfCurrent() {
        val target = messageOpenTarget("c1", "m1", "st1", "theater", currentChatId = "st2")
        assertEquals(MessageOpenTarget.Open("stage-chat/c1/st1?msg=m1"), target)
    }

    @Test
    fun messageWithoutChatKind_fallsBackToNormalChatRoute() {
        val target = messageOpenTarget("c1", "m1", "ch_old", null, currentChatId = "ch_new")
        assertEquals(MessageOpenTarget.Open("chat/c1?msg=m1&chat=ch_old"), target)
    }

    @Test
    fun messageWithoutChatId_opensPlainChatRoute() {
        assertEquals(
            MessageOpenTarget.Open("chat/c1?msg=m1"),
            messageOpenTarget("c1", "m1", null, null, currentChatId = "ch1"),
        )
        assertEquals(
            MessageOpenTarget.Open("chat/c1?msg=m1"),
            messageOpenTarget("c1", "m1", "", "", currentChatId = "ch1"),
        )
    }

    @Test
    fun missingCharacterOrMessage_returnsNull() {
        assertNull(messageOpenTarget(null, "m1", "ch1", "normal"))
        assertNull(messageOpenTarget("", "m1", "ch1", "normal"))
        assertNull(messageOpenTarget("c1", null, "ch1", "normal"))
        assertNull(messageOpenTarget("c1", " ", "ch1", "normal"))
    }

    @Test
    fun routeEncoding_keepsMessageAndChatAsEncodedQueryParams() {
        val target = messageOpenTarget("c1", "m 1", "ch old", "normal") as MessageOpenTarget.Open
        assertTrue(target.route.startsWith("chat/c1?"))
        assertTrue(target.route.contains("msg=m%201"))
        assertTrue(target.route.contains("chat=ch%20old"))
        assertEquals("stage-chat/c1/st_1?msg=m%201", Routes.stageChat("c1", "st_1", "m 1"))
        assertEquals("chat/c1", Routes.chat("c1"))
    }
}
