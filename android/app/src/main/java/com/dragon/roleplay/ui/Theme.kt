package com.dragon.roleplay.ui

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.os.Build
import android.view.Window
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat


private val AvatarPalette = listOf(
    Color(0xFF5BBF9A), Color(0xFF6D87C9), Color(0xFFA27AB8), Color(0xFF8AAB6A), Color(0xFFC7945D),
)
fun avatarColor(seed: String): Color {
    var h = 7
    for (c in seed) { h = h * 31 + c.code; h = h and 0x7fffffff }
    return AvatarPalette[h % AvatarPalette.size]
}
/** 微信浅色调色板。 */
object ThemeManager {
    private const val PREFS = "roleplay_theme"
    private const val KEY = "primary"
    const val DEFAULT = 0xFF07C160.toInt()
    const val DEFAULT_BG = 0xFFEDEDED.toInt()
    var primaryHex by mutableStateOf(DEFAULT)
        private set
    /** 页面背景色；默认保持原浅色背景，后续可随主题切换。 */
    var bgHex by mutableStateOf(DEFAULT_BG)
        private set
    val primary: Color get() = Color(primaryHex)
    val bg: Color get() = Color(bgHex)
    val primaryDark: Color get() = Color(darken(primaryHex, 0.84f))
    val primarySoft: Color get() = Color(mixWhite(primaryHex, 0.86f))
    val bubble: Color get() = Color(mixWhite(primaryHex, 0.55f))
    fun apply(hex: Int) { primaryHex = hex or 0xFF000000.toInt() }
    fun applyBg(hex: Int) { bgHex = hex or 0xFF000000.toInt() }
    fun save(ctx: Context, hex: Int) {
        apply(hex)
        ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putInt(KEY, primaryHex).apply()
    }
    fun load(ctx: Context) {
        val v = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getInt(KEY, DEFAULT)
        apply(v)
    }
    private fun darken(c: Int, factor: Float): Int {
        val r = ((c shr 16) and 0xFF) * factor; val g = ((c shr 8) and 0xFF) * factor; val b = (c and 0xFF) * factor
        return (0xFF shl 24) or (r.toInt() shl 16) or (g.toInt() shl 8) or b.toInt()
    }
    private fun mixWhite(c: Int, amount: Float): Int {
        fun ch(v: Int) = (v * (1f - amount) + 255f * amount).toInt().coerceIn(0, 255)
        return (0xFF shl 24) or (ch((c shr 16) and 0xFF) shl 16) or (ch((c shr 8) and 0xFF) shl 8) or ch(c and 0xFF)
    }
}

object Wx {
    val Bg: Color get() = ThemeManager.bg
    val Card = Color(0xFFFFFFFF)
    val Green: Color get() = ThemeManager.primary
    val GreenDark: Color get() = ThemeManager.primaryDark
    val BubbleOwn: Color get() = ThemeManager.bubble
    val Text = Color(0xFF191919)
    val Sub = Color(0xFF888888)
    val Line = Color(0xFFE6E6E6)
    val Soft = Color(0xFFF5F5F5)
    val Blue = Color(0xFF576B95)
    val Danger = Color(0xFFFA5151)
    val Purple = Color(0xFF8A5BD6)
    val ChipBg = Color(0xFFF0F0F0)
    val GreenSoft: Color get() = ThemeManager.primarySoft
    val AmberSoft = Color(0xFFFFF4DF)
    val Sheet = Color(0xFFF7F7F7)
}

/** 背景色线性亮度大于 0.5 视为浅底，使用深色系统栏图标；否则使用浅色图标。 */
fun isLightBackground(bg: Color): Boolean = bg.luminance() > 0.5f

/** 应用系统栏背景色并按明暗切换图标；空 Window（预览/编辑模式）直接跳过。 */
fun applySystemBarAppearance(window: Window?, bg: Color? = null) {
    if (window == null) return
    val color = bg ?: Wx.Bg
    val light = isLightBackground(color)
    window.statusBarColor = color.toArgb()
    window.navigationBarColor = color.toArgb()
    val insets = WindowCompat.getInsetsController(window, window.decorView)
    insets.isAppearanceLightStatusBars = light
    insets.isAppearanceLightNavigationBars = light
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
        window.isStatusBarContrastEnforced = false
        window.isNavigationBarContrastEnforced = false
    }
}

/** 沿 ContextWrapper 链找 Activity 的 Window；非 Activity（预览/编辑模式）返回 null。 */
private fun findActivityWindow(context: Context?): Window? {
    var current: Context? = context
    var depth = 0
    while (depth < 16) {
        when (current) {
            is Activity -> return current.window
            is ContextWrapper -> {
                current = current.baseContext
                depth++
            }
            else -> return null
        }
    }
    return null
}

// 把 M3 的 surfaceContainer* 全部压成白色/浅灰，避免弹窗默认淡紫底
private fun buildLightScheme() = lightColorScheme(
    primary = Wx.Green,
    onPrimary = Color.White,
    primaryContainer = Wx.GreenSoft,
    onPrimaryContainer = Wx.GreenDark,
    secondary = Wx.Blue,
    secondaryContainer = Wx.GreenSoft,
    onSecondaryContainer = Wx.GreenDark,
    tertiary = Wx.Green,
    onTertiary = Color.White,
    tertiaryContainer = Wx.GreenSoft,
    onTertiaryContainer = Wx.GreenDark,
    background = Wx.Bg,
    onBackground = Wx.Text,
    surface = Wx.Card,
    onSurface = Wx.Text,
    surfaceVariant = Wx.Soft,
    onSurfaceVariant = Wx.Sub,
    surfaceTint = Color.Transparent,
    surfaceContainerLowest = Color.White,
    surfaceContainerLow = Color.White,
    surfaceContainer = Color.White,
    surfaceContainerHigh = Color.White,
    surfaceContainerHighest = Color.White,
    outline = Wx.Line,
    outlineVariant = Wx.Line,
    error = Wx.Danger,
)

private val WxShapes = Shapes(
    extraSmall = RoundedCornerShape(6.dp),
    small = RoundedCornerShape(8.dp),
    medium = RoundedCornerShape(10.dp),
    large = RoundedCornerShape(12.dp),
    extraLarge = RoundedCornerShape(14.dp),
)

private val WxTypography = Typography(
    titleLarge = TextStyle(fontSize = 20.sp, fontWeight = FontWeight.SemiBold),
    titleMedium = TextStyle(fontSize = 16.sp, fontWeight = FontWeight.SemiBold),
    titleSmall = TextStyle(fontSize = 14.sp, fontWeight = FontWeight.SemiBold),
    bodyLarge = TextStyle(fontSize = 15.sp),
    bodyMedium = TextStyle(fontSize = 14.sp),
    bodySmall = TextStyle(fontSize = 12.sp),
    labelSmall = TextStyle(fontSize = 11.sp),
)

@Composable
fun AppTheme(content: @Composable () -> Unit) {
    val ctx = LocalContext.current
    remember { ThemeManager.load(ctx); true }
    val bg = ThemeManager.bg
    val window = findActivityWindow(ctx)
    SideEffect { applySystemBarAppearance(window, bg) }
    MaterialTheme(
        colorScheme = buildLightScheme(),
        typography = WxTypography,
        shapes = WxShapes,
        content = content,
    )
}
