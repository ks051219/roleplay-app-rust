package com.dragon.roleplay

import com.dragon.roleplay.core.SseParser
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class SseParserTest {
    @Test fun parsesTurnStart() {
        val p = SseParser()
        assertNull(p.feed("event: turn_start"))
        assertNull(p.feed("data: {\"turn_id\":\"t1\"}"))
        val f = p.feed("")
        assertEquals("turn_start", f?.event)
        assertEquals("{\"turn_id\":\"t1\"}", f?.data)
    }

    @Test fun ignoresCommentsAndHeartbeat() {
        val p = SseParser()
        assertNull(p.feed(": connected"))
        assertNull(p.feed(": hb"))
        assertNull(p.feed(""))
        assertNull(p.flush())
    }

    @Test fun joinsMultilineData() {
        val p = SseParser()
        p.feed("event: delta")
        p.feed("data: {\"a\":")
        assertNull(p.feed("data:  1}"))
        assertEquals("{\"a\":\n1}", p.feed("")?.data)
    }

    @Test fun flushReturnsTrailingFrame() {
        val p = SseParser()
        p.feed("event: done")
        p.feed("data: {}")
        assertEquals("done", p.flush()?.event)
        assertNull(p.flush())
    }
}
