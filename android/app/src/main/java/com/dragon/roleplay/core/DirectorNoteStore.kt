package com.dragon.roleplay.core

import android.content.Context
import com.dragon.roleplay.data.DirectorNote
import org.json.JSONArray
import org.json.JSONObject

/**
 * 导演备注按舞台 chatId 存本机 SharedPreferences（JSON 数组），不碰服务端。
 * 同时按 chatId 记「开场一次」的自动快捷回复是否已经用过；结束舞台清空该 chatId 的备注和标记。
 */
class DirectorNoteStore(context: Context) {
    private val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    fun load(chatId: String): List<DirectorNote> {
        val raw = prefs.getString(chatId, null) ?: return emptyList()
        return try {
            val arr = JSONArray(raw)
            (0 until arr.length()).mapNotNull { i ->
                val o = arr.optJSONObject(i) ?: return@mapNotNull null
                val content = o.optString("content")
                if (content.isBlank()) return@mapNotNull null
                val persistent = o.optBoolean("persistent", false)
                val remaining = o.optInt("remaining", 0)
                if (!persistent && remaining <= 0) return@mapNotNull null
                DirectorNote(
                    id = o.optString("id").ifBlank { java.util.UUID.randomUUID().toString() },
                    content = content,
                    remaining = if (persistent) 0 else remaining,
                    persistent = persistent,
                )
            }
        } catch (e: Exception) {
            emptyList()
        }
    }

    fun save(chatId: String, list: List<DirectorNote>) {
        val arr = JSONArray()
        list.forEach { n ->
            arr.put(JSONObject().apply {
                put("id", n.id)
                put("content", n.content)
                put("remaining", if (n.persistent) 0 else n.remaining)
                put("persistent", n.persistent)
            })
        }
        prefs.edit().putString(chatId, arr.toString()).apply()
    }

    fun wasOpeningUsed(chatId: String): Boolean = prefs.getBoolean(openingKey(chatId), false)

    fun markOpeningUsed(chatId: String) {
        prefs.edit().putBoolean(openingKey(chatId), true).apply()
    }

    /** 结束舞台：清掉该 chatId 的全部导演备注和「开场一次」标记。 */
    fun clear(chatId: String) {
        prefs.edit().remove(chatId).remove(openingKey(chatId)).apply()
    }

    private fun openingKey(chatId: String): String = "opening_used_$chatId"

    companion object {
        const val PREFS_NAME = "roleplay_director_notes"
    }
}
