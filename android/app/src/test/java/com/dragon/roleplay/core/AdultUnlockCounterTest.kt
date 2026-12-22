package com.dragon.roleplay.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** 关于弹窗版本号连点计数的纯逻辑测试。 */
class AdultUnlockCounterTest {

    @Test
    fun firstNineTaps_doNotTriggerUnlock() {
        val counter = AdultUnlockCounter()
        for (i in 1..9) {
            val count = counter.tap(i * 500L)
            assertEquals(i, count)
            assertTrue("第 $i 下不应触发解锁", count < AdultUnlockCounter.UNLOCK_TAPS)
        }
        assertEquals(9, counter.count)
    }

    @Test
    fun tenthTap_triggersUnlock() {
        val counter = AdultUnlockCounter()
        var last = 0
        for (i in 1..10) last = counter.tap(i * 500L)
        assertEquals(AdultUnlockCounter.UNLOCK_TAPS, last)
    }

    @Test
    fun gapOverTwoSeconds_resetsCountToFirstTap() {
        val counter = AdultUnlockCounter()
        for (i in 1..9) counter.tap(i * 500L)
        assertEquals(9, counter.count)

        // 与上一次点击相隔 2001ms：超过 2 秒，从第 1 下重新计
        val restartAt = 9 * 500L + 2001L
        assertEquals(1, counter.tap(restartAt))

        // 之后仍按新周期累加：前 9 下不触发，第 10 下才触发
        for (i in 1..8) assertEquals(1 + i, counter.tap(restartAt + i * 500L))
        assertEquals(AdultUnlockCounter.UNLOCK_TAPS, counter.tap(restartAt + 9 * 500L))
    }

    @Test
    fun gapExactlyTwoSeconds_stillAccumulates() {
        val counter = AdultUnlockCounter()
        assertEquals(1, counter.tap(0L))
        assertEquals(2, counter.tap(2000L))
        assertEquals(3, counter.tap(4000L))
    }

    @Test
    fun resetAfterClosingDialog_startsFromFirstTapAgain() {
        val counter = AdultUnlockCounter()
        for (i in 1..9) counter.tap(i * 100L)
        counter.reset()
        assertEquals(0, counter.count)

        // 关闭弹窗后重新来：前 9 下不触发
        for (i in 1..9) {
            val count = counter.tap(10_000L + i * 100L)
            assertEquals(i, count)
            assertFalse(count == AdultUnlockCounter.UNLOCK_TAPS)
        }
        // 第 10 下触发
        assertEquals(AdultUnlockCounter.UNLOCK_TAPS, counter.tap(10_000L + 10 * 100L))
    }

    @Test
    fun resetAfterTenthTap_needsFullTenTapsAgain() {
        val counter = AdultUnlockCounter()
        for (i in 1..10) counter.tap(i * 100L)
        assertEquals(AdultUnlockCounter.UNLOCK_TAPS, counter.count)
        counter.reset()
        for (i in 1..9) {
            assertFalse(counter.tap(20_000L + i * 100L) == AdultUnlockCounter.UNLOCK_TAPS)
        }
        assertEquals(AdultUnlockCounter.UNLOCK_TAPS, counter.tap(20_000L + 10 * 100L))
    }

    @Test
    fun timeGoingBackwards_resetsCount() {
        val counter = AdultUnlockCounter()
        counter.tap(1000L)
        assertEquals(1, counter.tap(500L))
    }

    @Test
    fun policy_onlyDisablesGlobalWhenLockedAndServerSwitchOn() {
        assertTrue(AdultModePolicy.shouldDisableGlobal(adultUnlocked = false, serverGlobalEnabled = true))
        assertFalse(AdultModePolicy.shouldDisableGlobal(adultUnlocked = false, serverGlobalEnabled = false))
        assertFalse(AdultModePolicy.shouldDisableGlobal(adultUnlocked = true, serverGlobalEnabled = true))
        assertFalse(AdultModePolicy.shouldDisableGlobal(adultUnlocked = true, serverGlobalEnabled = false))
    }

    @Test
    fun policy_hidesAdultsOnlyWhenGlobalSwitchTurnsFromOnToOff() {
        assertTrue(AdultModePolicy.shouldHideAfterGlobalDisabled(wasEnabled = true, nowEnabled = false))
        assertFalse("从关→开不收起", AdultModePolicy.shouldHideAfterGlobalDisabled(wasEnabled = false, nowEnabled = true))
        assertFalse("保持开不收起", AdultModePolicy.shouldHideAfterGlobalDisabled(wasEnabled = true, nowEnabled = true))
        assertFalse("保持关不重复收起", AdultModePolicy.shouldHideAfterGlobalDisabled(wasEnabled = false, nowEnabled = false))
        assertEquals("已关闭并隐藏深度内容设置", AdultModePolicy.GLOBAL_DISABLED_HIDDEN_MESSAGE)
    }
}
