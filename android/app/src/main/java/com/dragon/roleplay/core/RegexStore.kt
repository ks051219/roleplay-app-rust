package com.dragon.roleplay.core

import android.content.Context
import com.dragon.roleplay.data.RegexRule
import org.json.JSONArray
import org.json.JSONObject

/** 本机正则存储键：全局规则使用独立键，角色规则沿用 rules:<角色id>，旧版默认键仅作兼容回退。 */
const val REGEX_GLOBAL_STORAGE_KEY = "global_rules"
const val REGEX_CHARACTER_STORAGE_PREFIX = "rules:"
const val REGEX_LEGACY_DEFAULT_KEY = "rules"

internal fun regexCharacterStorageKey(characterId: String): String = "$REGEX_CHARACTER_STORAGE_PREFIX$characterId"
internal fun regexGlobalStorageKey(): String = REGEX_GLOBAL_STORAGE_KEY

/** 角色规则优先读 rules:<角色id>；该键缺失时才兼容回退旧版默认键 rules。 */
internal fun pickRegexCharacterRaw(characterId: String, read: (String) -> String?): String? =
    read(regexCharacterStorageKey(characterId)) ?: read(REGEX_LEGACY_DEFAULT_KEY)

/** 真正的全局规则只读独立键，不回退到旧默认键或任何角色的规则键。 */
internal fun pickRegexGlobalRaw(read: (String) -> String?): String? =
    read(regexGlobalStorageKey())

/** 正则排版规则：角色规则与全局规则均只存本机（显示层用，不改服务端数据）。 */
class RegexStore(context: Context) {
    private val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    /**
     * 角色专属规则：rules:<角色id>。
     * 兼容旧版：仅当角色键不存在时，回退读取旧版默认键 rules（作为该角色的初始值）；
     * 不迁移、不删除已有角色规则（例如“祎祎”的“隐藏正文时间”）。
     */
    fun load(characterId: String): List<RegexRule> {
        val raw = pickRegexCharacterRaw(characterId) { prefs.getString(it, null) } ?: return emptyList()
        return parseRules(raw)
    }

    /** 真正的全局规则：独立键 global_rules，初始为空，不自动迁移旧规则。 */
    fun loadGlobal(): List<RegexRule> {
        val raw = pickRegexGlobalRaw { prefs.getString(it, null) } ?: return emptyList()
        return parseRules(raw)
    }

    fun save(characterId: String, rules: List<RegexRule>) {
        writeRules(regexCharacterStorageKey(characterId), rules)
    }

    fun saveGlobal(rules: List<RegexRule>) {
        writeRules(regexGlobalStorageKey(), rules)
    }

    private fun parseRules(raw: String): List<RegexRule> {
        // 解析失败向调用方抛出，由 ViewModel 标记加载失败并禁止编辑，避免把损坏/未加载的数据误当成空列表覆盖。
        val arr = JSONArray(raw)
        return (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            val pattern = o.optString("pattern")
            if (pattern.isBlank()) return@mapNotNull null
            RegexRule(
                id = o.optString("id").ifBlank { java.util.UUID.randomUUID().toString() },
                name = o.optString("name"),
                pattern = pattern,
                replacement = o.optString("replacement"),
                scope = o.optString("scope").ifBlank { "assistant" },
                enabled = o.optBoolean("enabled", true),
            )
        }
    }

    private fun writeRules(key: String, rules: List<RegexRule>) {
        val arr = JSONArray()
        rules.forEach { r ->
            arr.put(JSONObject().apply {
                put("id", r.id)
                put("name", r.name)
                put("pattern", r.pattern)
                put("replacement", r.replacement)
                put("scope", r.scope)
                put("enabled", r.enabled)
            })
        }
        prefs.edit().putString(key, arr.toString()).apply()
    }

    companion object {
        const val PREFS_NAME = "roleplay_regex"
        const val KEY_RULES = REGEX_LEGACY_DEFAULT_KEY
        const val KEY_RULES_PREFIX = REGEX_CHARACTER_STORAGE_PREFIX
        const val KEY_GLOBAL_RULES = REGEX_GLOBAL_STORAGE_KEY
    }
}
