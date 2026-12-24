package com.dragon.roleplay.ui

/**
 * 回复完成后重新获取状态快照的时间点（纯 Kotlin，不依赖 Android/Compose）。
 * 服务端把状态抽取放在后台执行，「完成」通知里带的是更新中的快照；
 * 客户端按这些时间点各重新获取一次，让顶部状态栏跟上。时间点须递增，且都在用户可接受的等待范围内。
 */
internal object StateRefreshPolicy {

    /** 每个回复完成后，距离「完成」的刷新时间点（毫秒）；首个 1.5 秒让后台抽取尽早跟上。 */
    val refreshDelaysMs: List<Long> = listOf(1_500L, 3_000L, 10_000L)

    /** 最长等待上限：超过它还没更新就不再重试，避免长时间挂着无意义的请求。 */
    const val MAX_DELAY_MS: Long = 12_000L

    fun isValid(delays: List<Long>): Boolean =
        delays.isNotEmpty() && delays.all { it > 0 } &&
            delays.zipWithNext().all { (a, b) -> a < b } && delays.last() <= MAX_DELAY_MS

    /** 回复后状态延迟刷新是否仍属于当前流/窗口/聊天；已结束舞台与只读旧窗口一律不刷新。 */
    fun canRefresh(
        disposed: Boolean,
        streamMatches: Boolean,
        windowMatches: Boolean,
        reconnectMatches: Boolean,
        oldWindow: Boolean,
        stageEnded: Boolean,
        chatMatches: Boolean,
        cacheMatches: Boolean,
    ): Boolean =
        !disposed && streamMatches && windowMatches && reconnectMatches &&
            ChatWindowPolicy.canWrite(oldWindow, stageEnded) && chatMatches && cacheMatches
}
