package com.dragon.roleplay.core

import android.content.Context
import kotlin.math.abs
import kotlin.math.roundToInt

/** 界面缩放（0.80–1.50，默认 1.15）；存本机，根层用 LocalDensity 整体缩放。 */
class UiScaleStore(context: Context) {
    private val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    init {
        // 旧版本默认是 100%。升级后只把“未设置”或仍为旧默认 100% 的用户迁到新默认；
        // 用户自行调过的其他比例保持不动。
        if (!prefs.getBoolean(KEY_DEFAULT_V2, false)) {
            val stored = prefs.getFloat(KEY_SCALE, -1f)
            val editor = prefs.edit().putBoolean(KEY_DEFAULT_V2, true)
            if (stored < 0f || abs(stored - 1f) < 0.001f) editor.putFloat(KEY_SCALE, DEFAULT_SCALE)
            editor.apply()
        }
    }

    var scale: Float
        get() = prefs.getFloat(KEY_SCALE, DEFAULT_SCALE).coerceIn(MIN_SCALE, MAX_SCALE)
        set(value) { prefs.edit().putFloat(KEY_SCALE, value.coerceIn(MIN_SCALE, MAX_SCALE)).apply() }

    companion object {
        const val PREFS_NAME = "roleplay_ui_scale"
        const val KEY_SCALE = "scale"
        const val KEY_DEFAULT_V2 = "default_115_applied"
        const val DEFAULT_SCALE = 1.15f
        const val MIN_SCALE = 0.8f
        const val MAX_SCALE = 1.5f

        /** 以当前默认 115% 作为新的 100%。界面显示值只做换算，不改变实际视觉大小。 */
        fun percentOf(scale: Float): Int = ((scale.coerceIn(MIN_SCALE, MAX_SCALE) / DEFAULT_SCALE) * 100f).roundToInt()
        fun scaleForPercent(percent: Float): Float = (percent / 100f * DEFAULT_SCALE).coerceIn(MIN_SCALE, MAX_SCALE)
        const val MIN_PERCENT = 0.8f / 1.15f * 100f
        const val MAX_PERCENT = 1.5f / 1.15f * 100f
    }
}
