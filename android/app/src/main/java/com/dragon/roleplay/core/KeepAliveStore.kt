package com.dragon.roleplay.core

import android.content.Context

/** 后台保活开关（本机）。开启后由前台服务维持进程。 */
class KeepAliveStore(context: Context) {
    private val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    var enabled: Boolean
        get() = prefs.getBoolean(KEY_ENABLED, false)
        set(value) { prefs.edit().putBoolean(KEY_ENABLED, value).apply() }

    companion object {
        const val PREFS_NAME = "roleplay_keepalive"
        const val KEY_ENABLED = "enabled"
    }
}
