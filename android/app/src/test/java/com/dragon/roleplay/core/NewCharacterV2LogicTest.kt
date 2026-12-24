package com.dragon.roleplay.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NewCharacterV2LogicTest {
    @Test
    fun basicValidationRequiresNameAgeGenderAndCustomProfession() {
        assertEquals("先填名字，或者点「让 AI 起名」",
            NewCharacterV2Policy.validateBasic("", "24", "女", CHARACTER_PROFESSION_AI, "", emptyList()))
        assertEquals("年龄要填 1–130 之间的数字",
            NewCharacterV2Policy.validateBasic("林夏", "0", "女", CHARACTER_PROFESSION_AI, "", emptyList()))
        assertEquals("先选她的性别",
            NewCharacterV2Policy.validateBasic("林夏", "24", "", CHARACTER_PROFESSION_AI, "", emptyList()))
        assertEquals("自己写职业时，请填上职业方向",
            NewCharacterV2Policy.validateBasic("林夏", "24", "女", CHARACTER_PROFESSION_CUSTOM, "", emptyList()))
        assertNull(NewCharacterV2Policy.validateBasic(
            "林夏", "24", "女", CHARACTER_PROFESSION_CUSTOM, "摄影师", listOf("慢热", "直率")))
    }

    @Test
    fun personalitySelectionStopsAtThreeAndCanBeToggledOff() {
        var selected = emptyList<String>()
        listOf("温柔", "慢热", "直率", "高冷").forEach { selected = NewCharacterV2Policy.togglePersonality(selected, it) }
        assertEquals(listOf("温柔", "慢热", "直率"), selected)
        selected = NewCharacterV2Policy.togglePersonality(selected, "慢热")
        assertEquals(listOf("温柔", "直率"), selected)
        selected = NewCharacterV2Policy.togglePersonality(selected, "阳光")
        assertEquals(listOf("温柔", "直率", "阳光"), selected)
    }

    @Test
    fun seedValidationAllowsEmptyAnchorsAndCapsTraitsAtFive() {
        assertNull(NewCharacterV2Policy.validateSeed("林夏", "24", "女", listOf("慢热", "嘴硬心软"), emptyList()))
        assertEquals("初始性格要填 1–5 个",
            NewCharacterV2Policy.validateSeed("林夏", "24", "女", emptyList(), emptyList()))
        assertEquals("初始性格要填 1–5 个",
            NewCharacterV2Policy.validateSeed("林夏", "24", "女", listOf("一", "二", "三", "四", "五", "六"), emptyList()))
        assertEquals("初始性格不要重复",
            NewCharacterV2Policy.validateSeed("林夏", "24", "女", listOf("慢热", "慢热"), emptyList()))
        assertEquals("最多选 9 个固定设定",
            NewCharacterV2Policy.validateSeed("林夏", "24", "女", listOf("慢热"), (1..10).map { "固定$it" }))
        assertEquals(listOf("温柔", "慢热", "直率", "阳光", "高冷"),
            NewCharacterV2Policy.cleanTraits(listOf(" 温柔 ", "", "温柔", "慢热", "直率", "阳光", "高冷")))
    }

    @Test
    fun anchorCandidatesSplitBoundariesLikeServerAndKeepCommaFieldsWhole() {
        val traits = listOf("慢热", "嘴硬心软")
        val speech = "话不多，偶尔嘴硬"
        val boundaries = "不接受被命令；不喜欢被冷落,不能欺骗、随便碰；"
        val weakness = "嘴上说不在乎，其实怕被丢下"
        val attitude = "表面淡淡的，但会记住你的习惯"
        val candidates = NewCharacterV2Policy.anchorCandidates(traits, speech, boundaries, weakness, attitude)
        assertEquals(
            listOf("慢热", "嘴硬心软", speech, "不接受被命令", "不喜欢被冷落", "不能欺骗", "随便碰",
                weakness, attitude),
            candidates,
        )
        // 带逗号的完整候选先精确命中，不能被拆成片段或被丢掉。
        val raw = listOf(speech, weakness, attitude, "不接受被命令；不喜欢被冷落", "话不多")
        assertEquals(
            listOf(speech, weakness, attitude, "不接受被命令", "不喜欢被冷落"),
            NewCharacterV2Policy.matchSeedAnchors(raw, traits, speech, boundaries, weakness, attitude),
        )
        // 仅底线候选允许片段 fallback；说话方式片段不能命中。
        assertEquals(
            listOf("不接受被命令", "不能欺骗"),
            NewCharacterV2Policy.matchSeedAnchors(listOf("不接受被命令、不能欺骗"), traits, speech, boundaries, weakness, attitude),
        )
        assertEquals("abc", NewCharacterV2Policy.matchSeedAnchors(listOf("  ＡＢＣ  "), listOf("abc"), "", "", "", "").single())
    }

    @Test
    fun boundaryAnchorSyncDropsRemovedFragmentsAndKeepsRemainingOnes() {
        val speech = "话不多，偶尔嘴硬"
        val oldAnchors = listOf("慢热", "不接受被命令", "不喜欢被冷落", speech)
        assertEquals(
            listOf("慢热", "不接受被命令", speech),
            NewCharacterV2Policy.syncBoundaryAnchors(oldAnchors, "不接受被命令；不喜欢被冷落", "不接受被命令；不允许欺骗"),
        )
        assertEquals(
            listOf("慢热", "不接受被命令"),
            NewCharacterV2Policy.syncBoundaryAnchors(listOf("慢热", "不接受被命令", "不喜欢被冷落"), "不接受被命令,不喜欢被冷落", "不接受被命令；喜欢安静"),
        )
    }

    @Test
    fun inspirationPersonalitiesKeepOnlyVisibleOptionsAndAtMostThree() {
        val cleaned = NewCharacterV2Policy.sanitizeInspirationPersonalities(
            listOf("神秘", "慢热", "未知", "慢热", "直率", "高冷", "阳光"))
        assertEquals(listOf("慢热", "直率", "高冷"), cleaned)
        assertEquals("", NewCharacterV2Policy.resolvedProfession(CHARACTER_PROFESSION_AI, "摄影师"))
        assertEquals("摄影师", NewCharacterV2Policy.resolvedProfession(CHARACTER_PROFESSION_CUSTOM, "摄影师"))
        assertEquals("医生", NewCharacterV2Policy.resolvedProfession("医生", "摄影师"))
    }

    @Test
    fun draftCodecRoundTripsAllFieldsAndRestoresStep() {
        val draft = NewCharacterDraft(
            step = 2, name = "林夏", ageText = "24", gender = "女", relation = "同事",
            personalities = listOf("慢热", "嘴硬心软"), professionChoice = CHARACTER_PROFESSION_CUSTOM,
            professionCustom = "古画修复师", supplement = "话不多\n总记得小事", identity = "古画修复师",
            traits = listOf("慢热", "嘴硬心软", "直率"), speechStyle = "话不多，偶尔嘴硬",
            boundaries = "不接受被命令", weakness = "怕被丢下", initialAttitude = "表面淡淡的",
            anchors = listOf("慢热", "不接受被命令"),
        )
        val encoded = NewCharacterDraftCodec.encode(draft)
        val restored = NewCharacterDraftCodec.decode(encoded)
        assertEquals(draft, restored)
        assertNotNull(restored)
    }

    @Test
    fun draftCodecRejectsBrokenOrEmptyData() {
        assertNull(NewCharacterDraftCodec.decode(null))
        assertNull(NewCharacterDraftCodec.decode(""))
        assertNull(NewCharacterDraftCodec.decode("not-a-draft"))
        assertNull(NewCharacterDraftCodec.decode("v2.bad"))
        assertTrue(NewCharacterDraftCodec.encode(NewCharacterDraft()).startsWith("v2."))
    }
}
