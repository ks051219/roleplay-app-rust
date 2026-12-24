package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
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
import com.dragon.roleplay.data.Models
import com.dragon.roleplay.data.StorySave
import kotlinx.coroutines.launch

@Composable
fun StorySavesScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    val scope = rememberCoroutineScope()
    val name = remember(cid) { vm.characterName(cid) }
    var saves by remember(cid) { mutableStateOf(listOf<StorySave>()) }
    var loading by remember(cid) { mutableStateOf(true) }
    var busy by remember(cid) { mutableStateOf(false) }
    var saveDialog by remember { mutableStateOf(false) }
    var saveName by remember { mutableStateOf("") }
    var saveNote by remember { mutableStateOf("") }

    fun load() {
        scope.launch {
            loading = true
            when (val r = vm.api.storySaves(cid)) {
                is ApiResult.Success -> saves = Models.storySaves(r.body)
                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
            }
            loading = false
        }
    }
    LaunchedEffect(cid) { load() }

    PageScaffold("剧情存档", vm, nav, right = {
        TextButton(enabled = !busy, onClick = { saveName = ""; saveNote = ""; saveDialog = true }) {
            Text("保存当前", color = Wx.Green, fontSize = 13.sp)
        }
    }) { modifier ->
        Column(modifier.fillMaxSize().background(Wx.Bg).padding(14.dp)) {
            Text("$name · 存档与新分支", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
            Text("保存当前聊天与关系阶段；恢复时会另开一份新聊天，不会删掉原来的聊天。", fontSize = 11.sp, color = Wx.Sub, lineHeight = 16.sp, modifier = Modifier.padding(top = 4.dp))
            if (loading) {
                Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { CircularProgressIndicator(color = Wx.Green) }
            } else if (saves.isEmpty()) {
                Text("还没有剧情存档，点右上角“保存当前”。", fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(top = 20.dp))
            } else {
                Column(Modifier.fillMaxWidth().padding(top = 12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    saves.forEach { s ->
                        Column(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(14.dp)).padding(12.dp)) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Column(Modifier.weight(1f)) {
                                    Text(s.name, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
                                    Text("${s.messageCount} 条消息 · ${s.createdAt.take(16).replace("T", " ")}", fontSize = 10.5.sp, color = Wx.Sub)
                                    if (s.note.isNotBlank()) Text(s.note, fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 3.dp))
                                }
                                OutlinedButton(enabled = !busy, onClick = {
                                    scope.launch {
                                        busy = true
                                        when (val r = vm.api.restoreStorySave(cid, s.id)) {
                                            is ApiResult.Success -> {
                                                // 恢复存档不是服务端清空：只清理本地旧缓存，失败时已由 deleteCharacter 保持作废兜底，不中断恢复流程。
                                                try {
                                                    vm.cache.deleteCharacter(cid)
                                                } catch (e: Exception) {
                                                    android.util.Log.w("Roleplay", "restore cache delete failed: ${e.javaClass.simpleName}")
                                                }
                                                vm.show("已另开新分支")
                                                nav.navigate(Routes.chat(cid)) { launchSingleTop = true }
                                            }
                                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                                        }
                                        busy = false
                                    }
                                }) { Text("另开新分支", fontSize = 12.sp) }
                            }
                            Row(Modifier.padding(top = 4.dp), horizontalArrangement = Arrangement.End) {
                                Text("删除存档", fontSize = 11.sp, color = Color(0xFFB45309), modifier = Modifier.clickable(enabled = !busy) {
                                    scope.launch {
                                        busy = true
                                        when (val r = vm.api.deleteStorySave(cid, s.id)) {
                                            is ApiResult.Success -> load()
                                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                                        }
                                        busy = false
                                    }
                                }.padding(6.dp))
                            }
                        }
                    }
                }
            }
        }
    }

    if (saveDialog) {
        WxAlertDialog(
            onDismissRequest = { saveDialog = false },
            title = { Text("保存剧情存档") },
            text = {
                Column {
                    WxTextField(saveName, { saveName = it.take(60) }, label = { Text("存档名称") }, singleLine = true, modifier = Modifier.widthIn(max = dialogInputWidth("存档名称")))
                    WxTextField(saveNote, { saveNote = it.take(160) }, label = { Text("备注（可选）") }, modifier = Modifier.fillMaxWidth().padding(top = 6.dp))
                }
            },
            confirmButton = {
                TextButton(enabled = !busy, onClick = {
                    scope.launch {
                        busy = true
                        when (val r = vm.api.createStorySave(cid, saveName.ifBlank { "剧情存档" }, saveNote)) {
                            is ApiResult.Success -> { saveDialog = false; vm.show("已保存剧情存档"); load() }
                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                        }
                        busy = false
                    }
                }) { Text("保存", color = Wx.Green) }
            },
            dismissButton = { TextButton(onClick = { saveDialog = false }) { Text("取消") } },
        )
    }
}
