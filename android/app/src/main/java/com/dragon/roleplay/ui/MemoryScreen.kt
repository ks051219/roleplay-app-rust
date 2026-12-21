package com.dragon.roleplay.ui

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavHostController
import com.dragon.roleplay.core.ApiResult
import com.dragon.roleplay.data.Memory
import com.dragon.roleplay.data.MemoryReview
import com.dragon.roleplay.data.Models
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject

private val MemoryTypes = mapOf("self" to "自我", "cognition" to "认知", "experience" to "经历", "resonance" to "共鸣")
private val Perspectives = mapOf("fact" to "事实", "belief" to "角色以为", "hearsay" to "听说")

/** 提醒内容与服务端 chars().count() 对齐：按 Unicode 码点计数（不会把 emoji 代理对算成 2 个字）。 */
internal fun reminderCodePointCount(text: String): Int = text.codePointCount(0, text.length)

/** 按码点截断提醒内容，最多保留 maxCodePoints 个字，避免截断在 emoji 代理对中间。 */
internal fun reminderTakeCodePoints(text: String, maxCodePoints: Int = 1000): String {
    if (maxCodePoints <= 0) return ""
    val count = reminderCodePointCount(text)
    if (count <= maxCodePoints) return text
    return text.substring(0, text.offsetByCodePoints(0, maxCodePoints))
}

/** 提醒内容校验：trim 后 1–1000 个码点；空白内容视为空。 */
internal fun reminderContentValid(text: String): Boolean {
    val trimmed = text.trim()
    return trimmed.isNotEmpty() && reminderCodePointCount(trimmed) <= 1000
}

@OptIn(ExperimentalFoundationApi::class, ExperimentalMaterial3Api::class)
@Composable
fun MemoryScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    val items = remember(cid) { mutableStateListOf<Memory>() }
    val scope = rememberCoroutineScope()
    var query by remember(cid) { mutableStateOf("") }
    var word by remember(cid) { mutableStateOf<String?>(null) }
    var detail by remember(cid) { mutableStateOf<Memory?>(null) }
    var editing by remember(cid) { mutableStateOf<Memory?>(null) }
    var review by remember(cid) { mutableStateOf<MemoryReview?>(null) }
    var confirmForget by remember(cid) { mutableStateOf<Memory?>(null) }
    var remindOpen by remember(cid) { mutableStateOf(false) }
    var remindText by remember(cid) { mutableStateOf("") }
    var remindSaving by remember(cid) { mutableStateOf(false) }
    var memoryActionBusy by remember(cid) { mutableStateOf(false) }

    suspend fun reload() {
        when (val r = vm.api.memories(cid, q = query.takeIf { it.isNotBlank() })) {
            is ApiResult.Success -> { items.clear(); items.addAll(Models.memories(r.body)) }
            is ApiResult.Failure -> vm.show("加载记忆失败：${r.message.ifBlank { r.code }}")
        }
    }
    LaunchedEffect(cid) { reload() }

    Column(Modifier.fillMaxSize().background(Color(0xFFF5F5F5))) {
        Row(Modifier.fillMaxWidth().height(48.dp).background(Wx.Bg), verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = { nav.popBackStack() }) { Text("‹", fontSize = 30.sp, color = Wx.Text) }
            Text("记忆", fontWeight = FontWeight.SemiBold, fontSize = 16.sp, color = Wx.Text,
                modifier = Modifier.weight(1f))
            TextButton(onClick = {
                scope.launch {
                    when (val r = vm.api.memoryReview(cid)) {
                        is ApiResult.Success -> review = Models.memoryReview(r.body)
                        is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                    }
                }
            }) { Text("整理", fontSize = 11.sp, color = Wx.Green) }
            Text("共 ${items.size} 条", fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(end = 12.dp))
        }
        WxTextField(
            value = query, onValueChange = { query = it },
            placeholder = { Text("搜索记忆", fontSize = 13.sp, color = Wx.Sub) },
            modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp),
            singleLine = true, shape = RoundedCornerShape(8.dp),
            trailingIcon = { TextButton(onClick = { scope.launch { reload() } }) { Text("搜索", color = Wx.Green, fontSize = 12.sp) } },
        )
        Row(Modifier.padding(horizontal = 12.dp, vertical = 4.dp).horizontalScroll(rememberScrollState())) {
            listOf("全部", "强", "中", "弱", "已淡忘", "已遗忘", "提醒").forEach { label ->
                val value = if (label == "全部") null else label
                Surface(shape = RoundedCornerShape(14.dp),
                    color = if (word == value) Wx.GreenSoft else Color.White,
                    modifier = Modifier.padding(end = 6.dp).clickable { word = value }) {
                    Text(label, fontSize = 12.sp, color = if (word == value) Wx.GreenDark else Wx.Sub,
                        modifier = Modifier.padding(horizontal = 11.dp, vertical = 5.dp))
                }
            }
        }
        Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 2.dp),
            horizontalArrangement = Arrangement.End, verticalAlignment = Alignment.CenterVertically) {
            OutlinedButton(
                onClick = { remindOpen = true },
                shape = RoundedCornerShape(8.dp),
                contentPadding = PaddingValues(horizontal = 10.dp, vertical = 0.dp),
                modifier = Modifier.height(34.dp),
            ) { Text("＋ 提醒她一件事", fontSize = 11.5.sp, color = Wx.Green) }
        }
        val shown = items.filter { m ->
            when (word) {
                null -> true
                "已遗忘" -> m.forgotten || m.strengthWord == "已遗忘"
                "提醒" -> m.kind == "reminder"
                "已淡忘" -> m.archived || m.strengthWord == "已淡忘"
                else -> m.strengthWord == word
            }
        }
        LazyColumn(Modifier.weight(1f).fillMaxWidth().padding(horizontal = 12.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp), contentPadding = PaddingValues(vertical = 6.dp)) {
            items(shown, key = { it.id }) { m ->
                val forgotten = m.forgotten || m.strengthWord == "已遗忘"
                val faded = forgotten || m.archived || m.strengthWord == "已淡忘"
                Card(colors = CardDefaults.cardColors(containerColor = if (faded) Color(0xFFF6F6F6) else Color.White),
                    shape = RoundedCornerShape(10.dp),
                    modifier = Modifier.animateItem().fillMaxWidth().clickable { detail = m }) {
                    Column(Modifier.padding(11.dp)) {
                        Text(m.content, fontSize = 13.5.sp, color = if (faded) Wx.Sub else Wx.Text,
                            lineHeight = 20.sp, modifier = Modifier.padding(end = 16.dp))
                        Row(Modifier.padding(top = 7.dp).horizontalScroll(rememberScrollState()),
                            verticalAlignment = Alignment.CenterVertically) {
                            MemoryTag(MemoryTypes[m.type] ?: m.type, Wx.ChipBg, Wx.Text)
                            if (m.kind == "reminder") MemoryTag("提醒", Color(0xFFE8F3FF), Wx.Blue)
                            if (forgotten) MemoryTag("已遗忘", Color(0xFFFFE8E8), Wx.Danger)
                            val sw = when {
                                forgotten -> "已遗忘"
                                m.strengthWord.isBlank() -> if (m.archived) "已淡忘" else "强"
                                else -> m.strengthWord
                            }
                            MemoryTag("强度：$sw", if (sw == "强") Wx.GreenSoft else Wx.ChipBg,
                                if (sw == "强") Wx.GreenDark else Wx.Sub)
                            MemoryTag(Perspectives[m.perspective] ?: m.perspective,
                                if (m.perspective == "belief") Color(0xFFF1EDFF) else Wx.ChipBg, Wx.Sub)
                            if (m.status == "locked") MemoryTag("已锁定", Wx.AmberSoft, Color(0xFF9B6300))
                        }
                        Row(Modifier.fillMaxWidth().padding(top = 2.dp),
                            horizontalArrangement = Arrangement.End, verticalAlignment = Alignment.CenterVertically) {
                            if (forgotten) {
                                TextButton(
                                    enabled = !memoryActionBusy,
                                    onClick = {
                                        memoryActionBusy = true
                                        scope.launch {
                                            when (val r = vm.api.restoreMemory(m.id)) {
                                                is ApiResult.Success -> { vm.show("已恢复这条记忆"); reload() }
                                                is ApiResult.Failure -> vm.show("恢复失败：${r.message.ifBlank { r.code }}")
                                            }
                                            memoryActionBusy = false
                                        }
                                    },
                                    contentPadding = PaddingValues(horizontal = 6.dp, vertical = 0.dp),
                                ) { Text("恢复", fontSize = 11.sp, color = Wx.Green) }
                            } else {
                                TextButton(
                                    enabled = !memoryActionBusy,
                                    onClick = { confirmForget = m },
                                    contentPadding = PaddingValues(horizontal = 6.dp, vertical = 0.dp),
                                ) { Text("让她忘记", fontSize = 11.sp, color = Wx.Danger) }
                            }
                        }
                    }
                }
            }
            if (shown.isEmpty()) {
                item { Text("没有符合条件的记忆。", fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(20.dp)) }
            }
        }
        Text("强度显示 强/中/弱/已淡忘；已遗忘只是不再参与对话，记录不会删除，可随时恢复。", fontSize = 10.5.sp,
            color = Wx.Sub, modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp))
    }

    val d = detail
    if (d != null) {
        WxAlertDialog(onDismissRequest = { detail = null }, title = { Text("记忆详情") },
            text = {
                Column {
                    Text(d.content, fontSize = 14.sp, color = Wx.Text, lineHeight = 21.sp)
                    Spacer(Modifier.height(8.dp))
                    val dForgotten = d.forgotten || d.strengthWord == "已遗忘"
                    val dStrength = when {
                        dForgotten -> "已遗忘"
                        d.strengthWord.isBlank() -> "强"
                        else -> d.strengthWord
                    }
                    Text("类型：${MemoryTypes[d.type] ?: d.type}${if (d.kind == "reminder") " · 提醒" else ""}　强度：$dStrength　视角：${Perspectives[d.perspective] ?: d.perspective}${if (dForgotten) "　已遗忘" else ""}",
                        fontSize = 12.sp, color = Wx.Sub)
                    if (d.sourceTurns.isNotEmpty()) {
                        Text("来源轮次：${d.sourceTurns.joinToString("、")}", fontSize = 11.sp, color = Wx.Sub,
                            modifier = Modifier.padding(top = 4.dp))
                    }
                    Text("被检索到时，它会出现在提示词里并让强度回弹；长期不提到会慢慢变淡。",
                        fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 8.dp), lineHeight = 17.sp)
                }
            },
            confirmButton = {
                if (d.status != "locked") {
                    TextButton(onClick = {
                        detail = null
                        scope.launch {
                            when (val r = vm.api.lockMemory(d.id)) {
                                is ApiResult.Success -> { vm.show("已锁定"); reload() }
                                is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                            }
                        }
                    }) { Text("锁定这条", color = Wx.Blue) }
                } else {
                    TextButton(onClick = { detail = null }) { Text("关闭", color = Wx.Green) }
                }
            },
            dismissButton = {
                Row {
                    TextButton(onClick = { detail = null }) { Text("关闭", color = Wx.Sub) }
                    TextButton(onClick = { detail = null; editing = d }) { Text("编辑", color = Wx.Green) }
                }
            })
    }

    val e = editing
    if (e != null) {
        MemoryEditSheet(vm, e, onDismiss = { editing = null }, onSaved = {
            editing = null
            scope.launch { reload() }
        })
    }

    val rv = review
    if (rv != null) {
        WxAlertDialog(onDismissRequest = { review = null }, containerColor = Color.White,
            title = { Text("记忆整理提醒") },
            text = {
                Column {
                    if (rv.duplicates.isEmpty() && rv.contradictions.isEmpty()) {
                        Text("暂时没有发现明显重复或矛盾。", fontSize = 13.sp, color = Wx.Sub)
                    }
                    if (rv.duplicates.isNotEmpty()) {
                        Text("可能重复", fontSize = 12.sp, fontWeight = FontWeight.SemiBold,
                            color = Wx.Text, modifier = Modifier.padding(top = 8.dp))
                        rv.duplicates.forEach { p ->
                            Text("· ${p.a.take(50)} / ${p.b.take(50)}（${p.note}）",
                                fontSize = 11.5.sp, color = Wx.Sub, lineHeight = 17.sp,
                                modifier = Modifier.padding(top = 4.dp))
                        }
                    }
                    if (rv.contradictions.isNotEmpty()) {
                        Text("可能矛盾", fontSize = 12.sp, fontWeight = FontWeight.SemiBold,
                            color = Wx.Text, modifier = Modifier.padding(top = 10.dp))
                        rv.contradictions.forEach { p ->
                            Text("· ${p.a.take(50)} / ${p.b.take(50)}（${p.note}）",
                                fontSize = 11.5.sp, color = Wx.Sub, lineHeight = 17.sp,
                                modifier = Modifier.padding(top = 4.dp))
                        }
                    }
                    if (rv.supersededGroups > 0) {
                        Text("另有 ${rv.supersededGroups} 组已被新记忆替代的旧版本，可在详情里查看版本。",
                            fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 10.dp))
                    }
                    Text("这里只做提醒，不会自动合并或删除；选中记忆后可点编辑生成新版本。",
                        fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 10.dp))
                }
            },
            confirmButton = { TextButton(onClick = { review = null }) { Text("关闭", color = Wx.Green) } })
    }

    val cf = confirmForget
    if (cf != null) {
        WxAlertDialog(
            onDismissRequest = { confirmForget = null },
            title = { Text("让她忘记？") },
            text = {
                Text("这条内容会标记为「已遗忘」，不再参与对话或提示词，但记录不会删除，之后可以随时恢复。",
                    fontSize = 13.sp, color = Wx.Sub, lineHeight = 20.sp)
            },
            confirmButton = {
                TextButton(enabled = !memoryActionBusy, onClick = {
                    confirmForget = null
                    memoryActionBusy = true
                    scope.launch {
                        when (val r = vm.api.forgetMemory(cf.id)) {
                            is ApiResult.Success -> { vm.show("已标记为已遗忘，不再参与对话"); reload() }
                            is ApiResult.Failure -> vm.show("标记遗忘失败：${r.message.ifBlank { r.code }}")
                        }
                        memoryActionBusy = false
                    }
                }) { Text("让她忘记", color = Wx.Danger) }
            },
            dismissButton = { TextButton(enabled = !memoryActionBusy, onClick = { confirmForget = null }) { Text("取消", color = Wx.Sub) } },
        )
    }

    if (remindOpen) {
        WxAlertDialog(
            onDismissRequest = { if (!remindSaving) remindOpen = false },
            title = { Text("提醒她一件事") },
            text = {
                Column {
                    Text("写下一件希望她记得或主动提起的事（1–1000 字）。",
                        fontSize = 12.sp, color = Wx.Sub, lineHeight = 18.sp)
                    Spacer(Modifier.height(6.dp))
                    WxField("提醒内容", remindText, { remindText = reminderTakeCodePoints(it, 1000) },
                        placeholder = "比如：下周三是我的生日", singleLine = false, minLines = 3)
                    Text("${reminderCodePointCount(remindText)}/1000", fontSize = 10.5.sp, color = Wx.Sub,
                        textAlign = TextAlign.End, modifier = Modifier.fillMaxWidth().padding(top = 2.dp))
                }
            },
            confirmButton = {
                TextButton(enabled = !remindSaving, onClick = {
                    val content = remindText.trim()
                    if (!reminderContentValid(remindText)) {
                        vm.show("提醒内容必须是 1 到 1000 字")
                    } else {
                        remindSaving = true
                        scope.launch {
                            when (val r = vm.api.createReminder(cid, content)) {
                                is ApiResult.Success -> {
                                    vm.show("已添加提醒")
                                    remindOpen = false
                                    remindText = ""
                                    reload()
                                }
                                is ApiResult.Failure -> vm.show("提醒保存失败：${r.message.ifBlank { r.code }}")
                            }
                            remindSaving = false
                        }
                    }
                }) { Text(if (remindSaving) "提交中…" else "提交", color = Wx.Green) }
            },
            dismissButton = {
                TextButton(enabled = !remindSaving, onClick = { remindOpen = false }) { Text("取消", color = Wx.Sub) }
            },
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun MemoryEditSheet(vm: AppViewModel, m: Memory, onDismiss: () -> Unit, onSaved: () -> Unit) {
    var type by remember(m.id) { mutableStateOf(m.type) }
    var content by remember(m.id) { mutableStateOf(m.content) }
    var keywords by remember(m.id) { mutableStateOf(m.keywords.joinToString("，")) }
    var aliases by remember(m.id) { mutableStateOf(m.aliases.joinToString("，")) }
    var evidence by remember(m.id) { mutableStateOf(m.evidence) }
    var perspective by remember(m.id) { mutableStateOf(m.perspective) }
    var confidence by remember(m.id) { mutableStateOf(m.confidence.toString()) }
    var importance by remember(m.id) { mutableStateOf(m.importance.toString()) }
    var saving by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    fun terms(text: String): List<String> = text.split(',', '，', '、')
        .map { it.trim() }.filter { it.isNotBlank() }.distinct().take(8)

    ModalBottomSheet(onDismissRequest = onDismiss, containerColor = Color(0xFFF7F7F7)) {
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState())
            .padding(horizontal = 16.dp).padding(bottom = 22.dp)) {
            WxSheetHeader("编辑记忆",
                if (m.status == "locked") "已锁定：保存会生成新版本并保持锁定" else "旧内容不会删除，会保留在版本历史里")
            Text("类型", fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(top = 6.dp))
            Row(Modifier.padding(vertical = 4.dp).horizontalScroll(rememberScrollState())) {
                MemoryTypes.forEach { (key, label) ->
                    FilterChip(selected = type == key, onClick = { type = key },
                        label = { Text(label, fontSize = 11.sp) },
                        modifier = Modifier.padding(end = 4.dp))
                }
            }
            WxField("记忆内容", content, { content = it.take(4000) }, singleLine = false, minLines = 3)
            WxField("关键词（逗号分隔，最多 8 个）", keywords, { keywords = it })
            WxField("别名（逗号分隔，最多 8 个）", aliases, { aliases = it })
            WxField("证据原文", evidence, { evidence = it.take(2000) }, singleLine = false, minLines = 2)
            Text("视角", fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(top = 8.dp))
            Row(Modifier.padding(vertical = 4.dp).horizontalScroll(rememberScrollState())) {
                Perspectives.forEach { (key, label) ->
                    FilterChip(selected = perspective == key, onClick = { perspective = key },
                        label = { Text(label, fontSize = 11.sp) },
                        modifier = Modifier.padding(end = 4.dp))
                }
            }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Box(Modifier.weight(1f)) {
                    WxField("置信度 0–1", confidence, { confidence = it.filter { c -> c.isDigit() || c == '.' }.take(5) })
                }
                Box(Modifier.weight(1f)) {
                    WxField("重要度 0–1", importance, { importance = it.filter { c -> c.isDigit() || c == '.' }.take(5) })
                }
            }
            Text("只追加新版本，旧记忆会标为已替代；不会物理删除历史。",
                fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 8.dp))
            WxSheetButtons(saveText = if (saving) "保存中…" else "保存为新版本",
                saveEnabled = !saving && content.isNotBlank(), onCancel = onDismiss,
                onSave = {
                    val conf = confidence.toDoubleOrNull()
                    val imp = importance.toDoubleOrNull()
                    if (conf == null || conf !in 0.0..1.0 || imp == null || imp !in 0.0..1.0) {
                        vm.show("置信度和重要度填 0–1")
                        return@WxSheetButtons
                    }
                    saving = true
                    val body = JSONObject().apply {
                        put("type", type); put("content", content.trim())
                        put("keywords", JSONArray(terms(keywords)))
                        put("aliases", JSONArray(terms(aliases)))
                        put("evidence", evidence)
                        put("perspective", perspective)
                        put("confidence", conf); put("importance", imp)
                        if (m.status == "locked") put("override_locked", true)
                    }
                    scope.launch {
                        when (val r = vm.api.editMemory(m.id, body.toString())) {
                            is ApiResult.Success -> { vm.show("已保存为新版本"); onSaved() }
                            is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                        }
                        saving = false
                    }
                })
        }
    }
}

@Composable
private fun MemoryTag(text: String, bg: Color, fg: Color) {
    Surface(shape = RoundedCornerShape(10.dp), color = bg, modifier = Modifier.padding(end = 5.dp)) {
        Text(text, fontSize = 10.sp, color = fg, modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp))
    }
}
