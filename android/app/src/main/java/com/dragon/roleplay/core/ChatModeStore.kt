package com.dragon.roleplay.core

import android.content.Context

/** 每个角色自己的“聊天/剧情”选择；切出再进入不重置为聊天。 */
class ChatModeStore(context: Context) {
    private val prefs = context.getSharedPreferences("roleplay_chat_mode", Context.MODE_PRIVATE)
    fun mode(cid: String): String = prefs.getString(cid, "chat")?.takeIf { it in setOf("chat", "story") } ?: "chat"
    fun setMode(cid: String, mode: String) {
        prefs.edit().putString(cid, if (mode == "story") "story" else "chat").apply()
    }
}
