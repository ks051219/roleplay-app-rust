package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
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
import com.dragon.roleplay.data.Invitation
import com.dragon.roleplay.data.Models
import kotlinx.coroutines.launch

@Composable
fun InvitationsScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    val items = remember(cid) { mutableStateListOf<Invitation>() }
    var loaded by remember(cid) { mutableStateOf(false) }
    var showEditor by remember(cid) { mutableStateOf(false) }
    val scope = rememberCoroutineScope()

    suspend fun reload() {
        when (val r = vm.api.invitations(cid)) {
            is ApiResult.Success -> { items.clear(); items.addAll(Models.invitations(r.body)); loaded = true }
            is ApiResult.Failure -> { loaded = true; vm.show("${userErrorText(r.code, r.message)}") }
        }
    }
    LaunchedEffect(cid) { reload() }

    PageScaffold("她可以主动提起的事", vm, nav, right = {
        TextButton(onClick = { showEditor = true }) {
            Text("＋ 添加", color = Wx.Green, fontSize = 12.sp)
        }
    }) { modifier ->
        Column(modifier.fillMaxSize().background(Wx.Bg)) {
            Text("记下想让她主动提起的邀约或小事；开启她主动发消息后，还没提的条目会由她在合适的时候自然提起。",
                fontSize = 11.sp, color = Wx.Sub, lineHeight = 17.sp,
                modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp))
            LazyColumn(Modifier.weight(1f).fillMaxWidth().padding(horizontal = 12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
                contentPadding = PaddingValues(bottom = 16.dp)) {
                items(items, key = { it.id }) { inv ->
                    val statusLabel = when (inv.status) {
                        "done" -> "已完成"; "cancelled" -> "已取消"; else -> "还没提"
                    }
                    Card(colors = CardDefaults.cardColors(containerColor = Color.White),
                        shape = RoundedCornerShape(10.dp), modifier = Modifier.fillMaxWidth()) {
                        Column(Modifier.padding(12.dp)) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                val kindLabel = if (inv.kind == "event") "小事" else "邀约"
                                Surface(shape = RoundedCornerShape(10.dp), color = Wx.GreenSoft) {
                                    Text(kindLabel, fontSize = 10.sp, color = Wx.GreenDark,
                                        modifier = Modifier.padding(horizontal = 7.dp, vertical = 3.dp))
                                }
                                Text(inv.title, fontSize = 14.sp, fontWeight = FontWeight.SemiBold,
                                    color = Wx.Text, modifier = Modifier.padding(start = 8.dp).weight(1f))
                                Text(statusLabel, fontSize = 10.sp, color = Wx.Sub)
                            }
                            if (inv.detail.isNotBlank()) {
                                Text(inv.detail, fontSize = 12.sp, color = Wx.Sub, lineHeight = 18.sp,
                                    modifier = Modifier.padding(top = 6.dp))
                            }
                            Row(Modifier.fillMaxWidth().padding(top = 4.dp),
                                horizontalArrangement = Arrangement.End) {
                                if (inv.status == "pending") {
                                    TextButton(onClick = {
                                        scope.launch {
                                            when (val r = vm.api.updateInvitation(cid, inv.id, "done")) {
                                                is ApiResult.Success -> { vm.show("已完成"); reload() }
                                                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                                            }
                                        }
                                    }) { Text("标为已完成", fontSize = 12.sp, color = Wx.Green) }
                                }
                                TextButton(onClick = {
                                    scope.launch {
                                        when (val r = vm.api.deleteInvitation(cid, inv.id)) {
                                            is ApiResult.Success -> { vm.show("已删除"); reload() }
                                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                                        }
                                    }
                                }) { Text("删除", fontSize = 12.sp, color = Wx.Danger) }
                            }
                        }
                    }
                }
                if (items.isEmpty() && loaded) {
                    item { Text("还没有她可以主动提起的事，点右上角「＋ 添加」记下一条。",
                        fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(20.dp)) }
                }
            }
        }
    }

    if (showEditor) {
        var title by remember { mutableStateOf("") }
        var detail by remember { mutableStateOf("") }
        var kind by remember { mutableStateOf("invite") }
        WxAlertDialog(onDismissRequest = { showEditor = false }, containerColor = Color.White,
            title = { Text("添加邀约或小事") },
            text = {
                Column {
                    WxTextField(value = title, onValueChange = { title = it.take(120) },
                        label = { Text("想让她主动提起什么", fontSize = 12.sp) }, singleLine = true,
                        modifier = Modifier.widthIn(max = dialogInputWidth("想让她主动提起什么")))
                    WxTextField(value = detail, onValueChange = { detail = it.take(2000) },
                        label = { Text("补充说明（可选）", fontSize = 12.sp) }, minLines = 2,
                        modifier = Modifier.fillMaxWidth().padding(top = 8.dp))
                    Text("类型", fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(top = 8.dp))
                    Row(Modifier.horizontalScroll(rememberScrollState()).padding(top = 4.dp)) {
                        listOf("invite" to "邀约", "event" to "小事").forEach { (key, label) ->
                            FilterChip(selected = kind == key, onClick = { kind = key },
                                label = { Text(label, fontSize = 11.sp) },
                                modifier = Modifier.padding(end = 6.dp))
                        }
                    }
                }
            },
            confirmButton = {
                TextButton(enabled = title.isNotBlank(), onClick = {
                    scope.launch {
                        when (val r = vm.api.createInvitation(cid, title.trim(), detail.trim(), kind)) {
                            is ApiResult.Success -> { showEditor = false; vm.show("已添加"); reload() }
                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                        }
                    }
                }) { Text("保存", color = Wx.Green) }
            },
            dismissButton = { TextButton(onClick = { showEditor = false }) { Text("取消", color = Wx.Sub) } })
    }
}
