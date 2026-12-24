package com.dragon.roleplay.ui

import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * 聊天状态快照展示逻辑的纯 JUnit4 测试（不依赖 org.json）。
 * 覆盖顶部「当前状态」「心情」取值优先级、列表连接、空值兜底与完整弹窗格式。
 */
class ChatStateDisplayTest {
    private fun text(name: String, label: String, value: String) =
        ChatStateItem(name, label, ChatStateValue.Text(value))

    private fun list(name: String, label: String, values: List<String>) =
        ChatStateItem(name, label, ChatStateValue.ListValue(values))

    private fun empty(name: String, label: String) =
        ChatStateItem(name, label, ChatStateValue.Empty)

    @Test
    fun currentStatus_prefersCurrentStatusOverLocationAndActivity() {
        val items = listOf(
            text("current_location", "当前地点", "酒店房间"),
            text("current_activity", "当前活动", "看窗外"),
            text("current_status", "当前状态", "刚洗完澡"),
        )
        assertEquals("刚洗完澡", ChatStateDisplay.currentStatusText(items))
    }

    @Test
    fun currentStatus_fallsBackToLocationAndActivityJoined() {
        val items = listOf(
            text("current_location", "当前地点", "酒店房间"),
            text("current_activity", "当前活动", "看窗外"),
            text("mood", "情绪", "情欲高涨"),
        )
        assertEquals("酒店房间 · 看窗外", ChatStateDisplay.currentStatusText(items))
    }

    @Test
    fun currentStatus_fallsBackToLegacyActivityName() {
        val items = listOf(
            text("current_location", "当前地点", "咖啡店"),
            text("activity", "活动", "读书"),
        )
        assertEquals("咖啡店 · 读书", ChatStateDisplay.currentStatusText(items))
    }

    @Test
    fun currentStatus_prefersCurrentActivityOverLegacyActivity() {
        val items = listOf(
            text("current_location", "当前地点", "咖啡店"),
            text("activity", "活动", "读书"),
            text("current_activity", "当前活动", "写笔记"),
        )
        assertEquals("咖啡店 · 写笔记", ChatStateDisplay.currentStatusText(items))
    }

    @Test
    fun currentStatus_usesActivityAloneWhenLocationMissing() {
        val items = listOf(text("current_activity", "当前活动", "散步"))
        assertEquals("散步", ChatStateDisplay.currentStatusText(items))
    }

    @Test
    fun currentStatus_ignoresEmptyStatusAndUsesLocation() {
        val items = listOf(
            empty("current_status", "当前状态"),
            text("current_status", "当前状态", "  "),
            text("current_location", "当前地点", "走廊"),
        )
        assertEquals("走廊", ChatStateDisplay.currentStatusText(items))
    }

    @Test
    fun currentStatus_emptyWhenNoUsableFields() {
        assertEquals("暂无", ChatStateDisplay.currentStatusText(emptyList()))
        assertEquals(
            "暂无",
            ChatStateDisplay.currentStatusText(
                listOf(
                    empty("current_status", "当前状态"),
                    empty("current_location", "当前地点"),
                    list("current_activity", "当前活动", emptyList()),
                )
            ),
        )
    }

    @Test
    fun currentStatus_listValuesJoinedWithChineseEnumerationComma() {
        val items = listOf(
            list("current_status", "当前状态", listOf("疲惫", " ", "警觉")),
            text("current_location", "当前地点", "码头"),
        )
        assertEquals("疲惫、警觉", ChatStateDisplay.currentStatusText(items))
    }

    @Test
    fun mood_returnsValueOrFallback() {
        assertEquals("情欲高涨", ChatStateDisplay.moodText(listOf(text("mood", "情绪", "情欲高涨"))))
        assertEquals("暂无", ChatStateDisplay.moodText(emptyList()))
        assertEquals("暂无", ChatStateDisplay.moodText(listOf(empty("mood", "情绪"))))
        assertEquals("暂无", ChatStateDisplay.moodText(listOf(list("mood", "情绪", emptyList()))))
        assertEquals("平静、放松", ChatStateDisplay.moodText(listOf(list("mood", "情绪", listOf("平静", "放松")))))
    }

    @Test
    fun loading_showsSyncingInsteadOfEmptyOnlyWhenNoValueAvailable() {
        assertEquals("同步中…", ChatStateDisplay.currentStatusText(emptyList(), loading = true))
        assertEquals("同步中…", ChatStateDisplay.moodText(emptyList(), loading = true))
        assertEquals("暂无", ChatStateDisplay.currentStatusText(emptyList(), loading = false))
        assertEquals("暂无", ChatStateDisplay.moodText(emptyList(), loading = false))

        val items = listOf(
            text("current_status", "当前状态", "在看书"),
            text("mood", "情绪", "平静"),
        )
        assertEquals("在看书", ChatStateDisplay.currentStatusText(items, loading = true))
        assertEquals("平静", ChatStateDisplay.moodText(items, loading = true))
    }

    @Test
    fun fullText_includesEveryItemAndMarksEmptyValues() {
        val items = listOf(
            text("current_location", "当前地点", "酒店房间"),
            empty("mood", "情绪"),
            list("tags", "标签", emptyList()),
            list("items", "物品", listOf("钥匙", "手机")),
            empty("note", "备注"),
        )
        val expected = listOf(
            "当前地点：酒店房间",
            "情绪：（空）",
            "标签：（空）",
            "物品：钥匙、手机",
            "备注：（空）",
        ).joinToString("\n")
        assertEquals(expected, ChatStateDisplay.fullText(items))
    }

    @Test
    fun fullText_fallsBackToNameWhenLabelMissing() {
        val items = listOf(
            ChatStateItem("current_status", "", ChatStateValue.Text("等待")),
            ChatStateItem("secret", "   ", ChatStateValue.Empty),
        )
        assertEquals("current_status：等待\nsecret：（空）", ChatStateDisplay.fullText(items))
    }

    @Test
    fun fullText_emptyItemsShowsNoStateVariables() {
        assertEquals("暂无当前状态项目", ChatStateDisplay.fullText(emptyList()))
    }

    @Test
    fun valueText_handlesScalarsAndBlankLists() {
        assertEquals("42", ChatStateDisplay.valueText(ChatStateValue.Text("42")))
        assertEquals("true", ChatStateDisplay.valueText(ChatStateValue.Text("true")))
        assertEquals("", ChatStateDisplay.valueText(ChatStateValue.Text("   ")))
        assertEquals("", ChatStateDisplay.valueText(ChatStateValue.ListValue(emptyList())))
        assertEquals("a、b", ChatStateDisplay.valueText(ChatStateValue.ListValue(listOf("a", "", "b"))))
    }
}
