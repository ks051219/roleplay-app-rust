package com.dragon.roleplay.ui

/** 状态快照中的单个变量值（已从 JSON 解出，纯 Kotlin 数据，不依赖 org.json，便于单测）。 */
internal sealed class ChatStateValue {
    /** 空值：null、空串、空列表等。 */
    object Empty : ChatStateValue()
    data class Text(val text: String) : ChatStateValue()
    data class ListValue(val items: List<String>) : ChatStateValue()
}

/** 状态快照里的一项变量：name 用于取值，label 用于完整查看弹窗显示。 */
internal data class ChatStateItem(
    val name: String,
    val label: String,
    val value: ChatStateValue,
)

/**
 * 聊天状态快照的纯 Kotlin 展示逻辑：
 * - 顶部状态栏只取「当前状态」「心情」两项；
 * - 完整查看弹窗输出全部变量（包括空值项）。
 */
internal object ChatStateDisplay {
    const val EMPTY_VALUE = "暂无"
    const val SYNCING_VALUE = "同步中…"
    const val EMPTY_ITEM = "（空）"
    const val EMPTY_DIALOG = "暂无当前状态项目"

    /** 单个值的展示文本；空值返回空串。列表用「、」连接并过滤空项，空列表视为空。 */
    fun valueText(value: ChatStateValue): String = when (value) {
        is ChatStateValue.ListValue -> value.items
            .map { it.trim() }
            .filter { it.isNotEmpty() }
            .joinToString("、")
        is ChatStateValue.Text -> value.text.trim()
        ChatStateValue.Empty -> ""
    }

    /** 完整弹窗中单个值的展示文本：空值或空列表标「（空）」。 */
    fun dialogValueText(value: ChatStateValue): String =
        valueText(value).ifEmpty { EMPTY_ITEM }

    private fun firstNonEmpty(items: List<ChatStateItem>, names: List<String>): String {
        for (name in names) {
            for (item in items) {
                if (item.name == name) {
                    val text = valueText(item.value)
                    if (text.isNotEmpty()) return text
                }
            }
        }
        return ""
    }

    /**
     * 顶部左栏「当前状态」的值：
     * 优先 current_status 的非空值；否则取 current_location，非空的 current_activity（或 activity）用「 · 」连在后面；
     * 都为空的显示「暂无」。
     */
    fun currentStatusText(items: List<ChatStateItem>, loading: Boolean = false): String {
        val status = firstNonEmpty(items, listOf("current_status"))
        if (status.isNotEmpty()) return status
        val location = firstNonEmpty(items, listOf("current_location"))
        val activity = firstNonEmpty(items, listOf("current_activity", "activity"))
        val value = listOf(location, activity)
            .filter { it.isNotEmpty() }
            .joinToString(" · ")
        return when {
            value.isNotEmpty() -> value
            loading -> SYNCING_VALUE
            else -> EMPTY_VALUE
        }
    }

    /** 顶部右栏「心情」的值：取 mood，非空才显示；请求中无值时显示「同步中…」，否则「暂无」。 */
    fun moodText(items: List<ChatStateItem>, loading: Boolean = false): String {
        val mood = firstNonEmpty(items, listOf("mood"))
        return when {
            mood.isNotEmpty() -> mood
            loading -> SYNCING_VALUE
            else -> EMPTY_VALUE
        }
    }

    /** 完整查看弹窗文本：输出全部 items，空值标「（空）」，label 缺失回退 name；无 items 显示「暂无状态变量」。 */
    fun fullText(items: List<ChatStateItem>): String {
        if (items.isEmpty()) return EMPTY_DIALOG
        return items.joinToString("\n") { item ->
            val label = item.label.trim().ifEmpty { item.name.trim() }
            "$label：${dialogValueText(item.value)}"
        }.ifBlank { EMPTY_DIALOG }
    }
}
