package com.dragon.roleplay.data

/** 快捷回复：按角色存本机；短按发送、长按填入输入框、再进管理页编辑。 */
data class QuickReply(
    val id: String,
    val title: String,
    val content: String,
    /** 自动执行方式：none 不自动 / opening 开场一次 / every_turn 每轮。旧数据缺省 none。 */
    val autoTrigger: String = AUTO_NONE,
) {
    companion object {
        const val AUTO_NONE = "none"
        const val AUTO_OPENING = "opening"
        const val AUTO_EVERY_TURN = "every_turn"

        fun normalizeAutoTrigger(value: String?): String = when (value) {
            AUTO_OPENING -> AUTO_OPENING
            AUTO_EVERY_TURN -> AUTO_EVERY_TURN
            else -> AUTO_NONE
        }
    }
}
