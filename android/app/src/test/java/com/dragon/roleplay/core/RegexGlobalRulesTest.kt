package com.dragon.roleplay.core

import com.dragon.roleplay.data.RegexRule
import com.dragon.roleplay.data.RegexRulesLoadState
import com.dragon.roleplay.data.applyRegexRules
import com.dragon.roleplay.data.canEditRegexRules
import com.dragon.roleplay.data.mergeRegexRules
import com.dragon.roleplay.data.regexRulesSaveBlockedMessage
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** 全局正则 + 角色正则的纯逻辑测试（不依赖 Android Context/org.json）。 */
class RegexGlobalRulesTest {
    // 模拟“隐藏正文时间”样式规则（scope=all，去掉全角括号内的时间）。
    private val hideTime = RegexRule("time", "隐藏正文时间", "（\\d{1,2}:\\d{2}）", "", "all", true)

    @Test
    fun regexLoadStatesBlockEditingAndSavingUntilLoaded() {
        // 未加载（IDLE/加载中/加载失败）都不能当作已加载，也不能保存/编辑。
        for (state in listOf(RegexRulesLoadState.IDLE, RegexRulesLoadState.LOADING, RegexRulesLoadState.FAILED)) {
            assertFalse("$state 不应允许编辑", canEditRegexRules(state))
            assertNotNull("$state 保存必须给出拦截提示", regexRulesSaveBlockedMessage(state))
        }
        // 只有成功加载后才允许编辑/保存。
        assertTrue(canEditRegexRules(RegexRulesLoadState.LOADED))
        assertNull(regexRulesSaveBlockedMessage(RegexRulesLoadState.LOADED))
        assertEquals("规则还在加载，请稍后再试", regexRulesSaveBlockedMessage(RegexRulesLoadState.LOADING))
        assertEquals("规则加载失败，请先重试加载", regexRulesSaveBlockedMessage(RegexRulesLoadState.FAILED))
        assertEquals("规则尚未加载，请稍后再试", regexRulesSaveBlockedMessage(RegexRulesLoadState.IDLE))
    }

    @Test
    fun mergePutsGlobalRulesBeforeCharacterRules() {
        val global = listOf(RegexRule("g", "全局", "甲", "乙", "assistant", true))
        val character = listOf(RegexRule("c", "角色", "乙", "丙", "assistant", true))
        val merged = mergeRegexRules(global, character)
        assertEquals(listOf("g", "c"), merged.map { it.id })
        // 只有全局先执行（甲→乙）再角色（乙→丙）才得到丙；反过来是乙。
        assertEquals("丙", applyRegexRules("甲", "assistant", merged))
    }

    @Test
    fun characterRulesAreIsolatedWhileGlobalAppliesToEveryCharacter() {
        val global = listOf(hideTime)
        val rulesA = listOf(RegexRule("a", "角色A", "她", "小A", "assistant", true))
        val rulesB = listOf(RegexRule("b", "角色B", "她", "小B", "assistant", true))
        val text = "她（23:47）"
        // 全局对每个角色都生效，角色专属规则只合并自己角色的列表。
        assertEquals("小A", applyRegexRules(text, "assistant", mergeRegexRules(global, rulesA)))
        assertEquals("小B", applyRegexRules(text, "assistant", mergeRegexRules(global, rulesB)))
        assertEquals("她", applyRegexRules(text, "assistant", mergeRegexRules(global, emptyList())))
    }

    @Test
    fun hideBodyTimeRuleWorksFromGlobalOrCharacterSourceAndDuplicateIsIdempotent() {
        val plain = "她看了眼手机（23:47），把屏幕扣在桌上。"
        val hidden = "她看了眼手机，把屏幕扣在桌上。"
        val fromGlobal = mergeRegexRules(listOf(hideTime), emptyList())
        val fromCharacter = mergeRegexRules(emptyList(), listOf(hideTime))

        assertEquals(hidden, applyRegexRules(plain, "assistant", fromGlobal))
        assertEquals(hidden, applyRegexRules(plain, "assistant", fromCharacter))
        // scope=all 保持原语义：用户消息同样被替换。
        assertEquals("她", applyRegexRules("她（23:47）", "user", fromGlobal))
        assertEquals("她", applyRegexRules("她（23:47）", "user", fromCharacter))
        // 全局与角色同时保留同一条旧“隐藏正文时间”规则，重复执行结果不变。
        assertEquals(hidden, applyRegexRules(plain, "assistant", mergeRegexRules(listOf(hideTime), listOf(hideTime))))
    }

    @Test
    fun legacyCharacterHideTimeStillWorksAfterGlobalRulesAreAdded() {
        val global = listOf(RegexRule("g", "全局", "手机", "电话", "assistant", true))
        val combined = mergeRegexRules(global, listOf(hideTime))
        assertEquals("她看了眼电话，把屏幕扣在桌上。",
            applyRegexRules("她看了眼手机（23:47），把屏幕扣在桌上。", "assistant", combined))
    }

    @Test
    fun globalAndCharacterStorageKeysStaySeparateWithLegacyFallback() {
        assertEquals("global_rules", regexGlobalStorageKey())
        assertEquals("rules:yy", regexCharacterStorageKey("yy"))
        assertNotEquals(REGEX_GLOBAL_STORAGE_KEY, REGEX_LEGACY_DEFAULT_KEY)
        assertTrue(regexCharacterStorageKey("yy").startsWith(REGEX_CHARACTER_STORAGE_PREFIX))

        val store = mapOf(
            REGEX_LEGACY_DEFAULT_KEY to "legacy-default",
            "rules:yy" to "yy-rules",
            "rules:other" to "other-rules",
            REGEX_GLOBAL_STORAGE_KEY to "global-rules",
        )
        // 角色规则优先自己的键；缺角色键才回退旧版默认键；绝不读其它角色或全局键。
        assertEquals("yy-rules", pickRegexCharacterRaw("yy") { store[it] })
        assertEquals("other-rules", pickRegexCharacterRaw("other") { store[it] })
        assertEquals("legacy-default", pickRegexCharacterRaw("new-char") { store[it] })
        // 全局规则只读独立键，不读角色键或旧默认键。
        assertEquals("global-rules", pickRegexGlobalRaw { store[it] })

        val isolated = mapOf("rules:a" to "A", REGEX_GLOBAL_STORAGE_KEY to "G")
        assertEquals("A", pickRegexCharacterRaw("a") { isolated[it] })
        assertNull(pickRegexCharacterRaw("b") { isolated[it] })
        assertNull(pickRegexGlobalRaw { mapOf(REGEX_LEGACY_DEFAULT_KEY to "legacy", "rules:a" to "A")[it] })
    }
}
