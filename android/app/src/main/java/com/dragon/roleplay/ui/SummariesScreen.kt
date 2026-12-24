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
import com.dragon.roleplay.data.ChapterSummary
import com.dragon.roleplay.data.Models
import kotlinx.coroutines.launch

@Composable
fun SummariesScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    val items = remember(cid) { mutableStateListOf<ChapterSummary>() }
    var loaded by remember(cid) { mutableStateOf(false) }
    var generating by remember(cid) { mutableStateOf(false) }
    var editing by remember(cid) { mutableStateOf<ChapterSummary?>(null) }
    var showEditor by remember(cid) { mutableStateOf(false) }
    var deleting by remember(cid) { mutableStateOf<ChapterSummary?>(null) }
    val scope = rememberCoroutineScope()

    suspend fun reload() {
        when (val r = vm.api.summaries(cid)) {
            is ApiResult.Success -> {
                items.clear(); items.addAll(Models.summaries(r.body)); loaded = true
            }
            is ApiResult.Failure -> { loaded = true; vm.show("${userErrorText(r.code, r.message)}") }
        }
    }
    LaunchedEffect(cid) { reload() }

    PageScaffold("前情提要", vm, nav, right = {
        TextButton(onClick = { editing = null; showEditor = true }) {
            Text("＋ 新建", color = Wx.Green, fontSize = 12.sp)
        }
    }) { modifier ->
        Column(modifier.fillMaxSize().background(Wx.Bg)) {
            OutlinedButton(
                onClick = {
                    generating = true
                    scope.launch {
                        when (val r = vm.api.generateSummary(cid)) {
                            is ApiResult.Success -> { vm.show("已生成并保存"); reload() }
                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                        }
                        generating = false
                    }
                },
                enabled = !generating,
                modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp),
                shape = RoundedCornerShape(8.dp),
            ) { Text(if (generating) "正在根据最近聊天生成前情提要…" else "根据最近聊天生成前情提要", fontSize = 13.sp) }
            Text("只会读取最近聊天并新增一条前情提要，不会改动聊天记录和记忆；生成后还可以自己改。",
                fontSize = 10.5.sp, color = Wx.Sub,
                modifier = Modifier.padding(horizontal = 14.dp))
            LazyColumn(Modifier.weight(1f).fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
                contentPadding = PaddingValues(bottom = 16.dp)) {
                items(items, key = { it.id }) { item ->
                    Card(colors = CardDefaults.cardColors(containerColor = Color.White),
                        shape = RoundedCornerShape(10.dp),
                        modifier = Modifier.fillMaxWidth().clickable {
                            editing = item; showEditor = true
                        }) {
                        Column(Modifier.padding(12.dp)) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Text(item.title, fontSize = 14.sp, fontWeight = FontWeight.SemiBold,
                                    color = Wx.Text, modifier = Modifier.weight(1f))
                                Surface(shape = RoundedCornerShape(10.dp),
                                    color = if (item.source == "ai") Wx.GreenSoft else Wx.ChipBg) {
                                    Text(if (item.source == "ai") "自动生成" else "手动",
                                        fontSize = 10.sp,
                                        color = if (item.source == "ai") Wx.GreenDark else Wx.Sub,
                                        modifier = Modifier.padding(horizontal = 7.dp, vertical = 3.dp))
                                }
                            }
                            Text(item.content, fontSize = 12.sp, color = Wx.Sub, lineHeight = 18.sp,
                                modifier = Modifier.padding(top = 6.dp))
                            Row(Modifier.fillMaxWidth().padding(top = 4.dp),
                                verticalAlignment = Alignment.CenterVertically) {
                                Text(item.updatedAt.take(10), fontSize = 10.sp, color = Wx.Sub)
                                Spacer(Modifier.weight(1f))
                                TextButton(onClick = { editing = item; showEditor = true }) {
                                    Text("编辑", fontSize = 12.sp, color = Wx.Green)
                                }
                                TextButton(onClick = { deleting = item }) {
                                    Text("删除", fontSize = 12.sp, color = Wx.Danger)
                                }
                            }
                        }
                    }
                }
                if (items.isEmpty() && loaded) {
                    item { Text("还没有前情提要，可以手动新建，或从最近聊天生成一条。",
                        fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(20.dp)) }
                }
            }
        }
    }

    if (showEditor) {
        var title by remember(editing?.id) { mutableStateOf(editing?.title ?: "前情提要") }
        var content by remember(editing?.id) { mutableStateOf(editing?.content.orEmpty()) }
        WxAlertDialog(onDismissRequest = { showEditor = false }, containerColor = Color.White,
            title = { Text(if (editing == null) "新建前情提要" else "编辑前情提要") },
            text = {
                Column {
                    WxTextField(value = title, onValueChange = { title = it.take(80) },
                        label = { Text("标题", fontSize = 12.sp) }, singleLine = true,
                        modifier = Modifier.widthIn(max = dialogInputWidth("标题")))
                    WxTextField(value = content, onValueChange = { content = it.take(4000) },
                        label = { Text("前情提要内容", fontSize = 12.sp) }, minLines = 4,
                        modifier = Modifier.fillMaxWidth().padding(top = 8.dp))
                }
            },
            confirmButton = {
                TextButton(enabled = content.isNotBlank(), onClick = {
                    scope.launch {
                        val r = if (editing == null) {
                            vm.api.createSummary(cid, title.trim().ifBlank { "前情提要" }, content.trim())
                        } else {
                            vm.api.updateSummary(cid, editing!!.id, title.trim().ifBlank { "前情提要" }, content.trim())
                        }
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
        WxAlertDialog(onDismissRequest = { deleting = null }, title = { Text("删除这条前情提要？") },
            text = { Text("「${del.title}」会被删除，聊天记录与记忆不受影响。",
                fontSize = 13.sp, color = Wx.Sub, lineHeight = 20.sp) },
            confirmButton = { TextButton(onClick = {
                deleting = null
                scope.launch {
                    when (val r = vm.api.deleteSummary(cid, del.id)) {
                        is ApiResult.Success -> { vm.show("已删除"); reload() }
                        is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                    }
                }
            }) { Text("删除", color = Wx.Danger) } },
            dismissButton = { TextButton(onClick = { deleting = null }) { Text("取消", color = Wx.Sub) } })
    }
}
