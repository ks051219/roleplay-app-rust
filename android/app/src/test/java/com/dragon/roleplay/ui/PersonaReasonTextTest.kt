package com.dragon.roleplay.ui

import org.junit.Assert.assertEquals
import org.junit.Test

class PersonaReasonTextTest {

    @Test
    fun mapsKeyPersonaReasonsToChinese() {
        assertEquals("聊天里出现了新的稳定表现，系统自动记入性格设定", personaReasonText("new_persona_item"))
        assertEquals("聊天里出现了新的稳定表现，系统自动记入性格设定", personaReasonText("item_added"))
        assertEquals("这项表现缺少新的依据，系统自动淡出", personaReasonText("item_removed"))
        assertEquals("聊天依据积累够了，从推断变为已观察", personaReasonText("evidence_threshold_met"))
        assertEquals("近期依据不足，从已观察退回推断", personaReasonText("evidence_below_threshold"))
        assertEquals("依据不足或被新的表现替换", personaReasonText("evidence_insufficient_or_superseded"))
        assertEquals("重新有了依据", personaReasonText("status_reactivated"))
        assertEquals("设为固定设定", personaReasonText("anchor_locked"))
        assertEquals("固定设定被解开或改写", personaReasonText("locked_anchor_changed"))
        assertEquals("同一性格条目的措辞自动调整", personaReasonText("value_display_updated"))
        assertEquals("被更有依据的新说法替换", personaReasonText("conflict_superseded_by_higher_score"))
        assertEquals("被更有依据的新说法替换", personaReasonText("superseded"))
        assertEquals("你点了重新整理，按记忆重新生成", personaReasonText("persona_rebuild"))
    }

    @Test
    fun mapsRebuildRollbackResetAndStaleItemReasons() {
        assertEquals("重新整理性格时新加入的表现", personaReasonText("rebuild_item_added"))
        assertEquals("重新整理性格时移除的表现", personaReasonText("rebuild_item_removed"))
        assertEquals("恢复旧版本后新加入的表现", personaReasonText("rollback_item_added"))
        assertEquals("恢复旧版本后移除的表现", personaReasonText("rollback_item_removed"))
        assertEquals("重置性格后新加入的表现", personaReasonText("reset_item_added"))
        assertEquals("重置性格后移除的表现", personaReasonText("reset_item_removed"))
        assertEquals("清理过时内容时新加入的表现", personaReasonText("stale_item_added"))
        assertEquals("清理过时内容时移除的表现", personaReasonText("stale_item_removed"))
    }

    @Test
    fun mapsAdditionalBackendReasonsToChinese() {
        assertEquals("重复或多余的依据已合并、过滤", personaReasonText("evidence_merged_or_filtered"))
        assertEquals("这条表现的可信程度有更新", personaReasonText("confidence_updated"))
        assertEquals("这条表现的来源标记有更新", personaReasonText("origin_updated"))
        assertEquals("依据随时间变旧，可信程度已下调", personaReasonText("stale_evidence"))
        assertEquals("长期没有新依据，已收起为过时表现", personaReasonText("stale_expired"))
        assertEquals("根据初始设定生成性格", personaReasonText("initial_profile"))
        assertEquals("这条表现的状态发生变化", personaReasonText("status_changed"))
    }

    @Test
    fun rollbackVersionPrefixMapsToChinese() {
        assertEquals("恢复到旧版本", personaReasonText("rollback_to_version_1"))
        assertEquals("恢复到旧版本", personaReasonText("rollback_to_version_12"))
        assertEquals("恢复到旧版本", personaReasonText(" rollback_to_version_3 "))
    }

    @Test
    fun unknownOrBlankReasonFallsBackToNeutralChinese() {
        assertEquals("系统根据聊天记录自动更新", personaReasonText("some_future_reason"))
        assertEquals("系统根据聊天记录自动更新", personaReasonText(""))
        assertEquals("系统根据聊天记录自动更新", personaReasonText("   "))
    }
}
