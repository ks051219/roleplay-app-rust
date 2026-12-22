package com.dragon.roleplay.core

import com.dragon.roleplay.data.TheaterSession

/** 小剧场进入/退出/发送模式的纯策略，便于单测覆盖竞态与二选一规则。 */
object TheaterSessionPolicy {
    enum class TemporaryLeaveAction { NAVIGATE_NORMAL_CHAT, RESET_LOCAL_SESSION }

    /** 独立舞台路由进入 → 导航回普通聊天并清掉舞台路由；同一 ChatScreen 内进入 → 只清空本地 theaterSessionId。 */
    fun temporaryLeaveAction(startSessionId: String?): TemporaryLeaveAction =
        if (startSessionId != null) TemporaryLeaveAction.NAVIGATE_NORMAL_CHAT else TemporaryLeaveAction.RESET_LOCAL_SESSION

    /** 只读/已结束小剧场退出不弹结束选项；只有进行中的小剧场才弹二选一。 */
    fun shouldShowExitDialog(hasTheaterSession: Boolean, readOnly: Boolean): Boolean =
        hasTheaterSession && !readOnly

    /** 进入小剧场且成人状态已加载并可用时，直接进入亲密模式，不再要求点“进入亲密剧情”。 */
    fun shouldAutoIntimate(theaterSessionId: String?, growthLoaded: Boolean, nsfwActive: Boolean): Boolean =
        theaterSessionId != null && growthLoaded && nsfwActive

    /**
     * 成人状态加载中（growthLoaded=false）或短暂为 false 时不得把正在恢复的小剧场 intimate 重置；
     * 只有明确离开小剧场或成人状态确定关闭时才重置。
     */
    fun shouldResetIntimate(hasTheaterSession: Boolean, growthLoaded: Boolean, nsfwActive: Boolean): Boolean =
        !hasTheaterSession || (growthLoaded && !nsfwActive)

    /**
     * 发送模式：普通聊天固定 chat；小剧场成人可用时直接 intimate（除非余韵 afterglow），
     * 小剧场成人关闭时退回 story，不发送任何成人模式。
     */
    fun effectiveSendMode(
        theaterSessionId: String?,
        nsfwActive: Boolean,
        afterglow: Boolean,
        mode: String,
    ): String {
        val adultTheaterActive = theaterSessionId != null && nsfwActive
        return when {
            !adultTheaterActive -> if (mode == "story") "story" else "chat"
            afterglow -> "afterglow"
            else -> "intimate"
        }
    }

    /** “更多”菜单项：小剧场内显示“聊天”（点击弹退出选择），普通聊天显示“小剧场”（保持不变）。 */
    fun moreMenuLabel(hasTheaterSession: Boolean): String = if (hasTheaterSession) "聊天" else "小剧场"

    /** 普通聊天页只展示进行中的小剧场入口，不自动新建开场白。 */
    fun activeSession(sessions: List<TheaterSession>): TheaterSession? =
        sessions.firstOrNull { it.status == "active" }

    fun activeSessionId(sessions: List<TheaterSession>): String? = activeSession(sessions)?.id
}
