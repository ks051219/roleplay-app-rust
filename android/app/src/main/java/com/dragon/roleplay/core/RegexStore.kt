package com.dragon.roleplay.core

import android.content.Context
import com.dragon.roleplay.data.RegexRule
import org.json.JSONArray
import org.json.JSONObject

/** 正则排版规则：按角色独立、只存本机（显示层用，不改服务端数据）。 */
class RegexStore(context: Context) {
    private val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    private fun keyFor(characterId: String) = "$KEY_RULES_PREFIX$characterId"

    /** 旧版全局规则作为新角色的初始默认值；保存后只影响当前角色。 */
    fun load(characterId: String): List<RegexRule> {
        val raw = prefs.getString(keyFor(characterId), null)
            ?: prefs.getString(KEY_RULES, null)
            ?: return emptyList()
        return try {
            val arr = JSONArray(raw)
            (0 until arr.length()).mapNotNull { i ->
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
        } catch (e: Exception) {
            emptyList()
        }
    }

    fun save(characterId: String, rules: List<RegexRule>) {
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
        prefs.edit().putString(keyFor(characterId), arr.toString()).apply()
    }

    companion object {
        const val PREFS_NAME = "roleplay_regex"
        const val KEY_RULES = "rules"
        const val KEY_RULES_PREFIX = "rules:"
    }
}
