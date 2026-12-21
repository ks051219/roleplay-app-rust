package com.dragon.roleplay.ui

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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavHostController
import com.dragon.roleplay.core.ApiResult
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject

private fun formatSnapshot(raw: String): String {
    val o = JSONObject(raw); val arr = o.optJSONArray("items") ?: return "暂无状态变量"
    val sb = StringBuilder()
    for (i in 0 until arr.length()) {
        val it = arr.getJSONObject(i)
        val label = it.optString("label").ifBlank { it.optString("name") }
        val v = it.opt("value")
        val text = when (v) {
            null -> ""
            is JSONArray -> (0 until v.length()).joinToString("、") { j -> v.optString(j) }
            else -> v.toString()
        }
        if (text.isNotBlank()) sb.append(label).append("：").append(text).append("\n")
    }
    return sb.toString().trim().ifEmpty { "暂无状态变量" }
}

@Composable
fun ChatSettingsScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    val scope = rememberCoroutineScope()
    val ctx = LocalContext.current
    val prefs = remember { ctx.getSharedPreferences("chat_prefs", android.content.Context.MODE_PRIVATE) }
    var trainOn by remember { mutableStateOf(prefs.getBoolean("train_$cid", true)) }
    var stateText by remember { mutableStateOf<String?>(null) }
    var statusOpen by remember { mutableStateOf(false) }
    var clearOpen by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    val charName = vm.characterName(cid)

    fun openStatus() {
        scope.launch {
            when (val r = vm.api.getState(cid)) {
                is ApiResult.Success -> { stateText = formatSnapshot(r.body); statusOpen = true }
                is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
            }
        }
    }

    PageScaffold("聊天设置", vm, nav) { modifier ->
        Column(modifier.fillMaxSize().background(Wx.Bg).verticalScroll(rememberScrollState()).padding(12.dp)) {
            Text("当前角色：$charName", fontSize = 12.sp, color = Wx.Sub)
            Spacer(Modifier.height(8.dp))
            Column(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(14.dp))) {
                ChatSettingRow("当前状态", "只读查看状态快照") { openStatus() }
                HorizontalDivider(color = Color(0xFFF2F2F2))
                ChatSettingRow("前情提要", "章节摘要") { nav.navigate(Routes.summaries(cid)) }
                HorizontalDivider(color = Color(0xFFF2F2F2))
                ChatSettingRow("状态与生活线", "当前状态 / 生活线") { nav.navigate(Routes.characterState(cid)) }
                HorizontalDivider(color = Color(0xFFF2F2F2))
                ChatSettingRow("此刻与生活线", "作息 / 当前状态") { nav.navigate(Routes.life(cid)) }
                HorizontalDivider(color = Color(0xFFF2F2F2))
                ChatSettingRow("角色关系网", "独立关系") { nav.navigate(Routes.relations(cid)) }
                HorizontalDivider(color = Color(0xFFF2F2F2))
                ChatSettingRow("人格", "当前人格与版本") { nav.navigate(Routes.persona(cid)) }
                HorizontalDivider(color = Color(0xFFF2F2F2))
                ChatSettingRow("记忆", "角色记住的事") { nav.navigate(Routes.memories(cid)) }
                HorizontalDivider(color = Color(0xFFF2F2F2))
                ChatSettingRow("世界书", "设定与规则") { nav.navigate(Routes.world(cid)) }
                HorizontalDivider(color = Color(0xFFF2F2F2))
                ChatSettingRow("快捷回复", "常用句子") { nav.navigate(Routes.quickReplies(cid)) }
                HorizontalDivider(color = Color(0xFFF2F2F2))
                ChatSettingRow("主动消息设置", "频率 / 静音时段") { nav.navigate(Routes.proactive(cid)) }
            }
            Spacer(Modifier.height(10.dp))
            Column(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(14.dp))) {
                Row(Modifier.fillMaxWidth().padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text("默契模式", fontSize = 13.5.sp, color = Wx.Text, fontWeight = FontWeight.Medium)
                        Text("普通成长轴，可随时开关", fontSize = 10.5.sp, color = Wx.Sub)
                    }
                    Switch(checked = trainOn, onCheckedChange = {
                        trainOn = it
                        prefs.edit().putBoolean("train_$cid", it).apply()
                    })
                }
                HorizontalDivider(color = Color(0xFFF2F2F2))
                Row(Modifier.fillMaxWidth().clickable { clearOpen = true }.padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text("清空聊天记录", fontSize = 13.5.sp, color = Wx.Danger, fontWeight = FontWeight.Medium)
                        Text("删除该角色全部聊天消息与旧版本，保留角色、人格、世界书、成长数据", fontSize = 10.5.sp, color = Wx.Sub)
                    }
                    Text("›", fontSize = 18.sp, color = Wx.Sub)
                }
            }
            Spacer(Modifier.height(20.dp))
        }
    }

    if (statusOpen) {
        WxAlertDialog(
            onDismissRequest = { statusOpen = false }, containerColor = Color.White,
            title = { Text("当前状态") },
            text = { Text(stateText ?: "暂无状态变量", fontSize = 13.sp, lineHeight = 20.sp, color = Wx.Text) },
            confirmButton = { TextButton(onClick = { statusOpen = false }) { Text("关闭", color = Wx.Green) } },
        )
    }
    if (clearOpen) {
        WxAlertDialog(
            onDismissRequest = { clearOpen = false }, containerColor = Color.White,
            title = { Text("清空聊天记录") },
            text = { Text("将删除这个角色的全部聊天消息与旧版本、轮次记录和未完成的抽取任务。角色、人格、世界书、成长数据保留；清空后不可恢复。", fontSize = 13.sp, lineHeight = 20.sp, color = Wx.Text) },
            confirmButton = {
                TextButton(enabled = !busy, onClick = {
                    if (busy) return@TextButton
                    busy = true
                    scope.launch {
                        // 调用清空 API 前先同步作废本地缓存：即便随后离开页面/协程取消导致 delete 未执行，旧缓存也不会复活。
                        vm.cache.invalidateCharacter(cid)
                        when (val r = vm.api.clearChat(cid, false)) {
                            is ApiResult.Success -> {
                                // 服务端已清空：同步删除本地消息缓存（内部先持久作废并递增清空世代再删除，挡住旧实例迟到的缓存写入）。
                                var cacheDeleted = true
                                try {
                                    vm.cache.deleteCharacter(cid)
                                } catch (e: Exception) {
                                    cacheDeleted = false
                                    android.util.Log.w("Roleplay", "clear message cache failed: ${e.javaClass.simpleName}")
                                }
                                busy = false; clearOpen = false
                                vm.show(if (cacheDeleted) "聊天记录已清空" else "服务端已清空，本地缓存清理失败")
                                nav.popBackStack()
                            }
                            is ApiResult.Failure -> { busy = false; vm.show("${r.code}: ${r.message}") }
                        }
                    }
                }) { Text("清空", color = Wx.Danger) }
            },
            dismissButton = { TextButton(onClick = { clearOpen = false }) { Text("取消", color = Wx.Sub) } },
        )
    }
}

@Composable
private fun ChatSettingRow(title: String, sub: String, onClick: () -> Unit) {
    Row(Modifier.fillMaxWidth().clickable(onClick = onClick).padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text(title, fontSize = 13.5.sp, color = Wx.Text, fontWeight = FontWeight.Medium)
            Text(sub, fontSize = 10.5.sp, color = Wx.Sub)
        }
        Text("›", fontSize = 18.sp, color = Wx.Sub)
    }
}
