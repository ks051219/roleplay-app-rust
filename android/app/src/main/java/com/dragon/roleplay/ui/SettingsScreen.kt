package com.dragon.roleplay.ui

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import android.os.SystemClock
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import androidx.navigation.NavHostController
import com.dragon.roleplay.BackgroundRunSettings
import com.dragon.roleplay.R
import com.dragon.roleplay.core.AdultModePolicy
import com.dragon.roleplay.core.AdultUnlockCounter
import com.dragon.roleplay.core.ApiResult
import com.dragon.roleplay.core.LocalServer
import com.dragon.roleplay.core.RoleplayLog
import com.dragon.roleplay.core.TokenStore
import com.dragon.roleplay.data.Character
import com.dragon.roleplay.data.GenerationBudget
import com.dragon.roleplay.data.GenerationSettings
import com.dragon.roleplay.data.Models
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch

@Composable
fun SettingsScreen(vm: AppViewModel, nav: NavHostController) {
    val chars = remember { mutableStateListOf<Character>() }
    val nsfw = remember { mutableStateMapOf<String, Boolean>() }
    val scope = rememberCoroutineScope()
    val currentCid by vm.characterId.collectAsState()
    var identityName by remember { mutableStateOf("我的身份") }
    var identityDesc by remember { mutableStateOf("点击管理用户身份") }
    var adultOpen by remember { mutableStateOf(false) }
    var aboutOpen by remember { mutableStateOf(false) }
    var adultUnlockConfirmOpen by remember { mutableStateOf(false) }
    var hidingAdult by remember { mutableStateOf(false) }
    val unlockCounter = remember { AdultUnlockCounter() }
    val currentChatCid by vm.characterId.collectAsState()
    var globalNsfw by remember { mutableStateOf(true) }
    var jailbreakMode by remember { mutableStateOf("standard") }
    var profanityLevel by remember { mutableStateOf("off") }
    var sexDescription by remember { mutableStateOf("standard") }
    var objectificationLevel by remember { mutableStateOf("off") }
    var profanityWords by remember { mutableStateOf("") }
    var objectificationWords by remember { mutableStateOf("") }
    var autoIntimate by remember { mutableStateOf(true) }
    var adultTrainingLabel by remember { mutableStateOf("默契") }
    var lexiconTarget by remember { mutableStateOf<String?>(null) }
    var lexiconDraft by remember { mutableStateOf("") }
    var changePwdOpen by remember { mutableStateOf(false) }
    var quickPickOpen by remember { mutableStateOf(false) }
    var genOpen by remember { mutableStateOf(false) }
    var appearOpen by remember { mutableStateOf(false) }
    var themeColor by remember { mutableStateOf(ThemeManager.primaryHex) }
    var themeCustomOpen by remember { mutableStateOf(false) }
    var themeHexDraft by remember { mutableStateOf("") }
    val gen by vm.generation.collectAsState()
    val fpEnabled by vm.fingerprintEnabled.collectAsState()
    val uiScale by vm.uiScale.collectAsState()
    val adultUnlocked by vm.adultUnlocked.collectAsState()
    val ctx = LocalContext.current
    var ignoringBattery by remember { mutableStateOf(BackgroundRunSettings.isIgnoringBatteryOptimizations(ctx)) }
    val notifPermission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { ok ->
        if (!ok) vm.show("未开启通知权限；主动消息仍可在应用内查看")
    }

    suspend fun reload() {
        when (val r = vm.api.settings()) {
            is ApiResult.Success -> {
                val st = Models.appSettings(r.body)
                globalNsfw = st.nsfwGlobalEnabled
                jailbreakMode = st.nsfwJailbreakMode
                profanityLevel = st.profanityLevel
                sexDescription = st.sexDescription
                objectificationLevel = st.objectificationLevel
                profanityWords = st.profanityWords
                objectificationWords = st.objectificationWords
                autoIntimate = st.autoIntimate
                adultTrainingLabel = st.adultTrainingLabel
                // 默认锁定：本机未解锁而服务器全局成人开关仍开着时，设置加载时也幂等关闭一次；
                // 失败只提示错误并保留下次重试，不谎报已关闭，不动逐角色开关与任何数据。
                if (AdultModePolicy.shouldDisableGlobal(adultUnlocked, st.nsfwGlobalEnabled)) {
                    when (val p = vm.api.patchSettings(nsfwGlobalEnabled = false)) {
                        is ApiResult.Success -> globalNsfw = false
                        is ApiResult.Failure -> vm.show("关闭全局成人开关失败：${p.code}: ${p.message}")
                    }
                }
            }
            is ApiResult.Failure -> Unit
        }
        if (vm.characters.isEmpty()) {
            when (val r = vm.api.characters()) {
                is ApiResult.Success -> { vm.characters.clear(); vm.characters.addAll(Models.characters(r.body)) }
                is ApiResult.Failure -> { vm.show("${r.code}: ${r.message}"); return }
            }
        }
        chars.clear(); chars.addAll(vm.characters)
        var identityCid = currentCid ?: chars.firstOrNull()?.id
        val personaList = when (val r = vm.api.userPersonas()) {
            is ApiResult.Success -> Models.userPersonas(r.body)
            is ApiResult.Failure -> emptyList()
        }
        val activePersona = if (identityCid != null) {
            when (val r = vm.api.characterPersona(identityCid)) {
                is ApiResult.Success -> Models.userPersona(r.body)
                is ApiResult.Failure -> null
            }
        } else null
        val shown = activePersona ?: personaList.firstOrNull()
        identityName = shown?.name?.takeIf { it.isNotBlank() } ?: "我的身份"
        identityDesc = if (shown != null) "我的身份 · 点击进入" else "点击管理用户身份"
        coroutineScope {
            chars.map { c -> async { c.id to vm.api.growth(c.id) } }
                .awaitAll().forEach { (id, g) ->
                    if (g is ApiResult.Success) {
                        val state = Models.growth(g.body)
                        vm.growthCache[id] = state
                        nsfw[id] = state.nsfwEnabled
                    }
                }
        }
    }
    LaunchedEffect(currentCid, adultUnlocked) { reload() }

    Column(Modifier.fillMaxSize().background(Wx.Bg)) {
        Box(Modifier.fillMaxWidth().height(48.dp).background(Wx.Bg)) {
            TextButton(onClick = { nav.popBackStack() },
                modifier = Modifier.align(Alignment.CenterStart)) { Text("‹", fontSize = 30.sp, color = Wx.Text) }
            Text("设置", fontWeight = FontWeight.SemiBold, fontSize = 16.sp, color = Wx.Text,
                modifier = Modifier.align(Alignment.Center))
        }
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(12.dp)) {
            Row(
                Modifier.fillMaxWidth().padding(bottom = 10.dp).clickable { nav.navigate(Routes.USER_PERSONAS) }
                    .background(Color.White, RoundedCornerShape(18.dp)).padding(14.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(
                    Modifier.size(48.dp).clip(RoundedCornerShape(13.dp)).background(Wx.Green),
                    contentAlignment = Alignment.Center,
                ) { Text(identityName.take(1), color = Color.White, fontSize = 19.sp, fontWeight = FontWeight.Bold) }
                Column(Modifier.weight(1f).padding(start = 12.dp)) {
                    Text(identityName, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
                    Text(identityDesc, fontSize = 11.sp, color = Wx.Sub, maxLines = 1)
                }
                Text("›", fontSize = 18.sp, color = Wx.Sub)
            }

            SectionText("服务")
            Column(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(14.dp))) {
                SetLinkRow("AI 服务设置", "主通道 / 抽取 / 模型") { nav.navigate(Routes.PROVIDERS) }
                SetLinkRow("数据与工具", "导出 / 备份恢复 / 全局搜索") { nav.navigate(Routes.DATA_TOOLS) }
                SetLinkRow("关于我档案", "所有角色共享") { nav.navigate(Routes.ABOUT_ME) }
                HorizontalDivider(color = Color(0xFFF2F2F2))

                Row(
                    Modifier.fillMaxWidth().clickable { genOpen = !genOpen }.padding(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("回复生成", fontSize = 13.5.sp, color = Wx.Text, fontWeight = FontWeight.SemiBold)
                    Spacer(Modifier.weight(1f))
                    Text("采样与上下文", fontSize = 10.5.sp, color = Wx.Sub)
                    Text("›", fontSize = 18.sp, color = Wx.Sub, modifier = Modifier.padding(start = 4.dp))
                }
                if (genOpen) {
                    HorizontalDivider(color = Color(0xFFF2F2F2))
                    Column(Modifier.padding(horizontal = 12.dp)) {
                        Text("只存在这台手机上，下一次聊天生效；没动过的项跟随服务端默认。",
                            fontSize = 10.5.sp, color = Wx.Sub, lineHeight = 15.sp,
                            modifier = Modifier.padding(top = 8.dp))
                        GenSlider("温度", gen.temperature, 0.8f, 0f..2f, "%.2f") { vm.setGeneration(gen.copy(temperature = it)) }
                        GenSlider("Top P", gen.topP, 1f, 0f..1f, "%.2f") { vm.setGeneration(gen.copy(topP = it)) }
                        GenSlider("频率惩罚", gen.frequencyPenalty, 0f, -2f..2f, "%.2f") { vm.setGeneration(gen.copy(frequencyPenalty = it)) }
                        GenSlider("存在惩罚", gen.presencePenalty, 0f, -2f..2f, "%.2f") { vm.setGeneration(gen.copy(presencePenalty = it)) }
                        GenIntSlider("最大回复长度", GenerationBudget.clampMaxTokens(gen.maxTokens, gen.promptBudgetTokens), 800,
                            GenerationBudget.MIN_TOKENS..GenerationBudget.maxTokensCeiling(gen.promptBudgetTokens)) { vm.setGeneration(gen.copy(maxTokens = it)) }
                        GenIntSlider("上下文预算", gen.promptBudgetTokens, GenerationBudget.DEFAULT_PROMPT_BUDGET_UI, GenerationBudget.PROMPT_BUDGET_MIN..GenerationBudget.PROMPT_BUDGET_MAX) { v ->
                            // 调整预算时按服务端上限收敛回复长度；提示词放不下时由服务端自动缩短本轮回复长度。
                            vm.setGeneration(gen.copy(promptBudgetTokens = v, maxTokens = GenerationBudget.clampMaxTokens(gen.maxTokens, v)))
                        }
                        GenIntSlider("历史消息条数", gen.promptHistoryMax, 20, 1..100) { vm.setGeneration(gen.copy(promptHistoryMax = it)) }
                        Row(Modifier.fillMaxWidth().padding(vertical = 2.dp), horizontalArrangement = Arrangement.End) {
                            TextButton(onClick = { vm.setGeneration(GenerationSettings()) }) {
                                Text("全部恢复默认", fontSize = 12.sp, color = Wx.Sub)
                            }
                        }
                    }
                }
                HorizontalDivider(color = Color(0xFFF2F2F2))

                Row(
                    Modifier.fillMaxWidth().clickable {
                        when {
                            chars.isEmpty() -> vm.show("先创建角色")
                            chars.size == 1 -> nav.navigate(Routes.quickReplies(chars.first().id))
                            else -> quickPickOpen = true
                        }
                    }.padding(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("角色快捷回复", fontSize = 13.5.sp, color = Wx.Text, fontWeight = FontWeight.SemiBold)
                    Spacer(Modifier.weight(1f))
                    Text("按角色管理", fontSize = 10.5.sp, color = Wx.Sub)
                    Text("›", fontSize = 18.sp, color = Wx.Sub, modifier = Modifier.padding(start = 4.dp))
                }
                HorizontalDivider(color = Color(0xFFF2F2F2))
                SetLinkRow("正则规则") { nav.navigate(Routes.REGEX_RULES) }
            }

            SectionText("外观")
            Column(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(14.dp))) {
                Row(Modifier.fillMaxWidth().clickable { appearOpen = !appearOpen }.padding(12.dp),
                    verticalAlignment = Alignment.CenterVertically) {
                    Text("界面缩放",
                        fontSize = 13.5.sp, color = Wx.Text, modifier = Modifier.weight(1f))
                    Text("›", fontSize = 18.sp, color = Wx.Sub, modifier = Modifier.padding(start = 4.dp))
                }
                if (appearOpen) {
                    Column(Modifier.padding(horizontal = 12.dp)) {
                        val scalePercent = com.dragon.roleplay.core.UiScaleStore.percentOf(uiScale).toFloat()
                        Slider(
                            value = scalePercent,
                            onValueChange = { vm.setUiScale(com.dragon.roleplay.core.UiScaleStore.scaleForPercent(it)) },
                            valueRange = com.dragon.roleplay.core.UiScaleStore.MIN_PERCENT..
                                com.dragon.roleplay.core.UiScaleStore.MAX_PERCENT,
                            modifier = Modifier.fillMaxWidth(),
                            colors = SliderDefaults.colors(
                                thumbColor = Wx.Green, activeTrackColor = Wx.Green,
                                inactiveTrackColor = Color(0xFFE5E5E5), activeTickColor = Color.White,
                                inactiveTickColor = Color.White,
                            ),
                        )
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                            TextButton(onClick = { vm.setUiScale(com.dragon.roleplay.core.UiScaleStore.DEFAULT_SCALE) }) {
                                Text("恢复默认 100%", fontSize = 12.sp, color = Wx.Sub)
                            }
                        }
                        Text("以当前默认大小作为 100%；滑杆范围约为 70%–130%。",
                            fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(bottom = 4.dp))
                        HorizontalDivider(color = Color(0xFFF2F2F2), modifier = Modifier.padding(vertical = 6.dp))
                        Text("主题色", fontSize = 13.5.sp, color = Wx.Text)
                        Text("默认绿色，可点预设或自定义颜色；立即应用并保存在本机。",
                            fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 2.dp, bottom = 6.dp))
                        Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            listOf("绿" to 0xFF07C160.toInt(), "蓝" to 0xFF3B82F6.toInt(), "紫" to 0xFF8B5CF6.toInt(),
                                "粉" to 0xFFEC4899.toInt(), "橙" to 0xFFF59E0B.toInt(), "灰" to 0xFF6B7280.toInt()).forEach { (name, hex) ->
                                Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.clickable {
                                    ThemeManager.save(ctx, hex); themeColor = hex
                                }) {
                                    Box(Modifier.size(32.dp).clip(CircleShape).background(Color(hex)))
                                    Text(name, fontSize = 10.sp, color = Wx.Sub, modifier = Modifier.padding(top = 3.dp))
                                }
                            }
                        }
                        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                            TextButton(onClick = { themeCustomOpen = !themeCustomOpen; themeHexDraft = "#%06X".format(themeColor and 0xFFFFFF) }) {
                                Text("自定义颜色", fontSize = 11.5.sp, color = Wx.Green)
                            }
                            Text("#%06X".format(themeColor and 0xFFFFFF), fontSize = 10.5.sp, color = Wx.Sub)
                        }
                        if (themeCustomOpen) {
                            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                                WxTextField(value = themeHexDraft, onValueChange = { themeHexDraft = it.take(7) },
                                    placeholder = { Text("#RRGGBB", fontSize = 11.sp) }, singleLine = true,
                                    modifier = Modifier.weight(1f))
                                TextButton(onClick = {
                                    val raw = themeHexDraft.trim().removePrefix("#")
                                    val rgb = raw.takeIf { s ->
                                        s.length == 6 && s.all { it in '0'..'9' || it in 'a'..'f' || it in 'A'..'F' }
                                    }?.toLongOrNull(16)
                                    if (rgb != null) {
                                        val hex = (0xFF000000.toInt()) or rgb.toInt()
                                        ThemeManager.save(ctx, hex); themeColor = hex; themeCustomOpen = false
                                    } else vm.show("颜色格式填 #RRGGBB")
                                }) { Text("应用", fontSize = 12.sp, color = Wx.Green) }
                            }
                        }
                    }
                }
            }

            SectionText("安全与后台")
            Column(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(14.dp))) {
                Row(Modifier.fillMaxWidth().padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text("指纹锁", fontSize = 13.5.sp, color = Wx.Text)
                        Text("只在冷启动时验证一次；设备需已录入指纹", fontSize = 10.5.sp, color = Wx.Sub)
                    }
                    Switch(checked = fpEnabled, onCheckedChange = { want ->
                        if (!want) vm.setFingerprintEnabled(false)
                        else if (!biometricAvailable(ctx)) vm.show("设备未录入指纹或指纹不可用")
                        else {
                            val activity = ctx as? FragmentActivity
                            if (activity == null) vm.show("当前界面不支持指纹验证")
                            else promptBiometric(activity, "开启指纹锁", "验证指纹后开启",
                                onSuccess = { vm.setFingerprintEnabled(true); vm.show("指纹锁已开启") },
                                onFailed = { msg -> vm.show(msg) })
                        }
                    })
                }
                HorizontalDivider(color = Color(0xFFF2F2F2))
                Row(Modifier.fillMaxWidth().padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text("后台运行设置", fontSize = 13.5.sp, color = Wx.Text)
                        Text(if (ignoringBattery) "已允许忽略电池优化；系统清理策略仍可能停止应用"
                            else "未允许忽略电池优化；请按系统提示允许后台运行",
                            fontSize = 10.5.sp, color = Wx.Sub, lineHeight = 15.sp)
                        Row {
                            TextButton(onClick = {
                                RoleplayLog.log(ctx, "KEEPALIVE", "用户打开忽略电池优化设置")
                                vm.show(BackgroundRunSettings.requestIgnoreBatteryOptimization(ctx))
                            }, contentPadding = PaddingValues(0.dp)) { Text("忽略电池优化", fontSize = 11.sp, color = Wx.Green) }
                            TextButton(onClick = { vm.show(BackgroundRunSettings.openAppDetails(ctx)) },
                                contentPadding = PaddingValues(0.dp)) { Text("应用设置/自启动", fontSize = 11.sp, color = Wx.Green) }
                            TextButton(onClick = { ignoringBattery = BackgroundRunSettings.isIgnoringBatteryOptimizations(ctx) },
                                contentPadding = PaddingValues(0.dp)) { Text("刷新", fontSize = 11.sp, color = Wx.Sub) }
                        }
                    }
                }
                HorizontalDivider(color = Color(0xFFF2F2F2))
                Row(Modifier.fillMaxWidth().padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text("主动消息通知", fontSize = 13.5.sp, color = Wx.Text)
                        Text("开启通知权限后，后台每 15 分钟检查一次未读主动消息。", fontSize = 10.5.sp, color = Wx.Sub)
                    }
                    TextButton(onClick = {
                        if (Build.VERSION.SDK_INT >= 33 &&
                            ContextCompat.checkSelfPermission(ctx, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
                            notifPermission.launch(Manifest.permission.POST_NOTIFICATIONS)
                        } else vm.show("通知权限已可用")
                    }) { Text("开启通知", fontSize = 12.sp, color = Wx.Green) }
                }
                HorizontalDivider(color = Color(0xFFF2F2F2))
                SetLinkRow("诊断日志") { nav.navigate(Routes.LOGS) }
            }

            SectionText("账号")
            Column(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(14.dp))) {
                SetLinkRow("修改密码") { changePwdOpen = true }
                HorizontalDivider(color = Color(0xFFF2F2F2))
                SetLinkRow("退出登录") { vm.logout() }
            }
            if (adultUnlocked) {
            Spacer(Modifier.height(22.dp))
            Column(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(14.dp))) {
                Row(
                    Modifier.fillMaxWidth().clickable { adultOpen = !adultOpen }.padding(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("成人内容（18+）", fontSize = 11.5.sp, color = Wx.Sub)
                    Spacer(Modifier.weight(1f))
                    Text(if (adultOpen) "⌃" else "⌄", fontSize = 14.sp, color = Wx.Sub)
                }
                if (adultOpen) {
                    HorizontalDivider(color = Color(0xFFF2F2F2))
                    Row(Modifier.fillMaxWidth().padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text("成人内容 · 全局", fontSize = 13.5.sp, color = Wx.Text)
                            Text("关闭后所有角色都只写非成人内容；开关保存在服务器。",
                                fontSize = 10.5.sp, color = Wx.Sub, lineHeight = 15.sp)
                        }
                        Switch(checked = globalNsfw, onCheckedChange = { v ->
                            val wasEnabled = globalNsfw
                            scope.launch {
                                when (val r = vm.api.patchSettings(nsfwGlobalEnabled = v)) {
                                    is ApiResult.Success -> {
                                        globalNsfw = v
                                        // 方案第7条：从开→关成功后收起成人设置区并重新锁定本机；再次修改需重新解锁。
                                        if (AdultModePolicy.shouldHideAfterGlobalDisabled(wasEnabled, v)) {
                                            adultOpen = false
                                            vm.setAdultUnlocked(false)
                                            vm.show(AdultModePolicy.GLOBAL_DISABLED_HIDDEN_MESSAGE)
                                        }
                                    }
                                    is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                                }
                            }
                        })
                    }
                    HorizontalDivider(color = Color(0xFFF2F2F2))
                    Column(Modifier.padding(horizontal = 12.dp, vertical = 8.dp)) {
                        Text("成人模式第二轴称呼", fontSize = 13.5.sp, color = Wx.Text)
                        Text("只影响界面显示；默认“默契”，也可显示“驯服/臣服”。底层阶段与功能不变。",
                            fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 2.dp, bottom = 6.dp))
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            listOf("默契", "驯服", "臣服").forEach { label ->
                                ModeChip(label, adultTrainingLabel == label) {
                                    scope.launch {
                                        when (val r = vm.api.patchSettings(adultTrainingLabel = label)) {
                                            is ApiResult.Success -> {
                                                adultTrainingLabel = label
                                                vm.refreshStageLabel()
                                            }
                                            is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                                        }
                                    }
                                }
                            }
                        }
                    }
                    HorizontalDivider(color = Color(0xFFF2F2F2))
                    Column(Modifier.padding(horizontal = 12.dp, vertical = 8.dp)) {
                        Text("破甲强度", fontSize = 13.5.sp, color = Wx.Text)
                        Text("关闭=只写非成人内容；标准/强=按档位追加成人向叙事指令。",
                            fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 2.dp, bottom = 6.dp))
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            listOf("off" to "关闭", "standard" to "标准", "strong" to "强").forEach { (mode, label) ->
                                ModeChip(label, jailbreakMode == mode) {
                                    scope.launch {
                                        when (val r = vm.api.patchSettings(nsfwJailbreakMode = mode)) {
                                            is ApiResult.Success -> jailbreakMode = mode
                                            is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                                        }
                                    }
                                }
                            }
                        }
                    }
                    HorizontalDivider(color = Color(0xFFF2F2F2))
                    LevelRow("脏话程度", listOf("off" to "关闭", "light" to "轻度", "medium" to "中等", "heavy" to "重度"),
                        profanityLevel, onPick = { v ->
                            scope.launch {
                                when (val r = vm.api.patchSettings(profanityLevel = v)) {
                                    is ApiResult.Success -> profanityLevel = v
                                    is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                                }
                            }
                        }, extraLabel = "脏话词库", onExtra = {
                            lexiconTarget = "profanity"; lexiconDraft = profanityWords
                        })
                    HorizontalDivider(color = Color(0xFFF2F2F2))
                    LevelRow("性爱描写", listOf("subtle" to "含蓄", "standard" to "标准", "explicit" to "露骨", "detailed" to "极详尽"),
                        sexDescription, onPick = { v ->
                            scope.launch {
                                when (val r = vm.api.patchSettings(sexDescription = v)) {
                                    is ApiResult.Success -> sexDescription = v
                                    is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                                }
                            }
                        })
                    HorizontalDivider(color = Color(0xFFF2F2F2))
                    LevelRow("物化程度", listOf("off" to "关闭", "light" to "轻度", "medium" to "中等", "heavy" to "重度"),
                        objectificationLevel, onPick = { v ->
                            scope.launch {
                                when (val r = vm.api.patchSettings(objectificationLevel = v)) {
                                    is ApiResult.Success -> objectificationLevel = v
                                    is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                                }
                            }
                        }, extraLabel = "物化词库", onExtra = {
                            lexiconTarget = "objectification"; lexiconDraft = objectificationWords
                        })
                    HorizontalDivider(color = Color(0xFFF2F2F2))
                    chars.forEach { c ->
                        val locked = vm.growthCache[c.id]?.nsfwLocked == true
                        Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp),
                            verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Text("${c.name} · 允许成人内容", fontSize = 13.5.sp, color = Wx.Text)
                                Text(
                                    when {
                                        locked -> "未满 18 岁：仅非成人内容，开关已锁定"
                                        nsfw[c.id] == true -> "开：可写成人内容"
                                        else -> "关：只写非成人内容"
                                    },
                                    fontSize = 10.5.sp, color = Wx.Sub,
                                )
                            }
                            Switch(
                                checked = !locked && nsfw[c.id] == true,
                                enabled = !locked,
                                onCheckedChange = { v ->
                                    scope.launch {
                                        when (val r = vm.api.patchCharacter(c.id, nsfwEnabled = v)) {
                                            is ApiResult.Success -> nsfw[c.id] = v
                                            is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                                        }
                                    }
                                },
                            )
                        }
                        HorizontalDivider(color = Color(0xFFF2F2F2))
                    }
                    if (chars.isEmpty()) Text("还没有角色", fontSize = 12.sp, color = Wx.Sub,
                        modifier = Modifier.padding(12.dp))
                    HorizontalDivider(color = Color(0xFFF2F2F2))
                    Column(Modifier.padding(horizontal = 12.dp, vertical = 8.dp)) {
                        Text("关闭全局成人开关并隐藏这台手机上的成人设置；不会删除角色、聊天记录或逐角色开关。",
                            fontSize = 10.5.sp, color = Wx.Sub, lineHeight = 15.sp)
                        TextButton(
                            enabled = !hidingAdult,
                            onClick = {
                                scope.launch {
                                    hidingAdult = true
                                    // 先成功关闭全局成人开关，再清除本机解锁状态；失败时保持现状并提示。
                                    when (val r = vm.api.patchSettings(nsfwGlobalEnabled = false)) {
                                        is ApiResult.Success -> {
                                            globalNsfw = false
                                            vm.setAdultUnlocked(false)
                                            adultOpen = false
                                            vm.show("已重新隐藏成人模式")
                                        }
                                        is ApiResult.Failure -> vm.show("关闭全局成人开关失败：${r.code}: ${r.message}")
                                    }
                                    hidingAdult = false
                                }
                            },
                            contentPadding = PaddingValues(0.dp),
                        ) { Text("重新隐藏成人模式", fontSize = 13.sp, color = Wx.Danger) }
                    }
                }
            }
            }
            Text("密钥保存在服务器（应用内填写的优先于环境变量），不会回显到手机。",
                fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 12.dp, start = 2.dp))
            Spacer(Modifier.height(12.dp))
            Column(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(14.dp))) {
                SetLinkRow("关于", "版本信息") {
                    unlockCounter.reset()
                    aboutOpen = true
                }
            }
            Spacer(Modifier.height(12.dp))
        }
    }

    if (quickPickOpen) {
        WxAlertDialog(
            onDismissRequest = { quickPickOpen = false },
            title = { Text("角色快捷回复") },
            text = {
                Column {
                    chars.forEach { c ->
                        TextButton(
                            onClick = {
                                quickPickOpen = false
                                nav.navigate(Routes.quickReplies(c.id))
                            },
                            modifier = Modifier.fillMaxWidth(),
                        ) { Text(c.name, fontSize = 14.sp, color = Wx.Text) }
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = { quickPickOpen = false }) { Text("关闭", color = Wx.Sub) }
            },
        )
    }

    if (lexiconTarget != null) {
        val target = lexiconTarget!!
        WxAlertDialog(
            onDismissRequest = { lexiconTarget = null },
            title = { Text(if (target == "profanity") "脏话词库" else "物化词库") },
            text = {
                Column {
                    Text("用分号分隔，例如：词一；词二；词三。可混用分号和换行，最多 400 字；只在该程度开启且处于成人场景时生效。",
                        fontSize = 11.sp, color = Wx.Sub)
                    Spacer(Modifier.height(6.dp))
                    // 不在客户端硬切 400 字：由服务器统一整理并按完整词截断。
                    WxTextField(value = lexiconDraft, onValueChange = { lexiconDraft = it },
                        modifier = Modifier.fillMaxWidth().heightIn(min = 140.dp), minLines = 5,
                        placeholder = { Text("例如：词一；词二；词三", fontSize = 12.sp, color = Wx.Sub) })
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    scope.launch {
                        val key = lexiconApiKey(target)
                        val r = if (target == "profanity")
                            vm.api.patchSettings(profanityWords = lexiconDraft)
                        else vm.api.patchSettings(objectificationWords = lexiconDraft)
                        when (r) {
                            is ApiResult.Success -> {
                                // 本地显示以服务器整理后的结果为准；响应不含词库字段时重新 GET 一次设置。
                                val fromPatch = lexiconFieldFromBody(r.body, key)
                                val fromRefresh = if (fromPatch == null) {
                                    (vm.api.settings() as? ApiResult.Success)?.let { lexiconFieldFromBody(it.body, key) }
                                } else null
                                val shown = resolvedLexiconAfterSave(fromPatch, fromRefresh, lexiconDraft)
                                if (target == "profanity") profanityWords = shown else objectificationWords = shown
                                lexiconDraft = shown
                                lexiconTarget = null; vm.show("已保存")
                            }
                            is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                        }
                    }
                }) { Text("保存", color = Wx.Green) }
            },
            dismissButton = {
                Row {
                    TextButton(onClick = {
                        scope.launch {
                            val r = if (target == "profanity") vm.api.patchSettings(profanityWords = "")
                            else vm.api.patchSettings(objectificationWords = "")
                            when (r) {
                                is ApiResult.Success -> {
                                    if (target == "profanity") profanityWords = "" else objectificationWords = ""
                                    lexiconDraft = ""; lexiconTarget = null; vm.show("已清空")
                                }
                                is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                            }
                        }
                    }) { Text("清空", color = Wx.Danger) }
                    TextButton(onClick = { lexiconTarget = null }) { Text("取消", color = Wx.Sub) }
                }
            },
        )
    }

    if (changePwdOpen) {
        var current by remember { mutableStateOf("") }
        var newPwd by remember { mutableStateOf("") }
        var confirm by remember { mutableStateOf("") }
        var busy by remember { mutableStateOf(false) }
        WxAlertDialog(
            onDismissRequest = { if (!busy) changePwdOpen = false },
            title = { Text("修改密码") },
            text = {
                Column {
                    WxTextField(current, { current = it }, label = { Text("原密码") }, singleLine = true,
                        visualTransformation = PasswordVisualTransformation(), modifier = Modifier.fillMaxWidth())
                    Spacer(Modifier.height(6.dp))
                    WxTextField(newPwd, { newPwd = it }, label = { Text("新密码（至少 8 位）") }, singleLine = true,
                        visualTransformation = PasswordVisualTransformation(), modifier = Modifier.fillMaxWidth())
                    Spacer(Modifier.height(6.dp))
                    WxTextField(confirm, { confirm = it }, label = { Text("确认新密码") }, singleLine = true,
                        visualTransformation = PasswordVisualTransformation(), modifier = Modifier.fillMaxWidth())
                    Text("修改成功后旧登录会失效，需要用新密码重新登录。", fontSize = 11.sp, color = Wx.Sub,
                        modifier = Modifier.padding(top = 8.dp))
                }
            },
            confirmButton = {
                TextButton(enabled = !busy && current.isNotBlank() && newPwd.length >= 8 && newPwd == confirm,
                    onClick = {
                        busy = true
                        scope.launch {
                            when (val r = vm.api.changePassword(current, newPwd)) {
                                is ApiResult.Success -> {
                                    // 内嵌服务重启时仍用本机保存的随机密码自动登录；改密成功后同步更新。
                                    val synced = LocalServer.syncPassword(ctx, vm.tokenStore.baseUrl, newPwd)
                                    if (!synced && TokenStore.isLoopbackBaseUrl(vm.tokenStore.baseUrl)) {
                                        RoleplayLog.log(ctx, "LOCAL", "内嵌服务密码同步未命中（当前连接不是本进程内嵌服务）")
                                    }
                                    changePwdOpen = false
                                    vm.show("密码已修改，请重新登录")
                                    vm.logout()
                                    nav.navigate(Routes.LOGIN) { popUpTo(0) { inclusive = true } }
                                }
                                is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                            }
                            busy = false
                        }
                    }) { Text("确认修改", color = Wx.Green) }
            },
            dismissButton = { TextButton(enabled = !busy, onClick = { changePwdOpen = false }) { Text("取消", color = Wx.Sub) } },
        )
    }

    if (aboutOpen) {
        val appVersion = remember {
            runCatching {
                ctx.packageManager.getPackageInfo(ctx.packageName, 0).versionName.orEmpty()
            }.getOrDefault("")
        }
        var backendVersion by remember { mutableStateOf<String?>(null) }
        LaunchedEffect(Unit) {
            backendVersion = when (val r = vm.api.health()) {
                is ApiResult.Success -> Models.healthVersion(r.body)
                is ApiResult.Failure -> null
            }
        }
        WxAlertDialog(
            onDismissRequest = {
                unlockCounter.reset()
                aboutOpen = false
            },
            title = { Text("关于") },
            text = {
                Column(
                    Modifier.fillMaxWidth(),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    backendVersion?.let { version ->
                        Text(
                            "后端版本：$version",
                            fontSize = 14.sp, color = Wx.Text, textAlign = TextAlign.Center,
                            modifier = Modifier.fillMaxWidth().padding(vertical = 6.dp),
                        )
                    }
                    // 仅 App 版本号这一行可连点；前 1–9 下不显示任何成人提示，第 10 下弹确认框。
                    Text(
                        "App 版本号：${appVersion.ifBlank { "—" }}",
                        fontSize = 14.sp, color = Wx.Text, textAlign = TextAlign.Center,
                        modifier = Modifier.fillMaxWidth()
                            .clickable {
                                val taps = unlockCounter.tap(SystemClock.elapsedRealtime())
                                if (taps == AdultUnlockCounter.UNLOCK_TAPS) {
                                    unlockCounter.reset()
                                    aboutOpen = false
                                    adultUnlockConfirmOpen = true
                                }
                            }
                            .padding(vertical = 8.dp),
                    )
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    unlockCounter.reset()
                    aboutOpen = false
                }) { Text("关闭", color = Wx.Sub) }
            },
        )
    }

    if (adultUnlockConfirmOpen) {
        WxAlertDialog(
            onDismissRequest = {
                unlockCounter.reset()
                adultUnlockConfirmOpen = false
            },
            text = {
                Text(
                    "成人模式仅限 18 岁以上使用，是否解锁？",
                    fontSize = 14.sp, color = Wx.Text, textAlign = TextAlign.Center,
                    modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp),
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    unlockCounter.reset()
                    adultUnlockConfirmOpen = false
                    vm.setAdultUnlocked(true)
                    adultOpen = true
                    vm.show("成人模式已解锁")
                }) { Text("解锁", color = Wx.Green) }
            },
            dismissButton = {
                TextButton(onClick = {
                    unlockCounter.reset()
                    adultUnlockConfirmOpen = false
                }) { Text("取消", color = Wx.Sub) }
            },
        )
    }
}

@Composable
private fun SectionText(text: String) {
    Text(text, fontSize = 12.sp, color = Wx.Sub, fontWeight = FontWeight.SemiBold,
        modifier = Modifier.padding(top = 10.dp, bottom = 5.dp, start = 2.dp))
}

private fun modeLabel(mode: String): String = when (mode) {
    "off" -> "关闭"; "strong" -> "强"; else -> "标准"
}

@Composable
private fun ModeChip(label: String, active: Boolean, onClick: () -> Unit) {
    Surface(shape = RoundedCornerShape(14.dp), color = if (active) Wx.Green else Wx.ChipBg,
        modifier = Modifier.clickable(onClick = onClick)) {
        Text(label, fontSize = 12.sp, color = if (active) Color.White else Wx.Text,
            modifier = Modifier.padding(horizontal = 11.dp, vertical = 6.dp))
    }
}

@Composable
private fun LevelRow(label: String, options: List<Pair<String, String>>, value: String,
                     onPick: (String) -> Unit, extraLabel: String? = null, onExtra: (() -> Unit)? = null) {
    Column(Modifier.padding(horizontal = 12.dp, vertical = 8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(label, fontSize = 13.5.sp, color = Wx.Text, modifier = Modifier.weight(1f))
            if (extraLabel != null && onExtra != null) {
                TextButton(onClick = onExtra, contentPadding = PaddingValues(0.dp)) {
                    Text(extraLabel, fontSize = 11.5.sp, color = Wx.Green)
                }
            }
        }
        Row(Modifier.padding(top = 5.dp).horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            options.forEach { (key, text) -> ModeChip(text, value == key) { onPick(key) } }
        }
    }
}

@Composable
private fun GenSlider(label: String, value: Float?, default: Float,
                      range: ClosedFloatingPointRange<Float>, fmt: String,
                      onChange: (Float?) -> Unit) {
    Column(Modifier.padding(horizontal = 12.dp, vertical = 2.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(label, fontSize = 13.5.sp, color = Wx.Text, modifier = Modifier.weight(1f))
            if (value != null) TextButton(onClick = { onChange(null) }) { Text("还原", fontSize = 11.sp, color = Wx.Sub) }
            Text(if (value == null) "默认 ${fmt.format(default)}" else fmt.format(value), fontSize = 11.sp, color = Wx.Sub)
        }
        Slider(value = value ?: default, onValueChange = { onChange(it) }, valueRange = range, modifier = Modifier.fillMaxWidth())
    }
}

@Composable
private fun GenIntSlider(label: String, value: Int?, default: Int, range: IntRange, onChange: (Int?) -> Unit) {
    Column(Modifier.padding(horizontal = 12.dp, vertical = 2.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(label, fontSize = 13.5.sp, color = Wx.Text, modifier = Modifier.weight(1f))
            if (value != null) TextButton(onClick = { onChange(null) }) { Text("还原", fontSize = 11.sp, color = Wx.Sub) }
            Text(if (value == null) "默认 $default" else value.toString(), fontSize = 11.sp, color = Wx.Sub)
        }
        Slider(value = (value ?: default).toFloat(), onValueChange = { onChange(it.toInt()) },
            valueRange = range.first.toFloat()..range.last.toFloat(), modifier = Modifier.fillMaxWidth())
    }
}

internal fun lexiconApiKey(target: String): String =
    if (target == "profanity") "nsfw_profanity_words" else "nsfw_objectification_words"

private fun lexiconFieldFromBody(body: String, key: String): String? = try {
    val o = org.json.JSONObject(body)
    if (o.has(key) && !o.isNull(key)) o.optString(key) else null
} catch (e: Exception) { null }

/**
 * 词库保存成功后本地显示值的纯决策：优先用 PATCH 响应里服务器整理后的字段；
 * 响应不含该字段时用重新 GET 的结果；两者都缺失才回退到原草稿。
 * 空字符串是合法整理结果（清空词库），不得被当成缺失。
 */
internal fun resolvedLexiconAfterSave(fromPatch: String?, fromRefresh: String?, draft: String): String =
    fromPatch ?: fromRefresh ?: draft

@Composable
private fun SetLinkRow(text: String, subtitle: String? = null, onClick: () -> Unit) {
    Row(Modifier.fillMaxWidth().clickable(onClick = onClick).padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text(text, fontSize = 13.5.sp, color = Wx.Text)
            if (subtitle != null) {
                Text(subtitle, fontSize = 10.5.sp, color = Wx.Sub, lineHeight = 15.sp)
            }
        }
        Text("›", fontSize = 16.sp, color = Wx.Sub)
    }
}
