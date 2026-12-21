package com.dragon.roleplay.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Test

/** B5：发送完成后台历史核对合并策略的纯 JVM 测试。 */
class MessageReconcilerTest {

    private fun msg(
        id: String,
        content: String = id,
        createdAt: String = "2026-12-21T00:00:00.000Z",
        role: String = "assistant",
    ) = Message(
        id = id, chatId = "chat-1", characterId = "c1", role = role, content = content,
        turnId = null, clientMsgId = null, createdAt = createdAt,
    )

    @Test
    fun unchanged_returnsNull() {
        val local = listOf(msg("m1"), msg("m2"))
        val remote = listOf(msg("m1"), msg("m2"))
        assertNull(MessageReconciler.mergeIfChanged(local, remote))
    }

    @Test
    fun remoteUpdate_replacesOnlyChangedMessage_andKeepsOtherReferences() {
        val m1 = msg("m1")
        val m2 = msg("m2")
        val m2Server = msg("m2", content = "服务端补全后的内容")
        val result = MessageReconciler.mergeIfChanged(listOf(m1, m2), listOf(msg("m1"), m2Server))
        assertNotNull(result)
        assertEquals(2, result!!.size)
        assertSame("未变化的消息沿用原对象引用", m1, result[0])
        assertEquals("服务端补全后的内容", result[1].content)
    }

    @Test
    fun remoteOverridesSameId_sortsByCreatedAtThenId_andKeepsLocalOnlyHistory() {
        val old = msg("m0", createdAt = "2026-12-20T00:00:00.000Z")
        val local = listOf(old, msg("m2", createdAt = "2026-12-21T00:00:02.000Z"))
        val remote = listOf(
            msg("m2", content = "远端更新", createdAt = "2026-12-21T00:00:02.000Z"),
            msg("m1", content = "服务端补的上一轮", createdAt = "2026-12-21T00:00:01.000Z", role = "user"),
        )
        val result = MessageReconciler.mergeIfChanged(local, remote)
        assertNotNull(result)
        assertEquals(listOf("m0", "m1", "m2"), result!!.map { it.id })
        assertSame(old, result[0])
        assertEquals("远端更新", result[2].content)
    }

    @Test
    fun returnsNewList_whenOrderChanges() {
        val a = msg("a", createdAt = "2026-12-21T00:00:02.000Z")
        val b = msg("b", createdAt = "2026-12-21T00:00:01.000Z")
        val result = MessageReconciler.mergeIfChanged(listOf(a, b), listOf(a, b))
        assertNotNull("本地顺序与排序结果不同，需要让界面按时间对齐", result)
        assertEquals(listOf("b", "a"), result!!.map { it.id })
    }
}
