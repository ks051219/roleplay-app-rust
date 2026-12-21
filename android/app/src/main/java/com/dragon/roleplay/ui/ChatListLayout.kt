package com.dragon.roleplay.ui

/** 倒排聊天列表（reverseLayout）的索引与底部判定纯逻辑，便于 JVM 单测。 */
internal object ChatListLayout {
    const val BOTTOM_INDEX = 0

    /**
     * visible 按时间升序（旧→新）。reverseLayout 下 index 0 在底部：
     * 有流式回复时它在 index 0，最新消息占 index 1，越旧越大。
     */
    fun messageIndex(visibleCount: Int, chronologicalIndex: Int, streaming: Boolean): Int {
        require(visibleCount > 0) { "visibleCount must be > 0" }
        require(chronologicalIndex in 0 until visibleCount) { "chronologicalIndex out of range" }
        return (if (streaming) 1 else 0) + (visibleCount - 1 - chronologicalIndex)
    }

    /** reverseLayout 下滚到底部等价于从 index 0、偏移 0 开始；空列表视为在底部。 */
    fun isAtBottom(totalItemsCount: Int, firstVisibleItemIndex: Int, firstVisibleScrollOffset: Int): Boolean =
        totalItemsCount == 0 || (firstVisibleItemIndex == 0 && firstVisibleScrollOffset == 0)
}
