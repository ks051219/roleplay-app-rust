package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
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
import com.dragon.roleplay.data.CharacterState
import com.dragon.roleplay.data.Models
import kotlinx.coroutines.launch

private fun characterStateSourceLabel(source: String): String =
    if (source == "manual") "手动" else "自动"

@OptIn(ExperimentalTextApi::class)
@Composable
fun CharacterStateScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    // 输入框只编辑「新鲜手动覆盖」原文；统一后的当前状态只用于顶部展示。
    var currentStatus by remember(cid) { mutableStateOf("") }
    var serverManualStatus by remember(cid) { mutableStateOf("") }
    var lifeLine by remember(cid) { mutableStateOf("") }
    var unifiedStatus by remember(cid) { mutableStateOf("") }
    var statusSource by remember(cid) { mutableStateOf("") }
    var emotion by remember(cid) { mutableStateOf("") }
    var stateLoaded by remember(cid) { mutableStateOf(false) }
    var loading by remember(cid) { mutableStateOf(false) }
    var loadError by remember(cid) { mutableStateOf<String?>(null) }
    var saving by remember(cid) { mutableStateOf(false) }
    val scope = rememberCoroutineScope()

    fun applyState(s: CharacterState) {
        stateLoaded = true
        loadError = null
        currentStatus = s.manualStatus
        serverManualStatus = s.manualStatus
        lifeLine = s.lifeLine
        unifiedStatus = s.currentStatus
        statusSource = s.statusSource
        emotion = s.emotion
    }

    fun submitState(statusToSave: String, successMessage: String) {
        if (!stateLoaded || saving) return
        saving = true
        scope.launch {
            try {
                when (val r = vm.api.setCharacterState(cid, statusToSave, lifeLine.trim())) {
                    is ApiResult.Success -> {
                        applyState(Models.characterState(r.body))
                        vm.show(successMessage)
                    }
                    is ApiResult.Failure -> vm.show(userErrorText(r.code, r.message))
                }
            } finally {
                saving = false
            }
        }
    }

    suspend fun loadState() {
        if (loading) return
        loading = true
        loadError = null
        try {
            when (val r = vm.api.characterState(cid)) {
                is ApiResult.Success -> {
                    applyState(Models.characterState(r.body))
                    loadError = null
                }
                is ApiResult.Failure -> {
                    // 拿不到真实状态时禁用保存/恢复自动，避免用空默认值覆盖后端已有的生活线与手动状态。
                    stateLoaded = false
                    val message = userErrorText(r.code, r.message)
                    loadError = message
                    vm.show(message)
                }
            }
        } finally {
            loading = false
        }
    }
    LaunchedEffect(cid) { loadState() }

    PageScaffold("当前状态与近况", vm, nav, right = {
        TextButton(enabled = stateLoaded && !saving, onClick = {
            submitState(currentStatus.trim(), "已保存")
        }) { Text("保存", color = Wx.Green, fontSize = 13.sp) }
    }) { modifier ->
        Column(modifier.fillMaxSize().background(Wx.Bg).padding(horizontal = 14.dp)) {
            if (loading && !stateLoaded) {
                Text(
                    "正在加载当前状态…", fontSize = 12.sp, color = Wx.Sub,
                    modifier = Modifier.padding(top = 12.dp),
                )
            }
            loadError?.let { message ->
                Column(
                    Modifier.fillMaxWidth().padding(top = 10.dp)
                        .background(Color.White, RoundedCornerShape(10.dp)).padding(12.dp),
                ) {
                    Text(message, fontSize = 12.sp, color = Wx.Danger, lineHeight = 18.sp)
                    TextButton(
                        enabled = !loading,
                        contentPadding = PaddingValues(horizontal = 0.dp, vertical = 0.dp),
                        onClick = { scope.launch { loadState() } },
                    ) { Text(if (loading) "正在重试…" else "重试加载", fontSize = 12.sp, color = Wx.Blue) }
                }
            }
            if (stateLoaded) {
                Text(
                    "当前状态：${unifiedStatus.ifBlank { "—" }} · 来自：${characterStateSourceLabel(statusSource)} · 情绪：${emotion.ifBlank { "—" }}",
                    fontSize = 12.sp, color = Wx.GreenDark, lineHeight = 18.sp,
                    modifier = Modifier.padding(top = 12.dp),
                )
            }
            Text("手动设置当前状态（可不填）", fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text,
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
                    Text("手动状态文本", fontSize = 12.sp, color = Wx.Sub,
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
            Row(
                Modifier.fillMaxWidth().padding(top = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    "保存后 8 小时内优先显示，过期会自动回到聊天或作息里的状态；带给 AI 的只有这一份当前状态。",
                    fontSize = 11.sp, color = Wx.Sub, lineHeight = 16.sp,
                    modifier = Modifier.weight(1f),
                )
                if (serverManualStatus.isNotBlank() || statusSource == "manual") {
                    TextButton(
                        enabled = stateLoaded && !saving,
                        contentPadding = PaddingValues(horizontal = 6.dp, vertical = 0.dp),
                        onClick = { submitState("", "已恢复自动") },
                    ) { Text("恢复自动", fontSize = 12.sp, color = Wx.Blue) }
                }
            }
            Text("近况", fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text,
                modifier = Modifier.padding(top = 14.dp))
            // 生活线：视觉框固定 116dp，多行内容超出后在框内滚动（仍保留 1000 字限制）。
            Text("她这段时间在忙什么、挂心什么", fontSize = 12.sp, color = Wx.Sub,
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
            Text("当前状态会显示在聊天顶栏；状态与近况会作为长期背景带给 AI，让角色自然带着当下的生活说话。不会改动关系阶段和聊天记录。",
                fontSize = 11.sp, color = Wx.Sub, lineHeight = 17.sp,
                modifier = Modifier.padding(top = 10.dp))
        }
    }
}
