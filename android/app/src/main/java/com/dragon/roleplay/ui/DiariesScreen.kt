package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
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
import com.dragon.roleplay.data.DiaryEntry
import com.dragon.roleplay.data.Models
import kotlinx.coroutines.launch
import org.json.JSONObject

@Composable
fun DiariesScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    val items = remember(cid) { mutableStateListOf<DiaryEntry>() }
    var loaded by remember(cid) { mutableStateOf(false) }
    var generating by remember(cid) { mutableStateOf(false) }
    var editing by remember(cid) { mutableStateOf<DiaryEntry?>(null) }
    var showEditor by remember(cid) { mutableStateOf(false) }
    var deleting by remember(cid) { mutableStateOf<DiaryEntry?>(null) }
    var autoDiary by remember(cid) { mutableStateOf(true) }
    var autoBusy by remember(cid) { mutableStateOf(false) }
    var readback by remember(cid) { mutableStateOf(true) }
    var readbackBusy by remember(cid) { mutableStateOf(false) }
    val scope = rememberCoroutineScope()

    suspend fun reload() {
        when (val r = vm.api.diaries(cid)) {
            is ApiResult.Success -> { items.clear(); items.addAll(Models.diaries(r.body)); loaded = true }
            is ApiResult.Failure -> { loaded = true; vm.show("${userErrorText(r.code, r.message)}") }
        }
    }
    LaunchedEffect(cid) {
        reload()
        when (val r = vm.api.diarySettings(cid)) {
            is ApiResult.Success -> try {
                val o = JSONObject(r.body)
                autoDiary = o.optBoolean("auto_enabled", true)
                readback = o.optBoolean("readback_enabled", true)
            } catch (e: Exception) { autoDiary = true; readback = true }
            is ApiResult.Failure -> Unit
        }
    }

    PageScaffold("角色日记", vm, nav, right = {
        TextButton(onClick = { editing = null; showEditor = true }) {
            Text("＋ 写一篇", color = Wx.Green, fontSize = 12.sp)
        }
    }) { modifier ->
        Column(modifier.fillMaxSize().background(Wx.Bg)) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text("角色自己写日记", fontSize = 13.5.sp, color = Wx.Text)
                    Text("按真实日期，一天最多一篇；聊过才写，约 10 分钟后后台写", fontSize = 10.5.sp, color = Wx.Sub)
                }
                Switch(checked = autoDiary, enabled = !autoBusy, onCheckedChange = { on ->
                    autoBusy = true
                    scope.launch {
                        when (val r = vm.api.setDiarySettings(cid, on, readback)) {
                            is ApiResult.Success -> autoDiary = on
                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                        }
                        autoBusy = false
                    }
                })
            }
            Row(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text("让日记参与后续聊天", fontSize = 13.5.sp, color = Wx.Text)
                    Text("关闭后，日记仍可查看和手动写，但不再进入聊天与主动消息的背景", fontSize = 10.5.sp, color = Wx.Sub)
                }
                Switch(checked = readback, enabled = !readbackBusy, onCheckedChange = { on ->
                    readbackBusy = true
                    scope.launch {
                        when (val r = vm.api.setDiarySettings(cid, autoDiary, on)) {
                            is ApiResult.Success -> readback = on
                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                        }
                        readbackBusy = false
                    }
                })
            }
            OutlinedButton(
                onClick = {
                    generating = true
                    scope.launch {
                        when (val r = vm.api.generateDiary(cid)) {
                            is ApiResult.Success -> { vm.show("日记已生成"); reload() }
                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                        }
                        generating = false
                    }
                }, enabled = !generating,
                modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp),
                shape = RoundedCornerShape(8.dp),
            ) { Text(if (generating) "正在写日记…" else "根据最近聊天写一篇日记", fontSize = 13.sp) }
            Text("打开后，最近日记会作为她自己的日记内容，出现在后续聊天和主动消息里；不会改掉背景设定和已确认的记忆；修改或删除后，下一次就会生效。",
                fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(horizontal = 14.dp))
            LazyColumn(Modifier.weight(1f).fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
                contentPadding = PaddingValues(bottom = 16.dp)) {
                items(items, key = { it.id }) { d ->
                    Card(colors = CardDefaults.cardColors(containerColor = Color.White),
                        shape = RoundedCornerShape(10.dp),
                        modifier = Modifier.fillMaxWidth().clickable { editing = d; showEditor = true }) {
                        Column(Modifier.padding(12.dp)) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Text(d.title, fontSize = 14.sp, fontWeight = FontWeight.SemiBold,
                                    color = Wx.Text, modifier = Modifier.weight(1f))
                                if (d.mood.isNotBlank()) {
                                    Text("心情：${d.mood}", fontSize = 10.5.sp, color = Wx.Sub)
                                }
                            }
                            Text(d.content, fontSize = 12.sp, color = Wx.Sub, lineHeight = 18.sp,
                                modifier = Modifier.padding(top = 6.dp))
                            Row(Modifier.fillMaxWidth().padding(top = 4.dp),
                                verticalAlignment = Alignment.CenterVertically) {
                                Text(when { d.autoGenerated -> "角色自己写的"; d.source == "ai" -> "AI 生成"; else -> "手动" },
                                    fontSize = 10.sp, color = if (d.autoGenerated) Wx.GreenDark else if (d.source == "ai") Wx.Blue else Wx.Sub)
                                Spacer(Modifier.weight(1f))
                                TextButton(onClick = { editing = d; showEditor = true }) {
                                    Text("编辑", fontSize = 12.sp, color = Wx.Green)
                                }
                                TextButton(onClick = { deleting = d }) {
                                    Text("删除", fontSize = 12.sp, color = Wx.Danger)
                                }
                            }
                        }
                    }
                }
                if (items.isEmpty() && loaded) {
                    item { Text("还没有日记，可以手写，或根据最近聊天生成。",
                        fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(20.dp)) }
                }
            }
        }
    }

    if (showEditor) {
        var title by remember(editing?.id) { mutableStateOf(editing?.title ?: "角色日记") }
        var content by remember(editing?.id) { mutableStateOf(editing?.content.orEmpty()) }
        var mood by remember(editing?.id) { mutableStateOf(editing?.mood.orEmpty()) }
        WxAlertDialog(onDismissRequest = { showEditor = false }, containerColor = Color.White,
            title = { Text(if (editing == null) "写一篇日记" else "编辑日记") },
            text = {
                Column {
                    WxTextField(value = title, onValueChange = { title = it.take(80) },
                        label = { Text("标题", fontSize = 12.sp) }, singleLine = true,
                        modifier = Modifier.widthIn(max = dialogInputWidth("标题")))
                    WxTextField(value = content, onValueChange = { content = it.take(4000) },
                        label = { Text("正文", fontSize = 12.sp) }, minLines = 5,
                        modifier = Modifier.fillMaxWidth().padding(top = 8.dp))
                    WxTextField(value = mood, onValueChange = { mood = it.take(40) },
                        label = { Text("今天的心情（可选）", fontSize = 12.sp) }, singleLine = true,
                        modifier = Modifier.widthIn(max = dialogInputWidth("今天的心情（可选）")).padding(top = 8.dp))
                }
            },
            confirmButton = {
                TextButton(enabled = content.isNotBlank(), onClick = {
                    scope.launch {
                        val t = title.trim().ifBlank { "角色日记" }
                        val r = if (editing == null) vm.api.createDiary(cid, t, content.trim(), mood.trim())
                        else vm.api.updateDiary(cid, editing!!.id, t, content.trim(), mood.trim())
                        when (r) {
                            is ApiResult.Success -> { showEditor = false; vm.show("已保存"); reload() }
                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                        }
                    }
                }) { Text("保存", color = Wx.Green) }
            },
            dismissButton = { TextButton(onClick = { showEditor = false }) { Text("取消", color = Wx.Sub) } })
    }

    val del = deleting
    if (del != null) {
        WxAlertDialog(onDismissRequest = { deleting = null }, title = { Text("删除这篇日记？") },
            text = { Text("「${del.title}」会被删除，聊天记录与记忆不受影响。",
                fontSize = 13.sp, color = Wx.Sub, lineHeight = 20.sp) },
            confirmButton = { TextButton(onClick = {
                deleting = null
                scope.launch {
                    when (val r = vm.api.deleteDiary(cid, del.id)) {
                        is ApiResult.Success -> { vm.show("已删除"); reload() }
                        is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                    }
                }
            }) { Text("删除", color = Wx.Danger) } },
            dismissButton = { TextButton(onClick = { deleting = null }) { Text("取消", color = Wx.Sub) } })
    }
}
