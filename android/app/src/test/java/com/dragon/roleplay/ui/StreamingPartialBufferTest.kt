package com.dragon.roleplay.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** B1：流式增量缓冲节流策略的纯 JVM 测试。 */
class StreamingPartialBufferTest {

    @Test
    fun firstChunk_isImmediate_thenCoalescesWithinInterval() {
        val buffer = StreamingPartialBuffer(minIntervalMs = 100L)
        buffer.append("A")
        assertEquals("A", buffer.takeReady(nowMs = 0L))
        assertFalse(buffer.hasPending())

        buffer.append("B")
        assertNull("距上次输出不足 100ms，应继续缓冲", buffer.takeReady(nowMs = 10L))
        buffer.append("C")
        assertNull(buffer.takeReady(nowMs = 99L))
        assertTrue(buffer.hasPending())

        assertEquals("BC", buffer.takeReady(nowMs = 100L))
        assertFalse(buffer.hasPending())
        assertNull(buffer.takeReady(nowMs = 150L))
    }

    @Test
    fun forceDrainsPendingWithoutWaitingForInterval() {
        val buffer = StreamingPartialBuffer(minIntervalMs = 100L)
        buffer.append("A")
        assertEquals("A", buffer.takeReady(nowMs = 0L))
        buffer.append("B")
        buffer.append("C")
        assertEquals("BC", buffer.takeReady(nowMs = 10L, force = true))
        assertFalse(buffer.hasPending())
        assertNull(buffer.takeReady(nowMs = 20L))
    }

    @Test
    fun clear_discardsPendingAndResetsThrottleForNextMessage() {
        val buffer = StreamingPartialBuffer(minIntervalMs = 100L)
        buffer.append("A")
        assertEquals("A", buffer.takeReady(nowMs = 0L))
        buffer.append("迟到文字")
        buffer.clear()
        assertFalse(buffer.hasPending())
        assertNull(buffer.takeReady(nowMs = 500L))

        buffer.append("新消息")
        assertEquals("新消息", buffer.takeReady(nowMs = 600L))
    }
}
