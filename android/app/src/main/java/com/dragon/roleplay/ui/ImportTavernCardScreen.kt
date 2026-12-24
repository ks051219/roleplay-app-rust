package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavHostController
import com.dragon.roleplay.core.ApiResult
import com.dragon.roleplay.core.AvatarStore
import com.dragon.roleplay.core.RoleplayLog
import com.dragon.roleplay.data.Models
import com.dragon.roleplay.data.TavernCardFile
import com.dragon.roleplay.data.TavernImportPolicy
import com.dragon.roleplay.data.TavernImportResult
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

private const val MAX_CARD_FILE_BYTES = 20 * 1024 * 1024
private const val CARD_PICKER_MIME = "*/*"

/** 导入角色性别固定三选一，与后端合法值一致。 */
private val IMPORT_GENDER_OPTIONS = listOf("女", "男", "其他")

/**
 * 导入酒馆角色卡（.json / .png）+ 可选世界书。
 * 步骤：1 选角色卡 → 2 选世界书（卡内书或外部 .json，可选）→ 3 预览确认。
 */
@Composable
fun ImportTavernCardScreen(vm: AppViewModel, nav: NavHostController) {
    var step by remember { mutableStateOf(1) }
    var card by remember { mutableStateOf<JSONObject?>(null) }
    var cardInfo by remember { mutableStateOf(Models.tavernCardInfo(JSONObject())) }
    var hasCard by remember { mutableStateOf(false) }
    var cardFile by remember { mutableStateOf("") }
    var cardUri by remember { mutableStateOf<Uri?>(null) }
    var cardIsPng by remember { mutableStateOf(false) }
    var useCardAvatar by remember { mutableStateOf(true) }
    var worldbook by remember { mutableStateOf<JSONObject?>(null) }
    var worldbookFile by remember { mutableStateOf("") }
    var worldMode by remember { mutableStateOf(TavernImportPolicy.MODE_CARD) }
    var avatarWarning by remember { mutableStateOf("") }
    var nameInput by remember { mutableStateOf("") }
    var ageText by remember { mutableStateOf("25") }
    var gender by remember { mutableStateOf("") }
    var nsfw by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var result by remember { mutableStateOf<TavernImportResult?>(null) }
    val scope = rememberCoroutineScope()
    val ctx = LocalContext.current

    val cardLauncher = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) {
            scope.launch {
                val read = withContext(Dispatchers.IO) {
                    runCatching {
                        val fileName = queryDisplayName(ctx, uri)
                        val bytes = readFileBytes(ctx, uri)
                        val obj = TavernCardFile.parseCard(bytes, fileName)
                        Triple(fileName, obj, TavernCardFile.isPng(bytes))
                    }.onFailure { RoleplayLog.log(ctx, "IMPORT", "读取角色卡失败", it) }
                }
                read.onSuccess { (fileName, obj, isPng) ->
                    val info = Models.tavernCardInfo(obj)
                    card = obj
                    cardInfo = info
                    hasCard = true
                    cardFile = fileName
                    cardUri = uri
                    cardIsPng = isPng
                    useCardAvatar = true
                    avatarWarning = ""
                    nameInput = info.name
                    ageText = "25"
                    gender = ""
                    nsfw = false
                    worldbook = null
                    worldbookFile = ""
                    worldMode = TavernImportPolicy.MODE_CARD
                    step = 2
                }.onFailure { e ->
                    vm.show("角色卡内容看不懂，请换一份文件")
                }
            }
        }
    }

    val worldbookLauncher = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) {
            scope.launch {
                val read = withContext(Dispatchers.IO) {
                    runCatching {
                        val fileName = queryDisplayName(ctx, uri)
                        val obj = TavernCardFile.parseWorldbook(readFileBytes(ctx, uri))
                        fileName to obj
                    }.onFailure { RoleplayLog.log(ctx, "IMPORT", "背景设定读取失败", it) }
                }
                read.onSuccess { (fileName, obj) ->
                    val info = Models.tavernWorldbookInfo(obj)
                    if (info.entries == 0) {
                        vm.show("这份背景设定里没有可用的内容")
                    } else {
                        worldbook = obj
                        worldbookFile = fileName
                    }
                }.onFailure { e ->
                    vm.show("背景设定内容看不懂，请换一份文件")
                }
            }
        }
    }

    fun openCardPicker() {
        runCatching { cardLauncher.launch(arrayOf(CARD_PICKER_MIME)) }
            .onFailure {
                RoleplayLog.log(ctx, "IMPORT", "打不开文件选择窗口，请再试一次", it)
                vm.show("打不开文件选择窗口，请再试一次")
            }
    }

    fun openWorldbookPicker() {
        runCatching { worldbookLauncher.launch(arrayOf(CARD_PICKER_MIME)) }
            .onFailure {
                RoleplayLog.log(ctx, "IMPORT", "打不开文件选择窗口，请再试一次", it)
                vm.show("打不开文件选择窗口，请再试一次")
            }
    }

    fun doImport() {
        val c = card ?: return
        if (busy) return
        val name = nameInput.trim()
        val age = ageText.toIntOrNull()
        if (name.isEmpty()) { vm.show("先填角色名"); return }
        if (name.codePointCount(0, name.length) > 40) { vm.show("角色名最多 40 个字"); return }
        if (age == null || age !in 1..130) { vm.show("年龄填 1–130"); return }
        if (gender.isBlank()) { vm.show("先选她的性别"); return }
        val nsfwFinal = nsfw && age >= 18
        busy = true
        scope.launch {
            val effectiveMode = TavernImportPolicy.effectiveWorldMode(worldMode, worldbook != null)
            when (val r = vm.api.importTavernCard(c, gender, worldbook, name, age, nsfwFinal, worldMode = effectiveMode)) {
                is ApiResult.Success -> {
                    val res = Models.tavernImportResult(r.body)
                    if (res == null || res.characterId.isBlank()) {
                        vm.show("导入返回格式不对")
                    } else {
                        avatarWarning = ""
                        if (useCardAvatar && cardIsPng && cardUri != null) {
                            val avatarResult = AvatarStore.save(ctx, res.characterId, cardUri!!, maxInputBytes = MAX_CARD_FILE_BYTES.toLong())
                            if (avatarResult != AvatarStore.SaveResult.SUCCESS) {
                                avatarWarning = when (avatarResult) {
                                    AvatarStore.SaveResult.TOO_LARGE -> "卡面图片太大，头像没有保存（角色已导入）"
                                    AvatarStore.SaveResult.DECODE_FAILED -> "卡面图片读不出来，头像没有保存（角色已导入）"
                                    AvatarStore.SaveResult.WRITE_FAILED -> "头像保存失败，可稍后在角色页重设（角色已导入）"
                                    AvatarStore.SaveResult.SUCCESS -> ""
                                }
                            }
                        }
                        vm.invalidateCharacters()
                        val baseMsg = "已导入「${res.name}」：小剧场开场白 ${res.openings} 条、示例对话 ${res.examples} 条、背景设定 ${res.worldEntries} 条（其中停用 ${res.worldEntriesDisabled} 条）、角色卡补充内容 ${res.cardSetEntries} 条"
                        vm.show(if (avatarWarning.isBlank()) baseMsg else "$baseMsg；$avatarWarning")
                        result = res
                    }
                }
                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
            }
            busy = false
        }
    }

    Column(Modifier.fillMaxSize().background(Wx.Bg)) {
        Row(Modifier.fillMaxWidth().height(48.dp), verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = {
                if (result == null && step > 1) step -= 1 else nav.popBackStack()
            }) { Text("‹", fontSize = 30.sp, color = Wx.Text) }
            Text("导入角色卡（酒馆格式）", fontWeight = FontWeight.SemiBold, fontSize = 15.sp,
                color = Wx.Text, modifier = Modifier.weight(1f))
            Text("$step/3", color = Wx.Sub, fontSize = 13.sp, modifier = Modifier.padding(end = 14.dp))
        }
        when (step) {
            1 -> Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 14.dp)) {
                Spacer(Modifier.height(8.dp))
                Text("选择角色卡文件", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
                Text("支持酒馆角色卡的 .json 文件，或带角色信息的 .png 图片。只会读取你选的文件，不需要额外权限。",
                    fontSize = 11.5.sp, color = Wx.Sub, lineHeight = 17.sp, modifier = Modifier.padding(top = 6.dp, bottom = 12.dp))
                Button(onClick = { openCardPicker() }, enabled = !busy && result == null,
                    modifier = Modifier.fillMaxWidth().height(44.dp), shape = RoundedCornerShape(8.dp),
                    colors = ButtonDefaults.buttonColors(containerColor = Wx.Green)) {
                    Text("选择 .json 或 .png 角色卡", fontSize = 14.sp)
                }
                if (hasCard && cardFile.isNotBlank()) {
                    Text("已读取：$cardFile", fontSize = 11.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 10.dp))
                }
            }

            2 -> Column(Modifier.weight(1f)) {
                val embedded = cardInfo.characterBook
                val embeddedInfo = Models.tavernWorldbookInfo(embedded)
                Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 14.dp)) {
                    Spacer(Modifier.height(8.dp))
                    Card(colors = CardDefaults.cardColors(containerColor = Color.White),
                        shape = RoundedCornerShape(10.dp), modifier = Modifier.fillMaxWidth()) {
                        Column(Modifier.padding(12.dp)) {
                            Text("角色名：${cardInfo.name.ifBlank { "（卡里没有名字，下一步可填）" }}",
                                fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
                            Text("文件：$cardFile", fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 4.dp))
                            if (cardInfo.creator.isNotBlank() || cardInfo.characterVersion.isNotBlank()) {
                                Text("作者：${cardInfo.creator.ifBlank { "未填写" }} · 版本：${cardInfo.characterVersion.ifBlank { "未填写" }}",
                                    fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 4.dp))
                            }
                            if (cardInfo.tags.isNotEmpty()) {
                                Text("标签：${cardInfo.tags.joinToString("、")}",
                                    fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 4.dp))
                            }
                            Text(if (embedded == null) "角色卡自带的背景设定：无"
                                else "角色卡自带的背景设定：${embeddedInfo.entries} 条（其中停用 ${embeddedInfo.disabled} 条）",
                                fontSize = 12.sp, color = Wx.Text, modifier = Modifier.padding(top = 8.dp))
                        }
                    }
                    Spacer(Modifier.height(14.dp))
                    Text("背景设定（可选）", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
                    Text("先选怎么使用背景设定：只用角色卡自带的、只用你另选的文件，或者两边都保留。外部文件没有选时，按只用卡内处理。",
                        fontSize = 11.5.sp, color = Wx.Sub, lineHeight = 17.sp, modifier = Modifier.padding(top = 6.dp, bottom = 8.dp))
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        TavernImportPolicy.modes.forEach { (key, label) ->
                            val selected = worldMode == key
                            OutlinedButton(
                                onClick = { worldMode = key }, enabled = !busy,
                                modifier = Modifier.weight(1f), shape = RoundedCornerShape(8.dp),
                                contentPadding = PaddingValues(horizontal = 4.dp, vertical = 8.dp),
                                colors = ButtonDefaults.outlinedButtonColors(
                                    containerColor = if (selected) Wx.GreenSoft else Color.White,
                                ),
                            ) { Text(label, fontSize = 12.sp, color = if (selected) Wx.Green else Wx.Text) }
                        }
                    }
                    if (worldbook == null && worldMode != TavernImportPolicy.MODE_CARD) {
                        Text("还没选外部背景设定：导入时会按「只用卡内」处理。",
                            fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 6.dp))
                    }
                    Spacer(Modifier.height(4.dp))
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedButton(onClick = { openWorldbookPicker() }, enabled = !busy,
                            modifier = Modifier.weight(1f), shape = RoundedCornerShape(8.dp)) {
                            Text("选择背景设定文件（.json）", fontSize = 13.sp)
                        }
                        if (worldbook != null) {
                            OutlinedButton(onClick = { worldbook = null; worldbookFile = "" }, enabled = !busy,
                                shape = RoundedCornerShape(8.dp)) {
                                Text("清除", fontSize = 13.sp, color = Wx.Danger)
                            }
                        }
                    }
                    worldbook?.let { wb ->
                        val info = Models.tavernWorldbookInfo(wb)
                        Text("已选背景设定：$worldbookFile · ${info.entries} 条（停用 ${info.disabled} 条）",
                            fontSize = 12.sp, color = Wx.Text, modifier = Modifier.padding(top = 10.dp))
                    }
                    if (worldbook == null && embedded != null) {
                        Text("没有另选背景设定：会使用角色卡自带的（${embeddedInfo.entries} 条，其中停用 ${embeddedInfo.disabled} 条）。",
                            fontSize = 11.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 8.dp))
                    }
                    if (worldbook == null && embedded == null) {
                        Text("没有选背景设定：只导入角色卡；之后可以在角色页的背景设定里再导入。",
                            fontSize = 11.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 8.dp))
                    }
                    if (worldbook != null && embedded == null && worldMode == TavernImportPolicy.MODE_MERGE) {
                        Text("角色卡没有自带背景设定，合并时只导入外部文件。",
                            fontSize = 11.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 8.dp))
                    }
                }
                Row(Modifier.fillMaxWidth().padding(14.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    OutlinedButton(onClick = { step = 1 }, enabled = !busy,
                        modifier = Modifier.weight(0.35f).height(44.dp), shape = RoundedCornerShape(8.dp)) {
                        Text("上一步", color = Wx.Text)
                    }
                    Button(onClick = { step = 3 }, enabled = !busy,
                        modifier = Modifier.weight(0.65f).height(44.dp), shape = RoundedCornerShape(8.dp),
                        colors = ButtonDefaults.buttonColors(containerColor = Wx.Green)) {
                        Text("下一步", fontSize = 15.sp)
                    }
                }
            }

            else -> Column(Modifier.weight(1f)) {
                val info = cardInfo
                val openingCount = remember(info) { Models.tavernCardOpeningCount(info) }
                val exampleCount = remember(info) { Models.tavernCardExampleCount(info) }
                val embeddedInfo = remember(info.characterBook) { Models.tavernWorldbookInfo(info.characterBook) }
                val externalInfo = remember(worldbook) { Models.tavernWorldbookInfo(worldbook) }
                val hasExternal = worldbook != null
                val effectiveMode = TavernImportPolicy.effectiveWorldMode(worldMode, hasExternal)
                val bookStub = TavernImportPolicy.worldbookSummary(
                    worldMode, embeddedInfo.entries, embeddedInfo.disabled,
                    externalInfo.entries, externalInfo.disabled, hasExternal,
                )
                val bookInfo = remember(bookStub) { Models.TavernWorldbookInfo(bookStub.entries, bookStub.disabled) }
                val bookSource = when (effectiveMode) {
                    TavernImportPolicy.MODE_EXTERNAL -> "外部文件 $worldbookFile"
                    TavernImportPolicy.MODE_MERGE -> "卡内 + 外部文件 $worldbookFile"
                    else -> if (info.characterBook != null) "角色卡自带的背景设定" else "无（只导入角色卡）"
                }
                val cardSetCount = remember(card) { card?.let { Models.tavernCardSetCount(it) } ?: 0 }
                val age = ageText.toIntOrNull()
                val under18 = age != null && age < 18
                LaunchedEffect(under18) { if (under18) nsfw = false }

                Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 14.dp)) {
                    Spacer(Modifier.height(6.dp))
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Column(Modifier.weight(2f)) {
                            WxField("角色名（可改，1–40 字）", nameInput, { s ->
                                nameInput = s
                            }, placeholder = "角色名", singleLine = true, fitLabel = false)
                        }
                        Column(Modifier.weight(1f)) {
                            WxField("年龄（1–130，默认 25）", ageText, { s ->
                                ageText = s.filter { it.isDigit() }.take(3)
                            }, placeholder = "25", singleLine = true, fitLabel = false,
                                keyboard = KeyboardOptions(keyboardType = KeyboardType.Number))
                        }
                    }
                    Row(Modifier.fillMaxWidth().padding(top = 2.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Column(Modifier.weight(1f)) {
                            Text("她的性别（必选）", fontSize = 12.sp, color = Wx.Sub,
                                modifier = Modifier.padding(start = 2.dp, bottom = 2.dp))
                            ImportGenderDropdown(gender, { gender = it }, enabled = !busy && result == null)
                        }
                        Column(Modifier.weight(1f)) {
                            Spacer(Modifier.height(20.dp))
                            Row(Modifier.fillMaxWidth().height(44.dp)
                                .background(Color.White, RoundedCornerShape(8.dp))
                                .padding(horizontal = 11.dp),
                                verticalAlignment = Alignment.CenterVertically) {
                                Text("开启深度内容", fontSize = 13.sp, color = Wx.Text, modifier = Modifier.weight(1f))
                                Switch(checked = nsfw && !under18, enabled = !under18 && !busy,
                                    onCheckedChange = { nsfw = it })
                            }
                            Text(if (under18) "未满 18 岁不能开启" else "默认关闭；由你自己决定是否开启",
                                fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(start = 2.dp, top = 4.dp))
                        }
                    }
                    if (under18) {
                        Text("未满 18 岁：只使用普通内容，深度内容开关会锁住、不能打开。",
                            fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 4.dp))
                    }
                    if (TavernImportPolicy.showCardAvatarOption(cardIsPng)) {
                        Row(Modifier.fillMaxWidth().padding(top = 8.dp)
                            .background(Color.White, RoundedCornerShape(8.dp))
                            .clickable(enabled = !busy) { useCardAvatar = !useCardAvatar }
                            .padding(horizontal = 8.dp, vertical = 4.dp),
                            verticalAlignment = Alignment.CenterVertically) {
                            Checkbox(checked = useCardAvatar, enabled = !busy,
                                onCheckedChange = { useCardAvatar = it })
                            Column(Modifier.weight(1f)) {
                                Text("用卡面 PNG 作头像", fontSize = 13.sp, color = Wx.Text)
                                Text("只保存在手机 App 里，不上传服务器；可随时更换。", fontSize = 10.5.sp, color = Wx.Sub)
                            }
                        }
                    }
                    Card(colors = CardDefaults.cardColors(containerColor = Color.White),
                        shape = RoundedCornerShape(10.dp), modifier = Modifier.fillMaxWidth().padding(top = 12.dp)) {
                        Column(Modifier.padding(12.dp)) {
                            Text("将导入", fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
                            Text("她的性别：${gender.ifBlank { "未选择" }}",
                                fontSize = 12.sp, color = Wx.Text, modifier = Modifier.padding(top = 6.dp))
                            Text("小剧场开场白：$openingCount 条",
                                fontSize = 12.sp, color = Wx.Text, modifier = Modifier.padding(top = 6.dp))
                            Text("示例对话：$exampleCount 条",
                                fontSize = 12.sp, color = Wx.Text, modifier = Modifier.padding(top = 4.dp))
                            Text("背景设定：${bookInfo.entries} 条，其中停用 ${bookInfo.disabled} 条（来源：$bookSource）",
                                fontSize = 12.sp, color = Wx.Text, modifier = Modifier.padding(top = 4.dp))
                            Text("角色卡的补充内容：卡里放不下的续写描述、场景会拆成 $cardSetCount 条“提到关键词才出现”的设定（每条最多 800 字，关键词是角色名，不会一直显示）。",
                                fontSize = 12.sp, color = Wx.Text, lineHeight = 17.sp, modifier = Modifier.padding(top = 4.dp))
                            if (info.systemPrompt.isNotBlank() || info.depthPrompt.isNotBlank()) {
                                Text(buildString {
                                    if (info.systemPrompt.isNotBlank()) append("系统提示会作为常驻规则（受背景设定预算约束）。")
                                    if (info.depthPrompt.isNotBlank()) append("深度提示按第 ${info.depthPromptDepth} 层、${info.depthPromptRole} 角色插入。")
                                }, fontSize = 12.sp, color = Wx.Text, lineHeight = 17.sp, modifier = Modifier.padding(top = 4.dp))
                            }
                            Text("角色描述的前 600 字会作为身份，“性格”会作为人物描述；说话方式留空，由示例对话和模型自然表现。标签全部保存并展示，前 5 个短标签仍作为初始性格。作者备注只作资料展示，不进对话。",
                                fontSize = 10.5.sp, color = Wx.Sub, lineHeight = 15.sp, modifier = Modifier.padding(top = 6.dp))
                        }
                    }
                    Spacer(Modifier.height(8.dp))
                }
                Row(Modifier.fillMaxWidth().padding(14.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    OutlinedButton(onClick = { step = 2 }, enabled = !busy && result == null,
                        modifier = Modifier.weight(0.35f).height(44.dp), shape = RoundedCornerShape(8.dp)) {
                        Text("上一步", color = Wx.Text)
                    }
                    Button(onClick = { doImport() }, enabled = !busy && result == null && card != null,
                        modifier = Modifier.weight(0.65f).height(44.dp), shape = RoundedCornerShape(8.dp),
                        colors = ButtonDefaults.buttonColors(containerColor = Wx.Green)) {
                        Text(if (busy) "导入中……" else "确认导入", fontSize = 15.sp)
                    }
                }
            }
        }
    }

    result?.let { res ->
        WxAlertDialog(
            onDismissRequest = { result = null; nav.popBackStack() },
            containerColor = Color.White,
            title = { Text("导入完成") },
            text = {
                Text("角色「${res.name}」已创建。\n\n小剧场开场白 ${res.openings} 条 · 示例对话 ${res.examples} 条\n背景设定 ${res.worldEntries} 条（停用 ${res.worldEntriesDisabled} 条）\n角色卡补充内容 ${res.cardSetEntries} 条设定" +
                    if (avatarWarning.isBlank()) "" else "\n\n$avatarWarning",
                    fontSize = 13.sp, color = Wx.Sub, lineHeight = 20.sp)
            },
            confirmButton = {
                TextButton(onClick = {
                    val cid = res.characterId
                    result = null
                    vm.invalidateCharacters()
                    vm.selectCharacter(cid)
                    nav.navigate(Routes.chat(cid)) {
                        popUpTo(Routes.CHARACTERS) { inclusive = false }
                        launchSingleTop = true
                    }
                }) { Text("进入角色", color = Wx.Green) }
            },
            dismissButton = {
                TextButton(onClick = {
                    result = null
                    vm.invalidateCharacters()
                    nav.popBackStack()
                }) { Text("返回列表", color = Wx.Sub) }
            },
        )
    }
}

private fun queryDisplayName(ctx: Context, uri: Uri): String {
    var name: String? = null
    runCatching {
        ctx.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
            if (c.moveToFirst()) {
                val idx = c.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                if (idx >= 0) name = c.getString(idx)
            }
        }
    }
    return (name ?: uri.lastPathSegment ?: "文件").substringAfterLast('/')
}

private fun readFileBytes(ctx: Context, uri: Uri): ByteArray {
    val bytes = ctx.contentResolver.openInputStream(uri)?.use { it.readBytes() }
        ?: throw IllegalArgumentException("读取文件失败")
    if (bytes.size > MAX_CARD_FILE_BYTES) throw IllegalArgumentException("文件太大（超过 20MB）")
    return bytes
}

@Composable
private fun ImportGenderDropdown(value: String, onChange: (String) -> Unit, enabled: Boolean) {
    var open by remember { mutableStateOf(false) }
    Box(Modifier.fillMaxWidth()) {
        Row(
            Modifier.fillMaxWidth().height(44.dp)
                .background(if (enabled) Color.White else Color(0xFFF2F2F2), RoundedCornerShape(8.dp))
                .clickable(enabled = enabled) { open = true }
                .padding(horizontal = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = value.ifBlank { "请选择" },
                fontSize = 14.sp,
                color = if (value.isBlank()) Wx.Sub else Wx.Text,
                maxLines = 1,
                modifier = Modifier.weight(1f),
            )
            Text("∨", fontSize = 13.sp, color = Wx.Sub)
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            IMPORT_GENDER_OPTIONS.forEach { g ->
                DropdownMenuItem(
                    text = { Text(g, fontSize = 14.sp, color = if (g == value) Wx.Green else Wx.Text) },
                    onClick = { onChange(g); open = false },
                )
            }
        }
    }
}
