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
import com.dragon.roleplay.data.AlbumEntry
import com.dragon.roleplay.data.Models
import kotlinx.coroutines.launch

@Composable
fun AlbumScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    val items = remember(cid) { mutableStateListOf<AlbumEntry>() }
    var loaded by remember(cid) { mutableStateOf(false) }
    var showAdd by remember(cid) { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    suspend fun reload() {
        when (val r = vm.api.album(cid)) {
            is ApiResult.Success -> { items.clear(); items.addAll(Models.album(r.body)); loaded = true }
            is ApiResult.Failure -> { loaded = true; vm.show("${userErrorText(r.code, r.message)}") }
        }
    }
    LaunchedEffect(cid) { reload() }

    PageScaffold("回忆册", vm, nav, right = {
        TextButton(onClick = { showAdd = true }) { Text("＋ 添加", color = Wx.Green, fontSize = 12.sp) }
    }) { modifier ->
        Column(modifier.fillMaxSize().background(Wx.Bg)) {
            Text("也可以在聊天里长按一条消息，选“收藏到回忆册”；这里只收藏回忆，不影响聊天和记忆。",
                fontSize = 11.sp, color = Wx.Sub, lineHeight = 17.sp,
                modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp))
            LazyColumn(Modifier.weight(1f).fillMaxWidth().padding(horizontal = 12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
                contentPadding = PaddingValues(bottom = 16.dp)) {
                items(items, key = { it.id }) { a ->
                    Card(colors = CardDefaults.cardColors(containerColor = Color.White),
                        shape = RoundedCornerShape(10.dp), modifier = Modifier.fillMaxWidth()) {
                        Column(Modifier.padding(12.dp)) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Text(a.title, fontSize = 14.sp, fontWeight = FontWeight.SemiBold,
                                    color = Wx.Text, modifier = Modifier.weight(1f))
                                TextButton(onClick = {
                                    scope.launch {
                                        when (val r = vm.api.deleteAlbum(cid, a.id)) {
                                            is ApiResult.Success -> { vm.show("已移除"); reload() }
                                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                                        }
                                    }
                                }) { Text("移除", fontSize = 12.sp, color = Wx.Danger) }
                            }
                            Text(a.content, fontSize = 12.sp, color = Wx.Sub, lineHeight = 18.sp)
                            Text(a.createdAt.take(10), fontSize = 10.sp, color = Wx.Sub,
                                modifier = Modifier.padding(top = 4.dp))
                        }
                    }
                }
                if (items.isEmpty() && loaded) item {
                    Text("还没有收藏的回忆。", fontSize = 12.sp, color = Wx.Sub,
                        modifier = Modifier.padding(20.dp))
                }
            }
        }
    }

    if (showAdd) {
        var title by remember { mutableStateOf("回忆") }
        var content by remember { mutableStateOf("") }
        WxAlertDialog(onDismissRequest = { showAdd = false }, containerColor = Color.White,
            title = { Text("添加一段回忆") },
            text = { Column {
                WxTextField(value = title, onValueChange = { title = it.take(80) },
                    label = { Text("标题", fontSize = 12.sp) }, singleLine = true,
                    modifier = Modifier.widthIn(max = dialogInputWidth("标题")))
                WxTextField(value = content, onValueChange = { content = it.take(4000) },
                    label = { Text("内容", fontSize = 12.sp) }, minLines = 4,
                    modifier = Modifier.fillMaxWidth().padding(top = 8.dp))
            } },
            confirmButton = { TextButton(enabled = content.isNotBlank(), onClick = {
                scope.launch {
                    when (val r = vm.api.createAlbum(cid, title.trim().ifBlank { "回忆" }, content.trim())) {
                        is ApiResult.Success -> { showAdd = false; vm.show("已收藏"); reload() }
                        is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                    }
                }
            }) { Text("保存", color = Wx.Green) } },
            dismissButton = { TextButton(onClick = { showAdd = false }) { Text("取消", color = Wx.Sub) } })
    }
}
