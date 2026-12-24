package com.dragon.roleplay.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** 成长轴显示文案与接口/存储值映射的纯 JVM 测试。 */
class GrowthStageMappingTest {

    @Test
    fun defaultDisplayStagesAndManualValuesUseCanonicalStorageNames() {
        assertEquals(
            listOf("还不想说", "偶尔说一点", "愿意试试看", "比较放松", "愿意都说"),
            GrowthStageMapping.displayStages("heart", null),
        )
        assertEquals(
            listOf("紧闭着", "留着缝", "试着打开", "暂不设防", "坦然敞开"),
            GrowthStageMapping.actualStages("heart", null),
        )
        assertEquals(
            listOf("紧闭着", "留着缝", "试着打开", "暂不设防", "坦然敞开"),
            (0..4).map { GrowthStageMapping.manualStageValue("heart", null, it).orEmpty() },
        )
        assertEquals(
            listOf("还没动心", "开始留意", "心动了", "放下戒备", "主动靠近", "彼此交心"),
            GrowthStageMapping.displayStages("guide", null),
        )
        assertEquals(
            listOf("未动心", "留意", "心动", "失守", "主动靠近", "完全攻略"),
            (0..5).map { GrowthStageMapping.manualStageValue("guide", null, it).orEmpty() },
        )
        assertEquals(
            listOf("客客气气", "试探着来", "摸清脾气", "能接上话", "互相照应", "不用多话"),
            GrowthStageMapping.actualStages("training", null),
        )
    }

    @Test
    fun customAxisUsesItsOwnStageNamesAndDefaultDisplayMapsOnlyForDefaultAxes() {
        val customHeart = GrowthAxisValue(
            name = "慢慢靠近",
            custom = true,
            stages = listOf(
                GrowthAxisStageValue("不想说话"),
                GrowthAxisStageValue("偶尔开口"),
                GrowthAxisStageValue("愿意说一点"),
                GrowthAxisStageValue("比较放松"),
                GrowthAxisStageValue("什么都说"),
            ),
        )
        assertEquals(
            listOf("不想说话", "偶尔开口", "愿意说一点", "比较放松", "什么都说"),
            GrowthStageMapping.displayStages("heart", customHeart),
        )
        assertEquals("偶尔开口", GrowthStageMapping.manualStageValue("heart", customHeart, 1))
        assertEquals("慢慢靠近", GrowthStageMapping.displayAxisName("heart", customHeart))

        val defaultHeart = GrowthStageMapping.editorSeed("heart", null)
        assertEquals("心门", defaultHeart.name)
        assertEquals(listOf("紧闭着", "留着缝", "试着打开", "暂不设防", "坦然敞开"), defaultHeart.stages.map { it.name })
        assertEquals("不想说话", GrowthStageMapping.editorSeed("heart", customHeart).stages.first().name)
        val defaultGuide = GrowthStageMapping.editorSeed("guide", null)
        assertEquals("攻略进度", defaultGuide.name)
        assertEquals("未动心", defaultGuide.stages.first().name)
        // 服务端把未编辑的默认轴归一成 custom=true 后，界面仍按默认轴显示新文案。
        val normalizedDefault = GrowthAxisValue(
            name = "心门",
            custom = true,
            stages = GrowthStageMapping.canonicalStages("heart").map { GrowthAxisStageValue(it) },
        )
        assertEquals(
            listOf("还不想说", "偶尔说一点", "愿意试试看", "比较放松", "愿意都说"),
            GrowthStageMapping.displayStages("heart", normalizedDefault),
        )
        assertEquals("心里话", GrowthStageMapping.displayAxisName("heart", normalizedDefault))
    }

    @Test
    fun uneditedAxesPayloadKeepsServerObjectsAndMissingAxesFallBackToCanonicalDefaults() {
        val training = GrowthAxisValue(
            name = "相处模式",
            custom = false,
            stages = GrowthStageMapping.canonicalStages("training").map { GrowthAxisStageValue(it, "原有说明") },
        )
        val heart = GrowthAxisValue(
            name = "心门",
            custom = true,
            stages = listOf(GrowthAxisStageValue("紧闭着", "一"), GrowthAxisStageValue("留着缝", "二")),
        )
        val relation = GrowthAxisValue(
            name = "感情阶段",
            custom = false,
            stages = GrowthStageMapping.canonicalStages("relation").map { GrowthAxisStageValue(it) },
        )
        val guide = GrowthAxisValue(
            name = "攻略进度",
            custom = false,
            stages = GrowthStageMapping.canonicalStages("guide").map { GrowthAxisStageValue(it) },
        )
        val current = GrowthAxesValue(training, heart, relation, guide)
        val payload = GrowthStageMapping.buildAxesPayload(
            current,
            editedAxis = "guide",
            editedName = "新的进展",
            editedStages = listOf(GrowthAxisStageValue("开始", "起点"), GrowthAxisStageValue("靠近", "继续")),
        )
        assertEquals(training, payload.training)
        assertEquals(heart, payload.heart)
        assertEquals(relation, payload.relation)
        assertEquals("新的进展", payload.guide.name)
        assertTrue(payload.guide.custom)
        assertEquals(listOf("开始", "靠近"), payload.guide.stages.map { it.name })

        val missing = GrowthStageMapping.buildAxesPayload(
            null,
            editedAxis = "heart",
            editedName = "新的心门",
            editedStages = listOf(GrowthAxisStageValue("甲"), GrowthAxisStageValue("乙")),
        )
        assertEquals("相处模式", missing.training.name)
        assertFalse(missing.training.custom)
        assertEquals("客客气气", missing.training.stages.first().name)
        assertEquals("攻略进度", missing.guide.name)
        assertFalse(missing.guide.custom)
        assertEquals("未动心", missing.guide.stages.first().name)
        assertEquals("新的心门", missing.heart.name)
        assertTrue(missing.heart.custom)
    }
}
