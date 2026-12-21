package com.dragon.roleplay.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties

/**
 * 统一浅色弹窗：白色大圆角卡片、固定标题与操作区、内容区限高可滚动。
 * 兼容 AlertDialog 的参数形式，便于逐步替换旧弹窗。
 */
@Composable
fun WxAlertDialog(
    onDismissRequest: () -> Unit,
    confirmButton: @Composable () -> Unit,
    modifier: Modifier = Modifier,
    dismissButton: @Composable (() -> Unit)? = null,
    icon: @Composable (() -> Unit)? = null,
    title: @Composable (() -> Unit)? = null,
    text: @Composable (() -> Unit)? = null,
    shape: androidx.compose.ui.graphics.Shape = RoundedCornerShape(20.dp),
    containerColor: Color = Color.White,
    iconContentColor: Color = Wx.Green,
    titleContentColor: Color = Wx.Text,
    textContentColor: Color = Wx.Text,
    tonalElevation: androidx.compose.ui.unit.Dp = 0.dp,
    properties: DialogProperties = DialogProperties(usePlatformDefaultWidth = false),
) {
    Dialog(
        onDismissRequest = onDismissRequest,
        properties = DialogProperties(
            dismissOnBackPress = properties.dismissOnBackPress,
            dismissOnClickOutside = properties.dismissOnClickOutside,
            securePolicy = properties.securePolicy,
            usePlatformDefaultWidth = false,
            decorFitsSystemWindows = false,
        ),
    ) {
        BoxWithConstraints(
            Modifier.fillMaxSize().padding(horizontal = 18.dp, vertical = 24.dp),
            contentAlignment = Alignment.Center,
        ) {
            val maxCardHeight = maxHeight * 0.84f
            Surface(
                modifier = modifier.fillMaxWidth().heightIn(max = maxCardHeight),
                shape = shape,
                color = containerColor,
                tonalElevation = tonalElevation,
                shadowElevation = 14.dp,
            ) {
                Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 18.dp)) {
                    if (icon != null) {
                        CompositionLocalProvider(
                            androidx.compose.material3.LocalContentColor provides iconContentColor,
                        ) { icon() }
                        Spacer(Modifier.height(4.dp))
                    }
                    if (title != null) {
                        CompositionLocalProvider(
                            LocalContentColor provides titleContentColor,
                            LocalTextStyle provides MaterialTheme.typography.titleLarge,
                        ) { title() }
                        if (text != null) Spacer(Modifier.height(8.dp))
                    }
                    if (text != null) {
                        Column(
                            Modifier.weight(1f, fill = false)
                                .fillMaxWidth()
                                .verticalScroll(rememberScrollState()),
                        ) {
                            CompositionLocalProvider(
                                LocalContentColor provides textContentColor,
                                LocalTextStyle provides MaterialTheme.typography.bodyMedium,
                            ) { text() }
                        }
                    }
                    Spacer(Modifier.height(14.dp))
                    Row(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.End,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        if (dismissButton != null) dismissButton()
                        Spacer(Modifier.width(3.dp))
                        confirmButton()
                    }
                }
            }
        }
    }
}
