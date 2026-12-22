package com.dragon.roleplay.ui

import android.widget.Toast
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** 按标签文字长度给弹窗单行输入框一个收窄后的最大宽度（与弹窗设计稿规则一致）。 */
fun dialogInputWidth(label: String): androidx.compose.ui.unit.Dp {
    var width = 0
    for (ch in label) width += if (ch.code > 127) 13 else 7
    return (width + 56).coerceIn(120, 300).dp
}

/** 微信浅色表单字段：小标签在上、白底圆角输入框在下（不再用浮动 label）。 */
@Composable
fun WxField(
    label: String,
    value: String,
    onChange: (String) -> Unit,
    placeholder: String = "",
    singleLine: Boolean = true,
    minLines: Int = 1,
    keyboard: KeyboardOptions = KeyboardOptions.Default,
    visualTransformation: androidx.compose.ui.text.input.VisualTransformation =
        androidx.compose.ui.text.input.VisualTransformation.None,
    modifier: Modifier = Modifier,
    fitLabel: Boolean = true,
) {
    val fieldWidth = if (fitLabel && singleLine) Modifier.widthIn(max = dialogInputWidth(label)) else Modifier.fillMaxWidth()
    Column(modifier.then(fieldWidth).padding(top = 8.dp)) {
        Text(label, fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(bottom = 2.dp, start = 2.dp))
        WxTextField(
            value = value,
            onValueChange = onChange,
            placeholder = { if (placeholder.isNotEmpty()) Text(placeholder, fontSize = 13.sp, color = Color(0xFFB8B8B8)) },
            modifier = Modifier.fillMaxWidth(),
            singleLine = singleLine,
            minLines = minLines,
            keyboardOptions = keyboard,
            visualTransformation = visualTransformation,
            textStyle = TextStyleSimple,
        )
    }
}

/** 统一紧凑表单输入框尺寸（设计稿/各页面共用；实际高度另受调用方 modifier heightIn 约束）。 */
object WxFieldStyle {
    val Height = 44.dp
    val Radius = 8.dp
    val HorizontalPadding = 12.dp
    val SingleLineVerticalPadding = 4.dp
    val MultiLineVerticalPadding = 8.dp
    val TextSize = 14.sp
    val TextLineHeight = 20.sp
    val LabelSize = 12.sp
    val LabelLineHeight = 15.sp
    val LabelGap = 1.dp
}

private val TextStyleSimple = TextStyle(fontSize = WxFieldStyle.TextSize, lineHeight = WxFieldStyle.TextLineHeight, color = Wx.Text)

/**
 * 统一紧凑表单输入框：替代直接使用的 Material3 OutlinedTextField（后者默认约 56dp 高）。
 * - 单行整体最小 44dp；带内置小标签时标签占 15dp + 1dp 间距，文字区域保持 14sp/20sp 垂直居中；
 * - 多行按最小行数正比收紧：minLines≥2 时上下各 8dp（16dp + 行数×20dp），带内置标签另加 16dp；
 *   minLines=1 的多行无标签框上下各 12dp，带内置标签上下各 4dp，整体仍为 44dp；
 * - 使用 BasicTextField，保留 IME、光标、选择、单行/多行、密码变换、键盘选项；
 * - 标签、占位符、尾图标均支持原 OutlinedTextField 常见调用方式；调用方 modifier 的 widthIn/weight/heightIn 照常生效。
 */
@Composable
fun WxTextField(
    value: String,
    onValueChange: (String) -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    textStyle: TextStyle = TextStyle.Default,
    label: @Composable (() -> Unit)? = null,
    placeholder: @Composable (() -> Unit)? = null,
    trailingIcon: @Composable (() -> Unit)? = null,
    visualTransformation: VisualTransformation = VisualTransformation.None,
    keyboardOptions: KeyboardOptions = KeyboardOptions.Default,
    singleLine: Boolean = false,
    maxLines: Int = if (singleLine) 1 else Int.MAX_VALUE,
    minLines: Int = 1,
    shape: Shape = RoundedCornerShape(WxFieldStyle.Radius),
    unfocusedBorderColor: Color = Wx.Line,
    focusedBorderColor: Color = Wx.Green,
    containerColor: Color = Color.White,
) {
    val interactionSource = remember { MutableInteractionSource() }
    val focused = interactionSource.collectIsFocusedAsState().value
    val baseTextStyle = TextStyle(
        fontSize = WxFieldStyle.TextSize,
        lineHeight = WxFieldStyle.TextLineHeight,
        color = if (enabled) Wx.Text else Wx.Sub,
    )
    val effectiveTextStyle = baseTextStyle.merge(textStyle).let {
        if (enabled) it else it.copy(color = Wx.Sub)
    }
    val resolvedMinLines = if (singleLine) 1 else minLines.coerceAtLeast(1)
    val resolvedMaxLines = if (singleLine) 1 else if (maxLines <= 0) Int.MAX_VALUE else maxLines
    val verticalPadding = CompactFieldLayout.verticalPaddingDp(
        singleLine = singleLine,
        minLines = resolvedMinLines,
        hasEmbeddedLabel = label != null,
    ).dp
    val lineHeightDp = effectiveTextStyle.lineHeight.value.takeIf { it > 0f } ?: WxFieldStyle.TextLineHeight.value
    val minFieldHeight = CompactFieldLayout.minHeightDp(
        singleLine = singleLine,
        minLines = resolvedMinLines,
        lineHeightDp = lineHeightDp,
        hasEmbeddedLabel = label != null,
    ).dp
    val borderColor = when {
        !enabled -> unfocusedBorderColor.copy(alpha = 0.45f)
        focused -> focusedBorderColor
        else -> unfocusedBorderColor
    }
    val actualShape = shape

    BasicTextField(
        value = value,
        onValueChange = onValueChange,
        modifier = modifier.defaultMinSize(minHeight = minFieldHeight),
        enabled = enabled,
        textStyle = effectiveTextStyle,
        keyboardOptions = keyboardOptions,
        visualTransformation = visualTransformation,
        singleLine = singleLine,
        maxLines = resolvedMaxLines,
        minLines = resolvedMinLines,
        interactionSource = interactionSource,
        cursorBrush = SolidColor(if (enabled) focusedBorderColor else Wx.Sub),
        decorationBox = { innerTextField ->
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(containerColor, actualShape)
                    .border(1.dp, borderColor, actualShape)
                    .padding(horizontal = WxFieldStyle.HorizontalPadding, vertical = verticalPadding),
                contentAlignment = if (singleLine) Alignment.CenterStart else Alignment.TopStart,
            ) {
                Column(Modifier.fillMaxWidth()) {
                    if (label != null) {
                        CompositionLocalProvider(
                            LocalTextStyle provides TextStyle(
                                fontSize = WxFieldStyle.LabelSize,
                                lineHeight = WxFieldStyle.LabelLineHeight,
                                color = when {
                                    !enabled -> Wx.Sub.copy(alpha = 0.55f)
                                    focused -> focusedBorderColor
                                    else -> Wx.Sub
                                },
                            ),
                        ) { label() }
                        Spacer(Modifier.height(WxFieldStyle.LabelGap))
                    }
                    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                        Box(
                            modifier = Modifier.weight(1f),
                            contentAlignment = if (singleLine) Alignment.CenterStart else Alignment.TopStart,
                        ) {
                            if (value.isEmpty() && placeholder != null) {
                                CompositionLocalProvider(
                                    LocalTextStyle provides TextStyle(
                                        fontSize = WxFieldStyle.TextSize,
                                        lineHeight = WxFieldStyle.TextLineHeight,
                                        color = Wx.Sub,
                                    ),
                                ) { placeholder() }
                            }
                            innerTextField()
                        }
                        if (trailingIcon != null) {
                            Spacer(Modifier.width(4.dp))
                            // 压住 Material 按钮默认最小高度，避免把单行输入框撑超过 44dp。
                            Box(Modifier.heightIn(max = 36.dp), contentAlignment = Alignment.CenterEnd) {
                                trailingIcon()
                            }
                        }
                    }
                }
            }
        },
    )
}

/** 微信浅色勾选行：白底圆角条 + 绿色圆形勾选。 */
@Composable
fun WxCheckRow(label: String, checked: Boolean, onChange: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().padding(top = 6.dp)
            .background(Color.White, RoundedCornerShape(8.dp))
            .clickable { onChange(!checked) }
            .padding(horizontal = 11.dp, vertical = 9.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier.size(18.dp)
                .background(if (checked) Wx.Green else Color.White, RoundedCornerShape(9.dp)),
            contentAlignment = Alignment.Center,
        ) {
            if (checked) {
                Text("✓", color = Color.White, fontSize = 11.sp, fontWeight = FontWeight.Bold)
            } else {
                Box(Modifier.size(18.dp).background(Color.White, RoundedCornerShape(9.dp))
                    .background(Color(0xFFD0D0D0)).padding(1.dp)
                    .background(Color.White, RoundedCornerShape(9.dp)))
            }
        }
        Text(label, fontSize = 13.sp, color = Wx.Text, modifier = Modifier.padding(start = 9.dp))
    }
}

/** 底部弹层顶部：拖动条 + 标题 + 可选副标题。 */
@Composable
fun WxSheetHeader(title: String, subtitle: String = "") {
    Box(
        Modifier.fillMaxWidth().padding(top = 2.dp, bottom = 8.dp).height(4.dp)
            .padding(horizontal = 150.dp).background(Color(0xFFD0D0D0), RoundedCornerShape(2.dp)),
    )
    Text(title, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text,
        textAlign = TextAlign.Center, modifier = Modifier.fillMaxWidth())
    if (subtitle.isNotEmpty()) {
        Text(subtitle, fontSize = 11.5.sp, color = Wx.Sub, textAlign = TextAlign.Center,
            modifier = Modifier.fillMaxWidth().padding(top = 2.dp))
    }
}

/** 底部弹层的取消/保存按钮行。 */
@Composable
fun WxSheetButtons(cancelText: String = "取消", saveText: String = "保存",
                   saveEnabled: Boolean = true, onCancel: () -> Unit, onSave: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().padding(top = 12.dp, bottom = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        OutlinedButton(
            onClick = onCancel,
            modifier = Modifier.weight(0.40f).height(42.dp),
            shape = RoundedCornerShape(8.dp),
        ) { Text(cancelText, fontSize = 14.sp, color = Wx.Text) }
        Button(
            onClick = onSave,
            enabled = saveEnabled,
            modifier = Modifier.weight(0.60f).height(42.dp),
            shape = RoundedCornerShape(8.dp),
            colors = ButtonDefaults.buttonColors(containerColor = Wx.Green),
        ) { Text(saveText, fontSize = 15.sp) }
    }
}

/**
 * 小剧场顶栏双爱心角标（豆沙粉 #9B6F79）：18×18dp 占位、无底框无胶囊。
 * 主心约 12.2×11.2dp 在左下，小心约 8.6×8.0dp 在右上，实心交叠处用背景色留约 1.2dp 细缝。
 * 读屏/长按提示“深度内容已开启”；普通聊天不调用（由 adultTheaterActive 控制）。
 */
@Composable
internal fun DoubleHeartBadge(modifier: Modifier = Modifier, background: Color = Wx.Bg) {
    val ctx = LocalContext.current
    val bg = background
    val heartColor = Color(0xFF9B6F79)
    Canvas(
        modifier = modifier.size(18.dp)
            .semantics { contentDescription = "深度内容已开启" }
            .pointerInput(Unit) {
                detectTapGestures(onLongPress = {
                    Toast.makeText(ctx, "深度内容已开启", Toast.LENGTH_SHORT).show()
                })
            },
    ) {
        val u = size.width / 18f
        fun heart(oxDp: Float, oyDp: Float, wDp: Float, hDp: Float): Path {
            val ox = oxDp * u
            val oy = oyDp * u
            val w = wDp * u
            val h = hDp * u
            val cx = ox + w / 2f
            val bottom = oy + h
            return Path().apply {
                moveTo(cx, bottom)
                cubicTo(ox + w * 0.05f, oy + h * 0.70f, ox, oy + h * 0.42f, ox, oy + h * 0.28f)
                cubicTo(ox, oy + h * 0.08f, ox + w * 0.18f, oy, ox + w * 0.34f, oy)
                cubicTo(ox + w * 0.45f, oy, ox + w * 0.52f, oy + h * 0.07f, cx, oy + h * 0.18f)
                cubicTo(ox + w * 0.68f, oy + h * 0.07f, ox + w * 0.76f, oy, ox + w * 0.87f, oy)
                cubicTo(ox + w * 0.96f, oy, ox + w, oy + h * 0.10f, ox + w, oy + h * 0.28f)
                cubicTo(ox + w, oy + h * 0.46f, ox + w * 0.86f, oy + h * 0.68f, cx, bottom)
                close()
            }
        }
        val mainHeart = heart(0.5f, 6.0f, 12.2f, 11.2f)
        val smallHeart = heart(8.6f, 0.4f, 8.6f, 8.0f)
        drawPath(mainHeart, heartColor)
        // 背景色环宽 2.4dp，填充小心后仅交叠处外侧留下约 1.2dp 背景细缝，无描边。
        drawPath(smallHeart, bg, style = Stroke(width = 2.4f * u, join = StrokeJoin.Round, cap = StrokeCap.Round))
        drawPath(smallHeart, heartColor)
    }
}
