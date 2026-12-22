package com.dragon.roleplay.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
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
import com.dragon.roleplay.data.QuickReply
import java.util.UUID

private fun autoTriggerLabel(value: String): String = when (value) {
    QuickReply.AUTO_OPENING -> "自动·开场一次"
    QuickReply.AUTO_EVERY_TURN -> "自动·每轮"
    else -> ""
}

/** 每个角色自己的快捷回复：新建 / 编辑 / 删除 / 上下移动；只存本机。 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun QuickReplyScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    val items = remember(cid) { mutableStateListOf<QuickReply>() }
    var showEditor by remember { mutableStateOf(false) }
    var editIndex by remember { mutableStateOf(-1) }
    var editTitle by remember { mutableStateOf("") }
    var editContent by remember { mutableStateOf("") }
    var editAuto by remember { mutableStateOf(QuickReply.AUTO_NONE) }

    LaunchedEffect(cid) {
        vm.ensureQuickReplies(cid)
        items.clear()
        items.addAll(vm.quickReplies[cid] ?: emptyList())
    }

    fun persist() {
        vm.saveQuickReplies(cid, items.toList())
    }

    PageScaffold("快捷回复", vm, nav, right = {
        TextButton(onClick = {
            editIndex = -1; editTitle = ""; editContent = ""; editAuto = QuickReply.AUTO_NONE; showEditor = true
        }) { Text("＋ 新建", color = Wx.Green) }
    }) { padding ->
        Column(padding.fillMaxSize().padding(12.dp)) {
            Text("点按直接发送 · 长按填入输入框 · 只存在本机，按角色分开",
                fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(bottom = 4.dp))
            Text("设为「开场一次 / 每轮」的快捷回复会在小剧场里自动作为幕后指令带给 AI，不显示为聊天消息；点按发送 / 长按填入仍按原文当消息发。",
                fontSize = 10.5.sp, color = Wx.Sub, lineHeight = 15.sp, modifier = Modifier.padding(bottom = 8.dp))
            if (items.isEmpty()) {
                Text("还没有快捷回复，点右上角「＋ 新建」", fontSize = 13.sp, color = Wx.Sub,
                    modifier = Modifier.padding(top = 24.dp))
            } else {
                LazyColumn(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    itemsIndexed(items, key = { _, q -> q.id }) { index, q ->
                        Card(
                            modifier = Modifier.animateItem().fillMaxWidth().clickable {
                                editIndex = index; editTitle = q.title; editContent = q.content; editAuto = q.autoTrigger; showEditor = true
                            },
                        ) {
                            Column(Modifier.padding(12.dp)) {
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                    Text(q.title.ifBlank { "（无名）" }, fontSize = 13.5.sp,
                                        fontWeight = FontWeight.SemiBold, color = Wx.Text)
                                    if (autoTriggerLabel(q.autoTrigger).isNotEmpty()) {
                                        Spacer(Modifier.width(6.dp))
                                        Text(autoTriggerLabel(q.autoTrigger), fontSize = 10.sp, color = Wx.Green)
                                    }
                                }
                                Text(q.content, fontSize = 12.sp, color = Wx.Sub,
                                    maxLines = 2, modifier = Modifier.padding(top = 2.dp))
                                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                                    TextButton(enabled = index > 0, onClick = {
                                        val prev = items[index - 1]
                                        items[index - 1] = items[index]
                                        items[index] = prev
                                        persist()
                                    }) { Text("上移", fontSize = 11.sp, color = Wx.Sub) }
                                    TextButton(enabled = index < items.size - 1, onClick = {
                                        val next = items[index + 1]
                                        items[index + 1] = items[index]
                                        items[index] = next
                                        persist()
                                    }) { Text("下移", fontSize = 11.sp, color = Wx.Sub) }
                                    TextButton(onClick = {
                                        items.removeAt(index)
                                        persist()
                                    }) { Text("删除", fontSize = 11.sp, color = Wx.Danger) }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if (showEditor) {
        WxAlertDialog(
            onDismissRequest = { showEditor = false },
            containerColor = Color.White,
            title = { Text(if (editIndex >= 0) "编辑快捷回复" else "新建快捷回复") },
            text = {
                Column {
                    WxTextField(
                        value = editTitle, onValueChange = { editTitle = it },
                        label = { Text("名称（列表里显示）", fontSize = 12.sp) },
                        singleLine = true, modifier = Modifier.widthIn(max = dialogInputWidth("名称（列表里显示）")),
                    )
                    Spacer(Modifier.height(6.dp))
                    WxTextField(
                        value = editContent, onValueChange = { editContent = it },
                        label = { Text("正文（点按直接发送）", fontSize = 12.sp) },
                        minLines = 3, maxLines = 8, modifier = Modifier.fillMaxWidth(),
                    )
                    Spacer(Modifier.height(8.dp))
                    Text("自动执行", fontSize = 12.sp, color = Wx.Sub)
                    listOf(
                        QuickReply.AUTO_NONE to "不自动",
                        QuickReply.AUTO_OPENING to "开场一次",
                        QuickReply.AUTO_EVERY_TURN to "每轮",
                    ).forEach { (value, label) ->
                        Row(
                            Modifier.fillMaxWidth().clickable { editAuto = value }.padding(vertical = 1.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            RadioButton(selected = editAuto == value, onClick = { editAuto = value })
                            Text(label, fontSize = 12.5.sp, color = Wx.Text)
                        }
                    }
                    Text("自动执行的内容是幕后指令，不显示为聊天消息、不进聊天记录；点按发送 / 长按填入仍按原文发消息。",
                        fontSize = 10.5.sp, color = Wx.Sub, lineHeight = 15.sp)
                }
            },
            confirmButton = {
                TextButton(enabled = editContent.isNotBlank(), onClick = {
                    val text = editContent.trim()
                    if (editIndex >= 0) {
                        items[editIndex] = items[editIndex].copy(title = editTitle.trim(), content = text, autoTrigger = editAuto)
                    } else {
                        items.add(QuickReply(UUID.randomUUID().toString(), editTitle.trim(), text, editAuto))
                    }
                    persist()
                    showEditor = false
                }) { Text("保存") }
            },
            dismissButton = { TextButton(onClick = { showEditor = false }) { Text("取消") } },
        )
    }
}
