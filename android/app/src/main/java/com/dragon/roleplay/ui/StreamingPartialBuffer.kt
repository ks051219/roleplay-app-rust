package com.dragon.roleplay.ui

/**
 * 流式回复增量缓冲：SSE 每来一小段先累积，按最小时间间隔成批取出，
 * 使界面每秒最多刷新约 10 次（默认 100ms），只在取出时拼接一次已缓冲的新增文字。
 */
internal class StreamingPartialBuffer(
    private val minIntervalMs: Long = DEFAULT_MIN_INTERVAL_MS,
) {
    init {
        require(minIntervalMs >= 0L) { "minIntervalMs must be >= 0" }
    }

    private val pending = StringBuilder()
    private var lastEmitAt = Long.MIN_VALUE

    fun append(text: String) {
        if (text.isNotEmpty()) pending.append(text)
    }

    fun hasPending(): Boolean = pending.isNotEmpty()

    /** 到期返回新增文字并清空缓冲；未到间隔返回 null 并继续保留。首次输出立即放行；force 跳过间隔。 */
    fun takeReady(nowMs: Long, force: Boolean = false): String? {
        if (pending.isEmpty()) return null
        if (!force && lastEmitAt != Long.MIN_VALUE && nowMs - lastEmitAt < minIntervalMs) return null
        val out = pending.toString()
        pending.setLength(0)
        lastEmitAt = nowMs
        return out
    }

    /** 丢弃未输出内容并重置节流（取消、清空或下一次发送前调用）。 */
    fun clear() {
        pending.setLength(0)
        lastEmitAt = Long.MIN_VALUE
    }

    companion object {
        const val DEFAULT_MIN_INTERVAL_MS = 100L
    }
}
