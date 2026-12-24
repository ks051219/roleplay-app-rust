package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.navigation.NavHostController
import com.dragon.roleplay.core.ApiClient
import com.dragon.roleplay.core.ApiResult
import com.dragon.roleplay.data.MAX_PROVIDER_FALLBACKS
import com.dragon.roleplay.data.Models
import com.dragon.roleplay.data.ProviderChannel
import com.dragon.roleplay.data.ProviderProfile
import com.dragon.roleplay.data.normalizeFallbackProfiles
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject

private data class KeyTarget(val kind: String, val name: String, val env: String, val configured: Boolean)
private data class ModelPickerState(val kind: String, val name: String, val models: List<String>)

private fun channelLabel(c: String) = if (c == "main") "聊天用的 AI" else "后台整理用的 AI"

/** 试聊结果：成功/失败都只显示中文，不暴露 chat:true、http_401、connect_error 等内部标签。 */
private fun providerTestFailureText(errorCode: String, statusCode: Int): String {
    val code = errorCode.trim().lowercase()
    val status = code.removePrefix("http_").toIntOrNull() ?: statusCode
    return when {
        code == "connect_error" || code == "network_error" ->
            "连不上 AI 服务，请检查服务地址和网络后再试。"
        code == "model_not_configured" ->
            "还没填写模型名称：请到「设置 → AI 服务设置」检查模型名称后再试。"
        code == "bad_response" || code == "upstream_bad_response" || code.isEmpty() ->
            "AI 没有返回可用内容，请检查模型名称和服务地址后重试。"
        code.startsWith("http_") -> when (status) {
            401 -> "AI 服务拒绝了请求：API Key 不对或已失效，请检查后重试。"
            403 -> "AI 服务拒绝了请求：没有权限使用这个模型或服务，请检查后重试。"
            429 -> "AI 服务拒绝了请求：额度不足或被限流，请稍后再试或检查额度。"
            404 -> "AI 服务没有找到这个模型或接口，请检查模型名称和服务地址后重试。"
            in 400..499 -> "AI 服务拒绝了请求：可能是模型名称或设置不对，请检查后重试。"
            in 500..599 -> "AI 服务暂时出了问题，请稍后再试或换一个模型。"
            else -> "AI 服务没有返回可用内容，请检查设置后再试。"
        }
        else -> userErrorText(code, null).takeUnless { it == "请求没有成功，请稍后再试。" }
            ?: "AI 服务没有返回可用内容，请检查设置后再试。"
    }
}

private fun providerTestMessage(body: String): String {
    val o = runCatching { JSONObject(body) }.getOrNull()
        ?: return "聊天测试失败：没有返回可用内容，请检查设置后再试。"
    if (o.optBoolean("ok", false)) return "聊天测试成功，可以正常使用。"
    val rawCode = o.optString("error_code")
    val code = if (rawCode == "null") "" else rawCode.trim()
    val status = o.optInt("status_code", 0)
    return "聊天测试失败：${providerTestFailureText(code, status)}"
}

/** 备用站候选：除当前档案外的其它已存在档案；已选但当前列表缺失的名称也保留，便于取消引用。 */
internal fun fallbackCandidatesFor(allNames: List<String>, selfName: String?, selected: List<String>): List<String> {
    val out = LinkedHashSet<String>()
    (allNames + selected).forEach { raw ->
        val n = raw.trim()
        if (n.isNotEmpty() && n != selfName) out.add(n)
    }
    return out.toList()
}

/** 点选切换备用站：已选则取消并保持其余顺序，未选且未满则追加到末尾；满 3 个时原样返回。 */
internal fun toggleFallbackProfile(
    selected: List<String>, name: String, limit: Int = MAX_PROVIDER_FALLBACKS,
): List<String> {
    val n = name.trim()
    if (n.isEmpty()) return selected
    return when {
        selected.contains(n) -> selected.filterNot { it == n }
        selected.size >= limit -> selected
        else -> selected + n
    }
}

/** 备用站展示文案：空显示「无备用站」，否则按选择顺序显示「备用：A → B」。 */
internal fun fallbackSummaryText(fallbacks: List<String>): String =
    if (fallbacks.isEmpty()) "无备用 AI 服务" else "备用 AI 服务：${fallbacks.joinToString(" → ")}"

/** 中转站档案与双通道配置：应用内可添加/更换 key 与选择模型；key 只发给服务器保存，不回显。 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ProviderScreen(vm: AppViewModel, nav: NavHostController) {
    val channels = remember { mutableStateListOf<ProviderChannel>() }
    val profiles = remember { mutableStateListOf<ProviderProfile>() }
    var active by remember { mutableStateOf<Map<String, String>>(emptyMap()) }
    var loading by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    var editingChannel by remember { mutableStateOf<ProviderChannel?>(null) }
    var editingProfile by remember { mutableStateOf<ProviderProfile?>(null) }
    var creating by remember { mutableStateOf(false) }
    var keyTarget by remember { mutableStateOf<KeyTarget?>(null) }
    var picker by remember { mutableStateOf<ModelPickerState?>(null) }
    var deleting by remember { mutableStateOf<ProviderProfile?>(null) }

    suspend fun reload() {
        loading = true
        when (val r = vm.api.providers()) {
            is ApiResult.Success -> {
                channels.clear(); channels.addAll(Models.providers(r.body))
                profiles.clear(); profiles.addAll(Models.profiles(r.body))
                active = Models.activeProfiles(r.body)
            }
            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
        }
        loading = false
    }
    LaunchedEffect(Unit) { reload() }

    fun openModels(kind: String, name: String) {
        scope.launch {
            val r = if (kind == "channel") vm.api.providerModels(name) else vm.api.providerProfileModels(name)
            when (r) {
                is ApiResult.Success -> {
                    val ms = Models.models(r.body)
                    if (ms.isEmpty()) vm.show("没读到模型列表，可以在编辑里手动填写模型名称")
                    else picker = ModelPickerState(kind, name, ms)
                }
                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
            }
        }
    }

    fun selectModel(kind: String, name: String, model: String) {
        scope.launch {
            val body = ApiClient.jsonBody("default_model" to model)
            val r = if (kind == "channel") vm.api.patchProvider(name, body)
                    else vm.api.updateProviderProfile(name, body)
            when (r) {
                is ApiResult.Success -> { vm.show("已切换到 $model"); picker = null; reload() }
                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
            }
        }
    }

    PageScaffold("AI 服务设置", vm, nav) { padding ->
        Column(padding.fillMaxSize().background(Wx.Bg).padding(horizontal = 12.dp)) {
            Text("你填的 API Key 会交给服务器保存，手机上不回显、也不保存；留空就使用服务器原来的配置。",
                fontSize = 11.sp, color = Wx.Sub, lineHeight = 16.sp, modifier = Modifier.padding(top = 8.dp))
            Row(Modifier.padding(vertical = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically) {
                OutlinedButton(onClick = { scope.launch { reload() } }, shape = RoundedCornerShape(8.dp),
                    contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp)) {
                    Text(if (loading) "刷新中…" else "刷新", fontSize = 12.sp, color = Wx.Text)
                }
                Button(onClick = { creating = true }, shape = RoundedCornerShape(8.dp),
                    colors = ButtonDefaults.buttonColors(containerColor = Wx.Green),
                    contentPadding = PaddingValues(horizontal = 14.dp, vertical = 6.dp)) {
                    Text("＋ 新建 AI 服务", fontSize = 13.sp)
                }
            }
            LazyColumn(Modifier.weight(1f).fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp),
                contentPadding = PaddingValues(bottom = 16.dp)) {
                item { ProvSection("当前设置") }
                items(channels, key = { it.channel }) { c ->
                    Column(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(14.dp)).padding(12.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text(channelLabel(c.channel), fontSize = 14.sp,
                                fontWeight = FontWeight.SemiBold, color = Wx.Text, modifier = Modifier.weight(1f))
                            if (c.apiKeyConfigured) ProvTag("已填 API Key", Wx.GreenSoft, Wx.GreenDark)
                            else ProvTag("还没填 API Key", Color(0xFFFFECEC), Wx.Danger)
                        }
                        Text("使用配置：${c.profile ?: "未绑定"}", fontSize = 11.5.sp, color = Wx.Sub,
                            modifier = Modifier.padding(top = 3.dp))
                        val boundFallback = profiles.firstOrNull { it.name == c.profile }?.fallbackProfiles
                            ?: c.fallbackProfiles
                        Text(fallbackSummaryText(boundFallback), fontSize = 11.sp, color = Wx.Sub,
                            modifier = Modifier.padding(top = 2.dp))
                        Text("当前模型：${c.defaultModel}", fontSize = 13.sp, color = Wx.Text,
                            fontWeight = FontWeight.Medium, modifier = Modifier.padding(top = 5.dp))
                        Text("${c.type} · ${c.baseUrl}", fontSize = 11.sp, color = Wx.Sub,
                            maxLines = 1, modifier = Modifier.padding(top = 2.dp))
                        Text("保存名称：${c.apiKeyEnv}", fontSize = 11.sp, color = Wx.Sub)
                        Row(Modifier.padding(top = 8.dp).horizontalScroll(rememberScrollState()),
                            horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            SmallAction("换模型") { openModels("channel", c.channel) }
                            SmallAction(if (c.apiKeyConfigured) "改 API Key" else "填 API Key") {
                                keyTarget = KeyTarget("channel", c.channel, c.apiKeyEnv, c.apiKeyConfigured)
                            }
                            SmallAction("编辑") { editingChannel = c }
                            SmallAction("试聊一句") {
                                scope.launch {
                                    when (val r = vm.api.testProvider(c.channel, "chat")) {
                                        is ApiResult.Success -> vm.show(providerTestMessage(r.body))
                                        is ApiResult.Failure -> vm.show("聊天测试失败：${userErrorText(r.code, r.message)}")
                                    }
                                }
                            }
                        }
                    }
                }
                item { ProvSection("AI 服务（${profiles.size}）") }
                if (profiles.isEmpty()) {
                    item {
                        Text("还没有 AI 服务。点「新建 AI 服务」，填入地址、模型和 API Key。",
                            fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(vertical = 10.dp))
                    }
                }
                items(profiles, key = { it.name }) { p ->
                    Column(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(14.dp)).padding(12.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text(p.name, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text,
                                modifier = Modifier.weight(1f))
                            if (active["main"] == p.name) ProvTag("聊天用的 AI", Wx.GreenSoft, Wx.GreenDark)
                            if (active["extractor"] == p.name) ProvTag("后台整理用的 AI", Wx.GreenSoft, Wx.GreenDark)
                        }
                        Row(Modifier.padding(top = 5.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text("模型名称：${p.defaultModel}", fontSize = 13.sp, color = Wx.Text,
                                fontWeight = FontWeight.Medium, modifier = Modifier.weight(1f))
                            if (p.apiKeyConfigured) ProvTag("已填 API Key", Wx.GreenSoft, Wx.GreenDark)
                            else ProvTag("还没填 API Key", Color(0xFFFFECEC), Wx.Danger)
                        }
                        Text("${p.type} · ${p.baseUrl}", fontSize = 11.sp, color = Wx.Sub, maxLines = 1)
                        Text("保存名称：${p.apiKeyEnv} · 等待上限 ${p.timeoutS} 秒", fontSize = 11.sp, color = Wx.Sub)
                        Text(fallbackSummaryText(p.fallbackProfiles), fontSize = 11.sp, color = Wx.Sub,
                            modifier = Modifier.padding(top = 2.dp))
                        Row(Modifier.padding(top = 8.dp).horizontalScroll(rememberScrollState()),
                            horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            SmallAction("设为聊天用", accent = true) {
                                scope.launch {
                                    when (val r = vm.api.selectProviderProfile("main", p.name)) {
                                        is ApiResult.Success -> { vm.show("已把 ${p.name} 设为聊天用的 AI"); reload() }
                                        is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                                    }
                                }
                            }
                            SmallAction("设为后台整理用", accent = true) {
                                scope.launch {
                                    when (val r = vm.api.selectProviderProfile("extractor", p.name)) {
                                        is ApiResult.Success -> { vm.show("已把 ${p.name} 设为后台整理用的 AI"); reload() }
                                        is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                                    }
                                }
                            }
                            SmallAction("换模型") { openModels("profile", p.name) }
                            SmallAction(if (p.apiKeyConfigured) "改 API Key" else "填 API Key") {
                                keyTarget = KeyTarget("profile", p.name, p.apiKeyEnv, p.apiKeyConfigured)
                            }
                            SmallAction("编辑") { editingProfile = p }
                            SmallAction("试聊一句") {
                                scope.launch {
                                    when (val r = vm.api.testProviderProfile(p.name, "chat")) {
                                        is ApiResult.Success -> vm.show(providerTestMessage(r.body))
                                        is ApiResult.Failure -> vm.show("聊天测试失败：${userErrorText(r.code, r.message)}")
                                    }
                                }
                            }
                            SmallAction("删除", danger = true) { deleting = p }
                        }
                    }
                }
            }
        }
    }

    // 选择模型（底部弹层）
    val pk = picker
    if (pk != null) {
        ModalBottomSheet(onDismissRequest = { picker = null }, containerColor = Wx.Sheet,
            shape = RoundedCornerShape(topStart = 16.dp, topEnd = 16.dp)) {
            Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp).padding(bottom = 20.dp)) {
                WxSheetHeader("选择模型", "${if (pk.kind == "channel") channelLabel(pk.name) else pk.name} · 共 ${pk.models.size} 个")
                LazyColumn(Modifier.fillMaxWidth().heightIn(max = 420.dp)) {
                    items(pk.models, key = { it }) { m ->
                        Row(Modifier.fillMaxWidth().clickable { selectModel(pk.kind, pk.name, m) }
                            .padding(horizontal = 4.dp, vertical = 11.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text(m, fontSize = 13.5.sp, color = Wx.Text, modifier = Modifier.weight(1f))
                            Text("选择 ›", fontSize = 12.sp, color = Wx.Green)
                        }
                        HorizontalDivider(color = Color(0xFFF2F2F2))
                    }
                }
                WxSheetButtons(cancelText = "关闭", saveText = "", onCancel = { picker = null }, onSave = {})
            }
        }
    }

    // 填 key（底部弹层）
    val kt = keyTarget
    if (kt != null) {
        var keyText by remember(kt.name) { mutableStateOf("") }
        var working by remember { mutableStateOf(false) }
        ModalBottomSheet(onDismissRequest = { keyTarget = null }, containerColor = Wx.Sheet,
            shape = RoundedCornerShape(topStart = 16.dp, topEnd = 16.dp)) {
            Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState())
                .padding(horizontal = 16.dp).padding(bottom = 20.dp)) {
                WxSheetHeader("添加 API Key",
                    (if (kt.kind == "channel") channelLabel(kt.name) else kt.name) +
                        " · 名称 ${kt.env}" +
                        if (kt.configured) "（已经填过，保存会覆盖原来的）" else "")
                Text("API Key 只保存在服务器上，手机上不回显、也不保存。",
                    fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 8.dp, bottom = 4.dp))
                WxField("API Key", keyText, { keyText = it }, placeholder = "sk-…",
                    visualTransformation = PasswordVisualTransformation(), fitLabel = false)
                if (kt.configured) {
                    TextButton(onClick = {
                        scope.launch {
                            val r = if (kt.kind == "channel") vm.api.clearChannelKey(kt.name)
                                    else vm.api.clearProfileKey(kt.name)
                            when (r) {
                                is ApiResult.Success -> { vm.show("已清除 API Key"); keyTarget = null; reload() }
                                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                            }
                        }
                    }) { Text("清除服务器上保存的 API Key", fontSize = 12.sp, color = Wx.Danger) }
                }
                WxSheetButtons(saveEnabled = keyText.isNotBlank() && !working, onCancel = { keyTarget = null }, onSave = {
                    working = true
                    val key = keyText.trim()
                    scope.launch {
                        val r = if (kt.kind == "channel") vm.api.setChannelKey(kt.name, key)
                                else vm.api.setProfileKey(kt.name, key)
                        when (r) {
                            is ApiResult.Success -> { vm.show("API Key 已保存到服务器"); keyTarget = null; reload() }
                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                        }
                        working = false
                    }
                })
            }
        }
    }

    // 删除档案确认
    val del = deleting
    if (del != null) {
        WxAlertDialog(onDismissRequest = { deleting = null }, containerColor = Color.White,
            title = { Text("删除 AI 服务「${del.name}」？", fontSize = 16.sp) },
            text = { Text("删除后，用到它的地方需要重新选择；保存的 API Key 仍留在服务器上。",
                fontSize = 13.sp, color = Wx.Sub, lineHeight = 20.sp) },
            confirmButton = { TextButton(onClick = {
                deleting = null
                scope.launch {
                    when (val r = vm.api.deleteProviderProfile(del.name)) {
                        is ApiResult.Success -> { vm.show("已删除 ${del.name}"); reload() }
                        is ApiResult.Failure -> vm.show(
                            if (r.status == 409) "暂时不能删除：这套 AI 服务可能正在使用，或被设为备用。请先取消使用后再删。${userErrorText(r.code, r.message)}"
                            else "${userErrorText(r.code, r.message)}"
                        )
                    }
                }
            }) { Text("删除", color = Wx.Danger) } },
            dismissButton = { TextButton(onClick = { deleting = null }) { Text("取消", color = Wx.Sub) } })
    }

    editingChannel?.let { c ->
        ChannelEditor(vm, c) { changed -> editingChannel = null; if (changed) scope.launch { reload() } }
    }
    if (creating) {
        ProfileEditor(vm, null, profiles.map { it.name }) { changed ->
            creating = false; if (changed) scope.launch { reload() }
        }
    }
    editingProfile?.let { p ->
        ProfileEditor(vm, p, profiles.map { it.name }) { changed ->
            editingProfile = null; if (changed) scope.launch { reload() }
        }
    }
}

@Composable
private fun ProvSection(text: String) {
    Text(text, fontSize = 12.sp, color = Wx.Sub, fontWeight = FontWeight.SemiBold,
        modifier = Modifier.padding(top = 6.dp, bottom = 2.dp, start = 2.dp))
}

@Composable
private fun ProvTag(text: String, bg: Color, fg: Color) {
    Surface(shape = RoundedCornerShape(14.dp), color = bg, modifier = Modifier.padding(start = 4.dp)) {
        Text(text, fontSize = 10.sp, color = fg, modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp))
    }
}

@Composable
private fun SmallAction(text: String, accent: Boolean = false, danger: Boolean = false,
                        enabled: Boolean = true, onClick: () -> Unit) {
    Surface(shape = RoundedCornerShape(6.dp),
        color = when {
            danger -> Color(0xFFFFECEC)
            accent -> Wx.GreenSoft
            else -> Wx.ChipBg
        },
        modifier = Modifier.clickable(enabled = enabled, onClick = onClick)) {
        Text(text, fontSize = 12.sp,
            color = when {
                danger -> Wx.Danger
                accent -> Wx.GreenDark
                else -> Wx.Text
            },
            fontWeight = if (accent) FontWeight.Medium else FontWeight.Normal,
            modifier = Modifier.padding(horizontal = 9.dp, vertical = 5.dp))
    }
}

@Composable
private fun ModelChips(models: List<String>, current: String, onPick: (String) -> Unit) {
    if (models.isEmpty()) return
    Row(Modifier.fillMaxWidth().padding(top = 4.dp).horizontalScroll(rememberScrollState())) {
        models.take(40).forEach { m ->
            Surface(shape = RoundedCornerShape(12.dp),
                color = if (m == current) Wx.GreenSoft else Wx.ChipBg,
                modifier = Modifier.padding(end = 6.dp).clickable { onPick(m) }) {
                Text(m, fontSize = 11.sp, color = if (m == current) Wx.GreenDark else Wx.Text,
                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp))
            }
        }
    }
}

private val EditorDangerSoft = Color(0xFFFFECEC)

/** 编辑器底部弹层头部：拖动条 + 标题 + 可选档案名徽标 + 副标题。 */
@Composable
private fun EditorSheetHeader(title: String, badge: String?, subtitle: String) {
    Column(
        Modifier.fillMaxWidth().padding(start = 20.dp, end = 20.dp, top = 8.dp, bottom = 9.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(Modifier.width(36.dp).height(4.dp).background(Color(0xFFD0D0D0), RoundedCornerShape(2.dp)))
        Spacer(Modifier.height(8.dp))
        Row(
            Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.Center,
        ) {
            Text(title, fontSize = 18.sp, fontWeight = FontWeight.Bold, color = Wx.Text, maxLines = 1)
            if (!badge.isNullOrBlank()) {
                Spacer(Modifier.width(8.dp))
                Surface(
                    shape = RoundedCornerShape(999.dp),
                    color = Wx.GreenSoft,
                    modifier = Modifier.widthIn(max = 140.dp),
                ) {
                    Text(
                        badge, fontSize = 11.5.sp, fontWeight = FontWeight.SemiBold, color = Wx.GreenDark,
                        maxLines = 1, overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
                    )
                }
            }
        }
        Spacer(Modifier.height(2.dp))
        Text(subtitle, fontSize = 12.sp, lineHeight = 17.sp, color = Wx.Sub)
    }
}

/** 锁形前缀图标（API Key 输入框）。 */
@Composable
private fun EditorLockGlyph() {
    val tint = Wx.Sub
    Canvas(Modifier.size(14.dp)) {
        val w = size.width
        val h = size.height
        val sw = w * 0.09f
        drawArc(
            color = tint, startAngle = 180f, sweepAngle = 180f, useCenter = false,
            topLeft = Offset(w * 0.27f, h * 0.08f), size = Size(w * 0.46f, h * 0.46f),
            style = Stroke(width = sw, cap = StrokeCap.Round),
        )
        drawLine(tint, Offset(w * 0.27f, h * 0.31f), Offset(w * 0.27f, h * 0.5f), sw, cap = StrokeCap.Round)
        drawLine(tint, Offset(w * 0.73f, h * 0.31f), Offset(w * 0.73f, h * 0.5f), sw, cap = StrokeCap.Round)
        drawRoundRect(
            color = tint, topLeft = Offset(w * 0.16f, h * 0.46f), size = Size(w * 0.68f, h * 0.46f),
            cornerRadius = CornerRadius(w * 0.12f, w * 0.12f),
            style = Stroke(width = sw),
        )
    }
}

/** 刷新图标（获取模型按钮）。 */
@Composable
private fun EditorRefreshGlyph(color: Color) {
    Canvas(Modifier.size(14.dp)) {
        val sw = size.minDimension * 0.11f
        drawArc(
            color = color, startAngle = -55f, sweepAngle = 290f, useCenter = false,
            topLeft = Offset(size.width * 0.14f, size.height * 0.14f),
            size = Size(size.width * 0.72f, size.height * 0.72f),
            style = Stroke(width = sw, cap = StrokeCap.Round),
        )
        drawLine(
            color, Offset(size.width * 0.78f, size.height * 0.1f),
            Offset(size.width * 0.87f, size.height * 0.36f), sw, cap = StrokeCap.Round,
        )
        drawLine(
            color, Offset(size.width * 0.78f, size.height * 0.1f),
            Offset(size.width * 0.52f, size.height * 0.19f), sw, cap = StrokeCap.Round,
        )
    }
}

/** 圆形信息图标（帮助说明）。 */
@Composable
private fun EditorInfoGlyph(color: Color) {
    Canvas(Modifier.size(11.dp)) {
        val sw = size.minDimension * 0.11f
        val c = center
        drawCircle(color, radius = size.minDimension / 2f - sw, center = c, style = Stroke(width = sw))
        drawLine(
            color, Offset(c.x, c.y - size.height * 0.02f),
            Offset(c.x, c.y + size.height * 0.27f), sw, cap = StrokeCap.Round,
        )
        drawCircle(color, radius = sw * 0.65f, center = Offset(c.x, c.y - size.height * 0.25f))
    }
}

/** 滑块图标（高级设置折叠行）。 */
@Composable
private fun EditorSlidersGlyph(color: Color) {
    Canvas(Modifier.size(15.dp)) {
        val sw = size.minDimension * 0.09f
        val y1 = size.height * 0.3f
        val y2 = size.height * 0.7f
        val r = size.minDimension * 0.16f
        drawLine(color, Offset(0f, y1), Offset(size.width, y1), strokeWidth = sw, cap = StrokeCap.Round)
        drawLine(color, Offset(0f, y2), Offset(size.width, y2), strokeWidth = sw, cap = StrokeCap.Round)
        val c1 = Offset(size.width * 0.65f, y1)
        val c2 = Offset(size.width * 0.35f, y2)
        drawCircle(Wx.Card, radius = r, center = c1)
        drawCircle(Wx.Card, radius = r, center = c2)
        drawCircle(color, radius = r, center = c1, style = Stroke(width = sw))
        drawCircle(color, radius = r, center = c2, style = Stroke(width = sw))
    }
}

/** 胶囊小徽标（状态、数量等）。 */
@Composable
private fun EditorBadge(text: String, background: Color, foreground: Color, dotColor: Color? = null) {
    Surface(shape = RoundedCornerShape(999.dp), color = background) {
        Row(Modifier.padding(horizontal = 8.dp, vertical = 2.dp), verticalAlignment = Alignment.CenterVertically) {
            if (dotColor != null) {
                Box(Modifier.size(5.dp).background(dotColor, RoundedCornerShape(3.dp)))
                Spacer(Modifier.width(4.dp))
            }
            Text(text, fontSize = 11.sp, fontWeight = FontWeight.SemiBold, color = foreground, maxLines = 1)
        }
    }
}

/** 白底圆角卡片容器（编辑弹层内的分组）。 */
@Composable
private fun EditorCard(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    Column(
        modifier.fillMaxWidth().background(Wx.Card, RoundedCornerShape(18.dp)),
        content = content,
    )
}

/** 全宽输入框本体：白底、44dp 目标高度、聚焦绿边、错误红边，可带前缀图标与尾部单位。 */
@Composable
private fun EditorInputBox(
    value: String,
    onValueChange: (String) -> Unit,
    modifier: Modifier = Modifier,
    placeholder: String = "",
    singleLine: Boolean = true,
    minLines: Int = 1,
    keyboardOptions: KeyboardOptions = KeyboardOptions.Default,
    visualTransformation: VisualTransformation = VisualTransformation.None,
    isError: Boolean = false,
    enabled: Boolean = true,
    leading: (@Composable () -> Unit)? = null,
    trailingText: String? = null,
    onFocusChange: (Boolean) -> Unit = {},
) {
    var focused by remember { mutableStateOf(false) }
    val resolvedMinLines = if (singleLine) 1 else minLines.coerceAtLeast(1)
    val fieldShape = RoundedCornerShape(WxFieldStyle.Radius)
    val verticalPadding = CompactFieldLayout.verticalPaddingDp(
        singleLine = singleLine,
        minLines = resolvedMinLines,
        hasEmbeddedLabel = false,
    ).dp
    val minHeight = CompactFieldLayout.minHeightDp(
        singleLine = singleLine,
        minLines = resolvedMinLines,
        lineHeightDp = WxFieldStyle.TextLineHeight.value,
        hasEmbeddedLabel = false,
    ).dp
    val borderColor = when {
        isError -> Wx.Danger
        focused -> Wx.Green
        else -> Wx.Line
    }
    BasicTextField(
        value = value,
        onValueChange = onValueChange,
        modifier = modifier.defaultMinSize(minHeight = minHeight).onFocusChanged {
            focused = it.isFocused
            onFocusChange(it.isFocused)
        },
        enabled = enabled,
        textStyle = TextStyle(
            color = Wx.Text,
            fontSize = WxFieldStyle.TextSize,
            lineHeight = WxFieldStyle.TextLineHeight,
        ),
        keyboardOptions = keyboardOptions,
        visualTransformation = visualTransformation,
        singleLine = singleLine,
        maxLines = if (singleLine) 1 else Int.MAX_VALUE,
        minLines = resolvedMinLines,
        cursorBrush = SolidColor(if (enabled) Wx.Green else Wx.Sub),
        decorationBox = { innerTextField ->
            Row(
                Modifier.fillMaxWidth()
                    .heightIn(min = minHeight)
                    .background(Wx.Card, fieldShape)
                    .border(1.dp, if (enabled) borderColor else Wx.Line, fieldShape)
                    .padding(horizontal = WxFieldStyle.HorizontalPadding, vertical = verticalPadding),
                verticalAlignment = if (singleLine) Alignment.CenterVertically else Alignment.Top,
            ) {
                if (leading != null) {
                    leading()
                    Spacer(Modifier.width(7.dp))
                }
                Box(Modifier.weight(1f)) {
                    if (value.isEmpty() && placeholder.isNotEmpty()) {
                        Text(
                            placeholder,
                            fontSize = WxFieldStyle.TextSize,
                            lineHeight = WxFieldStyle.TextLineHeight,
                            color = Wx.Sub.copy(alpha = 0.78f),
                        )
                    }
                    innerTextField()
                }
                if (trailingText != null) {
                    Spacer(Modifier.width(8.dp))
                    Text(trailingText, fontSize = 12.sp, color = Wx.Sub.copy(alpha = 0.75f))
                }
            }
        },
    )
}

/** 标签在上、输入框全宽的表单字段（不再按标签长度收窄）。 */
@Composable
private fun EditorField(
    label: String,
    value: String,
    onValueChange: (String) -> Unit,
    modifier: Modifier = Modifier,
    placeholder: String = "",
    singleLine: Boolean = true,
    minLines: Int = 1,
    keyboardOptions: KeyboardOptions = KeyboardOptions.Default,
    visualTransformation: VisualTransformation = VisualTransformation.None,
    isError: Boolean = false,
    headerTrailing: @Composable RowScope.() -> Unit = {},
    leading: (@Composable () -> Unit)? = null,
    trailingText: String? = null,
    supportingText: String? = null,
    trailingSlot: (@Composable () -> Unit)? = null,
) {
    var focused by remember { mutableStateOf(false) }
    val labelColor = when {
        isError -> Wx.Danger
        focused -> Wx.GreenDark
        else -> Wx.Sub
    }
    Column(modifier.fillMaxWidth()) {
        Row(
            Modifier.fillMaxWidth().padding(start = 2.dp, end = 2.dp, bottom = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                label, fontSize = 12.sp, fontWeight = FontWeight.Medium, color = labelColor,
                modifier = Modifier.weight(1f),
            )
            headerTrailing()
        }
        Row(
            Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            EditorInputBox(
                value = value,
                onValueChange = onValueChange,
                modifier = Modifier.weight(1f),
                placeholder = placeholder,
                singleLine = singleLine,
                minLines = minLines,
                keyboardOptions = keyboardOptions,
                visualTransformation = visualTransformation,
                isError = isError,
                leading = leading,
                trailingText = trailingText,
                onFocusChange = { focused = it },
            )
            trailingSlot?.invoke()
        }
        if (supportingText != null) {
            Text(
                supportingText, fontSize = 11.sp, lineHeight = 15.sp,
                color = if (isError) Wx.Danger else Wx.Sub,
                modifier = Modifier.padding(start = 2.dp, top = 4.dp),
            )
        }
    }
}

/** 设计稿开关：44×26dp 轨道 + 22dp 白钮；整行负责触控与切换。 */
@Composable
private fun EditorSwitch(checked: Boolean) {
    Box(
        Modifier.size(width = 44.dp, height = 26.dp)
            .background(if (checked) Wx.Green else Wx.Line, RoundedCornerShape(13.dp))
            .padding(2.dp),
        contentAlignment = if (checked) Alignment.CenterEnd else Alignment.CenterStart,
    ) {
        Box(Modifier.size(22.dp).background(Wx.Card, RoundedCornerShape(11.dp)))
    }
}

/** 整行可点的开关行：标题 + 可选副文 / 行内小字 / 绿色帮助文案。 */
@Composable
private fun EditorSwitchRow(
    title: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
    modifier: Modifier = Modifier,
    inlineSubtitle: String? = null,
    subtitle: String? = null,
    help: String? = null,
    showDivider: Boolean = false,
) {
    Column(modifier.fillMaxWidth()) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = 48.dp)
                .clickable { onCheckedChange(!checked) }
                .padding(vertical = 7.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(title, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
                    if (inlineSubtitle != null) {
                        Spacer(Modifier.width(6.dp))
                        Text(inlineSubtitle, fontSize = 11.5.sp, color = Wx.Sub)
                    }
                }
                if (subtitle != null) {
                    Text(
                        subtitle, fontSize = 11.5.sp, lineHeight = 16.sp, color = Wx.Sub,
                        modifier = Modifier.padding(top = 1.dp),
                    )
                }
                if (help != null && checked) {
                    Row(Modifier.padding(top = 2.dp), verticalAlignment = Alignment.CenterVertically) {
                        EditorInfoGlyph(color = Wx.GreenDark)
                        Spacer(Modifier.width(4.dp))
                        Text(help, fontSize = 11.5.sp, lineHeight = 16.sp, color = Wx.GreenDark)
                    }
                }
            }
            Spacer(Modifier.width(12.dp))
            EditorSwitch(checked)
        }
        if (showDivider) HorizontalDivider(color = Wx.ChipBg)
    }
}

/** 接口类型分段：OpenAI / Anthropic，选中白底 + 绿字 + 勾。 */
@Composable
private fun EditorSegmented(type: String, onChange: (String) -> Unit) {
    Row(
        Modifier.fillMaxWidth().height(40.dp)
            .background(Wx.ChipBg, RoundedCornerShape(12.dp))
            .padding(3.dp),
        horizontalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        listOf("openai" to "OpenAI", "anthropic" to "Anthropic 接口（当前暂不支持）").forEach { (value, label) ->
            val selected = type == value
            Row(
                Modifier.weight(1f).fillMaxHeight()
                    .background(if (selected) Wx.Card else Color.Transparent, RoundedCornerShape(9.dp))
                    .clickable { onChange(value) },
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.Center,
            ) {
                if (selected) {
                    Text("✓", fontSize = 12.sp, fontWeight = FontWeight.Bold, color = Wx.Green)
                    Spacer(Modifier.width(5.dp))
                }
                Text(
                    label, fontSize = 13.5.sp, fontWeight = FontWeight.SemiBold,
                    color = if (selected) Wx.GreenDark else Wx.Sub,
                )
            }
        }
    }
}

/** 模型行的「获取模型」按钮：浅绿底、深绿字，新建态禁用并显示「保存后可获取」。 */
@Composable
private fun EditorFetchButton(
    text: String,
    enabled: Boolean,
    loading: Boolean,
    showIcon: Boolean = true,
    onClick: () -> Unit,
) {
    val active = enabled || loading
    val fg = if (active) Wx.GreenDark else Wx.Sub
    Row(
        Modifier.height(44.dp)
            .background(if (active) Wx.GreenSoft else Wx.ChipBg, RoundedCornerShape(12.dp))
            .clickable(enabled = enabled && !loading, onClick = onClick)
            .padding(horizontal = if (showIcon) 12.dp else 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.Center,
    ) {
        if (showIcon) {
            EditorRefreshGlyph(color = fg)
            Spacer(Modifier.width(5.dp))
        }
        Text(text, fontSize = 13.5.sp, fontWeight = FontWeight.SemiBold, color = fg, maxLines = 1)
    }
}

/** 高级设置折叠卡片：头部整行可点，展开后内容仍属于可滚动表单。 */
@Composable
private fun EditorAdvancedCard(
    expanded: Boolean,
    onToggle: () -> Unit,
    content: @Composable ColumnScope.() -> Unit,
) {
    EditorCard {
        Column(Modifier.fillMaxWidth()) {
            Row(
                Modifier.fillMaxWidth().heightIn(min = 46.dp)
                    .clickable(onClick = onToggle)
                    .padding(horizontal = 14.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                EditorSlidersGlyph(color = Wx.Sub)
                Spacer(Modifier.width(7.dp))
                Text(
                    "高级设置", fontSize = 13.5.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text,
                    modifier = Modifier.weight(1f),
                )
                Text(if (expanded) "已展开" else "已收起", fontSize = 12.sp, color = Wx.Sub)
                Spacer(Modifier.width(3.dp))
                Text(if (expanded) "▴" else "▾", fontSize = 12.sp, color = Wx.Sub)
            }
            if (expanded) {
                HorizontalDivider(color = Wx.ChipBg)
                Column(
                    Modifier.fillMaxWidth().padding(start = 14.dp, end = 14.dp, top = 10.dp, bottom = 12.dp),
                    content = content,
                )
            }
        }
    }
}

/** 固定底部操作栏：上分隔线 + 取消 / 保存（或完成），不随内容滚动。 */
@Composable
private fun EditorFooter(
    saveText: String,
    saveEnabled: Boolean,
    onCancel: () -> Unit,
    onSave: () -> Unit,
) {
    Column(Modifier.fillMaxWidth().background(Wx.Sheet)) {
        HorizontalDivider(color = Wx.Line)
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            OutlinedButton(
                onClick = onCancel,
                modifier = Modifier.width(104.dp).height(46.dp),
                shape = RoundedCornerShape(14.dp),
                border = BorderStroke(1.dp, Wx.Line),
                colors = ButtonDefaults.outlinedButtonColors(
                    containerColor = Wx.Card, contentColor = Wx.Text,
                ),
                contentPadding = PaddingValues(0.dp),
            ) {
                Text("取消", fontSize = 16.sp, fontWeight = FontWeight.Medium, color = Wx.Text)
            }
            Button(
                onClick = onSave,
                enabled = saveEnabled,
                modifier = Modifier.weight(1f).height(46.dp),
                shape = RoundedCornerShape(14.dp),
                colors = ButtonDefaults.buttonColors(
                    containerColor = Wx.Green,
                    contentColor = Color.White,
                    disabledContainerColor = Wx.Green.copy(alpha = 0.45f),
                    disabledContentColor = Color.White.copy(alpha = 0.85f),
                ),
                contentPadding = PaddingValues(0.dp),
            ) {
                Text(saveText, fontSize = 16.sp, fontWeight = FontWeight.Bold, letterSpacing = 2.sp)
            }
        }
        Spacer(Modifier.height(4.dp))
    }
}

/** 备用站顺序胶囊：序号 + 名称 + ×（整颗可点取消，取消后其余按原顺序前移）。 */
@Composable
private fun FallbackOrderChip(index: Int, name: String, onClick: () -> Unit) {
    Surface(
        shape = RoundedCornerShape(999.dp),
        color = Wx.GreenSoft,
        modifier = Modifier.clickable(onClick = onClick),
    ) {
        Row(
            Modifier.heightIn(min = 30.dp).padding(start = 5.dp, end = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                Modifier.size(20.dp).background(Wx.Green, RoundedCornerShape(10.dp)),
                contentAlignment = Alignment.Center,
            ) {
                Text("${index + 1}", fontSize = 11.sp, fontWeight = FontWeight.Bold, color = Color.White)
            }
            Spacer(Modifier.width(5.dp))
            Text(
                name, fontSize = 12.5.sp, fontWeight = FontWeight.SemiBold, color = Wx.GreenDark,
                maxLines = 1, overflow = TextOverflow.Ellipsis,
                modifier = Modifier.widthIn(max = 220.dp),
            )
            Spacer(Modifier.width(5.dp))
            Text("×", fontSize = 12.sp, color = Wx.GreenDark.copy(alpha = 0.65f))
        }
    }
}

/**
 * 备用站二级选择弹窗：独立全屏 Dialog（底部对齐 + 遮罩）。
 * 点遮罩、下滑或返回键只调用 onDismiss 关闭本选择层，不会触发外层编辑弹层的关闭与未保存编辑丢弃。
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun FallbackPickerDialog(
    selected: List<String>,
    candidates: List<String>,
    isNew: Boolean,
    onToggle: (String) -> Unit,
    onRemove: (String) -> Unit,
    onDismiss: () -> Unit,
    onDone: () -> Unit,
) {
    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(
            usePlatformDefaultWidth = false,
            decorFitsSystemWindows = false,
        ),
    ) {
        Box(Modifier.fillMaxSize()) {
            Box(
                Modifier.matchParentSize()
                    .background(Color.Black.copy(alpha = 0.42f))
                    .clickable(
                        interactionSource = remember { MutableInteractionSource() },
                        indication = null,
                        onClick = onDismiss,
                    ),
            ) {}
            Column(
                Modifier.align(Alignment.BottomCenter).fillMaxWidth().fillMaxHeight(0.72f)
                    .navigationBarsPadding()
                    .background(Wx.Sheet, RoundedCornerShape(topStart = 22.dp, topEnd = 22.dp))
                    .clickable(
                        interactionSource = remember { MutableInteractionSource() },
                        indication = null,
                        onClick = {},
                    ),
            ) {
        EditorSheetHeader(
            title = "选择备用 AI 服务",
            badge = null,
            subtitle = "最多 ${MAX_PROVIDER_FALLBACKS} 个 · 你点选的先后就是尝试顺序",
        )
        Column(
            Modifier.fillMaxWidth().weight(1f).verticalScroll(rememberScrollState())
                .padding(horizontal = 16.dp).padding(bottom = 12.dp),
        ) {
            Column(
                Modifier.fillMaxWidth().background(Wx.Card, RoundedCornerShape(18.dp))
                    .padding(horizontal = 14.dp, vertical = 10.dp),
            ) {
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically) {
                        Text("已选备用", fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
                        Spacer(Modifier.width(6.dp))
                        EditorBadge("${selected.size}/${MAX_PROVIDER_FALLBACKS}", Wx.GreenSoft, Wx.GreenDark)
                    }
                    Text(if (selected.isEmpty()) "还没选" else "按顺序尝试", fontSize = 11.5.sp, color = Wx.Sub)
                }
                Spacer(Modifier.height(7.dp))
                FlowRow(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    if (selected.isEmpty()) {
                        Surface(shape = RoundedCornerShape(999.dp), color = Wx.ChipBg) {
                            Text(
                                "0/${MAX_PROVIDER_FALLBACKS}，还没选", fontSize = 12.sp, color = Wx.Sub,
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                            )
                        }
                    } else {
                        selected.forEachIndexed { index, name ->
                            FallbackOrderChip(index = index, name = name) { onRemove(name) }
                        }
                    }
                }
            }
            Spacer(Modifier.height(10.dp))
            Column(
                Modifier.fillMaxWidth().background(Wx.Card, RoundedCornerShape(18.dp)).padding(vertical = 2.dp),
            ) {
                if (candidates.isEmpty()) {
                    Text(
                        if (isNew) "还没有其他已保存的 AI 服务；保存后可以再回来添加备用。"
                        else "还没有其他已保存的 AI 服务可选。",
                        fontSize = 12.sp, color = Wx.Sub, lineHeight = 18.sp,
                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                    )
                } else {
                    candidates.forEachIndexed { index, candidate ->
                        val order = selected.indexOf(candidate)
                        val picked = order >= 0
                        val full = !picked && selected.size >= MAX_PROVIDER_FALLBACKS
                        Row(
                            Modifier.fillMaxWidth().heightIn(min = 54.dp)
                                .clickable { onToggle(candidate) }
                                .padding(horizontal = 12.dp, vertical = 7.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Box(
                                Modifier.size(24.dp).background(
                                    if (picked) Wx.Green else Wx.ChipBg,
                                    RoundedCornerShape(12.dp),
                                ),
                                contentAlignment = Alignment.Center,
                            ) {
                                Text(
                                    if (picked) "${order + 1}" else "＋",
                                    fontSize = 11.sp, fontWeight = FontWeight.Bold,
                                    color = if (picked) Color.White else if (full) Wx.Sub.copy(alpha = 0.5f) else Wx.Sub,
                                )
                            }
                            Spacer(Modifier.width(10.dp))
                            Column(Modifier.weight(1f)) {
                                Text(
                                    candidate, fontSize = 14.sp, fontWeight = FontWeight.SemiBold,
                                    color = if (full) Wx.Sub else Wx.Text, maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Text(
                                    when {
                                        picked -> "已选 · 第 ${order + 1} 备用"
                                        full -> "已满 ${MAX_PROVIDER_FALLBACKS} 个"
                                        else -> "点选加入，排到末尾"
                                    },
                                    fontSize = 11.5.sp, color = Wx.Sub,
                                    modifier = Modifier.padding(top = 1.dp),
                                )
                            }
                            Spacer(Modifier.width(8.dp))
                            Text(
                                when {
                                    picked -> "已选"
                                    full -> "已满"
                                    else -> "添加"
                                },
                                fontSize = 11.5.sp,
                                color = if (picked) Wx.GreenDark else Wx.Sub,
                                fontWeight = if (picked) FontWeight.SemiBold else FontWeight.Normal,
                            )
                        }
                        if (index < candidates.lastIndex) {
                            HorizontalDivider(
                                color = Wx.ChipBg,
                                modifier = Modifier.padding(horizontal = 12.dp),
                            )
                        }
                    }
                }
            }
            Text(
                "只列出这套以外的已保存 AI 服务", fontSize = 11.sp, color = Wx.Sub,
                modifier = Modifier.padding(start = 2.dp, top = 8.dp),
            )
        }
        EditorFooter(saveText = "完成", saveEnabled = true, onCancel = onDismiss, onSave = onDone)
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
private fun ChannelEditor(vm: AppViewModel, c: ProviderChannel, onClose: (Boolean) -> Unit) {
    var baseUrl by remember { mutableStateOf(c.baseUrl) }
    var model by remember { mutableStateOf(c.defaultModel) }
    var keyEnv by remember { mutableStateOf(c.apiKeyEnv) }
    var timeout by remember { mutableStateOf(c.timeoutS.toString()) }
    var schema by remember { mutableStateOf(c.supportsJsonSchema) }
    var stream by remember { mutableStateOf(c.stream) }
    var completion by remember { mutableStateOf(c.maxTokensField == "max_completion_tokens") }
    var reasoning by remember { mutableStateOf(c.reasoningPassthrough) }
    var thinkingDisabled by remember { mutableStateOf(c.thinkingDisabled) }
    var headers by remember { mutableStateOf(c.extraHeaders) }
    var apiKey by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var advanced by remember { mutableStateOf(false) }
    var timeoutErrorShown by remember { mutableStateOf(false) }
    var fetching by remember { mutableStateOf(false) }
    val localModels = remember { mutableStateListOf<String>() }
    val scope = rememberCoroutineScope()
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val timeoutValue = timeout.toDoubleOrNull()
    val timeoutError = timeoutErrorShown && (timeoutValue == null || timeoutValue <= 0)

    fun fetchModels() {
        if (fetching) return
        fetching = true
        scope.launch {
            try {
                when (val r = vm.api.providerModels(c.channel)) {
                    is ApiResult.Success -> {
                        val ms = Models.models(r.body)
                        localModels.clear(); localModels.addAll(ms)
                        if (ms.isEmpty()) vm.show("没读到模型列表，可以手动填写")
                    }
                    is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                }
            } finally {
                fetching = false
            }
        }
    }

    ModalBottomSheet(
        onDismissRequest = { onClose(false) },
        sheetState = sheetState,
        containerColor = Wx.Sheet,
        shape = RoundedCornerShape(topStart = 22.dp, topEnd = 22.dp),
        dragHandle = null,
        contentWindowInsets = {
            WindowInsets.systemBars.only(WindowInsetsSides.Bottom + WindowInsetsSides.Horizontal)
        },
    ) {
        Column(Modifier.fillMaxWidth().fillMaxHeight(0.92f).imePadding()) {
            EditorSheetHeader(
                title = "${channelLabel(c.channel)} 设置",
                badge = null,
                subtitle = "留空的 API Key 不会改动",
            )
            Column(
                Modifier.fillMaxWidth().weight(1f).verticalScroll(rememberScrollState())
                    .padding(horizontal = 16.dp).padding(top = 2.dp, bottom = 10.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                EditorCard {
                    Column(
                        Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        EditorField(
                            label = "服务地址（AI 服务的网址）", value = baseUrl, onValueChange = { baseUrl = it },
                            placeholder = "例如 https://api.deepseek.com",
                        )
                        EditorField(
                            label = "模型名称", value = model, onValueChange = { model = it },
                            trailingSlot = {
                                EditorFetchButton(
                                    text = if (fetching) "正在读取…" else "读取可用模型",
                                    enabled = true, loading = fetching, showIcon = !fetching,
                                    onClick = { fetchModels() },
                                )
                            },
                        )
                        ModelChips(localModels, model) { model = it }
                        EditorField(
                            label = "API Key", value = apiKey, onValueChange = { apiKey = it },
                            placeholder = if (c.apiKeyConfigured) "已经填过 · 留空不改" else "sk-…",
                            visualTransformation = PasswordVisualTransformation(),
                            leading = { EditorLockGlyph() },
                            headerTrailing = {
                                if (c.apiKeyConfigured) {
                                    EditorBadge("已填 API Key", Wx.GreenSoft, Wx.GreenDark, dotColor = Wx.Green)
                                } else {
                                    EditorBadge("还没填 API Key", EditorDangerSoft, Wx.Danger, dotColor = Wx.Danger)
                                }
                            },
                        )
                        EditorField(
                            label = "等待回复超时（秒）", value = timeout,
                            onValueChange = { timeout = it.filter { ch -> ch.isDigit() || ch == '.' } },
                            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
                            trailingText = "秒", isError = timeoutError,
                            supportingText = if (timeoutError) "等待时间要填正数秒" else null,
                        )
                    }
                }
                EditorCard {
                    Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 6.dp)) {
                        EditorSwitchRow(
                            title = "边写边显示", inlineSubtitle = "流式输出",
                            checked = stream, onCheckedChange = { stream = it },
                        )
                        EditorSwitchRow(
                            title = "不让模型先思考", subtitle = "有些模型默认会先想一遍",
                            help = "开启后直接回答，不显示推理过程",
                            checked = thinkingDisabled, onCheckedChange = { thinkingDisabled = it },
                        )
                    }
                }
                EditorAdvancedCard(expanded = advanced, onToggle = { advanced = !advanced }) {
                    EditorField("保存名称（高级，一般不用改）", keyEnv, { keyEnv = it })
                    HorizontalDivider(Modifier.padding(top = 9.dp), color = Wx.ChipBg)
                    EditorSwitchRow(
                        title = "模型能按固定格式回答", subtitle = "结构化输出，JSON Schema",
                        checked = schema, onCheckedChange = { schema = it }, showDivider = true,
                    )
                    EditorSwitchRow(
                        title = "使用新版长度设置", subtitle = "max_completion_tokens",
                        checked = completion, onCheckedChange = { completion = it }, showDivider = true,
                    )
                    EditorSwitchRow(
                        title = "显示模型的思考过程（如果服务支持）", subtitle = "原样显示思考内容（reasoning）",
                        checked = reasoning, onCheckedChange = { reasoning = it }, showDivider = true,
                    )
                    EditorField(
                        label = "额外请求设置（一般不用填）", value = headers, onValueChange = { headers = it },
                        placeholder = "X-Custom-Header: value\nX-Another-Header: value",
                        singleLine = false, minLines = 2,
                        headerTrailing = {
                            Text("每行“名称: 值”，不要放 API Key", fontSize = 11.5.sp, color = Wx.Sub)
                        },
                        modifier = Modifier.padding(top = 7.dp),
                    )
                    Text(
                        "API Key 只存在服务器上，优先于服务器原来的配置；手机上不回显、也不保存。",
                        fontSize = 11.sp, lineHeight = 15.sp, color = Wx.Sub,
                        modifier = Modifier.padding(top = 9.dp),
                    )
                }
            }
            EditorFooter(
                saveText = if (busy) "保存中…" else "保存",
                saveEnabled = !busy,
                onCancel = { onClose(false) },
                onSave = save@{
                    val t = timeout.toDoubleOrNull()
                    if (t == null || t <= 0) {
                        timeoutErrorShown = true
                        vm.show("等待时间要填正数秒")
                        return@save
                    }
                    busy = true
                    scope.launch {
                        val body = ApiClient.jsonBody(
                            "base_url" to baseUrl.trim(), "default_model" to model.trim(),
                            "api_key_env" to keyEnv.trim(), "timeout_s" to t,
                            "supports_json_schema" to schema, "stream" to stream,
                            "max_tokens_field" to if (completion) "max_completion_tokens" else "max_tokens",
                            "reasoning_passthrough" to reasoning,
                            "thinking_disabled" to thinkingDisabled,
                            "extra_headers" to parseHeaders(headers),
                        )
                        when (val r = vm.api.patchProvider(c.channel, body)) {
                            is ApiResult.Success -> {
                                val key = apiKey.trim()
                                if (key.isNotEmpty()) {
                                    when (val kr = vm.api.setChannelKey(c.channel, key)) {
                                        is ApiResult.Success -> { vm.show("已保存并填好 API Key"); onClose(true) }
                                        is ApiResult.Failure -> { vm.show("配置已保存，但 API Key 没保存成功：${userErrorText(kr.code, kr.message)}"); onClose(true) }
                                    }
                                } else { vm.show("已保存"); onClose(true) }
                            }
                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                        }
                        busy = false
                    }
                },
            )
        }
    }
}

private fun parseHeaders(text: String): JSONObject {
    val obj = JSONObject()
    text.lines().forEach { line ->
        val idx = line.indexOf(':')
        if (idx > 0) {
            val k = line.substring(0, idx).trim()
            val v = line.substring(idx + 1).trim()
            if (k.isNotEmpty()) obj.put(k, v)
        }
    }
    return obj
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
private fun ProfileEditor(
    vm: AppViewModel, p: ProviderProfile?, existingNames: List<String>, onClose: (Boolean) -> Unit,
) {
    var name by remember { mutableStateOf(p?.name ?: "") }
    var type by remember { mutableStateOf(p?.type ?: "openai") }
    var baseUrl by remember { mutableStateOf(p?.baseUrl ?: "") }
    var model by remember { mutableStateOf(p?.defaultModel ?: "") }
    var keyEnv by remember { mutableStateOf(p?.apiKeyEnv ?: "MAIN_API_KEY") }
    var timeout by remember { mutableStateOf((p?.timeoutS ?: 60.0).toString()) }
    var schema by remember { mutableStateOf(p?.supportsJsonSchema ?: false) }
    var stream by remember { mutableStateOf(p?.stream ?: true) }
    var completion by remember { mutableStateOf(p?.maxTokensField == "max_completion_tokens") }
    var reasoning by remember { mutableStateOf(p?.reasoningPassthrough ?: false) }
    var thinkingDisabled by remember { mutableStateOf(p?.thinkingDisabled ?: false) }
    var headers by remember { mutableStateOf(p?.extraHeaders ?: "") }
    var apiKey by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var advanced by remember { mutableStateOf(false) }
    var timeoutErrorShown by remember { mutableStateOf(false) }
    var fetching by remember { mutableStateOf(false) }
    var fallbackPickerOpen by remember { mutableStateOf(false) }
    val localModels = remember { mutableStateListOf<String>() }
    val pickerDraft = remember { mutableStateListOf<String>() }
    val scope = rememberCoroutineScope()
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val isNew = p == null
    val keyConfigured = p?.apiKeyConfigured == true
    val timeoutValue = timeout.toDoubleOrNull()
    val timeoutError = timeoutErrorShown && (timeoutValue == null || timeoutValue <= 0)
    val typeSubtitle = if (type == "anthropic") "Anthropic 接口（当前暂不支持）" else "OpenAI 兼容接口（一般选这个）"
    val fallbackCandidates = remember(p?.name, existingNames) {
        fallbackCandidatesFor(existingNames, p?.name, p?.fallbackProfiles.orEmpty())
    }
    val selectedFallbacks = remember(p?.name) {
        mutableStateListOf<String>().apply {
            addAll(normalizeFallbackProfiles(p?.fallbackProfiles.orEmpty(), p?.name))
        }
    }

    fun openFallbackPicker() {
        pickerDraft.clear()
        pickerDraft.addAll(selectedFallbacks)
        fallbackPickerOpen = true
    }

    fun fetchModels() {
        val profileName = p?.name ?: return
        if (fetching) return
        fetching = true
        scope.launch {
            try {
                when (val r = vm.api.providerProfileModels(profileName)) {
                    is ApiResult.Success -> {
                        val ms = Models.models(r.body)
                        localModels.clear(); localModels.addAll(ms)
                        if (ms.isEmpty()) vm.show("没读到模型列表，可以手动填写模型名称")
                    }
                    is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                }
            } finally {
                fetching = false
            }
        }
    }

    ModalBottomSheet(
        onDismissRequest = { onClose(false) },
        sheetState = sheetState,
        containerColor = Wx.Sheet,
        shape = RoundedCornerShape(topStart = 22.dp, topEnd = 22.dp),
        dragHandle = null,
        contentWindowInsets = {
            WindowInsets.systemBars.only(WindowInsetsSides.Bottom + WindowInsetsSides.Horizontal)
        },
    ) {
        Box(Modifier.fillMaxWidth().fillMaxHeight(0.92f).imePadding()) {
            Column(Modifier.fillMaxSize()) {
                EditorSheetHeader(
                    title = if (isNew) "新建 AI 服务" else "编辑 AI 服务",
                    badge = if (isNew) null else p?.name,
                    subtitle = typeSubtitle,
                )
                Column(
                    Modifier.fillMaxWidth().weight(1f).verticalScroll(rememberScrollState())
                        .padding(horizontal = 16.dp).padding(top = 2.dp, bottom = 10.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    EditorCard {
                        Column(
                            Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            if (isNew) {
                                EditorField(
                                    label = "名称", value = name, onValueChange = { name = it },
                                    placeholder = "例如 deepseek",
                                )
                            }
                            Column {
                                Text(
                                    "接口类型", fontSize = 12.sp, fontWeight = FontWeight.Medium,
                                    color = Wx.Sub, modifier = Modifier.padding(start = 2.dp, bottom = 4.dp),
                                )
                                EditorSegmented(type = type) { type = it }
                            }
                            EditorField(
                                label = "服务地址（AI 服务的网址）", value = baseUrl, onValueChange = { baseUrl = it },
                                placeholder = "例如 https://api.deepseek.com",
                            )
                            EditorField(
                                label = "模型名称", value = model, onValueChange = { model = it },
                                placeholder = "例如 deepseek-chat",
                                trailingSlot = {
                                    EditorFetchButton(
                                        text = when {
                                            isNew -> "保存后才能读取"
                                            fetching -> "正在读取…"
                                            else -> "读取可用模型"
                                        },
                                        enabled = !isNew, loading = fetching,
                                        showIcon = !isNew && !fetching,
                                        onClick = { fetchModels() },
                                    )
                                },
                            )
                            ModelChips(localModels, model) { model = it }
                            EditorField(
                                label = "API Key", value = apiKey, onValueChange = { apiKey = it },
                                placeholder = when {
                                    isNew -> "sk-…（只交给服务器保存）"
                                    keyConfigured -> "已经填过 · 留空不改"
                                    else -> "sk-…"
                                },
                                visualTransformation = PasswordVisualTransformation(),
                                leading = { EditorLockGlyph() },
                                headerTrailing = {
                                    if (keyConfigured) {
                                        EditorBadge("已填 API Key", Wx.GreenSoft, Wx.GreenDark, dotColor = Wx.Green)
                                    } else {
                                        EditorBadge("还没填 API Key", EditorDangerSoft, Wx.Danger, dotColor = Wx.Danger)
                                    }
                                },
                            )
                            EditorField(
                                label = "等待回复超时（秒）", value = timeout,
                                onValueChange = { timeout = it.filter { ch -> ch.isDigit() || ch == '.' } },
                                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
                                trailingText = "秒", isError = timeoutError,
                                supportingText = if (timeoutError) "等待时间要填正数秒" else null,
                            )
                        }
                    }
                    EditorCard {
                        Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 6.dp)) {
                            EditorSwitchRow(
                                title = "边写边显示", inlineSubtitle = "流式输出",
                                checked = stream, onCheckedChange = { stream = it },
                            )
                            EditorSwitchRow(
                                title = "不让模型先思考", subtitle = "有些模型默认会先想一遍",
                                help = "开启后直接回答，不显示推理过程",
                                checked = thinkingDisabled, onCheckedChange = { thinkingDisabled = it },
                            )
                            HorizontalDivider(
                                modifier = Modifier.padding(top = 2.dp, bottom = 8.dp),
                                color = Wx.ChipBg,
                            )
                            Row(
                                Modifier.fillMaxWidth(),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically) {
                                    Text(
                                        "备用 AI 服务", fontSize = 13.5.sp, fontWeight = FontWeight.SemiBold,
                                        color = Wx.Text,
                                    )
                                    Spacer(Modifier.width(6.dp))
                                    Text(
                                        "最多 ${MAX_PROVIDER_FALLBACKS} 个", fontSize = 11.5.sp, color = Wx.Sub,
                                    )
                                }
                                Row(
                                    Modifier.clickable { openFallbackPicker() }.padding(vertical = 6.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Text(
                                        "选择备用 AI 服务", fontSize = 12.5.sp, fontWeight = FontWeight.SemiBold,
                                        color = Wx.GreenDark,
                                    )
                                    Spacer(Modifier.width(1.dp))
                                    Text("›", fontSize = 16.sp, color = Wx.GreenDark)
                                }
                            }
                            FlowRow(
                                Modifier.fillMaxWidth().padding(top = 2.dp),
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                verticalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                if (selectedFallbacks.isEmpty()) {
                                    Surface(shape = RoundedCornerShape(999.dp), color = Wx.ChipBg) {
                                        Text(
                                            "0/${MAX_PROVIDER_FALLBACKS}，还没选",
                                            fontSize = 12.sp, color = Wx.Sub,
                                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                                        )
                                    }
                                } else {
                                    selectedFallbacks.forEachIndexed { index, fallbackName ->
                                        FallbackOrderChip(index = index, name = fallbackName) {
                                            selectedFallbacks.remove(fallbackName)
                                        }
                                    }
                                    Text(
                                        "${selectedFallbacks.size}/${MAX_PROVIDER_FALLBACKS}",
                                        fontSize = 11.5.sp, color = Wx.Sub,
                                        modifier = Modifier.padding(start = 1.dp, top = 7.dp),
                                    )
                                }
                            }
                            if (fallbackCandidates.isEmpty()) {
                                Text(
                                    if (isNew) "还没有其他已保存的 AI 服务；保存后可以再回来添加备用。"
                                    else "还没有其他已保存的 AI 服务可选。",
                                    fontSize = 11.5.sp, color = Wx.Sub, lineHeight = 16.sp,
                                    modifier = Modifier.padding(start = 2.dp, top = 6.dp),
                                )
                            }
                        }
                    }
                    EditorAdvancedCard(expanded = advanced, onToggle = { advanced = !advanced }) {
                        EditorField("保存名称（高级，一般不用改）", keyEnv, { keyEnv = it })
                        HorizontalDivider(Modifier.padding(top = 9.dp), color = Wx.ChipBg)
                        EditorSwitchRow(
                            title = "模型能按固定格式回答", subtitle = "结构化输出，JSON Schema",
                            checked = schema, onCheckedChange = { schema = it }, showDivider = true,
                        )
                        EditorSwitchRow(
                            title = "使用新版长度设置", subtitle = "max_completion_tokens",
                            checked = completion, onCheckedChange = { completion = it }, showDivider = true,
                        )
                        EditorSwitchRow(
                            title = "显示模型的思考过程（如果服务支持）", subtitle = "原样显示思考内容（reasoning）",
                            checked = reasoning, onCheckedChange = { reasoning = it }, showDivider = true,
                        )
                        EditorField(
                            label = "额外请求设置（一般不用填）", value = headers, onValueChange = { headers = it },
                            placeholder = "X-Custom-Header: value\nX-Another-Header: value",
                            singleLine = false, minLines = 2,
                            headerTrailing = {
                                Text("每行“名称: 值”，不要放 API Key", fontSize = 11.5.sp, color = Wx.Sub)
                            },
                            modifier = Modifier.padding(top = 7.dp),
                        )
                        Text(
                            "API Key 只存在服务器上，优先于服务器原来的配置；手机上不回显、也不保存。",
                            fontSize = 11.sp, lineHeight = 15.sp, color = Wx.Sub,
                            modifier = Modifier.padding(top = 9.dp),
                        )
                    }
                }
                EditorFooter(
                    saveText = if (busy) "保存中…" else "保存",
                    saveEnabled = !busy,
                    onCancel = { onClose(false) },
                    onSave = save@{
                        val t = timeout.toDoubleOrNull()
                        if (t == null || t <= 0) {
                            timeoutErrorShown = true
                            vm.show("等待时间要填正数秒")
                            return@save
                        }
                        if (isNew && name.isBlank()) {
                            vm.show("请给这套 AI 服务起个名字")
                            return@save
                        }
                        busy = true
                        scope.launch {
                            val obj = JSONObject().apply {
                                if (isNew) put("name", name.trim())
                                put("type", type.trim())
                                put("base_url", baseUrl.trim())
                                put("default_model", model.trim())
                                put("api_key_env", keyEnv.trim())
                                put("timeout_s", t)
                                put("supports_json_schema", schema)
                                put("stream", stream)
                                put("max_tokens_field", if (completion) "max_completion_tokens" else "max_tokens")
                                put("reasoning_passthrough", reasoning)
                                put("thinking_disabled", thinkingDisabled)
                                put("extra_headers", parseHeaders(headers))
                                put("fallback_profiles", JSONArray(selectedFallbacks.toList()))
                            }
                            val r = if (isNew) vm.api.createProviderProfile(obj.toString())
                            else vm.api.updateProviderProfile(p!!.name, obj.toString())
                            when (r) {
                                is ApiResult.Success -> {
                                    val key = apiKey.trim()
                                    if (key.isNotEmpty()) {
                                        val target = if (isNew) name.trim() else p!!.name
                                        when (val kr = vm.api.setProfileKey(target, key)) {
                                            is ApiResult.Success -> { vm.show("已保存并填好 API Key"); onClose(true) }
                                            is ApiResult.Failure -> { vm.show("配置已保存，但 API Key 没保存成功：${userErrorText(kr.code, kr.message)}"); onClose(true) }
                                        }
                                    } else { vm.show("已保存"); onClose(true) }
                                }
                                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                            }
                            busy = false
                        }
                    },
                )
            }
        }
    }
    if (fallbackPickerOpen) {
        FallbackPickerDialog(
            selected = pickerDraft.toList(),
            candidates = fallbackCandidates,
            isNew = isNew,
            onToggle = { candidate ->
                val picked = pickerDraft.contains(candidate)
                if (!picked && pickerDraft.size >= MAX_PROVIDER_FALLBACKS) {
                    vm.show("最多只能选 ${MAX_PROVIDER_FALLBACKS} 个备用")
                } else {
                    val next = toggleFallbackProfile(pickerDraft.toList(), candidate)
                    pickerDraft.clear(); pickerDraft.addAll(next)
                }
            },
            onRemove = { candidate -> pickerDraft.remove(candidate) },
            onDismiss = { fallbackPickerOpen = false },
            onDone = {
                selectedFallbacks.clear()
                selectedFallbacks.addAll(normalizeFallbackProfiles(pickerDraft.toList(), p?.name))
                fallbackPickerOpen = false
            },
        )
    }
}
