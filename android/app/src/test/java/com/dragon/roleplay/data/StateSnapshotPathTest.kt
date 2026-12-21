package com.dragon.roleplay.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 状态快照请求路径与归属判定的纯 JVM 测试（不依赖 org.json / Android）：
 * - Api.getState 的 query 只带非空的 session_id / chat_id，且做 URL 编码；
 * - 舞台固定传 sessionId；普通聊天传当前查看的 chatId，未知/空白省略让后端回退 active；
 * - 普通聊天响应归属校验，防止 active 或旧窗口快照覆盖当前查看目标。
 */
class StateSnapshotPathTest {

    @Test
    fun path_withoutParams_pointsToStateSnapshot() {
        assertEquals(
            "/api/characters/c1/state-snapshot",
            StateSnapshotPath.build("c1"),
        )
    }

    @Test
    fun path_omitsBlankParamsAndEncodesNonBlankOnes() {
        assertEquals(
            "/api/characters/c1/state-snapshot",
            StateSnapshotPath.build("c1", "  ", ""),
        )
        assertEquals(
            "/api/characters/c1/state-snapshot?session_id=stage-1",
            StateSnapshotPath.build("c1", "stage-1", null),
        )
        assertEquals(
            "/api/characters/c1/state-snapshot?chat_id=old%2Fchat+1",
            StateSnapshotPath.build("c1", null, "old/chat 1"),
        )
        assertEquals(
            "/api/characters/c1/state-snapshot?session_id=stage+1&chat_id=chat%26id%3D2",
            StateSnapshotPath.build("c1", "stage 1", "chat&id=2"),
        )
    }

    @Test
    fun rules_stageAlwaysUsesSessionAndDropsChatId() {
        val p = StateSnapshotRules.params(sessionId = "stage-1", currentChatId = "old-chat")
        assertEquals("stage-1", p.sessionId)
        assertNull(p.chatId)
    }

    @Test
    fun rules_normalUsesCurrentChatOrOmitsWhenUnknownOrBlank() {
        assertEquals(StateSnapshotParams(null, "old-chat"), StateSnapshotRules.params(null, "old-chat"))
        assertEquals(StateSnapshotParams(null, "old-chat"), StateSnapshotRules.params(null, " old-chat "))
        assertEquals(StateSnapshotParams(null, null), StateSnapshotRules.params(null, null))
        assertEquals(StateSnapshotParams(null, null), StateSnapshotRules.params(null, "   "))
    }

    @Test
    fun acceptsNormal_onlyAcceptsSnapshotForCurrentTarget() {
        // 同一目标且响应 chat_id 一致：接受
        assertTrue(StateSnapshotRules.acceptsNormal("X", "X", true, "X"))
        // 请求 X 却返回 active 或其他 chat：拒绝
        assertFalse(StateSnapshotRules.acceptsNormal("X", "X", true, "A"))
        // 响应明确没有聊天（显式 null）：拒绝
        assertFalse(StateSnapshotRules.acceptsNormal("X", "X", true, null))
        // 响应到达时已切换到别的窗口：拒绝
        assertFalse(StateSnapshotRules.acceptsNormal("X", "A", true, "X"))
        // 初始未知目标（省略 chat_id 回退 active）：接受后端解析结果
        assertTrue(StateSnapshotRules.acceptsNormal(null, null, true, "A"))
        assertTrue(StateSnapshotRules.acceptsNormal(null, null, true, null))
        // 兼容不带 chat_id 字段的响应：按请求目标接受
        assertTrue(StateSnapshotRules.acceptsNormal("X", "X", false, null))
    }

    @Test
    fun acceptsServerState_rejectsOldWindowForNormalChat() {
        // 旧消息窗口只读：即使是目标匹配、目标未知或响应缺字段，SSE 快照也不能覆盖
        assertFalse(StateSnapshotRules.acceptsServerState(true, null, "X", true, "X"))
        assertFalse(StateSnapshotRules.acceptsServerState(true, null, null, true, "A"))
        assertFalse(StateSnapshotRules.acceptsServerState(true, null, "X", false, null))
    }

    @Test
    fun acceptsServerState_rejectsMismatchedNormalTarget() {
        // 当前目标是 X，却收到 active A 或明确没有聊天的快照：拒绝
        assertFalse(StateSnapshotRules.acceptsServerState(false, null, "X", true, "A"))
        assertFalse(StateSnapshotRules.acceptsServerState(false, null, "X", true, null))
        // 当前目标带空白时按 trim 后比较
        assertFalse(StateSnapshotRules.acceptsServerState(false, null, " X ", true, "A"))
    }

    @Test
    fun acceptsServerState_unknownTargetKeepsCompatAccept() {
        // 当前目标未知（省略 chat_id 回退 active）：沿用兼容规则接受后端解析结果
        assertTrue(StateSnapshotRules.acceptsServerState(false, null, null, true, "A"))
        assertTrue(StateSnapshotRules.acceptsServerState(false, null, null, true, null))
        assertTrue(StateSnapshotRules.acceptsServerState(false, null, "   ", true, "A"))
        assertTrue(StateSnapshotRules.acceptsServerState(false, null, null, false, null))
    }

    @Test
    fun acceptsServerState_acceptsMatchingNormalTarget() {
        assertTrue(StateSnapshotRules.acceptsServerState(false, null, "X", true, "X"))
        assertTrue(StateSnapshotRules.acceptsServerState(false, null, " X ", true, "X"))
    }

    @Test
    fun acceptsServerState_acceptsMissingChatIdFieldForKnownTarget() {
        // 兼容不带 chat_id 字段的响应：当前目标已知时按当前目标接受
        assertTrue(StateSnapshotRules.acceptsServerState(false, null, "X", false, null))
    }

    @Test
    fun acceptsServerState_keepsStageSessionAcceptance() {
        // 舞台固定按 sessionId 接受，不套用普通聊天的 chat 归属与 oldWindow 拒收
        assertTrue(StateSnapshotRules.acceptsServerState(false, "stage-1", "X", true, "A"))
        assertTrue(StateSnapshotRules.acceptsServerState(true, "stage-1", "X", true, "A"))
    }

    @Test
    fun ownerOf_prefersServerChatIdFieldOtherwiseRequestTarget() {
        assertEquals("X", StateSnapshotRules.ownerOf(true, "X", "X"))
        assertEquals("A", StateSnapshotRules.ownerOf(true, "A", null))
        assertNull(StateSnapshotRules.ownerOf(true, null, "X"))
        assertEquals("X", StateSnapshotRules.ownerOf(false, null, "X"))
    }

    @Test
    fun keepsSnapshot_onlyWhenOwnerMatchesNewTarget() {
        // 同一目标（如 active 未知被后端解析为 A 后，history 也返回 A）：保留已有快照，不闪「暂无」
        assertTrue(StateSnapshotRules.keepsSnapshot("A", "A"))
        // 旧窗口/active 切换：旧快照必须清掉，等新目标快照
        assertFalse(StateSnapshotRules.keepsSnapshot("A", "X"))
        assertFalse(StateSnapshotRules.keepsSnapshot("X", "A"))
        assertFalse(StateSnapshotRules.keepsSnapshot(null, "A"))
        assertTrue(StateSnapshotRules.keepsSnapshot(null, null))
    }
}
