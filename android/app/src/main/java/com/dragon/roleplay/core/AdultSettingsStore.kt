package com.dragon.roleplay.core

import android.content.Context

/** 本机“深度内容设置区已解锁”状态（类似开发者模式）；默认 false，新装/升级后均处于锁定。 */
class AdultSettingsStore(context: Context) {
    private val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    var unlocked: Boolean
        get() = prefs.getBoolean(KEY_UNLOCKED, false)
        set(value) { prefs.edit().putBoolean(KEY_UNLOCKED, value).apply() }

    companion object {
        const val PREFS_NAME = "roleplay_adult"
        const val KEY_UNLOCKED = "adult_settings_unlocked"
    }
}
