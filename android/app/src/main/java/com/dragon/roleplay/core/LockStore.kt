package com.dragon.roleplay.core

import android.content.Context

/** 指纹锁开关（仅本机）。开启后只在应用冷启动时验证一次。 */
class LockStore(context: Context) {
    private val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    var fingerprintEnabled: Boolean
        get() = prefs.getBoolean(KEY_ENABLED, false)
        set(value) { prefs.edit().putBoolean(KEY_ENABLED, value).apply() }

    companion object {
        const val PREFS_NAME = "roleplay_lock"
        const val KEY_ENABLED = "fingerprint_enabled"
    }
}
