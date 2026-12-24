package com.dragon.roleplay.ui

import com.dragon.roleplay.data.Message
import java.time.Duration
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


/**
 * 聊天消息列表的时间分隔纯逻辑（普通聊天与小剧场共用）。
 * - 今天：HH:mm；昨天：昨天 HH:mm；更早：MM月dd日 HH:mm；
 * - 只解析带时区的 UTC/RFC3339 createdAt，并按传入的本地时区展示；
 * - 首条有效消息、间隔超过 10 分钟或跨本地自然日时插入分隔，非法时间不显示也不打断上一有效时间比较。
 */
internal object ChatMessageTime {
    const val GAP_THRESHOLD_MINUTES: Long = 10L

    private val MESSAGE_HOUR_MINUTE: DateTimeFormatter = DateTimeFormatter.ofPattern("HH:mm", Locale.ROOT)
    private val MESSAGE_MONTH_DAY_TIME: DateTimeFormatter =
        DateTimeFormatter.ofPattern("MM月dd日 HH:mm", Locale.ROOT)

    fun parseInstant(raw: String?): Instant? {
        val value = raw?.trim().orEmpty()
        if (value.isEmpty()) return null
        return runCatching { OffsetDateTime.parse(value).toInstant() }
            .getOrElse { runCatching { Instant.parse(value) }.getOrNull() }
    }

    fun formatInstant(
        instant: Instant,
        now: Instant = Instant.now(),
        zone: ZoneId = ZoneId.systemDefault(),
    ): String {
        val local = instant.atZone(zone)
        val today = now.atZone(zone).toLocalDate()
        return when (local.toLocalDate()) {
            today -> local.format(MESSAGE_HOUR_MINUTE)
            today.minusDays(1) -> "昨天 " + local.format(MESSAGE_HOUR_MINUTE)
            else -> local.format(MESSAGE_MONTH_DAY_TIME)
        }
    }

    fun format(
        raw: String?,
        now: Instant = Instant.now(),
        zone: ZoneId = ZoneId.systemDefault(),
    ): String? = parseInstant(raw)?.let { formatInstant(it, now, zone) }

    fun shouldInsertDivider(
        previous: Instant?,
        current: Instant,
        zone: ZoneId = ZoneId.systemDefault(),
    ): Boolean {
        if (previous == null) return true
        if (previous.atZone(zone).toLocalDate() != current.atZone(zone).toLocalDate()) return true
        return Duration.between(previous, current) > Duration.ofMinutes(GAP_THRESHOLD_MINUTES)
    }

    /** 每条有效消息的展示时间（messageId -> 文案）；空/非法时间不产生条目。 */
    fun labels(
        messages: List<Message>,
        now: Instant = Instant.now(),
        zone: ZoneId = ZoneId.systemDefault(),
    ): Map<String, String> {
        val out = LinkedHashMap<String, String>()
        for (message in messages) {
            val instant = parseInstant(message.createdAt) ?: continue
            out[message.id] = formatInstant(instant, now, zone)
        }
        return out
    }

    /** 按时间升序消息返回 messageId -> 分隔文案；只包含需要展示分隔的条目。 */
    fun dividers(
        messages: List<Message>,
        now: Instant = Instant.now(),
        zone: ZoneId = ZoneId.systemDefault(),
    ): Map<String, String> {
        val out = LinkedHashMap<String, String>()
        var previous: Instant? = null
        for (message in messages) {
            val instant = parseInstant(message.createdAt) ?: continue
            if (shouldInsertDivider(previous, instant, zone)) {
                out[message.id] = formatInstant(instant, now, zone)
            }
            previous = instant
        }
        return out
    }
}
