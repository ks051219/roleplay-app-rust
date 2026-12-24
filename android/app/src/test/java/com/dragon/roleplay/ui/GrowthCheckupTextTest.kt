package com.dragon.roleplay.ui

import com.dragon.roleplay.data.GrowthCheckup
import com.dragon.roleplay.data.GrowthCheckupCheck
import com.dragon.roleplay.data.GrowthCheckupStats
import java.time.ZoneId
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class GrowthCheckupTextTest {

    @Test
    fun failureTextPrefersServerMessageAndFallsBack() {
        assertEquals("服务暂时不可用", checkupFailureText("  服务暂时不可用  "))
        assertEquals("加载失败，请重试", checkupFailureText(""))
        assertEquals("加载失败，请重试", checkupFailureText("   "))
    }

    @Test
    fun generatedAtFormatsIsoInstantInGivenZone() {
        val shanghai = ZoneId.of("Asia/Shanghai")
        assertEquals("2026-12-23 09:30", formatCheckupGeneratedAt("2026-12-23T01:30:00Z", shanghai))
        assertEquals("2026-12-23 09:30", formatCheckupGeneratedAt("2026-12-23T09:30:00+08:00", shanghai))
    }

    @Test
    fun generatedAtKeepsRawValueWhenBlankOrInvalid() {
        val shanghai = ZoneId.of("Asia/Shanghai")
        assertEquals("", formatCheckupGeneratedAt("", shanghai))
        assertEquals("不是时间", formatCheckupGeneratedAt("不是时间", shanghai))
    }

    @Test
    fun reportUsesActiveDaysAndSeparatesSeedFromLearnedPersona() {
        val stats = GrowthCheckupStats(
            doneTurns = 5,
            activeDays7d = 2,
            activeDays = 5.0,
            storyDays = 99.0,
            personaVersions = 2,
            personaItems = 8,
            personaSeedItems = 5,
            personaLearnedItems = 3,
            personaConfirmedItems = 1,
        )
        assertEquals("相处天数（按有聊天的日子算）", CHECKUP_TOGETHER_DAYS_LABEL)
        assertEquals("版本 2 · 初始 5 / 后天 3", checkupPersonaText(stats))

        val report = growthCheckupReportText(
            GrowthCheckup(
                characterName = "阿甲",
                overall = "pass",
                summary = "摘要",
                stats = stats,
                checks = listOf(
                    GrowthCheckupCheck(
                        id = "relation", label = "关系", status = "pass",
                        detail = "关系轴已推进到「亲近」，关系分 12.5。",
                    ),
                ),
            ),
        )
        assertTrue(report.contains("相处天数（按有聊天的日子算）：5"))
        assertFalse(report.contains("故事里的时间"))
        assertFalse(report.contains("99"))
        assertTrue(report.contains("性格：版本 2 · 初始 5 / 后天 3"))
        assertFalse(report.contains("条目 8"))
        assertTrue(report.contains("关系轴已推进到「亲近」，关系分 12.5。"))
    }
}
