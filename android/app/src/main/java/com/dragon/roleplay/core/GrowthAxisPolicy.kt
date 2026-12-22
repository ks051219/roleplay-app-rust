package com.dragon.roleplay.core

/** 成长轴显示策略（纯逻辑，便于 JVM 单测）。 */
object GrowthAxisPolicy {
    /** 感情轴自定义是否生效：只看是否保存为 5 阶段自定义轴，不因导入卡默认关闭深度内容而失效。 */
    fun relationCustomActive(custom: Boolean, stageCount: Int): Boolean = custom && stageCount == 5
}
