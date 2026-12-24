package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavHostController
import com.dragon.roleplay.core.ApiClient
import com.dragon.roleplay.core.ApiResult
import com.dragon.roleplay.core.RoleplayLog
import com.dragon.roleplay.data.Models
import com.dragon.roleplay.data.WorldEntry
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun WorldBookScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    val entries = remember(cid) { mutableStateListOf<WorldEntry>() }
    var editing by remember(cid) { mutableStateOf<WorldEntry?>(null) }
    var showEditor by remember(cid) { mutableStateOf(false) }
    var pendingImport by remember(cid) { mutableStateOf<String?>(null) }
    var exportText by remember(cid) { mutableStateOf<String?>(null) }
    var pasteOpen by remember(cid) { mutableStateOf(false) }
    var importChoiceOpen by remember(cid) { mutableStateOf(false) }
    var pasteText by remember(cid) { mutableStateOf("") }
    var previewOpen by remember(cid) { mutableStateOf(false) }
    var previewText by remember(cid) { mutableStateOf("") }
    var previewResult by remember(cid) { mutableStateOf("") }
    var toggling by remember(cid) { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val ctx = LocalContext.current
    val charName = remember(cid) { vm.characterName(cid) }

    suspend fun reload() {
        when (val r = vm.api.worldEntries(cid)) {
            is ApiResult.Success -> { entries.clear(); entries.addAll(Models.worldEntries(r.body)) }
            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
        }
    }
    LaunchedEffect(cid) { reload() }

    // 启用 / 停用：先本地翻转，再 PATCH disabled；失败时重新拉取还原。
    fun toggleDisabled(e: WorldEntry, enable: Boolean) {
        if (toggling) return
        val idx = entries.indexOfFirst { it.id == e.id }
        if (idx < 0) return
        entries[idx] = entries[idx].copy(disabled = !enable)
        toggling = true
        scope.launch {
            try {
                when (val r = vm.api.patchWorldEntry(cid, e.id, JSONObject().put("disabled", !enable).toString())) {
                    is ApiResult.Success -> Unit
                    is ApiResult.Failure -> { vm.show("${userErrorText(r.code, r.message)}"); reload() }
                }
            } finally { toggling = false }
        }
    }

    val importLauncher = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) {
            scope.launch {
                val text = withContext(Dispatchers.IO) {
                    runCatching {
                        ctx.contentResolver.openInputStream(uri)?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }
                    }.onFailure { RoleplayLog.log(ctx, "IMPORT", "读取文件失败，请重新选择", it) }.getOrNull()
                }
                if (text.isNullOrBlank()) vm.show("文件打不开，请再试一次") else pendingImport = text
            }
        }
    }
    val exportLauncher = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/json")) { uri ->
        val data = exportText
        exportText = null
        if (uri != null && data != null) {
            scope.launch {
                val ok = withContext(Dispatchers.IO) {
                    runCatching {
                        ctx.contentResolver.openOutputStream(uri)?.use { it.write(data.toByteArray(Charsets.UTF_8)) }
                    }.onFailure { RoleplayLog.log(ctx, "EXPORT", "导出文件保存失败", it) }.isSuccess
                }
                vm.show(if (ok) "已导出酒馆世界书" else "文件保存失败")
            }
        }
    }

    fun doImport(json: String, replace: Boolean) {
        pendingImport = null
        scope.launch {
            when (val r = vm.api.importWorldEntries(cid, json, replace)) {
                is ApiResult.Success -> {
                    val o = runCatching { JSONObject(r.body) }.getOrNull()
                    val imported = o?.optInt("imported", 0) ?: 0
                    val disabled = o?.optInt("disabled", 0) ?: 0
                    vm.show("导入 $imported 条设定" + (if (disabled > 0) "，其中 $disabled 条为停用" else ""))
                    reload()
                }
                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
            }
        }
    }

    PageScaffold("背景设定（世界书）", vm, nav, right = {
        TextButton(onClick = { scope.launch { reload() } }) { Text("刷新", color = Wx.Green, fontSize = 12.sp) }
    }) { padding ->
        Column(padding.fillMaxSize().background(Wx.Bg)) {
            Column(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp)) {
                Column(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(14.dp)).padding(12.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text("$charName · 共 ${entries.size} 条设定", fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
                            Text("点一条可以编辑", fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 2.dp))
                        }
                    }
                    Spacer(Modifier.height(10.dp))
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Button(onClick = { editing = null; showEditor = true }, modifier = Modifier.weight(1f), shape = RoundedCornerShape(10.dp)) {
                            Text("新建一条设定", fontSize = 13.sp)
                        }
                        OutlinedButton(onClick = { importChoiceOpen = true }, modifier = Modifier.weight(1f), shape = RoundedCornerShape(10.dp)) {
                            Text("导入背景设定", fontSize = 13.sp)
                        }
                    }
                    Spacer(Modifier.height(4.dp))
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                        TextButton(onClick = {
                            previewOpen = true; previewText = ""; previewResult = ""
                        }, contentPadding = PaddingValues(horizontal = 4.dp)) { Text("测试会不会触发", fontSize = 12.sp, color = Wx.Sub) }
                        TextButton(onClick = {
                            scope.launch {
                                when (val r = vm.api.exportWorldEntries(cid)) {
                                    is ApiResult.Success -> {
                                        exportText = r.body
                                        runCatching { exportLauncher.launch("${charName}-世界书.json") }
                                            .onFailure {
                                                RoleplayLog.log(ctx, "EXPORT", "打不开保存位置，请再试一次", it)
                                                vm.show("打不开保存位置，请再试一次")
                                            }
                                    }
                                    is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                                }
                            }
                        }, contentPadding = PaddingValues(horizontal = 4.dp)) { Text("导出酒馆", fontSize = 12.sp, color = Wx.Sub) }
                    }
                }
            }
            if (entries.isEmpty()) {
                Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                    Text("还没有设定条目\n可以先新建，或从文件 / 粘贴导入", fontSize = 12.sp, color = Wx.Sub,
                        textAlign = androidx.compose.ui.text.style.TextAlign.Center, lineHeight = 20.sp)
                }
            } else {
                LazyColumn(
                    modifier = Modifier.weight(1f).fillMaxWidth(),
                    contentPadding = PaddingValues(start = 12.dp, end = 12.dp, top = 2.dp, bottom = 16.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    items(entries, key = { it.id }) { e ->
                        Card(colors = CardDefaults.cardColors(containerColor = if (e.disabled) Wx.Soft else Color.White),
                            shape = RoundedCornerShape(12.dp),
                            modifier = Modifier.animateItem().fillMaxWidth().clickable {
                                editing = e; showEditor = true
                            }) {
                            Column(Modifier.padding(12.dp)) {
                                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                                    Text(
                                        (if (e.comment.isBlank()) "" else "${e.comment} · ") +
                                            "${e.uid}  ${if (e.constant) "常驻" else "按关键词"}",
                                        fontSize = 13.sp, fontWeight = FontWeight.Medium,
                                        color = if (e.disabled) Wx.Sub else Wx.Text,
                                        modifier = Modifier.weight(1f),
                                    )
                                    Text(if (e.disabled) "已停用" else "启用", fontSize = 10.sp,
                                        color = if (e.disabled) Wx.Sub else Wx.Green)
                                    Switch(
                                        checked = !e.disabled, enabled = !toggling,
                                        onCheckedChange = { enable -> toggleDisabled(e, enable) },
                                        modifier = Modifier.padding(start = 2.dp),
                                    )
                                }
                                Text(e.content, fontSize = 12.sp, color = if (e.disabled) Wx.Sub else Wx.Text, maxLines = 4,
                                    modifier = Modifier.padding(top = 4.dp), lineHeight = 18.sp)
                                val extra = buildString {
                                    if (e.keysecondary.isNotEmpty()) append(" · 次要关键词 ${e.keysecondary}")
                                    if (e.probability < 100) append(" · 出现几率 ${e.probability}%")
                                    if (e.insertPosition == 4) append(" · 插入位置 ${e.depth}")
                                    if (e.group.isNotBlank()) append(" · 分组 ${e.group}(${e.groupWeight})")
                                }
                                Text("关键词：${e.keys} · 顺序 ${e.position} · 查看最近 ${e.scanDepth} 条消息$extra",
                                    fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 4.dp))
                            }
                        }
                    }
                }
            }
        }
    }

    if (importChoiceOpen) {
        WxAlertDialog(
            onDismissRequest = { importChoiceOpen = false }, containerColor = Color.White,
            title = { Text("导入背景设定") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("选择从哪里导入内容，导入后会先让你确认合并还是清空后导入。", fontSize = 12.sp, color = Wx.Sub)
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically) {
                        OutlinedButton(onClick = {
                            importChoiceOpen = false
                            runCatching { importLauncher.launch(arrayOf("application/json", "text/plain", "*/*")) }
                                .onFailure {
                                    RoleplayLog.log(ctx, "IMPORT", "打不开文件选择窗口，请再试一次", it)
                                    vm.show("打不开文件选择窗口，请再试一次")
                                }
                        }, shape = RoundedCornerShape(50), contentPadding = PaddingValues(horizontal = 12.dp)) {
                            Text("从文件导入")
                        }
                        OutlinedButton(onClick = {
                            importChoiceOpen = false; pasteOpen = true; pasteText = ""
                        }, shape = RoundedCornerShape(50), contentPadding = PaddingValues(horizontal = 12.dp)) {
                            Text("粘贴内容")
                        }
                    }
                }
            },
            confirmButton = { TextButton(onClick = { importChoiceOpen = false }) { Text("取消", color = Wx.Sub) } },
        )
    }

    if (pasteOpen) {
        WxAlertDialog(
            onDismissRequest = { pasteOpen = false },
            containerColor = Color.White,
            title = { Text("粘贴背景设定内容") },
            text = {
                WxTextField(
                    value = pasteText, onValueChange = { pasteText = it },
                    placeholder = { Text("把酒馆世界书文件里的内容粘贴到这里", fontSize = 12.sp) },
                    modifier = Modifier.fillMaxWidth().heightIn(min = 120.dp, max = 260.dp),
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    val text = pasteText.trim()
                    if (text.isBlank()) {
                        vm.show("请先粘贴内容")
                    } else {
                        pasteOpen = false
                        pendingImport = text
                    }
                }) { Text("下一步", color = Wx.Green) }
            },
            dismissButton = {
                TextButton(onClick = { pasteOpen = false }) { Text("取消", color = Wx.Sub) }
            },
        )
    }

    pendingImport?.let { json ->
        WxAlertDialog(
            onDismissRequest = { pendingImport = null },
            containerColor = Color.White,
            title = { Text("导入酒馆背景设定") },
            text = { Text("已读取内容。合并导入会加进已有的背景设定；重复的条目编号会自动换新。清空后导入会先删掉这个角色现有的全部背景设定。") },
            confirmButton = {
                Row {
                    TextButton(onClick = { doImport(json, false) }) { Text("合并导入") }
                    TextButton(onClick = { doImport(json, true) }) { Text("清空后导入", color = Wx.Danger) }
                }
            },
            dismissButton = { TextButton(onClick = { pendingImport = null }) { Text("取消") } },
        )
    }

    if (showEditor) {
        WorldEntryEditor(vm, cid, editing) { changed ->
            showEditor = false
            if (changed) scope.launch { reload() }
        }
    }
    if (previewOpen) {
        WxAlertDialog(
            onDismissRequest = { previewOpen = false },
            containerColor = Color.White,
            title = { Text("背景设定触发测试") },
            text = {
                Column {
                    WxTextField(
                        value = previewText,
                        onValueChange = { previewText = it },
                        label = { Text("输入最近几条消息（一行一条，最后一行是刚发的）", fontSize = 11.sp) },
                        modifier = Modifier.fillMaxWidth().heightIn(min = 80.dp, max = 160.dp),
                        minLines = 2,
                    )
                    Spacer(Modifier.height(8.dp))
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                        OutlinedButton(
                            enabled = previewText.isNotBlank(),
                            shape = RoundedCornerShape(50),
                            contentPadding = PaddingValues(horizontal = 14.dp),
                            onClick = {
                                scope.launch {
                                    val lines = previewText.lines().map { it.trim() }.filter { it.isNotEmpty() }
                                    when (val r = vm.api.previewWorldEntries(cid, lines)) {
                                        is ApiResult.Success -> {
                                            val o = runCatching { JSONObject(r.body) }.getOrNull()
                                            val entries = o?.optJSONArray("entries")
                                            val sb = StringBuilder()
                                            if (entries == null || entries.length() == 0) {
                                                sb.append("没有任何设定被触发。")
                                            } else {
                                                for (i in 0 until entries.length()) {
                                                    val e = entries.optJSONObject(i) ?: continue
                                                    sb.append("${e.optString("uid")} · 触发 ${e.optString("matched_keys")}\n")
                                                    sb.append("${e.optString("content").take(120)}\n\n")
                                                }
                                            }
                                            val dropped = o?.optJSONArray("dropped")?.length() ?: 0
                                            if (dropped > 0) sb.append("内容太长，有 $dropped 条没放进去。")
                                            previewResult = sb.toString().trim()
                                        }
                                        is ApiResult.Failure -> previewResult = "${userErrorText(r.code, r.message)}"
                                    }
                                }
                            },
                        ) { Text("测试哪些会用到", fontSize = 12.sp) }
                    }
                    if (previewResult.isNotBlank()) {
                        Spacer(Modifier.height(8.dp))
                        Text(previewResult, fontSize = 11.5.sp, color = Wx.Text, lineHeight = 17.sp,
                            modifier = Modifier.heightIn(max = 220.dp))
                    }
                }
            },
            confirmButton = { TextButton(onClick = { previewOpen = false }) { Text("关闭", color = Wx.Green) } },
        )
    }

}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun WorldEntryEditor(
    vm: AppViewModel, cid: String, entry: WorldEntry?, onClose: (Boolean) -> Unit,
) {
    var uid by remember { mutableStateOf(entry?.uid ?: "") }
    var comment by remember { mutableStateOf(entry?.comment ?: "") }
    var keys by remember { mutableStateOf(entry?.keys?.joinToString(",") ?: "") }
    var content by remember { mutableStateOf(entry?.content ?: "") }
    var constant by remember { mutableStateOf(entry?.constant ?: false) }
    var position by remember { mutableStateOf((entry?.position ?: 100).toString()) }
    var depth by remember { mutableStateOf((entry?.scanDepth ?: 4).toString()) }
    var secondary by remember { mutableStateOf(entry?.keysecondary?.joinToString(",") ?: "") }
    var selective by remember { mutableStateOf(entry?.selective ?: false) }
    var selectiveLogic by remember { mutableStateOf(entry?.selectiveLogic ?: 0) }
    var probability by remember { mutableStateOf((entry?.probability ?: 100).toString()) }
    var insertDepth by remember { mutableStateOf((entry?.depth ?: 4).toString()) }
    var insertPosition by remember { mutableStateOf(entry?.insertPosition ?: 0) }
    var group by remember { mutableStateOf(entry?.group ?: "") }
    var groupWeight by remember { mutableStateOf((entry?.groupWeight ?: 100).toString()) }
    var logicMenuOpen by remember { mutableStateOf(false) }
    val logicOptions = listOf("满足任意一条", "一条都不满足", "不是全部满足", "全部满足")
    val scope = rememberCoroutineScope()

    WxAlertDialog(
        onDismissRequest = { onClose(false) },
        containerColor = Color.White,
        title = { Text(if (entry == null) "新建一条设定" else "编辑 ${entry.uid}") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                EntrySection("基本信息")
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    EntryField("条目编号", uid, { uid = it }, modifier = Modifier.weight(1f))
                    EntryField("名称或备注", comment, { comment = it }, modifier = Modifier.weight(2.2f))
                }

                EntrySection("什么时候出现")
                EntryField("关键词（用逗号隔开）", keys, { keys = it }, modifier = Modifier.fillMaxWidth())
                EntryField("次要关键词（用逗号隔开，可不填）", secondary, { secondary = it }, modifier = Modifier.fillMaxWidth())
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically) {
                        Checkbox(constant, { constant = it }, modifier = Modifier.size(24.dp))
                        Text("一直生效（常驻）", fontSize = 11.5.sp, lineHeight = 15.sp)
                    }
                    Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically) {
                        Checkbox(selective, { selective = it }, modifier = Modifier.size(24.dp))
                        Text("主、次关键词同时出现才生效（组合触发）", fontSize = 11.5.sp, lineHeight = 15.sp)
                    }
                }
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Text("组合方式", fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.weight(1f))
                    Box(Modifier.weight(1.6f)) {
                        OutlinedButton(
                            onClick = { logicMenuOpen = true },
                            modifier = Modifier.fillMaxWidth(),
                            shape = RoundedCornerShape(8.dp),
                            contentPadding = PaddingValues(horizontal = 10.dp),
                        ) {
                            Text(logicOptions[selectiveLogic.coerceIn(0, 3)], fontSize = 12.sp,
                                color = Wx.Text, modifier = Modifier.weight(1f))
                            Text("▾", fontSize = 12.sp, color = Wx.Sub)
                        }
                        DropdownMenu(expanded = logicMenuOpen, onDismissRequest = { logicMenuOpen = false }) {
                            logicOptions.forEachIndexed { idx, labelText ->
                                DropdownMenuItem(
                                    text = { Text(labelText, fontSize = 12.5.sp) },
                                    onClick = { selectiveLogic = idx; logicMenuOpen = false },
                                )
                            }
                        }
                    }
                }

                EntrySection("内容")
                EntryField("设定内容", content, { content = it }, modifier = Modifier.fillMaxWidth(),
                    singleLine = false, minLines = 3)

                EntrySection("放在哪里和顺序")
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Checkbox(insertPosition == 4, { insertPosition = if (it) 4 else 0 },
                        modifier = Modifier.size(24.dp))
                    Text("插入到聊天记录里（高级）", fontSize = 12.5.sp)
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    EntryField("插入到倒数第几条（0 表示最后）", insertDepth, { insertDepth = it },
                        modifier = Modifier.weight(1f))
                    EntryField("查看最近几条消息来找关键词", depth, { depth = it },
                        modifier = Modifier.weight(1f))
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    EntryField("分组（可不填）", group, { group = it }, modifier = Modifier.weight(1f))
                    EntryField("同组里的权重", groupWeight, { groupWeight = it },
                        modifier = Modifier.weight(1.35f))
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    EntryField("出现几率 %（100=每次，0=从不）", probability, { probability = it },
                        modifier = Modifier.weight(1f))
                    EntryField("顺序（高级）", position, { position = it },
                        modifier = Modifier.weight(1f))
                }
            }
        },
        confirmButton = {
            TextButton(onClick = {
                val body = ApiClient.jsonBody(
                    "uid" to uid,
                    "comment" to comment,
                    "keys" to keys.split(",").map { it.trim() }.filter { it.isNotEmpty() },
                    "keysecondary" to secondary.split(",").map { it.trim() }.filter { it.isNotEmpty() },
                    "content" to content,
                    "constant" to constant,
                    "selective" to selective,
                    "selective_logic" to selectiveLogic,
                    "probability" to (probability.toIntOrNull() ?: 100),
                    "depth" to (insertDepth.toIntOrNull() ?: 4),
                    "insert_position" to insertPosition,
                    "group" to group.trim(),
                    "group_weight" to (groupWeight.toIntOrNull() ?: 100),
                    "position" to (position.toIntOrNull() ?: 100),
                    "scan_depth" to (depth.toIntOrNull() ?: 4),
                )
                scope.launch {
                    val r = if (entry == null) vm.api.createWorldEntry(cid, body)
                    else vm.api.patchWorldEntry(cid, entry.id, body)
                    when (r) {
                        is ApiResult.Success -> { vm.show("已保存"); onClose(true) }
                        is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                    }
                }
            }) { Text("保存") }
        },
        dismissButton = {
            Row {
                if (entry != null) {
                    TextButton(onClick = {
                        scope.launch {
                            when (val r = vm.api.deleteWorldEntry(cid, entry.id)) {
                                is ApiResult.Success -> { vm.show("已删除"); onClose(true) }
                                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                            }
                        }
                    }) { Text("删除") }
                }
                TextButton(onClick = { onClose(false) }) { Text("取消") }
            }
        },
    )

}

@Composable
private fun EntrySection(title: String) {
    Row(Modifier.fillMaxWidth().padding(top = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(title, fontSize = 11.5.sp, color = Wx.Green, fontWeight = FontWeight.Bold)
        HorizontalDivider(
            modifier = Modifier.weight(1f).padding(start = 8.dp),
            color = Wx.Green.copy(alpha = 0.22f),
        )
    }
}

@Composable
private fun EntryField(
    label: String, value: String, onChange: (String) -> Unit,
    modifier: Modifier = Modifier, singleLine: Boolean = true, minLines: Int = 1,
) {
    WxTextField(
        value = value, onValueChange = onChange,
        label = { Text(label, fontSize = 10.5.sp) },
        singleLine = singleLine, minLines = minLines,
        modifier = modifier,
        textStyle = androidx.compose.ui.text.TextStyle(fontSize = WxFieldStyle.TextSize, color = Wx.Text),
    )
}
