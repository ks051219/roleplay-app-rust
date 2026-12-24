package com.dragon.roleplay.data

/**
 * 酒馆角色卡导入的纯规则（可在 JVM 单测直接验证）：
 * 世界书三选一、PNG 头像选项可见性、深度提示角色归一化、导入资料展示。
 */
object TavernImportPolicy {
    const val MODE_CARD = "card"
    const val MODE_EXTERNAL = "external"
    const val MODE_MERGE = "merge"

    val modes: List<Pair<String, String>> = listOf(
        MODE_CARD to "只用卡内",
        MODE_EXTERNAL to "只用外部",
        MODE_MERGE to "两者合并",
    )

    /** 外部文件未选时，无论界面选了什么，都按只用卡内处理。 */
    fun effectiveWorldMode(mode: String, hasExternal: Boolean): String {
        if (!hasExternal) return MODE_CARD
        return when (mode.trim()) {
            MODE_EXTERNAL -> MODE_EXTERNAL
            MODE_MERGE -> MODE_MERGE
            else -> MODE_CARD
        }
    }

    fun worldModeLabel(mode: String): String =
        modes.firstOrNull { it.first == mode }?.second ?: "只用卡内"

    /** 仅 PNG 角色卡显示“用卡面 PNG 作头像”，JSON 卡不显示。 */
    fun showCardAvatarOption(isPng: Boolean): Boolean = isPng

    /** 深度提示 role → 世界书深度插入角色；未知值按 system（与后端一致）。 */
    fun normalizeDepthRole(raw: String): String = when (raw.trim().lowercase()) {
        "user", "1" -> "user"
        "assistant", "2" -> "assistant"
        else -> "system"
    }

    data class WorldbookSummary(val entries: Int = 0, val disabled: Int = 0)

    /** 按最终生效模式汇总将导入的世界书条目（合并时相加；外部未选回退卡内）。 */
    fun worldbookSummary(
        mode: String,
        cardEntries: Int, cardDisabled: Int,
        externalEntries: Int, externalDisabled: Int,
        hasExternal: Boolean,
    ): WorldbookSummary {
        return when (effectiveWorldMode(mode, hasExternal)) {
            MODE_EXTERNAL -> WorldbookSummary(externalEntries, externalDisabled)
            MODE_MERGE -> WorldbookSummary(cardEntries + externalEntries, cardDisabled + externalDisabled)
            else -> WorldbookSummary(cardEntries, cardDisabled)
        }
    }
}
