package com.dragon.roleplay.ui

/** 消息搜索结果命中后的处理方式。 */
internal sealed interface MessageOpenTarget {
    /** 目标就在当前已打开的会话中：设置 pendingTarget 走定位、滚动和高亮。 */
    data object LocateCurrent : MessageOpenTarget
    /** 目标属于其他会话：跳转到对应路由（舞台或普通聊天）。 */
    data class Open(val route: String) : MessageOpenTarget
}

/**
 * 将一条消息搜索结果分流到当前页定位或目标会话路由。
 * - chatId 与当前会话相同：直接在当前页定位（舞台/普通均适用）。
 * - chatKind=theater：进入舞台路由并携带目标消息。
 * - 其余：进入普通聊天路由并携带 chat 参数，供 around 精确查找旧普通会话。
 * - chatId 缺失：沿用普通聊天路由，只带目标消息。
 */
internal fun messageOpenTarget(
    characterId: String?,
    messageId: String?,
    chatId: String?,
    chatKind: String?,
    currentChatId: String? = null,
): MessageOpenTarget? {
    if (characterId.isNullOrBlank() || messageId.isNullOrBlank()) return null
    if (!chatId.isNullOrBlank() && chatId == currentChatId) return MessageOpenTarget.LocateCurrent
    if (!chatId.isNullOrBlank() && chatKind == "theater") {
        return MessageOpenTarget.Open(Routes.stageChat(characterId, chatId, messageId))
    }
    return MessageOpenTarget.Open(Routes.chat(characterId, messageId, chatId))
}
