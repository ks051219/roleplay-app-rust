package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavHostController
import com.dragon.roleplay.core.ApiResult
import com.dragon.roleplay.data.Models
import com.dragon.roleplay.data.ProactiveSettings
import kotlinx.coroutines.launch
import org.json.JSONObject

@Composable
fun ProactiveSettingsScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    var state by remember(cid) { mutableStateOf(ProactiveSettings(characterId = cid)) }
    var loading by remember(cid) { mutableStateOf(true) }
    var saving by remember(cid) { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val name = remember(cid) { vm.characterName(cid) }

    fun load() {
        scope.launch {
            when (val r = vm.api.proactiveSettings(cid)) {
                is ApiResult.Success -> state = Models.proactiveSettings(r.body)
                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
            }
            loading = false
        }
    }
    LaunchedEffect(cid) { load() }

    fun save(patch: Map<String, Any?>) {
        scope.launch {
            saving = true
            val body = JSONObject().apply { patch.forEach { (k, v) -> put(k, v) } }
            when (val r = vm.api.patchProactiveSettings(cid, body.toString())) {
                is ApiResult.Success -> { state = Models.proactiveSettings(r.body); vm.show("已保存") }
                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
            }
            saving = false
        }
    }

    Column(Modifier.fillMaxSize().background(Wx.Bg)) {
        Row(Modifier.fillMaxWidth().height(48.dp).background(Wx.Bg), verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = { nav.popBackStack() }) { Text("‹", fontSize = 30.sp, color = Wx.Text) }
            Text("${name} · 她主动发来的消息", fontWeight = FontWeight.SemiBold, fontSize = 16.sp, color = Wx.Text)
        }
        if (loading) {
            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { CircularProgressIndicator(color = Wx.Green) }
        } else {
            Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(12.dp)) {
                Column(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(10.dp))) {
                    SwitchRow("允许她主动发消息", "打开后，约好的回访、你很久没说话时她来找你、她的日常分享，会出现在聊天里。", state.enabled) {
                        state = state.copy(enabled = it); save(mapOf("enabled" to it))
                    }
                    HorizontalDivider(color = Color(0xFFF2F2F2))
                    SwitchRow("暂停", "暂停后她不会再来找你，已有记录保留。", state.paused) {
                        state = state.copy(paused = it); save(mapOf("paused" to it))
                    }
                    HorizontalDivider(color = Color(0xFFF2F2F2))
                    Column(Modifier.padding(12.dp)) {
                        Text("频率", fontSize = 13.5.sp, color = Wx.Text)
                        Text("越频繁越容易收到；你们正聊着时不会打扰，每天最多 1–3 条。", fontSize = 10.5.sp, color = Wx.Sub)
                        Row(Modifier.padding(top = 7.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            listOf("low" to "少", "normal" to "正常", "high" to "多").forEach { (key, label) ->
                                ModeChip(label, state.frequency == key) {
                                    state = state.copy(frequency = key); save(mapOf("frequency" to key))
                                }
                            }
                        }
                    }
                    HorizontalDivider(color = Color(0xFFF2F2F2))
                    QuietTimeEditor(state, saving) { start, end ->
                        state = state.copy(quietStart = start, quietEnd = end)
                        save(mapOf("quiet_start" to start, "quiet_end" to end))
                    }
                }
                OutlinedButton(enabled = !saving, onClick = {
                    scope.launch {
                        saving = true
                        when (val r = vm.api.triggerProactive(cid)) {
                            is ApiResult.Success -> {
                                val content = Models.triggerProactiveMessage(r.body)
                                vm.show("她主动发来：${content.take(30)}")
                            }
                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                        }
                        saving = false
                    }
                }, modifier = Modifier.padding(top = 10.dp).fillMaxWidth()) { Text("现在让她试发一条", color = Wx.Green) }
                Text("她主动发来的消息会结合真实时间、情绪和生活状态、最近日记以及临近的纪念日/约定自然生成；本身不会增加关系分或默契分，你回复后按正常聊天计算。",
                    fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 12.dp))
            }
        }
    }
}

@Composable
private fun SwitchRow(title: String, subtitle: String, checked: Boolean, onChange: (Boolean) -> Unit) {
    Row(Modifier.fillMaxWidth().padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text(title, fontSize = 13.5.sp, color = Wx.Text)
            Text(subtitle, fontSize = 10.5.sp, color = Wx.Sub, lineHeight = 15.sp, modifier = Modifier.padding(top = 2.dp))
        }
        Switch(checked = checked, onCheckedChange = onChange)
    }
}

@Composable
private fun QuietTimeEditor(state: ProactiveSettings, saving: Boolean, onSave: (String, String) -> Unit) {
    var start by remember(state.quietStart) { mutableStateOf(state.quietStart) }
    var end by remember(state.quietEnd) { mutableStateOf(state.quietEnd) }
    Column(Modifier.padding(12.dp)) {
        Text("不打扰的时间", fontSize = 13.5.sp, color = Wx.Text)
        Text("这个时间段里她不会主动发消息（按北京时间），格式如 23:00 和 08:00。", fontSize = 10.5.sp, color = Wx.Sub)
        Row(
            Modifier.fillMaxWidth().padding(top = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            WxTextField(start, { start = it.take(5) }, label = { Text("开始", fontSize = 11.sp) }, singleLine = true,
                modifier = Modifier.weight(1f))
            Spacer(Modifier.width(6.dp))
            WxTextField(end, { end = it.take(5) }, label = { Text("结束", fontSize = 11.sp) }, singleLine = true,
                modifier = Modifier.weight(1f))
            Spacer(Modifier.width(4.dp))
            TextButton(
                enabled = !saving,
                onClick = { onSave(start, end) },
                contentPadding = PaddingValues(horizontal = 6.dp, vertical = 0.dp),
                modifier = Modifier,
            ) {
                Text("保存", color = Wx.Green, fontSize = 13.sp, maxLines = 1, softWrap = false)
            }
        }
    }
}

@Composable
private fun ModeChip(label: String, active: Boolean, onClick: () -> Unit) {
    Surface(shape = RoundedCornerShape(14.dp), color = if (active) Wx.Green else Wx.ChipBg,
        modifier = Modifier.clickable(onClick = onClick)) {
        Text(label, fontSize = 12.sp, color = if (active) Color.White else Wx.Text,
            modifier = Modifier.padding(horizontal = 14.dp, vertical = 6.dp))
    }
}
