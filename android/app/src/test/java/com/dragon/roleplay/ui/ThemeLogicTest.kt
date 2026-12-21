package com.dragon.roleplay.ui

import androidx.compose.ui.graphics.Color
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 系统栏明暗选择的纯逻辑测试：只验证背景亮度阈值判断，不依赖 Activity/Window。
 */
class ThemeLogicTest {

    @Test
    fun lightBackgrounds_chooseDarkSystemBarIcons() {
        assertTrue(isLightBackground(Color.White))
        assertTrue(isLightBackground(Color(0xFFEDEDED)))
        assertTrue(isLightBackground(Color(0xFFF7F7F7)))
    }

    @Test
    fun darkBackgrounds_chooseLightSystemBarIcons() {
        assertFalse(isLightBackground(Color.Black))
        assertFalse(isLightBackground(Color(0xFF191919)))
        assertFalse(isLightBackground(Color(0xFF303030)))
    }

    @Test
    fun midTones_followLuminanceThreshold() {
        assertFalse(isLightBackground(Color(0xFF808080)))
        assertTrue(isLightBackground(Color(0xFFE0E0E0)))
        assertFalse(isLightBackground(Color(0xFF2A8065)))
    }
}
