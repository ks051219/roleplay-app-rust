package com.dragon.roleplay.core

/** 深度内容模式默认隐藏与解锁的纯逻辑判定。 */
object AdultModePolicy {
    const val GLOBAL_DISABLED_HIDDEN_MESSAGE = "已关闭并隐藏深度内容设置"

    /**
     * 本机未解锁且服务器全局深度内容开关仍开着时，才需要幂等关闭全局开关。
     * 已解锁状态不自动打开全局开关，也不参与关闭。
     */
    fun shouldDisableGlobal(adultUnlocked: Boolean, serverGlobalEnabled: Boolean): Boolean =
        !adultUnlocked && serverGlobalEnabled

    /**
     * 全局深度内容开关从开→关成功后：收起深度内容设置区并重新锁定本机。
     * 关闭动作本身保持全局为关，不自动打开任何开关；再次修改需重新连点版本号 10 次解锁。
     */
    fun shouldHideAfterGlobalDisabled(wasEnabled: Boolean, nowEnabled: Boolean): Boolean =
        wasEnabled && !nowEnabled
}
