package com.dragon.roleplay.ui

import com.dragon.roleplay.core.GrowthStageMapping

/** 界面显示用的阶段文案；底层仍保存旧阶段值，不改数据库和逻辑。 */
object StageLabels {
    const val DEFAULT_LABEL = "默契"

    const val RELATION_AXIS = "感情阶段"
    fun relation(raw: String): String = when (raw) {
        "初识" -> "初见心动"
        "熟悉" -> "试探靠近"
        "亲近" -> "暧昧亲近"
        "信任" -> "信任交付"
        "依赖" -> "依赖相守"
        else -> raw
    }
    fun relationStages(): List<String> = listOf("初见心动", "试探靠近", "暧昧亲近", "信任交付", "依赖相守")

    fun axis(adultLabel: String, adult: Boolean): String = DEFAULT_LABEL

    fun stages(adultLabel: String, adult: Boolean): List<String> =
        GrowthStageMapping.displayStages("training", null)

    fun stage(raw: String, adultLabel: String, adult: Boolean): String =
        GrowthStageMapping.displayValue("training", null, raw, null)

    fun header(relationStage: String, trainingStage: String, adult: Boolean, adultLabel: String): String =
        "关系·${relation(relationStage)} ｜ ${axis(adultLabel, adult)}·${stage(trainingStage, adultLabel, adult)}"
}
