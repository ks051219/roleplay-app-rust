package com.dragon.roleplay.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/**
 * ChatViewModel 外部清空检测的纯逻辑测试：
 * 构造时记录当前世代；只有比已见值新的世代才触发一次清理；自身清空同步基线不误判。
 */
class CacheGenerationGuardTest {

    @Test
    fun initialGenerationIsRecordedAsSeen() {
        var version = 3L
        val guard = CacheGenerationGuard { version }
        assertEquals(3L, guard.seen)
        assertNull(guard.consumeIfNewer())
    }

    @Test
    fun newerGenerationIsConsumedOnceAndAdvancesBaseline() {
        var version = 0L
        val guard = CacheGenerationGuard { version }

        version = 1L
        assertEquals(1L, guard.consumeIfNewer())
        assertEquals(1L, guard.seen)
        // 同一世代不重复触发
        assertNull(guard.consumeIfNewer())

        version = 2L
        assertEquals(2L, guard.consumeIfNewer())
        assertEquals(2L, guard.seen)
    }

    @Test
    fun ownClearSyncsBaselineWithoutTriggeringExternalReset() {
        var version = 0L
        val guard = CacheGenerationGuard { version }

        version = 1L
        guard.syncOwnClear()
        assertEquals(1L, guard.seen)
        assertNull(guard.consumeIfNewer())

        // 自身清空之后又发生外部清空，仍能检测到
        version = 2L
        assertEquals(2L, guard.consumeIfNewer())
    }

    @Test
    fun olderOrEqualGenerationNeverTriggers() {
        var version = 5L
        val guard = CacheGenerationGuard { version }
        version = 5L
        assertNull(guard.consumeIfNewer())
        version = 4L
        assertNull(guard.consumeIfNewer())
        assertEquals(5L, guard.seen)
    }
}
