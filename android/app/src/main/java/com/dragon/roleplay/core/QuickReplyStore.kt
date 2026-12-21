package com.dragon.roleplay.core

import android.content.Context
import com.dragon.roleplay.data.QuickReply
import org.json.JSONArray
import org.json.JSONObject

/** 快捷回复按角色存本机 SharedPreferences（JSON 数组），不碰服务端、不随角色卡走。 */
class QuickReplyStore(context: Context) {
    private val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    fun load(characterId: String): List<QuickReply> {
        val raw = prefs.getString(characterId, null) ?: return emptyList()
        return try {
            val arr = JSONArray(raw)
            (0 until arr.length()).mapNotNull { i ->
                val o = arr.optJSONObject(i) ?: return@mapNotNull null
                QuickReply(
                    id = o.optString("id").ifBlank { java.util.UUID.randomUUID().toString() },
                    title = o.optString("title"),
                    content = o.optString("content"),
                    autoTrigger = QuickReply.normalizeAutoTrigger(o.optString("autoTrigger")),
                )
            }.filter { it.content.isNotBlank() }
        } catch (e: Exception) {
            emptyList()
        }
    }

    fun save(characterId: String, list: List<QuickReply>) {
        val arr = JSONArray()
        list.forEach { q ->
            arr.put(JSONObject().apply {
                put("id", q.id)
                put("title", q.title)
                put("content", q.content)
                put("autoTrigger", QuickReply.normalizeAutoTrigger(q.autoTrigger))
            })
        }
        prefs.edit().putString(characterId, arr.toString()).apply()
    }

    companion object {
        const val PREFS_NAME = "roleplay_quick_replies"
    }
}
