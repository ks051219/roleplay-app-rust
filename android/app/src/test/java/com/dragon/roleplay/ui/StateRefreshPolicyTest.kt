package com.dragon.roleplay.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** 回复完成后状态快照刷新时间点的纯 JVM 测试。 */
class StateRefreshPolicyTest {

    @Test
    fun defaultDelays_areAscending_andBounded() {
        assertTrue(StateRefreshPolicy.isValid(StateRefreshPolicy.refreshDelaysMs))
        assertEquals(1_500L, StateRefreshPolicy.refreshDelaysMs.first())
    }

    @Test
    fun empty_descending_orTooLate_delaysAreRejected() {
        assertFalse(StateRefreshPolicy.isValid(emptyList()))
        assertFalse(StateRefreshPolicy.isValid(listOf(10_000L, 3_000L)))
        assertFalse(StateRefreshPolicy.isValid(listOf(5_000L, 20_000L)))
    }

    @Test
    fun nonPositiveDelaysAreRejected_andMaxDelayBoundaryAccepted() {
        assertFalse(StateRefreshPolicy.isValid(listOf(0L)))
        assertFalse(StateRefreshPolicy.isValid(listOf(-1_000L)))
        assertFalse(StateRefreshPolicy.isValid(listOf(1_000L, 0L)))
        assertFalse(StateRefreshPolicy.isValid(listOf(-1_000L, 1_000L)))
        assertTrue(StateRefreshPolicy.isValid(listOf(StateRefreshPolicy.MAX_DELAY_MS)))
        assertFalse(StateRefreshPolicy.isValid(listOf(StateRefreshPolicy.MAX_DELAY_MS + 1L)))
    }

    @Test
    fun endedStageAndReadOnlyWindowStopDelayedRefresh() {
        assertTrue(StateRefreshPolicy.canRefresh(
            disposed = false, streamMatches = true, windowMatches = true, reconnectMatches = true,
            oldWindow = false, stageEnded = false, chatMatches = true, cacheMatches = true,
        ))
        assertFalse(StateRefreshPolicy.canRefresh(
            disposed = false, streamMatches = true, windowMatches = true, reconnectMatches = true,
            oldWindow = false, stageEnded = true, chatMatches = true, cacheMatches = true,
        ))
        assertFalse(StateRefreshPolicy.canRefresh(
            disposed = false, streamMatches = true, windowMatches = true, reconnectMatches = true,
            oldWindow = true, stageEnded = false, chatMatches = true, cacheMatches = true,
        ))
        assertFalse(StateRefreshPolicy.canRefresh(
            disposed = true, streamMatches = true, windowMatches = true, reconnectMatches = true,
            oldWindow = false, stageEnded = false, chatMatches = true, cacheMatches = true,
        ))
        assertFalse(StateRefreshPolicy.canRefresh(
            disposed = false, streamMatches = true, windowMatches = true, reconnectMatches = true,
            oldWindow = false, stageEnded = false, chatMatches = false, cacheMatches = true,
        ))
    }
}
