package com.dragon.roleplay.ui

import com.dragon.roleplay.data.Message
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.time.Duration
import java.time.Instant
import java.time.ZoneId

/** 聊天消息时间格式、本地时区转换与 10 分钟/跨天分隔的纯 JVM 测试。 */
class ChatMessageTimeTest {
    private val zone = ZoneId.of("Asia/Shanghai")
    private val now = Instant.parse("2026-12-20T03:38:00Z") // 本地 2026-12-20 11:38

    private fun message(id: String, createdAt: String) = Message(
        id = id, chatId = "chat", characterId = "cid", role = "user", content = "hi",
        turnId = null, clientMsgId = null, createdAt = createdAt,
    )

    @Test
    fun todayShowsHourMinute() {
        assertEquals("11:35", ChatMessageTime.format("2026-12-20T03:35:00.000Z", now, zone))
    }

    @Test
    fun yesterdayShowsYesterdayAndTime() {
        assertEquals("昨天 22:00", ChatMessageTime.format("2026-12-19T14:00:00Z", now, zone))
    }

    @Test
    fun crossYearShowsMonthDayAndTime() {
        val yearNow = Instant.parse("2026-01-02T03:00:00Z") // 本地 2026-01-02 11:00
        assertEquals("12月30日 10:00", ChatMessageTime.format("2025-12-30T02:00:00Z", yearNow, zone))
        // 跨年夜的昨天仍按本地自然日显示「昨天」，不因年份变化误标日期。
        val newYearNow = Instant.parse("2026-01-01T02:00:00Z") // 本地 2026-01-01 10:00
        assertEquals("昨天 23:50", ChatMessageTime.format("2025-12-31T15:50:00Z", newYearNow, zone))
    }

    @Test
    fun utcCreatedAtConvertsToDeviceZoneBeforeDateAndTime() {
        // UTC 12-19 16:30 = 上海 12-20 00:30，按本地日期是今天而不是昨天。
        assertEquals("00:30", ChatMessageTime.format("2026-12-19T16:30:00Z", now, zone))
        assertEquals("03:35", ChatMessageTime.format("2026-12-20T03:35:00Z", now, ZoneId.of("UTC")))
    }

    @Test
    fun invalidOrBlankTimeReturnsNull() {
        assertNull(ChatMessageTime.format(null, now, zone))
        assertNull(ChatMessageTime.format("   ", now, zone))
        assertNull(ChatMessageTime.format("not-a-time", now, zone))
        assertNull(ChatMessageTime.format("2026-12-20 03:35:00", now, zone))
    }

    @Test
    fun tenMinuteBoundaryAndCrossDay() {
        val start = Instant.parse("2026-12-20T03:00:00Z")
        assertTrue(ChatMessageTime.shouldInsertDivider(null, start, zone))
        assertFalse(ChatMessageTime.shouldInsertDivider(start, start.plus(Duration.ofMinutes(10)), zone))
        assertTrue(ChatMessageTime.shouldInsertDivider(start, start.plus(Duration.ofMinutes(10)).plusSeconds(1), zone))
        // 本地刚跨自然日，即使间隔小于 10 分钟也插入分隔。
        val beforeMidnight = Instant.parse("2026-12-19T15:55:00Z") // 上海 23:55
        val afterMidnight = Instant.parse("2026-12-19T16:00:00Z") // 上海 次日 00:00
        assertTrue(ChatMessageTime.shouldInsertDivider(beforeMidnight, afterMidnight, zone))
    }

    @Test
    fun dividers_includeFirstValidMessageGapsAndSkipInvalidTime() {
        val messages = listOf(
            message("a", "2026-12-20T03:00:00Z"),
            message("b", "2026-12-20T03:05:00Z"), // 5 分钟内：不插
            message("bad", "not-a-time"),
            message("c", "2026-12-20T03:15:00Z"), // 距 b 正好 10 分钟：不插
            message("d", "2026-12-20T03:25:01Z"), // 距 c 超过 10 分钟：插
            message("e", "2026-12-20T16:30:00Z"), // 本地次日 00:30：跨天插
        )
        val labels = ChatMessageTime.labels(messages, now, zone)
        assertEquals(setOf("a", "b", "c", "d", "e"), labels.keys)
        assertEquals("11:05", labels["b"])

        val dividers = ChatMessageTime.dividers(messages, now, zone)
        assertEquals(setOf("a", "d", "e"), dividers.keys)
        assertEquals("11:00", dividers["a"])
        assertEquals("11:25", dividers["d"])
        assertEquals("12月21日 00:30", dividers["e"])
    }
}
