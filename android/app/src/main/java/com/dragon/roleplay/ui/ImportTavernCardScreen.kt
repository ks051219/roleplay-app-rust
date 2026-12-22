package com.dragon.roleplay.ui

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
import com.dragon.roleplay.core.RoleplayLog
import com.dragon.roleplay.data.Models
import com.dragon.roleplay.data.TavernCardFile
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
    var worldbook by remember { mutableStateOf<JSONObject?>(null) }
    var worldbookFile by remember { mutableStateOf("") }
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
                        val obj = TavernCardFile.parseCard(readFileBytes(ctx, uri), fileName)
                        fileName to obj
                    }.onFailure { RoleplayLog.log(ctx, "IMPORT", "读取角色卡失败", it) }
                }
                read.onSuccess { (fileName, obj) ->
                    val info = Models.tavernCardInfo(obj)
                    card = obj
                    cardInfo = info
                    hasCard = true
                    cardFile = fileName
                    nameInput = info.name
                    ageText = "25"
                    gender = ""
                    nsfw = false
                    worldbook = null
                    worldbookFile = ""
                    step = 2
                }.onFailure { e ->
                    vm.show(e.message ?: "角色卡解析失败")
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
                    }.onFailure { RoleplayLog.log(ctx, "IMPORT", "读取世界书失败", it) }
                }
                read.onSuccess { (fileName, obj) ->
                    val info = Models.tavernWorldbookInfo(obj)
                    if (info.entries == 0) {
                        vm.show("这份世界书没有条目")
                    } else {
                        worldbook = obj
                        worldbookFile = fileName
                    }
                }.onFailure { e ->
                    vm.show(e.message ?: "世界书解析失败")
                }
            }
        }
    }

    fun openCardPicker() {
        runCatching { cardLauncher.launch(arrayOf(CARD_PICKER_MIME)) }
            .onFailure {
                RoleplayLog.log(ctx, "IMPORT", "文件选择器启动失败", it)
                vm.show("打不开文件选择器：${it.javaClass.simpleName}")
            }
    }

    fun openWorldbookPicker() {
        runCatching { worldbookLauncher.launch(arrayOf(CARD_PICKER_MIME)) }
            .onFailure {
                RoleplayLog.log(ctx, "IMPORT", "文件选择器启动失败", it)
                vm.show("打不开文件选择器：${it.javaClass.simpleName}")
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
        if (gender.isBlank()) { vm.show("先选角色性别"); return }
        val nsfwFinal = nsfw && age >= 18
        busy = true
        scope.launch {
            when (val r = vm.api.importTavernCard(c, gender, worldbook, name, age, nsfwFinal)) {
                is ApiResult.Success -> {
                    val res = Models.tavernImportResult(r.body)
                    if (res == null || res.characterId.isBlank()) {
                        vm.show("导入返回格式不对")
                    } else {
                        vm.invalidateCharacters()
                        vm.show("已导入「${res.name}」：开场白 ${res.openings} · 示例 ${res.examples} · 世界书 ${res.worldEntries}（停用 ${res.worldEntriesDisabled}）· 卡设定 ${res.cardSetEntries}")
                        result = res
                    }
                }
                is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
            }
            busy = false
        }
    }

    Column(Modifier.fillMaxSize().background(Wx.Bg)) {
        Row(Modifier.fillMaxWidth().height(48.dp), verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = {
                if (result == null && step > 1) step -= 1 else nav.popBackStack()
            }) { Text("‹", fontSize = 30.sp, color = Wx.Text) }
            Text("导入酒馆角色卡", fontWeight = FontWeight.SemiBold, fontSize = 15.sp,
                color = Wx.Text, modifier = Modifier.weight(1f))
            Text("$step/3", color = Wx.Sub, fontSize = 13.sp, modifier = Modifier.padding(end = 14.dp))
        }
        when (step) {
            1 -> Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 14.dp)) {
                Spacer(Modifier.height(8.dp))
                Text("选择角色卡文件", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
                Text("支持酒馆角色卡 JSON，或内嵌 chara 数据的 PNG 角色卡（tEXt / iTXt）。只读取你选的文件，不需要存储权限。",
                    fontSize = 11.5.sp, color = Wx.Sub, lineHeight = 17.sp, modifier = Modifier.padding(top = 6.dp, bottom = 12.dp))
                Button(onClick = { openCardPicker() }, enabled = !busy && result == null,
                    modifier = Modifier.fillMaxWidth().height(44.dp), shape = RoundedCornerShape(8.dp),
                    colors = ButtonDefaults.buttonColors(containerColor = Wx.Green)) {
                    Text("选择 .json / .png 角色卡文件", fontSize = 14.sp)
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
                            Text(if (embedded == null) "卡内世界书：无"
                                else "卡内世界书：${embeddedInfo.entries} 条（停用 ${embeddedInfo.disabled} 条）",
                                fontSize = 12.sp, color = Wx.Text, modifier = Modifier.padding(top = 8.dp))
                        }
                    }
                    Spacer(Modifier.height(14.dp))
                    Text("世界书（可选）", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
                    Text("选了外部世界书会优先使用它；不选则用卡内 character_book，没有就只导入角色卡。人妻五局这类卡没有卡内书，需要在这里选一份世界书 .json。",
                        fontSize = 11.5.sp, color = Wx.Sub, lineHeight = 17.sp, modifier = Modifier.padding(top = 6.dp, bottom = 10.dp))
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedButton(onClick = { openWorldbookPicker() }, enabled = !busy,
                            modifier = Modifier.weight(1f), shape = RoundedCornerShape(8.dp)) {
                            Text("选择世界书 .json", fontSize = 13.sp)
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
                        Text("已选世界书：$worldbookFile · ${info.entries} 条（停用 ${info.disabled} 条）",
                            fontSize = 12.sp, color = Wx.Text, modifier = Modifier.padding(top = 10.dp))
                    }
                    if (worldbook == null && embedded != null) {
                        Text("未选外部世界书：将使用卡内世界书（${embeddedInfo.entries} 条，停用 ${embeddedInfo.disabled} 条）。",
                            fontSize = 11.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 8.dp))
                    }
                    if (worldbook == null && embedded == null) {
                        Text("未选世界书：只导入角色卡；之后可在角色页的世界书里再导入。",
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
                val book = worldbook ?: info.characterBook
                val bookInfo = remember(book) { Models.tavernWorldbookInfo(book) }
                val bookSource = when {
                    worldbook != null -> "外部文件 $worldbookFile"
                    info.characterBook != null -> "卡内 character_book"
                    else -> "无（只导入角色卡）"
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
                            Text("角色性别（必选）", fontSize = 12.sp, color = Wx.Sub,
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
                        Text("未满 18 岁：只使用非深度内容，深度内容开关会锁定关闭。",
                            fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 4.dp))
                    }
                    Card(colors = CardDefaults.cardColors(containerColor = Color.White),
                        shape = RoundedCornerShape(10.dp), modifier = Modifier.fillMaxWidth().padding(top = 12.dp)) {
                        Column(Modifier.padding(12.dp)) {
                            Text("将导入", fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
                            Text("角色性别：${gender.ifBlank { "未选择" }}",
                                fontSize = 12.sp, color = Wx.Text, modifier = Modifier.padding(top = 6.dp))
                            Text("开场白：$openingCount 条（first_mes + alternate_greetings）",
                                fontSize = 12.sp, color = Wx.Text, modifier = Modifier.padding(top = 6.dp))
                            Text("示例对话：$exampleCount 条（mes_example 按 <START> 分段）",
                                fontSize = 12.sp, color = Wx.Text, modifier = Modifier.padding(top = 4.dp))
                            Text("世界书：${bookInfo.entries} 条，其中停用 ${bookInfo.disabled} 条（来源：$bookSource）",
                                fontSize = 12.sp, color = Wx.Text, modifier = Modifier.padding(top = 4.dp))
                            Text("角色卡设定：卡里放不下的描述续文、场景、历史后置指令、作者备注等会拆成 $cardSetCount 条绿灯条目（每条 ≤800 字，关键词为角色名，不常驻蓝灯）。",
                                fontSize = 12.sp, color = Wx.Text, lineHeight = 17.sp, modifier = Modifier.padding(top = 4.dp))
                            Text("描述前 600 字作为身份，personality 作为说话风格，标签前 5 个作为初始性格；其余种子字段留空。",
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
                Text("角色「${res.name}」已创建。\n\n开场白 ${res.openings} 条 · 示例 ${res.examples} 条\n世界书 ${res.worldEntries} 条（停用 ${res.worldEntriesDisabled} 条）\n卡设定拆成 ${res.cardSetEntries} 条绿灯条目",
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
