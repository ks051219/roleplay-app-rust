package com.dragon.roleplay.ui

import java.time.Instant
import java.time.OffsetDateTime
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.temporal.ChronoUnit
import java.util.Locale

private val HOUR_MINUTE: DateTimeFormatter = DateTimeFormatter.ofPattern("HH:mm", Locale.ROOT)
private val MONTH_DAY: DateTimeFormatter = DateTimeFormatter.ofPattern("M月d日", Locale.ROOT)
private val FULL_DATE: DateTimeFormatter = DateTimeFormatter.ofPattern("yyyy年M月d日", Locale.ROOT)
private val WEEKDAYS = arrayOf("周一", "周二", "周三", "周四", "周五", "周六", "周日")

/**
 * 对话列表右侧的最后消息时间。
 * 今天显示 HH:mm；昨天显示“昨天”；一周内显示星期；更早显示日期。
 * 无法解析的时间不显示，避免旧数据或异常时间导致列表出错。
 */
internal fun chatTimeLabel(
    raw: String?,
    now: Instant = Instant.now(),
    zone: ZoneId = ZoneId.systemDefault(),
): String? {
    if (raw.isNullOrBlank()) return null
    val instant = try {
        OffsetDateTime.parse(raw).toInstant()
    } catch (_: Exception) {
        return null
    }
    val time = instant.atZone(zone)
    val today = now.atZone(zone).toLocalDate()
    val days = ChronoUnit.DAYS.between(time.toLocalDate(), today)
    return when {
        days == 0L -> time.format(HOUR_MINUTE)
        days == 1L -> "昨天"
        days in 2L..6L -> WEEKDAYS[time.dayOfWeek.value - 1]
        time.year == today.year -> time.format(MONTH_DAY)
        else -> time.format(FULL_DATE)
    }
}
