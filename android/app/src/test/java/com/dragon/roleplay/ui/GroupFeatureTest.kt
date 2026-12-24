package com.dragon.roleplay.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

class GroupFeatureTest {

    @Test
    fun featureSwitchIsOff() {
        assertFalse(GroupFeature.enabled)
    }

    @Test
    fun disabledStateFiltersGroupSearchKinds() {
        val all = listOf(
            "" to "全部", "message" to "聊天", "group_message" to "群聊",
            "diary" to "日记", "memory" to "记忆", "summary" to "摘要", "relation" to "关系",
        )
        val expected = listOf(
            "" to "全部", "message" to "聊天", "diary" to "日记",
            "memory" to "记忆", "summary" to "摘要", "relation" to "关系",
        )
        assertEquals(expected, visibleSearchKinds(all, enabled = false))
        assertEquals(all, visibleSearchKinds(all, enabled = true))
    }

    @Test
    fun disabledStateFiltersGroupResults() {
        val items = listOf("message", "group_message", "diary", "group_message", "relation")
        assertEquals(
            listOf("message", "diary", "relation"),
            filterVisibleSearchResults(items, { it }, enabled = false),
        )
        assertEquals(items, filterVisibleSearchResults(items, { it }, enabled = true))
    }
}
