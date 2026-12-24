package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

import android.app.Activity
import android.os.SystemClock
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavHostController
import com.dragon.roleplay.core.ApiResult
import com.dragon.roleplay.data.Character
import com.dragon.roleplay.data.ChatGroup
import com.dragon.roleplay.data.GroupMember
import com.dragon.roleplay.data.Models
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch

private val AvatarColors = listOf(
    Color(0xFF5BBF9A), Color(0xFF6D87C9), Color(0xFFA27AB8), Color(0xFF8AAB6A), Color(0xFFC7945D),
)

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun CharacterListScreen(vm: AppViewModel, nav: NavHostController) {
    var deletingChat by remember { mutableStateOf<Character?>(null) }
    var deletingGroup by remember { mutableStateOf<ChatGroup?>(null) }
    var deletingBusy by remember { mutableStateOf(false) }
    var addMenu by remember { mutableStateOf(false) }
    var groups by remember { mutableStateOf<List<ChatGroup>>(emptyList()) }
    val scope = rememberCoroutineScope()
    val version by vm.charactersVersion.collectAsState()
    val context = LocalContext.current
    var lastBackAt by remember { mutableStateOf(0L) }

    BackHandler(enabled = true) {
        val now = SystemClock.elapsedRealtime()
        if (now - lastBackAt <= 2000L) {
            (context as? Activity)?.moveTaskToBack(true)
        } else {
            lastBackAt = now
            vm.show("再返回一次退出到桌面")
        }
    }

    suspend fun reload() {
        when (val r = vm.api.characters()) {
            is ApiResult.Success -> {
                val parsed = Models.characters(r.body)
                vm.characters.clear(); vm.characters.addAll(parsed)
                coroutineScope {
                    parsed.map { c -> async { c.id to vm.api.growth(c.id) } }.awaitAll().forEach { (id, g) ->
                        if (g is ApiResult.Success) vm.growthCache[id] = Models.growth(g.body)
                    }
                }
            }
            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
        }
        if (GroupFeature.enabled) {
            when (val r = vm.api.groups()) {
                is ApiResult.Success -> groups = Models.groups(r.body)
                is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
            }
        } else {
            // 关闭态不做群聊接口请求，也不展示旧数据；已有数据仍保留在后端。
            groups = emptyList()
        }
    }
    LaunchedEffect(version) { reload() }

    Column(Modifier.fillMaxSize().background(Color.White)) {
        Box(Modifier.fillMaxWidth().height(48.dp).background(Wx.Bg), contentAlignment = Alignment.Center) {
            Text("对话", fontSize = 17.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
            Box(Modifier.align(Alignment.CenterEnd).padding(end = 4.dp)) {
                TextButton(onClick = { addMenu = true }) { Text("＋", fontSize = 24.sp, color = Wx.Text) }
                DropdownMenu(expanded = addMenu, onDismissRequest = { addMenu = false }) {
                    DropdownMenuItem(text = { Text("新角色") }, onClick = {
                        addMenu = false; nav.navigate(Routes.NEW_CHARACTER)
                    })
                    DropdownMenuItem(text = { Text("导入角色卡（酒馆格式）") }, onClick = {
                        addMenu = false; nav.navigate(Routes.IMPORT_TAVERN_CARD)
                    })
                    if (GroupFeature.enabled) {
                        DropdownMenuItem(text = { Text("新群聊") }, onClick = {
                            addMenu = false; nav.navigate(Routes.GROUP_NEW)
                        })
                    }
                }
            }
        }
        LazyColumn(Modifier.weight(1f).fillMaxWidth()) {
            if (GroupFeature.enabled && groups.isNotEmpty()) {
                item { Text("群聊", fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(start = 14.dp, top = 8.dp, bottom = 5.dp)) }
                items(groups, key = { "g:${it.id}" }) { g ->
                    Row(
                        Modifier.animateItem().fillMaxWidth().combinedClickable(
                            onClick = { nav.navigate(Routes.groupChat(g.id)) { launchSingleTop = true } },
                            onLongClick = { deletingGroup = g },
                        ).padding(horizontal = 12.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Row(horizontalArrangement = Arrangement.spacedBy(2.dp)) {
                            g.members.take(3).forEachIndexed { i, m ->
                                CharacterAvatar(
                                    id = m.characterId,
                                    name = m.name,
                                    seed = m.characterId.ifBlank { m.name },
                                    size = 42.dp,
                                    cornerRadius = 7.dp,
                                    fontSize = 16.sp,
                                    fontWeight = FontWeight.Bold,
                                )
                            }
                        }
                        Column(Modifier.weight(1f).padding(start = 12.dp)) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Text(g.name, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
                                Text("  ${g.members.size}个角色", fontSize = 10.5.sp, color = Wx.Sub)
                                Spacer(Modifier.weight(1f))
                                chatTimeLabel(g.lastMessage?.createdAt)?.let { Text(it, fontSize = 11.sp, color = Wx.Sub) }
                            }
                            Text(when (g.replyMode) { "specified" -> "指定角色"; "free" -> "自由接话"; else -> "轮流回复" },
                                fontSize = 11.sp, color = Wx.Green, modifier = Modifier.padding(top = 3.dp))
                            g.lastMessage?.let { Text(it.content, fontSize = 12.sp, color = Wx.Sub, maxLines = 1,
                                modifier = Modifier.padding(top = 3.dp)) }
                        }
                    }
                    HorizontalDivider(color = Color(0xFFF0F0F0), thickness = 1.dp)
                }
            }
            val conversationCharacters = vm.characters.filter { it.hasChat }
            if (conversationCharacters.isNotEmpty()) {
                item { Text("角色对话", fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(start = 14.dp, top = 10.dp, bottom = 5.dp)) }
            }
            items(conversationCharacters, key = { "c:${it.id}" }) { c ->
                val idx = vm.characters.indexOf(c).coerceAtLeast(0) % AvatarColors.size
                Row(
                    Modifier.animateItem().fillMaxWidth().background(Color.White)
                        .combinedClickable(
                            onClick = { vm.selectCharacter(c.id); nav.navigate(Routes.chat(c.id)) { launchSingleTop = true } },
                            onLongClick = { deletingChat = c },
                        ).padding(horizontal = 12.dp, vertical = 11.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    CharacterAvatar(
                        id = c.id, name = c.name, size = 46.dp, cornerRadius = 6.dp,
                        fontSize = 18.sp, fontWeight = FontWeight.Bold,
                    )
                    Column(Modifier.weight(1f).padding(start = 11.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text(c.name, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
                            if (c.unread > 0) {
                                Spacer(Modifier.width(6.dp))
                                Surface(shape = RoundedCornerShape(10.dp), color = Wx.Danger) {
                                    Text("${c.unread} 条新消息", fontSize = 9.5.sp, color = Color.White, modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp))
                                }
                            }
                            Spacer(Modifier.weight(1f))
                            chatTimeLabel(c.lastChatAt)?.let { Text(it, fontSize = 11.sp, color = Wx.Sub) }
                        }
                    }
                }
                HorizontalDivider(color = Color(0xFFF0F0F0), thickness = 1.dp)
            }
            if (conversationCharacters.isEmpty() && groups.isEmpty()) {
                item {
                    Text(
                        if (GroupFeature.enabled) "点 ＋ 新建角色或群聊" else "点 ＋ 新建角色或导入角色卡",
                        color = Wx.Sub, fontSize = 12.sp,
                        modifier = Modifier.fillMaxWidth().padding(32.dp), textAlign = TextAlign.Center,
                    )
                }
            }
        }
        Row(Modifier.fillMaxWidth().height(54.dp).background(Color(0xFFF7F7F7)), verticalAlignment = Alignment.CenterVertically) {
            BottomTab("◉", "对话", true, Modifier.weight(1f)) {}
            BottomTab("♙", "角色", false, Modifier.weight(1f)) {
                nav.navigate(Routes.ROLES) { launchSingleTop = true }
            }
            BottomTab("☰", "设置", false, Modifier.weight(1f)) { nav.navigate(Routes.SETTINGS) { launchSingleTop = true } }
        }
    }

    deletingChat?.let { target ->
        WxAlertDialog(
            onDismissRequest = { if (!deletingBusy) deletingChat = null }, containerColor = Color.White,
            title = { Text("删除对话") },
            text = { Text("只删除和「${target.name}」的聊天记录及回复修改记录；\n角色、性格、背景设定、记忆和成长记录都会保留。") },
            confirmButton = { TextButton(enabled = !deletingBusy, onClick = {
                deletingBusy = true
                scope.launch {
                    // 调用清空 API 前先同步作废本地缓存：即便随后离开页面/协程取消导致 delete 未执行，旧缓存也不会复活。
                    vm.cache.invalidateCharacter(target.id)
                    when (val r = vm.api.clearChat(target.id, false)) {
                        is ApiResult.Success -> {
                            var cacheDeleted = true
                            try {
                                vm.cache.deleteCharacter(target.id)
                            } catch (e: Exception) {
                                cacheDeleted = false
                                android.util.Log.w("Roleplay", "clear message cache failed: ${e.javaClass.simpleName}")
                            }
                            deletingChat = null
                            vm.invalidateCharacters()
                            vm.show(if (cacheDeleted) "已删除与「${target.name}」的对话" else "已删除与「${target.name}」的对话，但手机上的临时记录还没清掉")
                        }
                        is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                    }
                    deletingBusy = false
                }
            }) { Text("删除对话", color = Wx.Danger) } },
            dismissButton = { TextButton(enabled = !deletingBusy, onClick = { deletingChat = null }) { Text("取消", color = Wx.Sub) } },
        )
    }

    deletingGroup?.takeIf { GroupFeature.enabled }?.let { target ->
        WxAlertDialog(
            onDismissRequest = { if (!deletingBusy) deletingGroup = null }, containerColor = Color.White,
            title = { Text("删除群聊") },
            text = { Text("只删除群聊「${target.name}」和其中的群聊消息；\n群里的角色、角色卡、单角色聊天和成长数据都会保留。") },
            confirmButton = { TextButton(enabled = !deletingBusy, onClick = {
                deletingBusy = true
                scope.launch {
                    when (val r = vm.api.deleteGroup(target.id)) {
                        is ApiResult.Success -> { deletingGroup = null; vm.invalidateCharacters(); vm.show("已删除群聊「${target.name}」") }
                        is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                    }
                    deletingBusy = false
                }
            }) { Text("删除群聊", color = Wx.Danger) } },
            dismissButton = { TextButton(enabled = !deletingBusy, onClick = { deletingGroup = null }) { Text("取消", color = Wx.Sub) } },
        )
    }
}

@Composable
fun BottomTab(icon: String, label: String, active: Boolean, modifier: Modifier = Modifier, onClick: () -> Unit) {
    Column(
        modifier.clickable(onClick = onClick).padding(vertical = 4.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Text(icon, fontSize = 17.sp, color = if (active) Wx.Green else Wx.Sub)
        Text(label, fontSize = 10.5.sp, color = if (active) Wx.Green else Wx.Sub,
            fontWeight = if (active) FontWeight.SemiBold else FontWeight.Normal)
    }
}

@Composable
private fun GroupAvatar(members: List<GroupMember>) {
    val shown = members.take(9)
    if (shown.isEmpty()) {
        Box(
            Modifier.size(46.dp).clip(RoundedCornerShape(6.dp)).background(Color(0xFFD9DCE1)),
            contentAlignment = Alignment.Center,
        ) {
            Text("群", color = Color.White, fontSize = 16.sp, fontWeight = FontWeight.Bold)
        }
        return
    }
    Box(
        Modifier.size(46.dp).clip(RoundedCornerShape(6.dp)).background(Color.White)
            .border(1.dp, Color(0xFFE3E6EA), RoundedCornerShape(6.dp)),
    ) {
        when (shown.size) {
            1 -> MiniAvatar(shown[0], Modifier.fillMaxSize(), 18)
            2 -> Row(Modifier.fillMaxSize(), horizontalArrangement = Arrangement.spacedBy(1.dp)) {
                MiniAvatar(shown[0], Modifier.weight(1f).fillMaxHeight(), 16)
                MiniAvatar(shown[1], Modifier.weight(1f).fillMaxHeight(), 16)
            }
            3 -> Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                Row(Modifier.weight(1f).fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(1.dp)) {
                    MiniAvatar(shown[0], Modifier.weight(1f).fillMaxHeight(), 12)
                    MiniAvatar(shown[1], Modifier.weight(1f).fillMaxHeight(), 12)
                }
                Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                    MiniAvatar(shown[2], Modifier.fillMaxHeight().aspectRatio(1f), 12)
                }
            }
            4 -> Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                Row(Modifier.weight(1f).fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(1.dp)) {
                    MiniAvatar(shown[0], Modifier.weight(1f).fillMaxHeight(), 12)
                    MiniAvatar(shown[1], Modifier.weight(1f).fillMaxHeight(), 12)
                }
                Row(Modifier.weight(1f).fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(1.dp)) {
                    MiniAvatar(shown[2], Modifier.weight(1f).fillMaxHeight(), 12)
                    MiniAvatar(shown[3], Modifier.weight(1f).fillMaxHeight(), 12)
                }
            }
            else -> Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                for (row in 0 until (shown.size + 2) / 3) {
                    Row(Modifier.weight(1f).fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(1.dp)) {
                        for (col in 0 until 3) {
                            val index = row * 3 + col
                            if (index < shown.size) {
                                MiniAvatar(shown[index], Modifier.weight(1f).fillMaxHeight(), 8)
                            } else {
                                Spacer(Modifier.weight(1f))
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun MiniAvatar(member: GroupMember, modifier: Modifier, fontSize: Int) {
    Box(
        modifier.clip(RoundedCornerShape(2.dp)).background(avatarColor(member.characterId ?: member.name)),
        contentAlignment = Alignment.Center,
    ) {
        Text(member.name.take(1), color = Color.White, fontSize = fontSize.sp, fontWeight = FontWeight.Bold)
    }
}
