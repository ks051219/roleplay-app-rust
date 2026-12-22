package com.dragon.roleplay.ui

import com.dragon.roleplay.data.normalizeObjectificationLevel
import com.dragon.roleplay.data.normalizeSexDescription
import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * 词库弹窗保存回写逻辑的纯函数测试。
 * 只验证字段映射和“以服务器整理结果为准”的决策，不依赖 org.json、Compose 或 Android 设备。
 */
class SettingsLexiconLogicTest {

    @Test
    fun resolvedLexiconAfterSave_prefersServerNormalizedPatchValue() {
        val shown = resolvedLexiconAfterSave(
            fromPatch = "词一；词二；词三",
            fromRefresh = "旧值",
            draft = " 词一 ;词二\n词三 ",
        )
        assertEquals("词一；词二；词三", shown)
    }

    @Test
    fun resolvedLexiconAfterSave_usesRefreshedSettingsWhenPatchResponseHasNoLexiconField() {
        val shown = resolvedLexiconAfterSave(
            fromPatch = null,
            fromRefresh = "词一；词二",
            draft = "词一\n词二",
        )
        assertEquals("词一；词二", shown)
    }

    @Test
    fun resolvedLexiconAfterSave_keepsEmptyServerValueInsteadOfFallingBack() {
        // 空字符串是合法的服务器整理结果（清空词库），必须优先于刷新值和草稿。
        assertEquals("", resolvedLexiconAfterSave(fromPatch = "", fromRefresh = "旧值", draft = "草稿"))
        assertEquals("", resolvedLexiconAfterSave(fromPatch = null, fromRefresh = "", draft = "草稿"))
    }

    @Test
    fun resolvedLexiconAfterSave_fallsBackToDraftWhenPatchAndRefreshLackLexicon() {
        val shown = resolvedLexiconAfterSave(
            fromPatch = null,
            fromRefresh = null,
            draft = "词一;词二",
        )
        assertEquals("词一;词二", shown)
    }

    @Test
    fun newLevelsMapLegacyValuesToCardAndKeepDefaults() {
        assertEquals("standard", normalizeSexDescription(null))
        assertEquals("standard", normalizeSexDescription(""))
        assertEquals("subtle", normalizeSexDescription("subtle"))
        assertEquals("standard", normalizeSexDescription("standard"))
        assertEquals("card", normalizeSexDescription("card"))
        assertEquals("card", normalizeSexDescription("explicit"))
        assertEquals("card", normalizeSexDescription("detailed"))
        assertEquals("off", normalizeObjectificationLevel(null))
        assertEquals("off", normalizeObjectificationLevel(""))
        assertEquals("light", normalizeObjectificationLevel("light"))
        assertEquals("card", normalizeObjectificationLevel("card"))
        assertEquals("card", normalizeObjectificationLevel("medium"))
        assertEquals("card", normalizeObjectificationLevel("heavy"))
    }

}
