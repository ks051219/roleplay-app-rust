package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

import android.content.Intent
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavHostController
import com.dragon.roleplay.core.ApiResult
import com.dragon.roleplay.data.Character
import com.dragon.roleplay.data.ChatGroup
import com.dragon.roleplay.data.Models
import com.dragon.roleplay.data.nullableString
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject

private data class SearchItem(
    val kind: String, val title: String, val name: String, val snippet: String,
    val createdAt: String, val characterId: String?, val groupId: String?,
    val id: String?, val chatId: String?, val chatKind: String?,
)

@Composable
fun ToolsScreen(vm: AppViewModel, nav: NavHostController) {
    val scope = rememberCoroutineScope()
    val ctx = LocalContext.current
    var chars by remember { mutableStateOf(listOf<Character>()) }
    var groups by remember { mutableStateOf(listOf<ChatGroup>()) }
    var selectedChar by remember { mutableStateOf<Character?>(null) }
    var selectedGroup by remember { mutableStateOf<ChatGroup?>(null) }
    var query by remember { mutableStateOf("") }
    var results by remember { mutableStateOf(listOf<SearchItem>()) }
    var searched by remember { mutableStateOf(false) }
    var searchBusy by remember { mutableStateOf(false) }
    var searchKind by remember { mutableStateOf("") }
    var searchCharId by remember { mutableStateOf("") }
    var searchFrom by remember { mutableStateOf("") }
    var searchTo by remember { mutableStateOf("") }
    var backupText by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }

    fun shareText(label: String, text: String) {
        val intent = Intent(Intent.ACTION_SEND).apply {
            type = "text/plain"
            putExtra(Intent.EXTRA_SUBJECT, label)
            putExtra(Intent.EXTRA_TEXT, text)
        }
        runCatching { ctx.startActivity(Intent.createChooser(intent, label)) }
            .onFailure { vm.show("没有可以接收分享的应用") }
    }

    LaunchedEffect(Unit) {
        when (val r = vm.api.characters()) {
            is ApiResult.Success -> { chars = Models.characters(r.body); selectedChar = chars.firstOrNull() }
            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
        }
        if (GroupFeature.enabled) {
            when (val r = vm.api.groups()) {
                is ApiResult.Success -> { groups = Models.groups(r.body); selectedGroup = groups.firstOrNull() }
                else -> Unit
            }
        } else {
            // 关闭态不请求群聊列表，隐藏导出区。
            groups = emptyList()
            selectedGroup = null
        }
    }

    PageScaffold("数据与工具", vm, nav) { modifier ->
        Column(modifier.fillMaxSize().background(Wx.Bg).verticalScroll(rememberScrollState()).padding(14.dp)) {
            SectionTitle("导出角色")
            Column(
                Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(14.dp)).padding(12.dp),
            ) {
                Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    chars.forEach { c ->
                        ToolChip(c.name, selectedChar?.id == c.id) { selectedChar = c }
                    }
                }
                Row(Modifier.padding(top = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(enabled = !busy && selectedChar != null, onClick = {
                        val c = selectedChar ?: return@OutlinedButton
                        scope.launch {
                            busy = true
                            when (val r = vm.api.exportCharacter(c.id, "markdown")) {
                                is ApiResult.Success -> shareText("导出「${c.name}」的文字档", JSONObject(r.body).optString("content"))
                                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                            }
                            busy = false
                        }
                    }) { Text("导出为文字（Markdown，可阅读）") }
                    OutlinedButton(enabled = !busy && selectedChar != null, onClick = {
                        val c = selectedChar ?: return@OutlinedButton
                        scope.launch {
                            busy = true
                            when (val r = vm.api.exportCharacter(c.id, "json")) {
                                is ApiResult.Success -> shareText("导出「${c.name}」的备份文件", JSONObject(r.body).optString("content"))
                                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                            }
                            busy = false
                        }
                    }) { Text("导出备份文件（JSON，可再导入）") }
                }
            }

            if (GroupFeature.enabled && groups.isNotEmpty()) {
                SectionTitle("导出群聊")
                Column(
                    Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(14.dp)).padding(12.dp),
                ) {
                    Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        groups.forEach { g -> ToolChip(g.name, selectedGroup?.id == g.id) { selectedGroup = g } }
                    }
                    Row(Modifier.padding(top = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedButton(enabled = !busy && selectedGroup != null, onClick = {
                            val g = selectedGroup ?: return@OutlinedButton
                            scope.launch {
                                busy = true
                                when (val r = vm.api.exportGroup(g.id, "markdown")) {
                                    is ApiResult.Success -> shareText("${g.name} 群聊导出", JSONObject(r.body).optString("content"))
                                    is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                                }
                                busy = false
                            }
                        }) { Text("群聊 Markdown") }
                        OutlinedButton(enabled = !busy && selectedGroup != null, onClick = {
                            val g = selectedGroup ?: return@OutlinedButton
                            scope.launch {
                                busy = true
                                when (val r = vm.api.exportGroup(g.id, "json")) {
                                    is ApiResult.Success -> shareText("${g.name} 群聊导出 JSON", JSONObject(r.body).optString("content"))
                                    is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                                }
                                busy = false
                            }
                        }) { Text("群聊 JSON") }
                    }
                }
            }

            SectionTitle("整机备份与恢复")
            Column(
                Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(14.dp)).padding(12.dp),
            ) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button(enabled = !busy, onClick = {
                        scope.launch {
                            busy = true
                            when (val r = vm.api.backup()) {
                                is ApiResult.Success -> {
                                    backupText = r.body
                                    shareText("备份这台手机上的全部数据", r.body)
                                    vm.show("备份已生成，可以分享保存成文件，或存到笔记里")
                                }
                                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                            }
                            busy = false
                        }
                    }) { Text("生成并分享备份") }
                }
                Text("怎么恢复：把备份文件里的内容粘贴到下面，点“合并恢复”。已有的内容会保留，不会被覆盖；只会补上缺少的部分。",
                    fontSize = 10.5.sp, color = Wx.Sub, lineHeight = 15.sp, modifier = Modifier.padding(top = 6.dp))
                WxTextField(
                    value = backupText, onValueChange = { backupText = it },
                    placeholder = { Text("把备份内容粘贴到这里…") },
                    modifier = Modifier.fillMaxWidth().padding(top = 6.dp), maxLines = 5, minLines = 2,
                )
                OutlinedButton(enabled = !busy && backupText.isNotBlank(), onClick = {
                    scope.launch {
                        busy = true
                        when (val r = vm.api.restoreBackup(backupText.trim())) {
                            is ApiResult.Success -> vm.show("恢复完成：已补上缺少的内容")
                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                        }
                        busy = false
                    }
                }, modifier = Modifier.padding(top = 4.dp)) { Text("合并恢复") }
            }

            SectionTitle("全局搜索")
            Column(
                Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(14.dp)).padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    WxTextField(
                        value = query, onValueChange = { query = it.take(100) },
                        placeholder = { Text(if (GroupFeature.enabled) "搜索聊天、日记、记忆、群聊、前情提要…" else "搜索聊天、日记、记忆、前情提要…") },
                        singleLine = true, modifier = Modifier.weight(1f),
                    )
                    TextButton(enabled = !searchBusy && query.isNotBlank(), onClick = {
                        scope.launch {
                            searchBusy = true
                            when (val r = vm.api.globalSearch(query.trim(), searchKind, searchCharId, searchFrom.trim(), searchTo.trim())) {
                                is ApiResult.Success -> {
                                    val arr = JSONObject(r.body).optJSONArray("items") ?: JSONArray()
                                    val parsed = (0 until arr.length()).mapNotNull { i ->
                                        val o = arr.optJSONObject(i) ?: return@mapNotNull null
                                        SearchItem(
                                            kind = o.optString("kind"),
                                            title = o.optString("title"),
                                            name = o.optString("character_name"),
                                            snippet = o.optString("snippet"),
                                            createdAt = o.optString("created_at"),
                                            characterId = o.optString("character_id").takeIf { it.isNotBlank() },
                                            groupId = o.optString("group_id").takeIf { it.isNotBlank() },
                                            id = o.optString("id").takeIf { it.isNotBlank() },
                                            chatId = o.nullableString("chat_id"),
                                            chatKind = o.nullableString("chat_kind"),
                                        )
                                    }
                                    results = filterVisibleSearchResults(parsed, { it.kind }, GroupFeature.enabled)
                                    searched = true
                                }
                                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                            }
                            searchBusy = false
                        }
                    }) { Text(if (searchBusy) "正在搜索" else "搜索", color = Wx.Green) }
                }
                Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    visibleSearchKinds(
                        listOf(
                            "" to "全部", "message" to "聊天", "group_message" to "群聊",
                            "diary" to "日记", "memory" to "记忆", "summary" to "前情提要", "relation" to "人物关系",
                        ),
                        GroupFeature.enabled,
                    ).forEach { (v, l) ->
                        ToolChip(l, searchKind == v) { searchKind = v }
                    }
                }
                Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    ToolChip("全部角色", searchCharId == "") { searchCharId = "" }
                    chars.forEach { c -> ToolChip(c.name, searchCharId == c.id) { searchCharId = c.id } }
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    WxTextField(
                        value = searchFrom, onValueChange = { searchFrom = it.take(10) },
                        label = { Text("开始日期", fontSize = 11.sp) },
                        placeholder = { Text("YYYY-MM-DD", fontSize = 10.sp) },
                        singleLine = true, modifier = Modifier.weight(1f),
                    )
                    WxTextField(
                        value = searchTo, onValueChange = { searchTo = it.take(10) },
                        label = { Text("结束日期", fontSize = 11.sp) },
                        placeholder = { Text("YYYY-MM-DD", fontSize = 10.sp) },
                        singleLine = true, modifier = Modifier.weight(1f),
                    )
                }
            }
            if (searched && results.isEmpty()) {
                Text("没有找到相关内容", fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(top = 8.dp))
            }
            results.forEach { item ->
                Column(Modifier.fillMaxWidth().padding(top = 8.dp).background(Color.White, RoundedCornerShape(12.dp))
                    .clickable {
                        val cid = item.characterId
                        when {
                            item.kind == "message" && cid != null && item.id != null -> {
                                when (val target = messageOpenTarget(cid, item.id, item.chatId, item.chatKind)) {
                                    is MessageOpenTarget.Open -> nav.navigate(target.route)
                                    is MessageOpenTarget.LocateCurrent -> Unit
                                    null -> vm.show("这条搜索结果不完整，可能已被删除")
                                }
                            }
                            item.kind == "group_message" && GroupFeature.enabled && item.groupId != null ->
                                nav.navigate(Routes.groupChat(item.groupId))
                            item.kind == "relation" && cid != null -> nav.navigate(Routes.relations(cid))
                            item.kind == "diary" && cid != null -> nav.navigate(Routes.diaries(cid))
                            item.kind == "summary" && cid != null -> nav.navigate(Routes.summaries(cid))
                            item.kind == "memory" && cid != null -> nav.navigate(Routes.memories(cid))
                            cid != null -> nav.navigate(Routes.chat(cid))
                        }
                    }.padding(10.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(kindLabel(item.kind), fontSize = 11.sp, color = Wx.Green, fontWeight = FontWeight.SemiBold)
                        val subtitle = resultSubtitle(item)
                        if (subtitle.isNotBlank()) {
                            Text(" · $subtitle", fontSize = 11.sp, color = Wx.Sub, maxLines = 1,
                                overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                        }
                    }
                    Text(item.snippet.take(260), fontSize = 12.sp, color = Wx.Text, modifier = Modifier.padding(top = 4.dp))
                    Text(item.createdAt.take(16).replace("T", " "), fontSize = 10.sp, color = Wx.Sub, modifier = Modifier.padding(top = 3.dp))
                }
            }
            Spacer(Modifier.height(30.dp))
        }
    }
}

private fun kindLabel(kind: String): String = when (kind) {
    "message" -> "聊天"
    "diary" -> "日记"
    "memory" -> "记忆"
    "summary" -> "前情提要"
    "group_message" -> if (GroupFeature.enabled) "群聊" else "记录"
    "relation" -> "人物关系"
    else -> kind
}

/**
 * 搜索结果副标题：kindLabel · name。
 * title 仅在非空、不等于 kindLabel、且不是消息默认标题「聊天记录」时追加。
 */
private fun resultSubtitle(item: SearchItem): String {
    val label = kindLabel(item.kind)
    val titleDuplicate = item.title.isBlank() || item.title == label ||
        (item.kind == "message" && item.title == "聊天记录")
    return buildList {
        if (item.name.isNotBlank()) add(item.name)
        if (!titleDuplicate) add(item.title)
    }.joinToString(" · ")
}

@Composable
private fun SectionTitle(text: String) {
    Text(text, fontSize = 13.5.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text,
        modifier = Modifier.padding(top = 16.dp, bottom = 6.dp))
}

@Composable
private fun ToolChip(text: String, selected: Boolean, onClick: () -> Unit) {
    Surface(shape = RoundedCornerShape(12.dp), color = if (selected) Wx.Green else Color.White,
        modifier = Modifier.clickable(onClick = onClick)) {
        Text(text, fontSize = 12.sp, color = if (selected) Color.White else Wx.Text,
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp))
    }
}
