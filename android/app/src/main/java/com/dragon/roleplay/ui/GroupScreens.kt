package com.dragon.roleplay.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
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
import com.dragon.roleplay.data.ChatGroup
import com.dragon.roleplay.data.GroupMember
import com.dragon.roleplay.data.GroupMessage
import com.dragon.roleplay.data.Models
import kotlinx.coroutines.launch

private val GroupAvatarColors = listOf(
    Color(0xFF5BBF9A), Color(0xFFA27AB8), Color(0xFF6D87C9), Color(0xFFC7945D),
)

private fun modeLabel(mode: String) = when (mode) {
    "specified" -> "指定角色"
    "free" -> "自由接话"
    else -> "轮流回复"
}

@Composable
fun NewGroupScreen(vm: AppViewModel, nav: NavHostController) {
    var name by remember { mutableStateOf("") }
    val selected = remember { mutableStateListOf<String>() }
    var mode by remember { mutableStateOf("round_robin") }
    var loading by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(Unit) {
        if (vm.characters.isEmpty()) {
            when (val r = vm.api.characters()) {
                is ApiResult.Success -> { vm.characters.clear(); vm.characters.addAll(Models.characters(r.body)) }
                is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
            }
        }
    }
    Column(Modifier.fillMaxSize().background(Wx.Bg)) {
        Row(Modifier.fillMaxWidth().height(48.dp), verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = { nav.popBackStack() }) { Text("‹", fontSize = 30.sp, color = Wx.Text) }
            Text("新建群聊", fontSize = 16.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text, modifier = Modifier.weight(1f))
        }
        Column(Modifier.weight(1f).padding(horizontal = 14.dp)) {
            Text("群聊名称", fontSize = 12.sp, color = Wx.Sub)
            WxTextField(value = name, onValueChange = { name = it.take(40) }, singleLine = true,
                modifier = Modifier.fillMaxWidth().padding(top = 5.dp), shape = RoundedCornerShape(8.dp))
            Text("选择角色（2–4 个，单用户多角色群聊）", fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(top = 14.dp))
            vm.characters.forEach { c ->
                val checked = c.id in selected
                Row(Modifier.fillMaxWidth().padding(top = 6.dp).clickable {
                    if (checked) selected.remove(c.id) else if (selected.size < 4) selected.add(c.id) else vm.show("最多选择 4 个角色")
                }, verticalAlignment = Alignment.CenterVertically) {
                    Checkbox(checked = checked, onCheckedChange = { on ->
                        if (on) { if (selected.size < 4) selected.add(c.id) else vm.show("最多选择 4 个角色") }
                        else selected.remove(c.id)
                    })
                    Text(c.name, fontSize = 14.sp, color = Wx.Text)
                }
            }
            Text("回复方式", fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(top = 14.dp))
            Row(Modifier.horizontalScroll(rememberScrollState()).padding(top = 6.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                listOf("specified" to "指定角色", "round_robin" to "轮流回复", "free" to "自由接话").forEach { (value, label) ->
                    FilterChip(selected = mode == value, onClick = { mode = value }, label = { Text(label, fontSize = 12.sp) })
                }
            }
            Text("指定角色：发消息时选谁回复；轮流回复：按上面顺序下一位；自由接话：自动接话。", fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 6.dp))
        }
        Button(enabled = !loading, onClick = {
            if (name.isBlank()) { vm.show("先填群聊名称"); return@Button }
            if (selected.size !in 2..4) { vm.show("请选择 2–4 个角色"); return@Button }
            loading = true
            scope.launch {
                when (val r = vm.api.createGroup(name.trim(), selected.toList(), mode)) {
                    is ApiResult.Success -> {
                        val g = Models.group(r.body)
                        vm.invalidateCharacters()
                        if (g == null) { vm.show("群聊创建失败"); nav.popBackStack() }
                        else nav.navigate(Routes.groupChat(g.id)) { popUpTo(Routes.CHARACTERS) { inclusive = false } }
                    }
                    is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                }
                loading = false
            }
        }, modifier = Modifier.fillMaxWidth().padding(14.dp).height(44.dp), shape = RoundedCornerShape(8.dp),
            colors = ButtonDefaults.buttonColors(containerColor = Wx.Green)) {
            Text(if (loading) "创建中…" else "创建群聊", fontSize = 15.sp)
        }
    }
}

@Composable
fun GroupChatScreen(vm: AppViewModel, nav: NavHostController, gid: String) {
    var group by remember { mutableStateOf<ChatGroup?>(null) }
    val messages = remember { mutableStateListOf<GroupMessage>() }
    var input by remember { mutableStateOf("") }
    var targetId by remember { mutableStateOf<String?>(null) }
    var sending by remember { mutableStateOf(false) }
    var showDelete by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val listState = rememberLazyListState()

    fun applyMessages(items: List<GroupMessage>) {
        items.forEach { m -> if (messages.none { it.id == m.id }) messages.add(m) }
        messages.sortWith(compareBy<GroupMessage> { it.createdAt }.thenBy { it.id })
    }
    suspend fun reload() {
        when (val r = vm.api.group(gid)) {
            is ApiResult.Success -> {
                val g = Models.group(r.body); group = g
                if (g?.replyMode == "specified" && targetId == null) targetId = g.members.firstOrNull()?.characterId
            }
            is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
        }
        when (val r = vm.api.groupMessages(gid)) {
            is ApiResult.Success -> { messages.clear(); applyMessages(Models.groupMessages(r.body)) }
            is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
        }
    }
    LaunchedEffect(gid) { reload() }
    LaunchedEffect(messages.size) { if (messages.isNotEmpty()) listState.animateScrollToItem(messages.lastIndex) }

    val g = group
    Column(Modifier.fillMaxSize().background(Wx.Bg)) {
        Row(Modifier.fillMaxWidth().height(52.dp).padding(horizontal = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = { nav.popBackStack() }, contentPadding = PaddingValues(0.dp)) {
                Text("‹", fontSize = 30.sp, color = Wx.Text)
            }
            Column(Modifier.weight(1f).padding(start = 4.dp)) {
                Text(g?.name ?: "群聊", fontWeight = FontWeight.SemiBold, fontSize = 16.sp, color = Wx.Text, maxLines = 1)
                Text("${g?.members?.size ?: 0} 个角色 ｜ ${modeLabel(g?.replyMode ?: "round_robin")}", fontSize = 11.sp, color = Wx.Sub, maxLines = 1)
            }
            TextButton(onClick = { showDelete = true }) { Text("⋮", fontSize = 22.sp, color = Wx.Text) }
        }
        var targetOpen by remember { mutableStateOf(false) }
        Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 2.dp), verticalAlignment = Alignment.CenterVertically) {
            Box {
                TextButton(onClick = { targetOpen = true }, contentPadding = PaddingValues(horizontal = 4.dp)) {
                    val selectedName = g?.members?.firstOrNull { it.characterId == targetId }?.name
                    Text("指定回复：${selectedName ?: "自动"}", fontSize = 11.sp, color = Wx.Green)
                }
                DropdownMenu(expanded = targetOpen, onDismissRequest = { targetOpen = false }) {
                    DropdownMenuItem(text = { Text("自动") }, onClick = { targetId = null; targetOpen = false })
                    g?.members?.forEach { m ->
                        DropdownMenuItem(text = { Text(m.name) }, onClick = { targetId = m.characterId; targetOpen = false })
                    }
                }
            }
            Spacer(Modifier.weight(1f))
            if (g?.replyMode == "specified" && targetId == null) Text("请选择回复角色", fontSize = 11.sp, color = Wx.Danger)
        }
        LazyColumn(state = listState, modifier = Modifier.weight(1f).fillMaxWidth(), contentPadding = PaddingValues(vertical = 8.dp)) {
            items(messages, key = { it.id }) { m ->
                val mine = m.role == "user"
                Row(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 5.dp),
                    horizontalArrangement = if (mine) Arrangement.End else Arrangement.Start,
                    verticalAlignment = Alignment.Top) {
                    if (!mine) {
                        CharacterAvatar(
                            id = m.characterId,
                            name = m.characterName ?: "?",
                            seed = m.characterId ?: m.characterName ?: m.content.take(4),
                            size = 32.dp,
                            cornerRadius = 7.dp,
                            fontSize = 14.sp,
                            fontWeight = FontWeight.Bold,
                        )
                        Spacer(Modifier.width(7.dp))
                    }
                    Column(horizontalAlignment = if (mine) Alignment.End else Alignment.Start, modifier = Modifier.widthIn(max = 270.dp)) {
                        if (!mine) Text(m.characterName ?: "角色", fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(bottom = 2.dp))
                        Surface(shape = RoundedCornerShape(10.dp), color = if (mine) Color(0xFFA8E86D) else Color.White) {
                            Text(m.content, fontSize = 14.sp, color = Wx.Text, modifier = Modifier.padding(horizontal = 11.dp, vertical = 8.dp))
                        }
                    }
                }
            }
            if (messages.isEmpty()) item { Text("发第一条消息，开始群聊", color = Wx.Sub, fontSize = 12.sp, modifier = Modifier.fillMaxWidth().padding(32.dp), textAlign = androidx.compose.ui.text.style.TextAlign.Center) }
        }
        Row(Modifier.fillMaxWidth().background(Wx.Bg).padding(horizontal = 10.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            WxTextField(value = input, onValueChange = { input = it }, placeholder = { Text("发消息…", fontSize = 13.sp) },
                modifier = Modifier.weight(1f), shape = RoundedCornerShape(8.dp), maxLines = 3)
            Spacer(Modifier.width(6.dp))
            Button(enabled = !sending && input.isNotBlank(), onClick = {
                val text = input.trim()
                val target = targetId ?: if (g?.replyMode == "specified") g?.members?.firstOrNull()?.characterId else null
                if (g?.replyMode == "specified" && target == null) { vm.show("请选择回复角色"); return@Button }
                sending = true
                scope.launch {
                    when (val r = vm.api.sendGroupMessage(gid, text, target)) {
                        is ApiResult.Success -> {
                            input = ""
                            Models.groupFromSend(r.body)?.let { group = it }
                            applyMessages(Models.groupMessages(r.body))
                        }
                        is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                    }
                    sending = false
                }
            }, shape = RoundedCornerShape(8.dp), colors = ButtonDefaults.buttonColors(containerColor = Wx.Green)) {
                Text(if (sending) "…" else "发送", fontSize = 13.sp)
            }
        }
    }
    if (showDelete) {
        WxAlertDialog(
            onDismissRequest = { showDelete = false }, containerColor = Color.White,
            title = { Text("删除群聊") },
            text = { Text("只删除这个群聊和群聊消息；群里的角色、角色卡、单角色聊天和成长数据都会保留。") },
            confirmButton = { TextButton(onClick = {
                showDelete = false
                scope.launch {
                    when (val r = vm.api.deleteGroup(gid)) {
                        is ApiResult.Success -> { vm.invalidateCharacters(); nav.navigate(Routes.CHARACTERS) { popUpTo(Routes.CHARACTERS) { inclusive = false } } }
                        is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                    }
                }
            }) { Text("删除群聊", color = Wx.Danger) } },
            dismissButton = { TextButton(onClick = { showDelete = false }) { Text("取消", color = Wx.Sub) } },
        )
    }
}
