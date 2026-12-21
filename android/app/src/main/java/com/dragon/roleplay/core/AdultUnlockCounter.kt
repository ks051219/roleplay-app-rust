package com.dragon.roleplay.core

/**
 * “关于”弹窗里 App 版本号连点解锁的纯逻辑计数。
 * 同一弹窗打开期间，两次点击间隔不超过 2 秒则累加；超过 2 秒从 1 重新开始。
 * 第 10 下触发确认框；关闭弹窗或取消时由调用方 [reset] 清零。
 */
class AdultUnlockCounter(private val tapWindowMs: Long = TAP_WINDOW_MS) {
    var count: Int = 0
        private set

    private var lastTapAtMs: Long? = null

    /** 记录一次点击并返回当前连续点击计数。 */
    fun tap(nowMs: Long): Int {
        val last = lastTapAtMs
        count = if (last != null && nowMs >= last && nowMs - last <= tapWindowMs) count + 1 else 1
        lastTapAtMs = nowMs
        return count
    }

    /** 弹窗关闭、取消或触发确认框后清零，下次重新从第 1 下计数。 */
    fun reset() {
        count = 0
        lastTapAtMs = null
    }

    companion object {
        const val TAP_WINDOW_MS = 2000L
        const val UNLOCK_TAPS = 10
    }
}
