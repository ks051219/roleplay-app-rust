package com.dragon.roleplay.ui

import com.dragon.roleplay.data.MemoryExtractAlert
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** 记忆整理连续失败提示的纯 JVM 测试。 */
class ExtractAlertPolicyTest {

    @Test
    fun releasedTurns_areReportedWithAutoRetryHint() {
        val msg = ExtractAlertPolicy.message(MemoryExtractAlert(failCount = 3, releasedTurns = 6, lastError = "upstream_error"))
        assertEquals("记忆整理连续失败 3 次，6 轮对话还没整理成记忆，下次对话结束会自动重试。（upstream_error）", msg)
    }

    @Test
    fun noReleasedTurns_doesNotPromiseAutoRetry() {
        val msg = ExtractAlertPolicy.message(MemoryExtractAlert(failCount = 2, releasedTurns = 0, lastError = ""))
        assertEquals("记忆整理连续失败 2 次，这部分对话不会自动重试。", msg)
    }

    @Test
    fun blankErrorCodeIsOmitted() {
        val msg = ExtractAlertPolicy.message(MemoryExtractAlert(failCount = 1, releasedTurns = 2, lastError = "  "))
        assertEquals("记忆整理连续失败 1 次，2 轮对话还没整理成记忆，下次对话结束会自动重试。", msg)
    }

    @Test
    fun nonPositiveFailCountHasNoMessage() {
        assertNull(ExtractAlertPolicy.message(MemoryExtractAlert(failCount = 0, releasedTurns = 3)))
    }

    @Test
    fun sameRecordSharesKey_andNewFailureChangesKey() {
        val first = MemoryExtractAlert(failCount = 1, lastJobId = "job-a")
        val again = first.copy(releasedTurns = 9)
        val next = MemoryExtractAlert(failCount = 2, lastJobId = "job-b")
        assertEquals(ExtractAlertPolicy.dedupKey(first), ExtractAlertPolicy.dedupKey(again))
        org.junit.Assert.assertNotEquals(ExtractAlertPolicy.dedupKey(first), ExtractAlertPolicy.dedupKey(next))
    }

    @Test
    fun alertRecord_isBuiltOnlyWhenFailureCountIsPositive() {
        assertNull(MemoryExtractAlert.of(0, 3, "upstream_error", "job-a"))
        assertNull(MemoryExtractAlert.of(-1, 0, null, null))
        val alert = MemoryExtractAlert.of(3, -4, null, null)
        assertEquals(3, alert?.failCount)
        assertEquals("负数轮数按 0 处理", 0, alert?.releasedTurns)
    }
}
