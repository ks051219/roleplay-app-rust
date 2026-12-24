package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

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

/** 开场白库管理页：V2 样式，新建 / 编辑 / 删除 + 让 AI 写一条。 */
@Composable
fun OpeningsScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    val items = remember(cid) { mutableStateListOf<Opening>() }
    var loaded by remember(cid) { mutableStateOf(false) }
    var editing by remember(cid) { mutableStateOf<Opening?>(null) }
    var showEditor by remember(cid) { mutableStateOf(false) }
    var deleting by remember(cid) { mutableStateOf<Opening?>(null) }
    var saving by remember(cid) { mutableStateOf(false) }
    var deletingBusy by remember(cid) { mutableStateOf(false) }
    var generating by remember(cid) { mutableStateOf(false) }
    val scope = rememberCoroutineScope()

    fun reload() {
        scope.launch {
            when (val r = vm.api.openings(cid)) {
                is ApiResult.Success -> { items.clear(); items.addAll(Models.openings(r.body)); loaded = true }
                is ApiResult.Failure -> { loaded = true; vm.show("${userErrorText(r.code, r.message)}") }
            }
        }
    }
    LaunchedEffect(cid) { reload() }

    PageScaffold("小剧场开场白", vm, nav, right = {
        TextButton(onClick = { editing = null; showEditor = true }) {
            Text("＋ 新建", color = Wx.Green, fontSize = 13.sp)
        }
    }) { modifier ->
        Column(modifier.fillMaxSize().background(Wx.Bg)) {
            Column(Modifier.padding(horizontal = 14.dp)) {
                Surface(color = Wx.GreenSoft, shape = RoundedCornerShape(12.dp), modifier = Modifier.fillMaxWidth().padding(top = 8.dp)) {
                    Column(Modifier.padding(horizontal = 12.dp, vertical = 10.dp)) {
                        Surface(color = Color.White, shape = RoundedCornerShape(14.dp)) {
                            Text("仅供小剧场使用", fontSize = 11.sp, color = Wx.GreenDark,
                                modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp))
                        }
                        Text("只在进入小剧场时使用，普通聊天不使用开场白", fontSize = 12.sp, color = Wx.GreenDark,
                            modifier = Modifier.padding(top = 8.dp))
                    }
                }
                Row(Modifier.fillMaxWidth().padding(top = 12.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text("开场白库", fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text, modifier = Modifier.weight(1f))
                    Text("共 ${items.size} 条", fontSize = 11.sp, color = Wx.Sub)
                }
            }
            LazyColumn(
                Modifier.weight(1f).fillMaxWidth().padding(horizontal = 14.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
                contentPadding = PaddingValues(bottom = 10.dp),
            ) {
                itemsIndexed(items, key = { _, o -> o.id }) { index, o ->
                    Card(
                        colors = CardDefaults.cardColors(containerColor = Color.White),
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Column(Modifier.padding(14.dp)) {
                            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                                Text(o.title.ifBlank { "小剧场开场白 ${index + 1}" }, fontSize = 15.sp,
                                    fontWeight = FontWeight.SemiBold, color = Wx.Text, modifier = Modifier.weight(1f),
                                    maxLines = 1, overflow = TextOverflow.Ellipsis)
                                Text("${index + 1} / ${items.size}", fontSize = 11.sp, color = Wx.Sub,
                                    modifier = Modifier.padding(start = 8.dp))
                            }
                            Text(o.content.trim().replace('\n', ' '), fontSize = 12.sp, color = Wx.Sub,
                                lineHeight = 18.sp, maxLines = 3, overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.padding(top = 8.dp))
                            HorizontalDivider(Modifier.padding(top = 12.dp), color = Wx.Line)
                            Row(Modifier.fillMaxWidth().padding(top = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                                Surface(color = Wx.ChipBg, shape = RoundedCornerShape(14.dp)) {
                                    Text("仅供小剧场", fontSize = 10.5.sp, color = Wx.Sub,
                                        modifier = Modifier.padding(horizontal = 9.dp, vertical = 4.dp))
                                }
                                Spacer(Modifier.weight(1f))
                                OutlinedButton(
                                    onClick = { editing = o; showEditor = true },
                                    contentPadding = PaddingValues(horizontal = 12.dp, vertical = 2.dp),
                                    modifier = Modifier.height(34.dp),
                                    shape = RoundedCornerShape(8.dp),
                                ) { Text("编辑", fontSize = 12.sp, color = Wx.Green) }
                                Spacer(Modifier.width(8.dp))
                                OutlinedButton(
                                    onClick = { deleting = o },
                                    contentPadding = PaddingValues(horizontal = 12.dp, vertical = 2.dp),
                                    modifier = Modifier.height(34.dp),
                                    shape = RoundedCornerShape(8.dp),
                                ) { Text("删除", fontSize = 12.sp, color = Wx.Danger) }
                            }
                        }
                    }
                }
                if (items.isEmpty() && loaded) {
                    item {
                        Text("还没有小剧场开场白。点右上角「＋ 新建」写一段，或点下面「让 AI 写一条」。",
                            fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(16.dp))
                    }
                }
            }
            Column(Modifier.padding(horizontal = 14.dp, vertical = 10.dp)) {
                Surface(color = Color.White, shape = RoundedCornerShape(12.dp), modifier = Modifier.fillMaxWidth()) {
                    Text("进入小剧场时可以选择其中一条，\n也可以临时自己写或让 AI 现编",
                        fontSize = 12.sp, color = Wx.Sub, lineHeight = 19.sp,
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 11.dp))
                }
                Button(
                    onClick = {
                        if (generating) return@Button
                        generating = true
                        scope.launch {
                            when (val r = vm.api.generateOpening(cid)) {
                                is ApiResult.Success -> { vm.show("AI 写好了一条开场白"); reload() }
                                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                            }
                            generating = false
                        }
                    },
                    enabled = !generating,
                    modifier = Modifier.fillMaxWidth().padding(top = 10.dp).height(48.dp),
                    shape = RoundedCornerShape(10.dp),
                    colors = ButtonDefaults.buttonColors(containerColor = Wx.Green),
                ) { Text(if (generating) "正在写…" else "让 AI 写一条", fontSize = 15.sp) }
            }
        }
    }

    if (showEditor) {
        var title by remember(editing?.id) { mutableStateOf(editing?.title.orEmpty()) }
        var content by remember(editing?.id) { mutableStateOf(editing?.content.orEmpty()) }
        WxAlertDialog(
            onDismissRequest = { if (!saving) showEditor = false }, containerColor = Color.White,
            title = { Text(if (editing == null) "新建小剧场开场白" else "编辑小剧场开场白") },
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
                TextButton(enabled = content.isNotBlank() && !saving, onClick = {
                    if (saving) return@TextButton
                    saving = true
                    scope.launch {
                        try {
                            val r = if (editing == null) vm.api.createOpening(cid, title.trim(), content)
                            else vm.api.updateOpening(cid, editing!!.id, title = title.trim(), content = content)
                            when (r) {
                                is ApiResult.Success -> { showEditor = false; vm.show("已保存"); reload() }
                                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                            }
                        } finally {
                            saving = false
                        }
                    }
                }) { Text(if (saving) "保存中…" else "保存", color = Wx.Green) }
            },
            dismissButton = { TextButton(enabled = !saving, onClick = { if (!saving) showEditor = false }) { Text("取消", color = Wx.Sub) } },
        )
    }

    val del = deleting
    if (del != null) {
        WxAlertDialog(
            onDismissRequest = { if (!deletingBusy) deleting = null }, title = { Text("删除这段小剧场开场白？") },
            text = {
                Text("「${del.title.ifBlank { del.content.take(20) }}」会被删除，已有小剧场和聊天记录不受影响。",
                    fontSize = 13.sp, color = Wx.Sub, lineHeight = 20.sp)
            },
            confirmButton = {
                TextButton(enabled = !deletingBusy, onClick = {
                    if (deletingBusy) return@TextButton
                    deletingBusy = true
                    scope.launch {
                        try {
                            when (val r = vm.api.deleteOpening(cid, del.id)) {
                                is ApiResult.Success -> { deleting = null; vm.show("已删除"); reload() }
                                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                            }
                        } finally {
                            deletingBusy = false
                        }
                    }
                }) { Text(if (deletingBusy) "删除中…" else "删除", color = Wx.Danger) }
            },
            dismissButton = { TextButton(enabled = !deletingBusy, onClick = { if (!deletingBusy) deleting = null }) { Text("取消", color = Wx.Sub) } },
        )
    }
}

internal const val OPENING_CUSTOM_MAX_CHARS = 200_000

internal fun openingCustomCharCount(text: String): Int = text.codePointCount(0, text.length)

/** 与服务端 OPENING_MAX_CHARS 对齐：trim 后非空且不超过上限才可提交。 */
internal fun openingCustomSubmission(text: String, maxChars: Int = OPENING_CUSTOM_MAX_CHARS): String? {
    val trimmed = text.trim()
    if (trimmed.isEmpty()) return null
    if (openingCustomCharCount(trimmed) > maxChars) return null
    return trimmed
}

internal fun openingPickerIntro(characterName: String, count: Int): String =
    if (count <= 0) "「$characterName」还没有小剧场开场白，可以自己写一段，或让 AI 写一段。"
    else "「$characterName」有 $count 段小剧场开场白，可以选一段直接开场，或让 AI 写一段。"

/** 进入舞台前的开场白选择弹窗：已有开场白 + 自己写一个 + 让 AI 现编（onPick(null)）。 */
@Composable
fun OpeningPickerDialog(
    characterName: String,
    openings: List<Opening>,
    onDismiss: () -> Unit,
    onPick: (Opening?) -> Unit,
    onCustom: (String) -> Unit,
) {
    var customMode by remember { mutableStateOf(false) }
    var customText by remember { mutableStateOf("") }
    fun clearAndDismiss() {
        customMode = false
        customText = ""
        onDismiss()
    }
    WxAlertDialog(
        onDismissRequest = { clearAndDismiss() },
        containerColor = Color.White,
        title = {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Text(if (customMode) "自己写小剧场开场白" else "选择小剧场开场白",
                    fontWeight = FontWeight.SemiBold, fontSize = 16.sp, color = Wx.Text,
                    modifier = Modifier.weight(1f))
                if (customMode) {
                    Text("‹ 返回列表", fontSize = 12.sp, color = Wx.Green,
                        modifier = Modifier.clickable {
                            customMode = false
                            customText = ""
                        }.padding(4.dp))
                }
            }
        },
        text = {
            if (customMode) {
                // 与服务端一致：首尾空白不计入上限；计数/超限/提交统一基于 trim 后文本。
                val overLimit = openingCustomCharCount(customText.trim()) > OPENING_CUSTOM_MAX_CHARS
                Column(Modifier.fillMaxWidth()) {
                    OutlinedTextField(
                        value = customText,
                        onValueChange = { customText = it },
                        placeholder = { Text("写下这段小剧场开场白…", fontSize = 13.sp, color = Wx.Sub) },
                        textStyle = LocalTextStyle.current.copy(fontSize = 13.5.sp, lineHeight = 20.sp),
                        modifier = Modifier.fillMaxWidth().heightIn(min = 150.dp, max = 260.dp),
                        shape = RoundedCornerShape(10.dp),
                        colors = OutlinedTextFieldDefaults.colors(
                            unfocusedContainerColor = Color.White, focusedContainerColor = Color.White,
                            unfocusedBorderColor = Color(0xFFD8D8D8), focusedBorderColor = Wx.Green,
                        ),
                    )
                    Text("只用于这次小剧场，不会自动保存到小剧场开场白库",
                        fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 8.dp))
                    if (overLimit) {
                        Text("已超过 $OPENING_CUSTOM_MAX_CHARS 字上限，请删减后再使用",
                            fontSize = 10.5.sp, color = Wx.Danger, modifier = Modifier.padding(top = 4.dp))
                    }
                }
            } else {
                Column(Modifier.fillMaxWidth()) {
                    Text(openingPickerIntro(characterName, openings.size),
                        fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(bottom = 8.dp))
                    openings.forEachIndexed { idx, o ->
                        Surface(
                            shape = RoundedCornerShape(10.dp), color = Wx.ChipBg,
                            modifier = Modifier.fillMaxWidth().padding(vertical = 3.dp).clickable { onPick(o) },
                        ) {
                            Column(Modifier.padding(horizontal = 12.dp, vertical = 9.dp)) {
                                Text(o.title.ifBlank { "小剧场开场白 ${idx + 1}" }, fontSize = 14.sp,
                                    fontWeight = FontWeight.SemiBold, color = Wx.Text)
                                Text(o.content.trim(), fontSize = 12.sp, color = Wx.Sub, lineHeight = 17.sp,
                                    maxLines = 4, overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.padding(top = 3.dp))
                            }
                        }
                    }
                    Surface(
                        shape = RoundedCornerShape(10.dp), color = Wx.GreenSoft,
                        modifier = Modifier.fillMaxWidth().padding(vertical = 3.dp).clickable {
                            customText = ""
                            customMode = true
                        },
                    ) {
                        Column(Modifier.padding(horizontal = 12.dp, vertical = 9.dp)) {
                            Text("自己写一个", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.GreenDark)
                            Text("写一段只用于这次小剧场的小剧场开场白", fontSize = 11.sp, color = Wx.Sub,
                                modifier = Modifier.padding(top = 2.dp))
                        }
                    }
                    Surface(
                        shape = RoundedCornerShape(10.dp), color = Wx.GreenSoft,
                        modifier = Modifier.fillMaxWidth().padding(vertical = 3.dp).clickable { onPick(null) },
                    ) {
                        Column(Modifier.padding(horizontal = 12.dp, vertical = 9.dp)) {
                            Text("让 AI 写一段", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.GreenDark)
                            Text("按你们最近的聊天记录写一段小剧场开场白", fontSize = 11.sp, color = Wx.Sub,
                                modifier = Modifier.padding(top = 2.dp))
                        }
                    }
                }
            }
        },
        confirmButton = {
            if (customMode) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    TextButton(onClick = { clearAndDismiss() }) { Text("取消", color = Wx.Sub) }
                    val canSubmit = openingCustomSubmission(customText) != null
                    TextButton(
                        enabled = canSubmit,
                        onClick = {
                            val submitted = openingCustomSubmission(customText)
                            if (submitted != null) {
                                customMode = false
                                customText = ""
                                onCustom(submitted)
                            }
                        },
                    ) { Text("用这段小剧场开场白", color = if (canSubmit) Wx.Green else Wx.Sub) }
                }
            } else {
                TextButton(onClick = { clearAndDismiss() }) { Text("取消", color = Wx.Sub) }
            }
        },
    )
}
