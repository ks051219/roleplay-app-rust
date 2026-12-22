package com.dragon.roleplay.core

import com.dragon.roleplay.data.GrowthState
import com.dragon.roleplay.data.TheaterSession
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TheaterSessionPolicyTest {
    @Test
    fun growthStateDefaultsFailClosed() {
        assertFalse("GrowthState.nsfwActive 默认值必须 fail-closed 为 false", GrowthState().nsfwActive)
    }

    @Test
    fun autoIntimateRequiresTheaterAdultLoadedAndEnabled() {
        assertTrue(TheaterSessionPolicy.shouldAutoIntimate("sid-1", growthLoaded = true, nsfwActive = true))
        assertFalse("成长状态加载中不得判定成人可用", TheaterSessionPolicy.shouldAutoIntimate("sid-1", growthLoaded = false, nsfwActive = true))
        assertFalse(TheaterSessionPolicy.shouldAutoIntimate("sid-1", growthLoaded = true, nsfwActive = false))
        assertFalse("普通聊天不自动亲密", TheaterSessionPolicy.shouldAutoIntimate(null, growthLoaded = true, nsfwActive = true))
    }

    @Test
    fun transientAdultFalseDuringLoadingDoesNotResetIntimate() {
        assertFalse("growth 未加载的短暂 false 不得重置 intimate",
            TheaterSessionPolicy.shouldResetIntimate(hasTheaterSession = true, growthLoaded = false, nsfwActive = false))
        assertTrue("确认成人关闭后重置",
            TheaterSessionPolicy.shouldResetIntimate(hasTheaterSession = true, growthLoaded = true, nsfwActive = false))
        assertFalse(TheaterSessionPolicy.shouldResetIntimate(hasTheaterSession = true, growthLoaded = true, nsfwActive = true))
        assertTrue("离开小剧场回普通聊天后重置",
            TheaterSessionPolicy.shouldResetIntimate(hasTheaterSession = false, growthLoaded = true, nsfwActive = true))
    }

    @Test
    fun sendModeIsIntimateImmediatelyInAdultTheater() {
        assertEquals("intimate", TheaterSessionPolicy.effectiveSendMode("sid-1", nsfwActive = true, afterglow = false, mode = "story"))
        assertEquals("afterglow", TheaterSessionPolicy.effectiveSendMode("sid-1", nsfwActive = true, afterglow = true, mode = "story"))
        assertEquals("story", TheaterSessionPolicy.effectiveSendMode("sid-1", nsfwActive = false, afterglow = false, mode = "story"))
        assertEquals("chat", TheaterSessionPolicy.effectiveSendMode(null, nsfwActive = true, afterglow = false, mode = "chat"))
        assertEquals("story", TheaterSessionPolicy.effectiveSendMode(null, nsfwActive = true, afterglow = false, mode = "story"))
    }

    @Test
    fun activeTheaterBannerSelectsOnlyActiveSessionAndNeverEnded() {
        val sessions = listOf(
            TheaterSession("ended-1", status = "ended"),
            TheaterSession("active-1", status = "active", title = "小剧场"),
            TheaterSession("active-2", status = "active"),
        )
        assertEquals("active-1", TheaterSessionPolicy.activeSessionId(sessions))
        assertEquals("active-1", TheaterSessionPolicy.activeSession(sessions)?.id)
        assertNull(TheaterSessionPolicy.activeSession(listOf(TheaterSession("ended-1", status = "ended"))))
        assertNull(TheaterSessionPolicy.activeSession(emptyList()))
    }

    @Test
    fun moreMenuLabelIsChatInsideTheaterAndKeepsTheaterOutside() {
        assertEquals("聊天", TheaterSessionPolicy.moreMenuLabel(hasTheaterSession = true))
        assertEquals("小剧场", TheaterSessionPolicy.moreMenuLabel(hasTheaterSession = false))
    }

    @Test
    fun temporaryLeaveUsesNavigationOnlyForIndependentStageRoute() {
        assertEquals(TheaterSessionPolicy.TemporaryLeaveAction.NAVIGATE_NORMAL_CHAT,
            TheaterSessionPolicy.temporaryLeaveAction("sid-from-route"))
        assertEquals(TheaterSessionPolicy.TemporaryLeaveAction.RESET_LOCAL_SESSION,
            TheaterSessionPolicy.temporaryLeaveAction(null))
    }

    @Test
    fun exitDialogOnlyForOngoingTheaterNotReadOnly() {
        assertTrue(TheaterSessionPolicy.shouldShowExitDialog(hasTheaterSession = true, readOnly = false))
        assertFalse("只读/已结束小剧场退出不弹选项", TheaterSessionPolicy.shouldShowExitDialog(hasTheaterSession = true, readOnly = true))
        assertFalse(TheaterSessionPolicy.shouldShowExitDialog(hasTheaterSession = false, readOnly = false))
    }
}
