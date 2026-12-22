package com.dragon.roleplay.ui

import org.junit.Assert.assertEquals
import org.junit.Test

/** 成长页关系标签编辑的纯 JVM 测试。 */
class GrowthRelationEditTest {

    @Test
    fun displayLabel_showsOriginalValueOrSetRelationWhenBlank() {
        assertEquals("恋人", GrowthRelationEdit.displayLabel("恋人"))
        assertEquals("非空值按原值展示", " 同事 ", GrowthRelationEdit.displayLabel(" 同事 "))
        assertEquals("设置关系", GrowthRelationEdit.displayLabel(null))
        assertEquals("设置关系", GrowthRelationEdit.displayLabel(""))
        assertEquals("设置关系", GrowthRelationEdit.displayLabel("   "))
    }

    @Test
    fun limitInput_capsAt80CodePoints() {
        val long = "关".repeat(90)
        assertEquals(80, GrowthRelationEdit.limitInput(long).codePointCount(0, GrowthRelationEdit.limitInput(long).length))
        assertEquals("恋人", GrowthRelationEdit.limitInput("恋人"))

        // 正好 80 个码点不截断
        val exact = "关".repeat(79) + "😀"
        assertEquals(80, exact.codePointCount(0, exact.length))
        assertEquals(exact, GrowthRelationEdit.limitInput(exact))

        // emoji（UTF-16 代理对）按 1 个码点计：80 个保留，第 81 个截掉
        val eightyEmoji = "😀".repeat(80)
        assertEquals(160, eightyEmoji.length)
        assertEquals(80, eightyEmoji.codePointCount(0, eightyEmoji.length))
        assertEquals(eightyEmoji, GrowthRelationEdit.limitInput(eightyEmoji))
        assertEquals(eightyEmoji, GrowthRelationEdit.limitInput("😀".repeat(81)))

        // 补充平面与 BMP 混排：按码点截断，不拆开代理对
        val mixed = "关".repeat(79) + "😀😀"
        val truncated = GrowthRelationEdit.limitInput(mixed)
        assertEquals("关".repeat(79) + "😀", truncated)
        assertEquals(80, truncated.codePointCount(0, truncated.length))
    }

    @Test
    fun relationToSave_usesSameCodePointLimitAndAllowsEmptyValueToClear() {
        assertEquals("恋人", GrowthRelationEdit.relationToSave(" 恋人 "))
        assertEquals("", GrowthRelationEdit.relationToSave(""))
        assertEquals("", GrowthRelationEdit.relationToSave("   "))
        assertEquals("同".repeat(80), GrowthRelationEdit.relationToSave("同".repeat(90)))
        assertEquals("😀".repeat(80), GrowthRelationEdit.relationToSave("😀".repeat(81)))
        // 81 个码点的混合内容按同一规则截断后再 trim
        assertEquals("关".repeat(79) + "😀", GrowthRelationEdit.relationToSave("关".repeat(79) + "😀😀"))
    }
}
