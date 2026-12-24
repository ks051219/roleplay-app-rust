package com.dragon.roleplay.ui

import com.dragon.roleplay.data.MAX_PROVIDER_FALLBACKS
import com.dragon.roleplay.data.ProviderChannel
import com.dragon.roleplay.data.ProviderProfile
import com.dragon.roleplay.data.normalizeFallbackProfiles
import com.dragon.roleplay.data.parseFallbackProfiles
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 中转站「备用站」纯逻辑测试：fallback_profiles 字段归一化、选择顺序、上限与展示文案。
 * 不依赖 Compose 运行时或 Android 设备。
 */
class ProviderFallbackLogicTest {

    private fun profile(name: String, fallbackProfiles: List<String> = emptyList()) = ProviderProfile(
        name = name,
        type = "openai",
        baseUrl = "https://api.example.com",
        apiKeyEnv = "MAIN_API_KEY",
        defaultModel = "model-a",
        timeoutS = 60.0,
        supportsJsonSchema = false,
        apiKeyConfigured = true,
        stream = true,
        maxTokensField = "max_tokens",
        reasoningPassthrough = false,
        extraHeaders = "",
        fallbackProfiles = fallbackProfiles,
    )

    // ---- fallback_profiles 字段解析（数组值 -> 名称列表） ----

    @Test
    fun parseFallbackProfiles_jsonArrayValues_keepOrderAndDropInvalid() {
        val raw: List<Any?> = listOf(" backup-a ", "", "  ", null, 42, "backup-b", "backup-a")

        val parsed = parseFallbackProfiles(raw, selfName = "main")

        assertEquals(listOf("backup-a", "backup-b"), parsed)
    }

    @Test
    fun parseFallbackProfiles_missingOrEmptyArray_isEmptyList() {
        assertEquals(emptyList<String>(), parseFallbackProfiles(emptyList<Any?>(), selfName = "main"))
    }

    @Test
    fun parseFallbackProfiles_excludesSelfAndCapsAtThree() {
        val raw: List<Any?> = listOf("self", "a", "b", "c", "d")

        val parsed = parseFallbackProfiles(raw, selfName = "self")

        assertEquals(listOf("a", "b", "c"), parsed)
        assertEquals(3, MAX_PROVIDER_FALLBACKS)
    }

    // ---- 构造兼容性 ----

    @Test
    fun providerProfile_defaultFallbackIsEmpty_andExplicitOrderKept() {
        assertTrue(profile("main").fallbackProfiles.isEmpty())
        assertEquals(listOf("b", "c"), profile("main", listOf("b", "c")).fallbackProfiles)
        assertFalse(profile("main").thinkingDisabled)
    }

    @Test
    fun providerChannel_existingPositionalConstructorStillCompiles_andFallbackDefaultsEmpty() {
        val channel = ProviderChannel(
            "main", "openai", "https://api.example.com", "MAIN_API_KEY",
            "model-a", 60.0, false, true,
        )

        assertTrue(channel.fallbackProfiles.isEmpty())
        assertNull(channel.profile)
        assertTrue(channel.stream)
        assertFalse(channel.thinkingDisabled)
    }

    // ---- 归一化 ----

    @Test
    fun normalizeFallbackProfiles_trimDedupDropSelfAndCap() {
        val normalized = normalizeFallbackProfiles(
            listOf(" a ", "", "a", "self", "b", "c", "d"), selfName = "self",
        )

        assertEquals(listOf("a", "b", "c"), normalized)
    }

    @Test
    fun normalizeFallbackProfiles_customLimitAndEmptyPrefix() {
        assertEquals(listOf("a"), normalizeFallbackProfiles(listOf("a", "b", "c"), limit = 1))
        assertEquals(emptyList<String>(), normalizeFallbackProfiles(listOf("", "  "), limit = 3))
    }

    // ---- 选择顺序、上限、去重 ----

    @Test
    fun toggleFallbackProfile_appendsInSelectionOrder() {
        var selected = toggleFallbackProfile(emptyList(), "a")
        selected = toggleFallbackProfile(selected, "b")
        selected = toggleFallbackProfile(selected, "c")

        assertEquals(listOf("a", "b", "c"), selected)
    }

    @Test
    fun toggleFallbackProfile_unselectKeepsRemainingOrder_andReselectGoesLast() {
        var selected = listOf("a", "b", "c")

        selected = toggleFallbackProfile(selected, "b")
        assertEquals(listOf("a", "c"), selected)

        selected = toggleFallbackProfile(selected, "b")
        assertEquals(listOf("a", "c", "b"), selected)
    }

    @Test
    fun toggleFallbackProfile_atLimitCannotAddMore() {
        val selected = listOf("a", "b", "c")

        val after = toggleFallbackProfile(selected, "d")

        assertEquals(selected, after)
    }

    @Test
    fun toggleFallbackProfile_ignoresBlank_andExistingNameTogglesInsteadOfDuplicating() {
        val selected = listOf("a", "b")

        assertEquals(selected, toggleFallbackProfile(selected, "  "))
        assertEquals(listOf("b"), toggleFallbackProfile(selected, " a "))
    }

    // ---- 候选列表 ----

    @Test
    fun fallbackCandidatesFor_excludesSelfBlankAndDuplicates() {
        val candidates = fallbackCandidatesFor(
            allNames = listOf("main", " backup-a ", "", "backup-b", "backup-a"),
            selfName = "main",
            selected = emptyList(),
        )

        assertEquals(listOf("backup-a", "backup-b"), candidates)
    }

    @Test
    fun fallbackCandidatesFor_newProfileListsAllExistingProfiles() {
        val candidates = fallbackCandidatesFor(
            allNames = listOf("main", "backup"),
            selfName = null,
            selected = emptyList(),
        )

        assertEquals(listOf("main", "backup"), candidates)
    }

    @Test
    fun fallbackCandidatesFor_onlySelfIsEmpty_butNewProfileSeesIt() {
        assertTrue(fallbackCandidatesFor(listOf("main"), selfName = "main", selected = emptyList()).isEmpty())
        assertEquals(
            listOf("main"),
            fallbackCandidatesFor(listOf("main"), selfName = null, selected = emptyList()),
        )
    }

    @Test
    fun fallbackCandidatesFor_keepsSelectedNameMissingFromListForUnselect() {
        val candidates = fallbackCandidatesFor(
            allNames = listOf("main", "b"),
            selfName = "main",
            selected = listOf("gone", "main"),
        )

        assertEquals(listOf("b", "gone"), candidates)
    }

    // ---- 展示文案 ----

    @Test
    fun fallbackSummaryText_emptyShowsNoFallback_andNonEmptyShowsArrowOrder() {
        assertEquals("无备用 AI 服务", fallbackSummaryText(emptyList()))
        assertEquals("备用 AI 服务：A → B", fallbackSummaryText(listOf("A", "B")))
    }
}
