package com.dragon.roleplay.ui

/** 群聊功能总开关：当前关闭，只隐藏入口/路由，不删除后端数据，恢复时改为 true。 */
object GroupFeature {
    const val enabled: Boolean = false
}

/** 搜索类别过滤：关闭态隐藏 group_message 类别；显式暴露 enabled 便于单测。 */
internal fun visibleSearchKinds(
    all: List<Pair<String, String>>,
    enabled: Boolean = GroupFeature.enabled,
): List<Pair<String, String>> =
    if (enabled) all else all.filterNot { it.first == "group_message" }

/** 搜索结果过滤：关闭态丢弃 group_message 条目，避免展示与跳转。 */
internal fun <T> filterVisibleSearchResults(
    items: List<T>,
    kindOf: (T) -> String,
    enabled: Boolean = GroupFeature.enabled,
): List<T> =
    if (enabled) items else items.filterNot { kindOf(it) == "group_message" }
