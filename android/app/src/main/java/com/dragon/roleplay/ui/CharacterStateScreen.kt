package com.dragon.roleplay.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.ExperimentalTextApi
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavHostController
import com.dragon.roleplay.core.ApiResult
import com.dragon.roleplay.data.Models
import kotlinx.coroutines.launch

@OptIn(ExperimentalTextApi::class)
@Composable
fun CharacterStateScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    var currentStatus by remember(cid) { mutableStateOf("") }
    var lifeLine by remember(cid) { mutableStateOf("") }
    var autoEmotion by remember(cid) { mutableStateOf("") }
    var autoLife by remember(cid) { mutableStateOf("") }
    var loaded by remember(cid) { mutableStateOf(false) }
    var saving by remember(cid) { mutableStateOf(false) }
    val scope = rememberCoroutineScope()

    LaunchedEffect(cid) {
        when (val r = vm.api.characterState(cid)) {
            is ApiResult.Success -> {
                val s = Models.characterState(r.body)
                currentStatus = s.currentStatus; lifeLine = s.lifeLine
                autoEmotion = s.emotion; autoLife = s.lifeStatus
            }
            is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
        }
        loaded = true
    }

    PageScaffold("状态与生活线", vm, nav, right = {
        TextButton(enabled = loaded && !saving, onClick = {
            saving = true
            scope.launch {
                when (val r = vm.api.setCharacterState(cid, currentStatus.trim(), lifeLine.trim())) {
                    is ApiResult.Success -> vm.show("已保存")
                    is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                }
                saving = false
            }
        }) { Text("保存", color = Wx.Green, fontSize = 13.sp) }
    }) { modifier ->
        Column(modifier.fillMaxSize().background(Wx.Bg).padding(horizontal = 14.dp)) {
            if (autoEmotion.isNotBlank() || autoLife.isNotBlank()) {
                Text("自动状态：情绪 ${autoEmotion.ifBlank { "—" }} · 生活 ${autoLife.ifBlank { "—" }}（按真实时间和聊天自动更新）",
                    fontSize = 12.sp, color = Wx.GreenDark, modifier = Modifier.padding(top = 12.dp))
            }
            Text("当前状态", fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text,
                modifier = Modifier.padding(top = 12.dp))
            // 当前状态框按文字实际宽度 + 24dp（左右内边距）收窄，至少 120dp 便于输入，封顶页面可用宽度；单行高 44dp。
            val textMeasurer = rememberTextMeasurer()
            val density = LocalDensity.current
            val statusTextStyle = TextStyle(fontSize = 14.sp, lineHeight = 20.sp)
            BoxWithConstraints(Modifier.fillMaxWidth()) {
                val measuredWidthPx = if (currentStatus.isEmpty()) 0 else textMeasurer.measure(
                    text = currentStatus,
                    style = statusTextStyle,
                    maxLines = 1,
                    softWrap = false,
                ).size.width
                val minFieldWidth = minOf(120.dp, maxWidth)
                val fieldWidth = (with(density) { measuredWidthPx.toDp() } + 24.dp)
                    .coerceIn(minFieldWidth, maxWidth)
                Column {
                    Text("聊天顶栏显示的一句话", fontSize = 12.sp, color = Wx.Sub,
                        modifier = Modifier.padding(bottom = 2.dp, start = 2.dp))
                    WxTextField(
                        value = currentStatus,
                        onValueChange = { currentStatus = it.take(200) },
                        placeholder = {
                            Text("如：刚下班 · 有点累", fontSize = 13.sp, color = Color(0xFFB8B8B8),
                                maxLines = 1, overflow = TextOverflow.Ellipsis)
                        },
                        modifier = Modifier.width(fieldWidth),
                        singleLine = true,
                        textStyle = TextStyle(fontSize = 14.sp, lineHeight = 20.sp, color = Wx.Text),
                        shape = RoundedCornerShape(8.dp),
                    )
                }
            }
            Text("生活线", fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text,
                modifier = Modifier.padding(top = 14.dp))
            // 生活线：视觉框固定 116dp，多行内容超出后在框内滚动（仍保留 1000 字限制）。
            Text("这段时间在忙什么、挂心什么", fontSize = 12.sp, color = Wx.Sub,
                modifier = Modifier.padding(bottom = 2.dp, start = 2.dp))
            WxTextField(
                value = lifeLine,
                onValueChange = { lifeLine = it.take(1000) },
                placeholder = {
                    Text("如：这周在赶稿，周末想去书店", fontSize = 13.sp, color = Color(0xFFB8B8B8))
                },
                modifier = Modifier.fillMaxWidth().height(116.dp),
                singleLine = false,
                minLines = 5,
                textStyle = TextStyle(fontSize = 14.sp, lineHeight = 20.sp, color = Wx.Text),
                shape = RoundedCornerShape(8.dp),
            )
            Text("状态会显示在聊天顶栏；状态与生活线会作为长期背景放进提示词，让角色自然带着当下的生活说话。不会改动关系阶段和聊天记录。",
                fontSize = 11.sp, color = Wx.Sub, lineHeight = 17.sp,
                modifier = Modifier.padding(top = 10.dp))
        }
    }
}
