package com.dragon.roleplay.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 较早消息查看窗口（around 窗口）只读策略与定位失败文案的纯逻辑测试。
 * 覆盖普通会话/舞台共用的写入禁用、发送按钮、快捷回复、长按菜单与错误文案选择。
 */
class ChatWindowPolicyTest {

    @Test
    fun oldWindow_blocksAllWriteActions() {
        assertFalse(ChatWindowPolicy.canWrite(oldWindow = true))
        assertFalse(ChatWindowPolicy.showWriteMenu(oldWindow = true))
        assertFalse(ChatWindowPolicy.inputEnabled(oldWindow = true))
        assertFalse(ChatWindowPolicy.canUseQuickReply(oldWindow = true, busy = false))
        assertFalse(ChatWindowPolicy.canUseQuickReply(oldWindow = true, busy = true))
        assertFalse(ChatWindowPolicy.canSend(oldWindow = true, busy = false, hasText = true))
    }

    @Test
    fun latestWindow_allowsNormalSending() {
        assertTrue(ChatWindowPolicy.canWrite(oldWindow = false))
        assertTrue(ChatWindowPolicy.showWriteMenu(oldWindow = false))
        assertTrue(ChatWindowPolicy.inputEnabled(oldWindow = false))
        assertTrue(ChatWindowPolicy.canUseQuickReply(oldWindow = false, busy = false))
        assertTrue(ChatWindowPolicy.canSend(oldWindow = false, busy = false, hasText = true))
    }

    @Test
    fun sendButton_staysDisabledWhenBusyOrBlank() {
        assertFalse(ChatWindowPolicy.canSend(oldWindow = false, busy = true, hasText = true))
        assertFalse(ChatWindowPolicy.canSend(oldWindow = false, busy = false, hasText = false))
        assertFalse(ChatWindowPolicy.canUseQuickReply(oldWindow = false, busy = true))
    }

    @Test
    fun regenerating_blocksSendQuickReplyAndClearChat() {
        assertFalse(ChatWindowPolicy.canSend(oldWindow = false, busy = false, hasText = true, isRegenerating = true))
        assertFalse(ChatWindowPolicy.canUseQuickReply(oldWindow = false, busy = false, isRegenerating = true))
        assertFalse(ChatWindowPolicy.canClearChat(busy = false, isRegenerating = true))
        assertTrue(ChatWindowPolicy.canSend(oldWindow = false, busy = false, hasText = true, isRegenerating = false))
        assertTrue(ChatWindowPolicy.canUseQuickReply(oldWindow = false, busy = false, isRegenerating = false))
        assertTrue(ChatWindowPolicy.canClearChat(busy = false, isRegenerating = false))
        assertFalse(ChatWindowPolicy.canClearChat(busy = true, isRegenerating = false))
    }

    @Test
    fun resumeAutoReconnect_onlyForDisconnected_notForStickyValidationError() {
        assertTrue(ChatWindowPolicy.autoReconnectOnResume(disconnected = true))
        assertFalse("校验类常驻错误条 disconnected=false，不自动重连", ChatWindowPolicy.autoReconnectOnResume(disconnected = false))
    }

    @Test
    fun oldWindowHint_pointsUserToViewLatest() {
        assertTrue(ChatWindowPolicy.OLD_WINDOW_HINT.contains("只读"))
        assertTrue(ChatWindowPolicy.OLD_WINDOW_HINT.contains("查看最新"))
    }

    @Test
    fun stageEnded_blocksAllWriteActions() {
        assertTrue(ChatWindowPolicy.isReadOnly(oldWindow = false, stageEnded = true))
        assertFalse(ChatWindowPolicy.canWrite(oldWindow = false, stageEnded = true))
        assertFalse(ChatWindowPolicy.showWriteMenu(oldWindow = false, stageEnded = true))
        assertFalse(ChatWindowPolicy.inputEnabled(oldWindow = false, stageEnded = true))
        assertFalse(ChatWindowPolicy.canUseQuickReply(oldWindow = false, busy = false, stageEnded = true))
        assertFalse(ChatWindowPolicy.canUseQuickReply(oldWindow = false, busy = true, stageEnded = true))
        assertFalse(ChatWindowPolicy.canSend(oldWindow = false, busy = false, hasText = true, stageEnded = true))
    }

    @Test
    fun stageEnded_hintTakesPriorityOverOldWindowHint() {
        assertTrue(ChatWindowPolicy.STAGE_ENDED_HINT.contains("小剧场已结束"))
        assertTrue(ChatWindowPolicy.STAGE_ENDED_HINT.contains("仅可查看"))
        assertEquals(ChatWindowPolicy.STAGE_ENDED_HINT,
            ChatWindowPolicy.readOnlyHint(oldWindow = false, stageEnded = true))
        assertEquals(ChatWindowPolicy.STAGE_ENDED_HINT,
            ChatWindowPolicy.readOnlyHint(oldWindow = true, stageEnded = true))
        assertEquals(ChatWindowPolicy.OLD_WINDOW_HINT,
            ChatWindowPolicy.readOnlyHint(oldWindow = true, stageEnded = false))
    }

    @Test
    fun stageEndedFalse_keepsLegacySingleArgCallBehavior() {
        assertTrue(ChatWindowPolicy.canWrite(oldWindow = false))
        assertTrue(ChatWindowPolicy.showWriteMenu(oldWindow = false))
        assertTrue(ChatWindowPolicy.inputEnabled(oldWindow = false))
        assertTrue(ChatWindowPolicy.canUseQuickReply(oldWindow = false, busy = false))
        assertTrue(ChatWindowPolicy.canSend(oldWindow = false, busy = false, hasText = true))
        assertFalse(ChatWindowPolicy.canWrite(oldWindow = true))
        assertFalse(ChatWindowPolicy.isReadOnly(oldWindow = false))
    }

    @Test
    fun locateFailureHint_onlyNotFoundCodesSayNotFound() {
        val missingMessage = ChatWindowPolicy.locateFailureHint("message_not_found", "gone")
        assertTrue(missingMessage.startsWith("找不到"))
        val missingChat = ChatWindowPolicy.locateFailureHint("chat_not_found", "gone")
        assertTrue(missingChat.startsWith("找不到"))
    }

    @Test
    fun locateFailureHint_otherErrorsReportLoadFailureNotDeletion() {
        val network = ChatWindowPolicy.locateFailureHint("network_error", "连接超时")
        assertEquals("加载历史记录失败：服务器迟迟没有回应，请稍后再试。", network)
        assertFalse(network.contains("找不到"))
        assertFalse(network.contains("删除"))

        val server = ChatWindowPolicy.locateFailureHint("http_500", "internal error")
        assertEquals("加载历史记录失败：应用内部出错了，请重试；如果一直出现，请到「设置 → 诊断日志」导出日志给开发者。", server)
        assertFalse(server.contains("找不到"))
    }
}
