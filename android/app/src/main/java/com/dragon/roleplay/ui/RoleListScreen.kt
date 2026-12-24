package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavHostController
import com.dragon.roleplay.core.ApiResult
import com.dragon.roleplay.data.Character
import com.dragon.roleplay.data.Models
import com.dragon.roleplay.data.Opening
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch
import org.json.JSONObject

private val RoleColors = listOf(
    Color(0xFF5BBF9A), Color(0xFF6D87C9), Color(0xFFA27AB8), Color(0xFF8AAB6A), Color(0xFFC7945D),
)

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun RoleListScreen(vm: AppViewModel, nav: NavHostController) {
    val version by vm.charactersVersion.collectAsState()
    val scope = rememberCoroutineScope()
    var pickerFor by remember { mutableStateOf<Character?>(null) }
    var stageTarget by remember { mutableStateOf<Character?>(null) }
    var stageStatus by remember { mutableStateOf("正在进入小剧场…") }
    var openingPicker by remember { mutableStateOf<Pair<Character, List<Opening>>?>(null) }
    var avatarForId by rememberSaveable { mutableStateOf<String?>(null) }

    LaunchedEffect(version) {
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
    }

    fun openChat(c: Character) {
        vm.selectCharacter(c.id)
        nav.navigate(Routes.chat(c.id)) { launchSingleTop = true }
    }

    suspend fun createStageNow(c: Character, openingId: String?, openingContent: String? = null): Boolean {
        when (val created = vm.api.createTheaterSession(c.id, "默契", openingId, openingContent)) {
            is ApiResult.Success -> {
                val obj = runCatching { JSONObject(created.body) }.getOrNull()
                val sid = obj?.optString("id").orEmpty()
                if (sid.isBlank()) {
                    vm.show("进入小剧场失败：没有拿到这次的内容，请再试一次")
                    return false
                }
                val adjusted = obj?.optBoolean("style_adjusted", false) == true
                val adjustedMsg = obj?.optString("style_adjusted_message").orEmpty().trim()
                vm.selectCharacter(c.id)
                nav.navigate(Routes.stageChat(c.id, sid)) { launchSingleTop = true }
                if (adjusted || adjustedMsg.isNotEmpty()) {
                    vm.show(adjustedMsg.ifBlank { "小剧场风格已按当前设置调整。" })
                }
                return true
            }
            is ApiResult.Failure -> {
                vm.show("进入小剧场失败：${userErrorText(created.code, created.message)}")
                return false
            }
        }
    }

    fun enterStage(c: Character) {
        if (stageTarget != null) return
        pickerFor = null
        stageTarget = c
        stageStatus = "正在查看小剧场…"
        scope.launch {
            try {
                // 1) 有进行中的舞台就直接恢复
                when (val list = vm.api.theaterSessions(c.id)) {
                    is ApiResult.Success -> {
                        val active = Models.theaterSessions(list.body).firstOrNull { it.status == "active" }
                        if (active != null) {
                            vm.selectCharacter(c.id)
                            nav.navigate(Routes.stageChat(c.id, active.id)) { launchSingleTop = true }
                            return@launch
                        }
                    }
                    is ApiResult.Failure -> {
                        vm.show("进入小剧场失败：${userErrorText(list.code, list.message)}")
                        return@launch
                    }
                }
                // 2) 没有进行中的舞台：读取开场白库（即使 0 条也弹选择器：自己写一个 / 让 AI 现编）
                stageStatus = "正在读取小剧场开场白…"
                when (val r = vm.api.openings(c.id)) {
                    is ApiResult.Success -> {
                        stageTarget = null
                        openingPicker = c to Models.openings(r.body)
                        return@launch
                    }
                    is ApiResult.Failure -> {
                        vm.show("小剧场开场白读取失败：${userErrorText(r.code, r.message)}")
                        return@launch
                    }
                }
            } finally {
                stageTarget = null
            }
        }
    }

    fun enterStageWithOpening(c: Character, openingId: String?, openingContent: String? = null) {
        if (stageTarget != null) return
        stageTarget = c
        stageStatus = if (openingId == null && openingContent == null) "正在生成小剧场开场白…" else "正在进入小剧场…"
        scope.launch {
            try {
                if (!createStageNow(c, openingId, openingContent)) return@launch
            } finally {
                stageTarget = null
            }
        }
    }

    Box(Modifier.fillMaxSize().background(Color.White)) {
        Column(Modifier.fillMaxSize()) {
            Box(Modifier.fillMaxWidth().height(48.dp).background(Wx.Bg), contentAlignment = Alignment.Center) {
                Text("角色", fontSize = 17.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
                TextButton(onClick = { nav.navigate(Routes.NEW_CHARACTER) }, modifier = Modifier.align(Alignment.CenterEnd).padding(end = 4.dp)) {
                    Text("＋", fontSize = 24.sp, color = Wx.Text)
                }
            }
            LazyColumn(Modifier.weight(1f).fillMaxWidth()) {
                items(vm.characters, key = { it.id }) { c ->
                    val idx = vm.characters.indexOf(c).coerceAtLeast(0) % RoleColors.size
                    Row(
                        Modifier.fillMaxWidth().combinedClickable(
                            onClick = { openChat(c) },
                            onLongClick = { if (stageTarget == null) pickerFor = c },
                        ).padding(horizontal = 12.dp, vertical = 11.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        CharacterAvatar(
                            id = c.id, name = c.name, size = 46.dp, cornerRadius = 6.dp,
                            fontSize = 18.sp, fontWeight = FontWeight.Bold,
                        )
                        Column(Modifier.weight(1f).padding(start = 11.dp)) {
                            Text(c.name, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
                            val g = vm.growthCache[c.id]
                            Text(when {
                                g == null -> "关系·…"; g.nsfwActive -> StageLabels.header(g.relationStage, g.trainingStage, true, vm.adultTrainingLabel); else -> "关系·${StageLabels.relation(g.relationStage)}"
                            }, fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 3.dp))
                            if (g?.seed?.initialAttitude?.isNotBlank() == true) Text(g.seed.initialAttitude, fontSize = 12.sp, color = Wx.Sub, maxLines = 1, modifier = Modifier.padding(top = 3.dp))
                        }
                    }
                    HorizontalDivider(color = Color(0xFFF0F0F0), thickness = 1.dp)
                }
                if (vm.characters.isEmpty()) item { Text("点 ＋ 新建角色", color = Wx.Sub, fontSize = 12.sp, modifier = Modifier.fillMaxWidth().padding(32.dp), textAlign = TextAlign.Center) }
            }
            Row(Modifier.fillMaxWidth().height(54.dp).background(Color(0xFFF7F7F7)), verticalAlignment = Alignment.CenterVertically) {
                BottomTab("◉", "对话", false, Modifier.weight(1f)) {
                    nav.navigate(Routes.CHARACTERS) { popUpTo(Routes.CHARACTERS) { inclusive = false }; launchSingleTop = true }
                }
                BottomTab("♙", "角色", true, Modifier.weight(1f)) {}
                BottomTab("☰", "设置", false, Modifier.weight(1f)) { nav.navigate(Routes.SETTINGS) { launchSingleTop = true } }
            }
        }

        stageTarget?.let { target ->
            BackHandler(enabled = true) { vm.show("正在进入「${target.name}」的小剧场，请稍候…") }
            Box(
                Modifier.fillMaxSize().background(Color(0x66000000)).clickable(onClick = {}),
                contentAlignment = Alignment.Center,
            ) {
                Surface(shape = RoundedCornerShape(12.dp), color = Color.White) {
                    Row(
                        Modifier.padding(horizontal = 18.dp, vertical = 14.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        CircularProgressIndicator(Modifier.size(18.dp), color = Wx.Green, strokeWidth = 2.dp)
                        Spacer(Modifier.width(10.dp))
                        Text("「${target.name}」$stageStatus", fontSize = 13.sp, color = Wx.Text)
                    }
                }
            }
        }
    }

    pickerFor?.let { target ->
        WxAlertDialog(
            onDismissRequest = { pickerFor = null },
            containerColor = Color.White,
            title = { Text("选择聊天方式") },
            text = {
                Column(Modifier.fillMaxWidth()) {
                    Text("「${target.name}」", fontSize = 13.sp, color = Wx.Sub, modifier = Modifier.padding(bottom = 8.dp))
                    ModeOption("普通聊天", "进入普通聊天，不会自动开小剧场") {
                        pickerFor = null
                        openChat(target)
                    }
                    Spacer(Modifier.height(8.dp))
                    ModeOption("小剧场（临时剧情）", "有没结束的小剧场就继续，没有就新建一场并生成小剧场开场白") {
                        enterStage(target)
                    }
                    Spacer(Modifier.height(8.dp))
                    ModeOption("小剧场开场白库", "管理进入小剧场时可选的几段小剧场开场白（标题 + 正文）") {
                        pickerFor = null
                        nav.navigate(Routes.openings(target.id)) { launchSingleTop = true }
                    }
                    Spacer(Modifier.height(8.dp))
                    ModeOption("示例对话", "管理示范角色说话方式的几段对话（只学语气，不当作剧情）") {
                        pickerFor = null
                        nav.navigate(Routes.examples(target.id)) { launchSingleTop = true }
                    }
                    Spacer(Modifier.height(8.dp))
                    ModeOption("更换头像", "从相册选一张图，只保存在手机上") {
                        pickerFor = null
                        avatarForId = target.id
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = { pickerFor = null }) { Text("取消", color = Wx.Sub) }
            },
        )
    }

    openingPicker?.let { (target, list) ->
        OpeningPickerDialog(
            characterName = target.name,
            openings = list,
            onDismiss = { openingPicker = null },
            onPick = { picked ->
                openingPicker = null
                enterStageWithOpening(target, picked?.id)
            },
            onCustom = { text ->
                openingPicker = null
                enterStageWithOpening(target, null, text)
            },
        )
    }

    avatarForId?.let { aid ->
        AvatarPickerDialog(
            characterId = aid,
            characterName = vm.characterName(aid),
            onDismiss = { avatarForId = null },
            onMessage = { vm.show(it) },
        )
    }
}

@Composable
private fun ModeOption(title: String, desc: String, onClick: () -> Unit) {
    Surface(
        shape = RoundedCornerShape(10.dp),
        color = Wx.ChipBg,
        modifier = Modifier.fillMaxWidth().clickable(onClick = onClick),
    ) {
        Column(Modifier.padding(horizontal = 12.dp, vertical = 10.dp)) {
            Text(title, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
            Text(desc, fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 2.dp))
        }
    }
}
