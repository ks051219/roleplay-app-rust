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
import com.dragon.roleplay.data.GrowthEvent
import com.dragon.roleplay.data.Models
import kotlinx.coroutines.launch

private val EventKinds = listOf(
    "milestone" to "重要时刻", "warmth" to "温暖", "conflict" to "争执",
    "change" to "变化", "other" to "其他",
)

@Composable
fun GrowthEventsScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    val items = remember(cid) { mutableStateListOf<GrowthEvent>() }
    var loaded by remember(cid) { mutableStateOf(false) }
    var showEditor by remember(cid) { mutableStateOf(false) }
    val scope = rememberCoroutineScope()

    suspend fun reload() {
        when (val r = vm.api.growthEvents(cid)) {
            is ApiResult.Success -> {
                items.clear(); items.addAll(Models.growthEvents(r.body)); loaded = true
            }
            is ApiResult.Failure -> { loaded = true; vm.show("${userErrorText(r.code, r.message)}") }
        }
    }
    LaunchedEffect(cid) { reload() }

    PageScaffold("发生过的重要事", vm, nav, right = {
        TextButton(onClick = { showEditor = true }) {
            Text("＋ 记录", color = Wx.Green, fontSize = 12.sp)
        }
    }) { modifier ->
        Column(modifier.fillMaxSize().background(Wx.Bg)) {
            Text("记录她经历的重要事件；勾选后会同时写成一条经历记忆，供以后的聊天与成长参考。",
                fontSize = 11.sp, color = Wx.Sub,
                modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp))
            LazyColumn(Modifier.weight(1f).fillMaxWidth().padding(horizontal = 12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
                contentPadding = PaddingValues(bottom = 16.dp)) {
                items(items, key = { it.id }) { event -> EventCard(event) }
                if (items.isEmpty() && loaded) {
                    item { Text("还没有记录重要的事，点右上角「＋ 记录」写一件。",
                        fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(20.dp)) }
                }
            }
        }
    }

    if (showEditor) {
        EventEditorDialog(onDismiss = { showEditor = false }, onSave = { title, detail, kind, saveMemory ->
            scope.launch {
                when (val r = vm.api.createGrowthEvent(cid, title, detail, kind, saveMemory)) {
                    is ApiResult.Success -> { showEditor = false; vm.show("事件已记录"); reload() }
                    is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                }
            }
        })
    }
}

@Composable
private fun EventCard(event: GrowthEvent) {
    Card(colors = CardDefaults.cardColors(containerColor = Color.White),
        shape = RoundedCornerShape(10.dp), modifier = Modifier.fillMaxWidth()) {
        Column(Modifier.padding(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                val label = EventKinds.firstOrNull { it.first == event.kind }?.second ?: event.kind
                Surface(shape = RoundedCornerShape(10.dp), color = Wx.GreenSoft) {
                    Text(label, fontSize = 10.sp, color = Wx.GreenDark,
                        modifier = Modifier.padding(horizontal = 7.dp, vertical = 3.dp))
                }
                Text(event.title, fontSize = 14.sp, fontWeight = FontWeight.SemiBold,
                    color = Wx.Text, modifier = Modifier.padding(start = 8.dp).weight(1f))
            }
            if (event.detail.isNotBlank()) {
                Text(event.detail, fontSize = 12.sp, color = Wx.Sub, lineHeight = 18.sp,
                    modifier = Modifier.padding(top = 6.dp))
            }
            Row(Modifier.padding(top = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                if (!event.memoryId.isNullOrBlank()) {
                    Text("已写入记忆", fontSize = 10.sp, color = Wx.Blue)
                }
                Spacer(Modifier.weight(1f))
                Text(event.createdAt.take(10), fontSize = 10.sp, color = Wx.Sub)
            }
        }
    }
}

@Composable
private fun EventEditorDialog(onDismiss: () -> Unit,
                              onSave: (String, String, String, Boolean) -> Unit) {
    var title by remember { mutableStateOf("") }
    var detail by remember { mutableStateOf("") }
    var kind by remember { mutableStateOf("milestone") }
    var saveMemory by remember { mutableStateOf(true) }
    WxAlertDialog(onDismissRequest = onDismiss, containerColor = Color.White,
        title = { Text("记录重要的事") },
        text = {
            Column {
                WxTextField(value = title, onValueChange = { title = it.take(120) },
                    label = { Text("发生了什么", fontSize = 12.sp) }, singleLine = true,
                    modifier = Modifier.widthIn(max = dialogInputWidth("发生了什么")))
                WxTextField(value = detail, onValueChange = { detail = it.take(2000) },
                    label = { Text("补充说明（可选）", fontSize = 12.sp) }, minLines = 2,
                    modifier = Modifier.fillMaxWidth().padding(top = 8.dp))
                Text("类型", fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(top = 10.dp))
                Row(Modifier.horizontalScroll(rememberScrollState()).padding(top = 4.dp)) {
                    EventKinds.forEach { (key, label) ->
                        FilterChip(selected = kind == key, onClick = { kind = key },
                            label = { Text(label, fontSize = 11.sp) },
                            modifier = Modifier.padding(end = 4.dp))
                    }
                }
                WxCheckRow("同时写成一条经历记忆", saveMemory) { saveMemory = it }
            }
        },
        confirmButton = {
            TextButton(enabled = title.isNotBlank(), onClick = {
                onSave(title.trim(), detail.trim(), kind, saveMemory)
            }) { Text("保存", color = Wx.Green) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("取消", color = Wx.Sub) } })
}
