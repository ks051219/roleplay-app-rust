package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

import androidx.compose.foundation.background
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
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavHostController
import com.dragon.roleplay.core.ApiResult
import com.dragon.roleplay.data.DialogueExample
import com.dragon.roleplay.data.Models
import kotlinx.coroutines.launch

/** 示例对话管理页：列表 + 启用停用 / 新建 / 编辑 / 删除 / 上移下移。 */
@Composable
fun ExamplesScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    val items = remember(cid) { mutableStateListOf<DialogueExample>() }
    var loaded by remember(cid) { mutableStateOf(false) }
    var editing by remember(cid) { mutableStateOf<DialogueExample?>(null) }
    var showEditor by remember(cid) { mutableStateOf(false) }
    var deleting by remember(cid) { mutableStateOf<DialogueExample?>(null) }
    var moving by remember(cid) { mutableStateOf(false) }
    var toggling by remember(cid) { mutableStateOf(false) }
    val scope = rememberCoroutineScope()

    fun reload() {
        scope.launch {
            when (val r = vm.api.examples(cid)) {
                is ApiResult.Success -> { items.clear(); items.addAll(Models.dialogueExamples(r.body)); loaded = true }
                is ApiResult.Failure -> { loaded = true; vm.show("${userErrorText(r.code, r.message)}") }
            }
        }
    }
    LaunchedEffect(cid) { reload() }

    // 上移 / 下移：先本地调换，再把整份列表的 sort_order 重写为 0..n-1。
    fun move(index: Int, delta: Int) {
        val j = index + delta
        if (moving || j !in items.indices) return
        val copy = items.toMutableList()
        val tmp = copy[index]; copy[index] = copy[j]; copy[j] = tmp
        items.clear(); items.addAll(copy)
        moving = true
        scope.launch {
            try {
                for ((i, o) in copy.withIndex()) {
                    if (o.sortOrder != i) {
                        when (val r = vm.api.updateExample(cid, o.id, sortOrder = i)) {
                            is ApiResult.Success -> Unit
                            is ApiResult.Failure -> { vm.show("${userErrorText(r.code, r.message)}"); break }
                        }
                    }
                }
            } finally {
                moving = false
                reload()
            }
        }
    }

    // 启用 / 停用：先本地翻转，再落库；失败时重新拉取还原。
    fun toggle(o: DialogueExample, checked: Boolean) {
        if (toggling) return
        val idx = items.indexOfFirst { it.id == o.id }
        if (idx < 0) return
        items[idx] = o.copy(enabled = checked)
        toggling = true
        scope.launch {
            try {
                when (val r = vm.api.updateExample(cid, o.id, enabled = checked)) {
                    is ApiResult.Success -> Unit
                    is ApiResult.Failure -> { vm.show("${userErrorText(r.code, r.message)}"); reload() }
                }
            } finally {
                toggling = false
            }
        }
    }

    PageScaffold("示例对话", vm, nav, right = {
        TextButton(onClick = { editing = null; showEditor = true }) {
            Text("＋ 新建", color = Wx.Green, fontSize = 12.sp)
        }
    }) { modifier ->
        Column(modifier.fillMaxSize().background(Wx.Bg)) {
            Text("只示范角色平时怎么说话，不是已经发生过的剧情，不会当成事实或记忆。建议 3–4 段、每段 2–4 句，用「」写台词。总共约 1000 字，超出时会先去掉后面的部分。",
                fontSize = 10.5.sp, color = Wx.Sub, lineHeight = 16.sp,
                modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp))
            LazyColumn(
                Modifier.weight(1f).fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
                contentPadding = PaddingValues(bottom = 16.dp),
            ) {
                itemsIndexed(items, key = { _, o -> o.id }) { index, o ->
                    Card(
                        colors = CardDefaults.cardColors(containerColor = Color.White),
                        shape = RoundedCornerShape(10.dp),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Column(Modifier.padding(12.dp)) {
                            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                                Text(o.title.ifBlank { "示例 ${index + 1}" }, fontSize = 14.sp,
                                    fontWeight = FontWeight.SemiBold, color = Wx.Text,
                                    modifier = Modifier.weight(1f))
                                Text(if (o.enabled) "启用" else "停用", fontSize = 10.sp,
                                    color = if (o.enabled) Wx.Green else Wx.Sub)
                                Switch(
                                    checked = o.enabled, enabled = !toggling,
                                    onCheckedChange = { checked -> toggle(o, checked) },
                                    modifier = Modifier.padding(start = 2.dp),
                                )
                            }
                            Text(o.content.trim().replace('\n', ' '), fontSize = 12.sp, color = Wx.Sub,
                                lineHeight = 18.sp, maxLines = 3, overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.padding(top = 2.dp))
                            Row(Modifier.fillMaxWidth().padding(top = 4.dp),
                                verticalAlignment = Alignment.CenterVertically) {
                                Text("${index + 1} / ${items.size}", fontSize = 10.sp, color = Wx.Sub)
                                Spacer(Modifier.weight(1f))
                                TextButton(
                                    onClick = { move(index, -1) },
                                    enabled = !moving && index > 0,
                                    contentPadding = PaddingValues(horizontal = 6.dp, vertical = 2.dp),
                                ) { Text("上移", fontSize = 12.sp, color = Wx.Green) }
                                TextButton(
                                    onClick = { move(index, 1) },
                                    enabled = !moving && index < items.size - 1,
                                    contentPadding = PaddingValues(horizontal = 6.dp, vertical = 2.dp),
                                ) { Text("下移", fontSize = 12.sp, color = Wx.Green) }
                                TextButton(
                                    onClick = { editing = o; showEditor = true },
                                    contentPadding = PaddingValues(horizontal = 6.dp, vertical = 2.dp),
                                ) { Text("编辑", fontSize = 12.sp, color = Wx.Green) }
                                TextButton(
                                    onClick = { deleting = o },
                                    contentPadding = PaddingValues(horizontal = 6.dp, vertical = 2.dp),
                                ) { Text("删除", fontSize = 12.sp, color = Wx.Danger) }
                            }
                        }
                    }
                }
                if (items.isEmpty() && loaded) {
                    item {
                        Text("还没有示例对话。点右上角「＋ 新建」写一段，让 AI 知道这个角色平时怎么说话。",
                            fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(20.dp))
                    }
                }
            }
        }
    }

    if (showEditor) {
        var title by remember(editing?.id) { mutableStateOf(editing?.title.orEmpty()) }
        var content by remember(editing?.id) { mutableStateOf(editing?.content.orEmpty()) }
        WxAlertDialog(
            onDismissRequest = { showEditor = false }, containerColor = Color.White,
            title = { Text(if (editing == null) "新建示例对话" else "编辑示例对话") },
            text = {
                Column {
                    WxTextField(
                        value = title, onValueChange = { title = it.take(120) },
                        label = { Text("场景 / 标题（可选）", fontSize = 12.sp) }, singleLine = true,
                        modifier = Modifier.widthIn(max = dialogInputWidth("场景 / 标题（可选）")),
                    )
                    WxTextField(
                        value = content, onValueChange = { content = it.take(200000) },
                        label = { Text("对话内容", fontSize = 12.sp) }, minLines = 6,
                        placeholder = { Text("用「」写她说的话，可以带少量动作描写", fontSize = 12.sp, color = Wx.Sub) },
                        modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
                    )
                }
            },
            confirmButton = {
                TextButton(enabled = content.isNotBlank(), onClick = {
                    scope.launch {
                        val r = if (editing == null) vm.api.createExample(cid, title.trim(), content)
                        else vm.api.updateExample(cid, editing!!.id, title = title.trim(), content = content)
                        when (r) {
                            is ApiResult.Success -> { showEditor = false; vm.show("已保存"); reload() }
                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                        }
                    }
                }) { Text("保存", color = Wx.Green) }
            },
            dismissButton = { TextButton(onClick = { showEditor = false }) { Text("取消", color = Wx.Sub) } },
        )
    }

    val del = deleting
    if (del != null) {
        WxAlertDialog(
            onDismissRequest = { deleting = null }, title = { Text("删除这条示例对话？") },
            text = {
                Text("「${del.title.ifBlank { del.content.take(20) }}」会被删除，已有的聊天记录不受影响。",
                    fontSize = 13.sp, color = Wx.Sub, lineHeight = 20.sp)
            },
            confirmButton = {
                TextButton(onClick = {
                    deleting = null
                    scope.launch {
                        when (val r = vm.api.deleteExample(cid, del.id)) {
                            is ApiResult.Success -> { vm.show("已删除"); reload() }
                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                        }
                    }
                }) { Text("删除", color = Wx.Danger) }
            },
            dismissButton = { TextButton(onClick = { deleting = null }) { Text("取消", color = Wx.Sub) } },
        )
    }
}
