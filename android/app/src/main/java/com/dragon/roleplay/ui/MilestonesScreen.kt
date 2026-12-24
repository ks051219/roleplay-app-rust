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
import com.dragon.roleplay.data.Milestone
import com.dragon.roleplay.data.Models
import kotlinx.coroutines.launch

@Composable
fun MilestonesScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    val items = remember(cid) { mutableStateListOf<Milestone>() }
    var loaded by remember(cid) { mutableStateOf(false) }
    var editing by remember(cid) { mutableStateOf<Milestone?>(null) }
    var showEditor by remember(cid) { mutableStateOf(false) }
    var deleting by remember(cid) { mutableStateOf<Milestone?>(null) }
    val scope = rememberCoroutineScope()

    suspend fun reload() {
        when (val r = vm.api.milestones(cid)) {
            is ApiResult.Success -> { items.clear(); items.addAll(Models.milestones(r.body)); loaded = true }
            is ApiResult.Failure -> { loaded = true; vm.show("${userErrorText(r.code, r.message)}") }
        }
    }
    LaunchedEffect(cid) { reload() }

    PageScaffold("共同纪念日", vm, nav, right = {
        TextButton(onClick = { editing = null; showEditor = true }) {
            Text("＋ 添加", color = Wx.Green, fontSize = 12.sp)
        }
    }) { modifier ->
        Column(modifier.fillMaxSize().background(Wx.Bg)) {
            Text("记下你们共同的重要日子；打开“每年重复”的会按年出现，最近的一个会被当作她的背景资料记得。",
                fontSize = 11.sp, color = Wx.Sub, lineHeight = 17.sp,
                modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp))
            LazyColumn(Modifier.weight(1f).fillMaxWidth().padding(horizontal = 12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
                contentPadding = PaddingValues(bottom = 16.dp)) {
                items(items, key = { it.id }) { m ->
                    val countdown = when {
                        m.daysUntil == 0 -> "就是今天"
                        m.daysUntil > 0 -> "还有 ${m.daysUntil} 天"
                        else -> "已过去 ${-m.daysUntil} 天"
                    }
                    Card(colors = CardDefaults.cardColors(containerColor = Color.White),
                        shape = RoundedCornerShape(10.dp),
                        modifier = Modifier.fillMaxWidth().clickable { editing = m; showEditor = true }) {
                        Column(Modifier.padding(12.dp)) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Text(m.title, fontSize = 14.sp, fontWeight = FontWeight.SemiBold,
                                    color = Wx.Text, modifier = Modifier.weight(1f))
                                Text(countdown, fontSize = 11.sp, color = Wx.GreenDark)
                            }
                            Text("${m.nextDate}${if (m.recurring) " · 每年重复" else ""}",
                                fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 4.dp))
                            if (m.note.isNotBlank()) {
                                Text(m.note, fontSize = 12.sp, color = Wx.Sub, lineHeight = 18.sp,
                                    modifier = Modifier.padding(top = 4.dp))
                            }
                            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                                TextButton(onClick = { editing = m; showEditor = true }) {
                                    Text("编辑", fontSize = 12.sp, color = Wx.Green)
                                }
                                TextButton(onClick = { deleting = m }) {
                                    Text("删除", fontSize = 12.sp, color = Wx.Danger)
                                }
                            }
                        }
                    }
                }
                if (items.isEmpty() && loaded) {
                    item { Text("还没有纪念日，点右上角「＋ 添加」记下第一个共同日子。",
                        fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(20.dp)) }
                }
            }
        }
    }

    if (showEditor) {
        var title by remember(editing?.id) { mutableStateOf(editing?.title.orEmpty()) }
        var date by remember(editing?.id) { mutableStateOf(editing?.date ?: "2026-01-01") }
        var recurring by remember(editing?.id) { mutableStateOf(editing?.recurring ?: true) }
        var note by remember(editing?.id) { mutableStateOf(editing?.note.orEmpty()) }
        WxAlertDialog(onDismissRequest = { showEditor = false }, containerColor = Color.White,
            title = { Text(if (editing == null) "添加纪念日" else "编辑纪念日") },
            text = {
                Column {
                    WxTextField(value = title, onValueChange = { title = it.take(80) },
                        label = { Text("名称", fontSize = 12.sp) }, singleLine = true,
                        modifier = Modifier.widthIn(max = dialogInputWidth("名称")))
                    WxTextField(value = date, onValueChange = { date = it.take(10) },
                        label = { Text("日期（YYYY-MM-DD）", fontSize = 12.sp) }, singleLine = true,
                        modifier = Modifier.widthIn(max = dialogInputWidth("日期（YYYY-MM-DD）")).padding(top = 8.dp))
                    WxCheckRow("每年重复", recurring) { recurring = it }
                    WxTextField(value = note, onValueChange = { note = it.take(500) },
                        label = { Text("备注（可选）", fontSize = 12.sp) }, minLines = 2,
                        modifier = Modifier.fillMaxWidth().padding(top = 6.dp))
                }
            },
            confirmButton = {
                TextButton(enabled = title.isNotBlank() && date.length == 10, onClick = {
                    scope.launch {
                        val r = if (editing == null) {
                            vm.api.createMilestone(cid, title.trim(), date.trim(), recurring, note.trim())
                        } else {
                            vm.api.updateMilestone(cid, editing!!.id, title.trim(), date.trim(), recurring, note.trim())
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
        WxAlertDialog(onDismissRequest = { deleting = null }, title = { Text("删除这个纪念日？") },
            text = { Text("「${del.title}」会被删除，聊天记录不受影响。", fontSize = 13.sp, color = Wx.Sub) },
            confirmButton = { TextButton(onClick = {
                deleting = null
                scope.launch {
                    when (val r = vm.api.deleteMilestone(cid, del.id)) {
                        is ApiResult.Success -> { vm.show("已删除"); reload() }
                        is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                    }
                }
            }) { Text("删除", color = Wx.Danger) } },
            dismissButton = { TextButton(onClick = { deleting = null }) { Text("取消", color = Wx.Sub) } })
    }
}
