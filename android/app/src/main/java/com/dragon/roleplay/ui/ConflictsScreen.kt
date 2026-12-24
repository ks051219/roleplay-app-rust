package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

import androidx.compose.foundation.background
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
import com.dragon.roleplay.data.ConflictEvent
import com.dragon.roleplay.data.Models
import kotlinx.coroutines.launch

@Composable
fun ConflictsScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    val items = remember(cid) { mutableStateListOf<ConflictEvent>() }
    var loaded by remember(cid) { mutableStateOf(false) }
    var showAdd by remember(cid) { mutableStateOf(false) }
    var resolving by remember(cid) { mutableStateOf<ConflictEvent?>(null) }
    val scope = rememberCoroutineScope()
    suspend fun reload() {
        when (val r = vm.api.conflicts(cid)) {
            is ApiResult.Success -> { items.clear(); items.addAll(Models.conflicts(r.body)); loaded = true }
            is ApiResult.Failure -> { loaded = true; vm.show("${userErrorText(r.code, r.message)}") }
        }
    }
    LaunchedEffect(cid) { reload() }

    PageScaffold("争执与和好", vm, nav, right = {
        TextButton(onClick = { showAdd = true }) { Text("＋ 记录", color = Wx.Green, fontSize = 12.sp) }
    }) { modifier ->
        Column(modifier.fillMaxSize().background(Wx.Bg)) {
            Text("还没和好的事会被当作情绪背景带给 AI；标成“已和好”后就不再影响聊天。",
                fontSize = 11.sp, color = Wx.Sub, lineHeight = 17.sp,
                modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp))
            LazyColumn(Modifier.weight(1f).fillMaxWidth().padding(horizontal = 12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
                contentPadding = PaddingValues(bottom = 16.dp)) {
                items(items, key = { it.id }) { c ->
                    Card(colors = CardDefaults.cardColors(containerColor = Color.White),
                        shape = RoundedCornerShape(10.dp), modifier = Modifier.fillMaxWidth()) {
                        Column(Modifier.padding(12.dp)) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Text(c.title, fontSize = 14.sp, fontWeight = FontWeight.SemiBold,
                                    color = Wx.Text, modifier = Modifier.weight(1f))
                                Text(if (c.status == "open") "还没和好" else "已和好", fontSize = 10.sp,
                                    color = if (c.status == "open") Wx.Danger else Wx.GreenDark)
                            }
                            if (c.detail.isNotBlank()) Text(c.detail, fontSize = 12.sp, color = Wx.Sub,
                                lineHeight = 18.sp, modifier = Modifier.padding(top = 5.dp))
                            if (c.resolution.isNotBlank()) Text("和好记录：${c.resolution}",
                                fontSize = 11.5.sp, color = Wx.GreenDark, lineHeight = 17.sp,
                                modifier = Modifier.padding(top = 5.dp))
                            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                                if (c.status == "open") {
                                    TextButton(onClick = { resolving = c }) {
                                        Text("标为已和好", fontSize = 12.sp, color = Wx.Green)
                                    }
                                }
                                TextButton(onClick = {
                                    scope.launch {
                                        when (val r = vm.api.deleteConflict(cid, c.id)) {
                                            is ApiResult.Success -> { vm.show("已删除"); reload() }
                                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                                        }
                                    }
                                }) { Text("删除", fontSize = 12.sp, color = Wx.Danger) }
                            }
                        }
                    }
                }
                if (items.isEmpty() && loaded) item {
                    Text("还没有记录争执。", fontSize = 12.sp, color = Wx.Sub,
                        modifier = Modifier.padding(20.dp))
                }
            }
        }
    }

    if (showAdd) {
        var title by remember { mutableStateOf("") }
        var detail by remember { mutableStateOf("") }
        WxAlertDialog(onDismissRequest = { showAdd = false }, containerColor = Color.White,
            title = { Text("记录一次争执") },
            text = { Column {
                WxTextField(value = title, onValueChange = { title = it.take(120) },
                    label = { Text("为了什么争执", fontSize = 12.sp) }, singleLine = true,
                    modifier = Modifier.widthIn(max = dialogInputWidth("为了什么争执")))
                WxTextField(value = detail, onValueChange = { detail = it.take(2000) },
                    label = { Text("经过（可不填）", fontSize = 12.sp) }, minLines = 3,
                    modifier = Modifier.fillMaxWidth().padding(top = 8.dp))
            } },
            confirmButton = { TextButton(enabled = title.isNotBlank(), onClick = {
                scope.launch {
                    when (val r = vm.api.createConflict(cid, title.trim(), detail.trim())) {
                        is ApiResult.Success -> { showAdd = false; vm.show("已记录"); reload() }
                        is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                    }
                }
            }) { Text("保存", color = Wx.Green) } },
            dismissButton = { TextButton(onClick = { showAdd = false }) { Text("取消", color = Wx.Sub) } })
    }

    val target = resolving
    if (target != null) {
        var resolution by remember(target.id) { mutableStateOf("") }
        WxAlertDialog(onDismissRequest = { resolving = null }, containerColor = Color.White,
            title = { Text("怎么和好的？") },
            text = { Column {
                Text("「${target.title}」", fontSize = 12.sp, color = Wx.Sub)
                WxTextField(value = resolution, onValueChange = { resolution = it.take(1000) },
                    label = { Text("是怎么和好的（可不填）", fontSize = 12.sp) }, minLines = 3,
                    modifier = Modifier.fillMaxWidth().padding(top = 8.dp))
            } },
            confirmButton = { TextButton(onClick = {
                scope.launch {
                    when (val r = vm.api.updateConflict(cid, target.id, "resolved", resolution.trim())) {
                        is ApiResult.Success -> { resolving = null; vm.show("已标为和好"); reload() }
                        is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                    }
                }
            }) { Text("确定和好", color = Wx.Green) } },
            dismissButton = { TextButton(onClick = { resolving = null }) { Text("取消", color = Wx.Sub) } })
    }
}
