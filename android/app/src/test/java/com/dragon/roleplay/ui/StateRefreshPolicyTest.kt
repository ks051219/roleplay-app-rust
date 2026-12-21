package com.dragon.roleplay.ui

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** 回复完成后状态快照刷新时间点的纯 JVM 测试。 */
class StateRefreshPolicyTest {

    @Test
    fun defaultDelays_areAscending_andBounded() {
        assertTrue(StateRefreshPolicy.isValid(StateRefreshPolicy.refreshDelaysMs))
    }

    @Test
    fun empty_descending_orTooLate_delaysAreRejected() {
        assertFalse(StateRefreshPolicy.isValid(emptyList()))
        assertFalse(StateRefreshPolicy.isValid(listOf(10_000L, 3_000L)))
        assertFalse(StateRefreshPolicy.isValid(listOf(5_000L, 20_000L)))
    }
}
