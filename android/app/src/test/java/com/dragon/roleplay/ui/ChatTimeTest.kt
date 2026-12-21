package com.dragon.roleplay.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import java.time.Instant
import java.time.ZoneId

class ChatTimeTest {
    private val now = Instant.parse("2026-12-20T03:38:00Z")
    private val zone = ZoneId.of("Asia/Shanghai")

    @Test fun todayShowsHourMinute() {
        assertEquals("11:35", chatTimeLabel("2026-12-20T03:35:00.000Z", now, zone))
    }

    @Test fun yesterday() {
        assertEquals("昨天", chatTimeLabel("2026-12-19T14:00:00.000Z", now, zone))
    }

    @Test fun withinWeekShowsWeekday() {
        assertEquals("周三", chatTimeLabel("2026-12-16T02:00:00.000Z", now, zone))
    }

    @Test fun olderThisYearShowsMonthDay() {
        assertEquals("12月10日", chatTimeLabel("2026-12-10T02:00:00.000Z", now, zone))
    }

    @Test fun previousYearShowsFullDate() {
        assertEquals("2025年12月31日", chatTimeLabel("2025-12-31T02:00:00.000Z", now, zone))
    }

    @Test fun blankOrInvalidReturnsNull() {
        assertNull(chatTimeLabel(null, now, zone))
        assertNull(chatTimeLabel("not-a-time", now, zone))
    }
}
