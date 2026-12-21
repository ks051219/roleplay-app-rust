package com.dragon.roleplay.ui

/** 界面显示用的阶段文案；底层仍保存旧阶段值，不改数据库和逻辑。 */
object StageLabels {
    const val DEFAULT_LABEL = "相处模式"
    private val QIMO_STAGES = listOf("客客气气", "试探着来", "摸清脾气", "能接上话", "互相照应", "不用多话")
    private val XUNFU_STAGES = QIMO_STAGES
    private val CHENFU_STAGES = QIMO_STAGES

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

    fun stages(adultLabel: String, adult: Boolean): List<String> = when (axis(adultLabel, adult)) {
        "驯服" -> XUNFU_STAGES
        "臣服" -> CHENFU_STAGES
        else -> QIMO_STAGES
    }

    fun stage(raw: String, adultLabel: String, adult: Boolean): String {
        val idx = when (raw) {
            "未服", "陌生", "生疏", "未驯", "未臣" -> 0
            "试探" -> 1
            "松动", "磨合" -> 2
            "依从", "合拍" -> 3
            "习惯" -> 4
            "自发", "自如" -> 5
            else -> return raw
        }
        return stages(adultLabel, adult).getOrElse(idx) { raw }
    }

    fun header(relationStage: String, trainingStage: String, adult: Boolean, adultLabel: String): String =
        "感情·${relation(relationStage)} ｜ ${axis(adultLabel, adult)}·${stage(trainingStage, adultLabel, adult)}"
}
