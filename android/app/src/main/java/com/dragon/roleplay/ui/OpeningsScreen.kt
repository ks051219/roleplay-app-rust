package com.dragon.roleplay.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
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
import com.dragon.roleplay.data.Models
import com.dragon.roleplay.data.Opening
import kotlinx.coroutines.launch

/** 开场白库管理页：列表 + 新建 / 编辑 / 删除 / 上移下移。 */
@Composable
fun OpeningsScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    val items = remember(cid) { mutableStateListOf<Opening>() }
    var loaded by remember(cid) { mutableStateOf(false) }
    var editing by remember(cid) { mutableStateOf<Opening?>(null) }
    var showEditor by remember(cid) { mutableStateOf(false) }
    var deleting by remember(cid) { mutableStateOf<Opening?>(null) }
    var moving by remember(cid) { mutableStateOf(false) }
    val scope = rememberCoroutineScope()

    fun reload() {
        scope.launch {
            when (val r = vm.api.openings(cid)) {
                is ApiResult.Success -> { items.clear(); items.addAll(Models.openings(r.body)); loaded = true }
                is ApiResult.Failure -> { loaded = true; vm.show("${r.code}: ${r.message}") }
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
                        when (val r = vm.api.updateOpening(cid, o.id, sortOrder = i)) {
                            is ApiResult.Success -> Unit
                            is ApiResult.Failure -> { vm.show("${r.code}: ${r.message}"); break }
                        }
                    }
                }
            } finally {
                moving = false
                reload()
            }
        }
    }

    PageScaffold("开场白库", vm, nav, right = {
        TextButton(onClick = { editing = null; showEditor = true }) {
            Text("＋ 新建", color = Wx.Green, fontSize = 12.sp)
        }
    }) { modifier ->
        Column(modifier.fillMaxSize().background(Wx.Bg)) {
            Text("进入舞台时会先让你从这里选一条直接开场；不选就用 AI 现编。选开场白不影响成长轴。",
                fontSize = 10.5.sp, color = Wx.Sub,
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
                            Text(o.title.ifBlank { "开场白 ${index + 1}" }, fontSize = 14.sp,
                                fontWeight = FontWeight.SemiBold, color = Wx.Text)
                            Text(o.content.trim().replace('\n', ' '), fontSize = 12.sp, color = Wx.Sub,
                                lineHeight = 18.sp, maxLines = 3, overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.padding(top = 5.dp))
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
                        Text("还没有开场白。点右上角「＋ 新建」写一条，进入舞台时就能直接选。",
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
            title = { Text(if (editing == null) "新建开场白" else "编辑开场白") },
            text = {
                Column {
                    WxTextField(
                        value = title, onValueChange = { title = it.take(120) },
                        label = { Text("标题（可选）", fontSize = 12.sp) }, singleLine = true,
                        modifier = Modifier.widthIn(max = dialogInputWidth("标题（可选）")),
                    )
                    WxTextField(
                        value = content, onValueChange = { content = it.take(200000) },
                        label = { Text("正文", fontSize = 12.sp) }, minLines = 6,
                        modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
                    )
                }
            },
            confirmButton = {
                TextButton(enabled = content.isNotBlank(), onClick = {
                    scope.launch {
                        val r = if (editing == null) vm.api.createOpening(cid, title.trim(), content)
                        else vm.api.updateOpening(cid, editing!!.id, title = title.trim(), content = content)
                        when (r) {
                            is ApiResult.Success -> { showEditor = false; vm.show("已保存"); reload() }
                            is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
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
            onDismissRequest = { deleting = null }, title = { Text("删除这条开场白？") },
            text = {
                Text("「${del.title.ifBlank { del.content.take(20) }}」会被删除，已有的舞台和聊天记录不受影响。",
                    fontSize = 13.sp, color = Wx.Sub, lineHeight = 20.sp)
            },
            confirmButton = {
                TextButton(onClick = {
                    deleting = null
                    scope.launch {
                        when (val r = vm.api.deleteOpening(cid, del.id)) {
                            is ApiResult.Success -> { vm.show("已删除"); reload() }
                            is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                        }
                    }
                }) { Text("删除", color = Wx.Danger) }
            },
            dismissButton = { TextButton(onClick = { deleting = null }) { Text("取消", color = Wx.Sub) } },
        )
    }
}

/** 进入舞台前的开场白选择弹窗：每条显示标题 + 正文前几行，另有「让 AI 现编」（onPick(null)）。 */
@Composable
fun OpeningPickerDialog(
    characterName: String,
    openings: List<Opening>,
    onDismiss: () -> Unit,
    onPick: (Opening?) -> Unit,
) {
    WxAlertDialog(
        onDismissRequest = onDismiss,
        containerColor = Color.White,
        title = { Text("选择开场白") },
        text = {
            Column(Modifier.fillMaxWidth()) {
                Text("「$characterName」有 ${openings.size} 条开场白，选一条直接开场；也可以让 AI 现编。",
                    fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(bottom = 8.dp))
                openings.forEachIndexed { idx, o ->
                    Surface(
                        shape = RoundedCornerShape(10.dp), color = Wx.ChipBg,
                        modifier = Modifier.fillMaxWidth().padding(vertical = 3.dp).clickable { onPick(o) },
                    ) {
                        Column(Modifier.padding(horizontal = 12.dp, vertical = 9.dp)) {
                            Text(o.title.ifBlank { "开场白 ${idx + 1}" }, fontSize = 14.sp,
                                fontWeight = FontWeight.SemiBold, color = Wx.Text)
                            Text(o.content.trim(), fontSize = 12.sp, color = Wx.Sub, lineHeight = 17.sp,
                                maxLines = 4, overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.padding(top = 3.dp))
                        }
                    }
                }
                Spacer(Modifier.height(6.dp))
                Surface(
                    shape = RoundedCornerShape(10.dp), color = Wx.GreenSoft,
                    modifier = Modifier.fillMaxWidth().padding(vertical = 3.dp).clickable { onPick(null) },
                ) {
                    Column(Modifier.padding(horizontal = 12.dp, vertical = 9.dp)) {
                        Text("让 AI 现编", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.GreenDark)
                        Text("按你们最近的聊天记录生成一段新开场白", fontSize = 11.sp, color = Wx.Sub,
                            modifier = Modifier.padding(top = 2.dp))
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text("取消", color = Wx.Sub) } },
    )
}
