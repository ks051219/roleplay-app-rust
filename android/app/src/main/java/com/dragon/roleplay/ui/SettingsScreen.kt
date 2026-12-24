package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import android.os.SystemClock
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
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
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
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
import com.dragon.roleplay.data.GenerationFieldPolicy
import com.dragon.roleplay.data.GenerationSettings
import com.dragon.roleplay.data.Models
import kotlinx.coroutines.launch
import kotlin.math.roundToInt

@Composable
fun SettingsScreen(vm: AppViewModel, nav: NavHostController) {
    val chars = remember { mutableStateListOf<Character>() }
    val scope = rememberCoroutineScope()
    val currentCid by vm.characterId.collectAsState()
    var identityName by remember { mutableStateOf("我的身份") }
    var identityDesc by remember { mutableStateOf("点击管理我的身份") }
    var adultOpen by remember { mutableStateOf(false) }
    var aboutOpen by remember { mutableStateOf(false) }
    var adultUnlockConfirmOpen by remember { mutableStateOf(false) }
    var hidingAdult by remember { mutableStateOf(false) }
    val unlockCounter = remember { AdultUnlockCounter() }
    val currentChatCid by vm.characterId.collectAsState()
    var globalNsfw by remember { mutableStateOf(true) }
    var jailbreakMode by remember { mutableStateOf("standard") }
    var sexDescription by remember { mutableStateOf("standard") }
    var objectificationLevel by remember { mutableStateOf("off") }
    var objectificationWords by remember { mutableStateOf("") }
    var autoIntimate by remember { mutableStateOf(true) }
    var adultTrainingLabel by remember { mutableStateOf("默契") }
    var lexiconOpen by remember { mutableStateOf(false) }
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
        if (!ok) vm.show("通知还没打开；她主动发来的消息仍可在应用内查看")
    }

    suspend fun reload() {
        when (val r = vm.api.settings()) {
            is ApiResult.Success -> {
                val st = Models.appSettings(r.body)
                globalNsfw = st.nsfwGlobalEnabled
                jailbreakMode = st.nsfwJailbreakMode
                sexDescription = st.sexDescription
                objectificationLevel = st.objectificationLevel
                objectificationWords = st.objectificationWords
                autoIntimate = st.autoIntimate
                adultTrainingLabel = st.adultTrainingLabel
                // 默认锁定：本机未解锁而服务器全局深度内容开关仍开着时，设置加载时也幂等关闭一次；
                // 失败只提示错误并保留下次重试，不谎报已关闭，不动逐角色开关与任何数据。
                if (AdultModePolicy.shouldDisableGlobal(adultUnlocked, st.nsfwGlobalEnabled)) {
                    when (val p = vm.api.patchSettings(nsfwGlobalEnabled = false)) {
                        is ApiResult.Success -> globalNsfw = false
                        is ApiResult.Failure -> vm.show("关闭全局深度内容开关失败：${userErrorText(p.code, p.message)}")
                    }
                }
            }
            is ApiResult.Failure -> Unit
        }
        if (vm.characters.isEmpty()) {
            when (val r = vm.api.characters()) {
                is ApiResult.Success -> { vm.characters.clear(); vm.characters.addAll(Models.characters(r.body)) }
                is ApiResult.Failure -> { vm.show("${userErrorText(r.code, r.message)}"); return }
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
        identityDesc = if (shown != null) "我的身份 · 点击进入" else "点击管理我的身份"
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
                SetLinkRow("AI 服务设置", "聊天用的 AI / 后台整理用的 AI / 模型") { nav.navigate(Routes.PROVIDERS) }
                SetLinkRow("数据与工具", "导出 / 备份恢复 / 全局搜索") { nav.navigate(Routes.DATA_TOOLS) }
                SetLinkRow("关于我", "所有角色共用") { nav.navigate(Routes.ABOUT_ME) }
                HorizontalDivider(color = Color(0xFFF2F2F2))

                Row(
                    Modifier.fillMaxWidth().clickable { genOpen = !genOpen }.padding(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("回复设置", fontSize = 13.5.sp, color = Wx.Text, fontWeight = FontWeight.SemiBold)
                    Spacer(Modifier.weight(1f))
                    Text("怎么回答、能带多少", fontSize = 10.5.sp, color = Wx.Sub)
                    Text("›", fontSize = 18.sp, color = Wx.Sub, modifier = Modifier.padding(start = 4.dp))
                }
                if (genOpen) {
                    HorizontalDivider(color = Color(0xFFF2F2F2))
                    Column(Modifier.padding(horizontal = 12.dp)) {
                        Text("这些设置只保存在这台手机上，下一次聊天生效；没改过的项目使用默认设置。",
                            fontSize = 10.5.sp, color = Wx.Sub, lineHeight = 15.sp,
                            modifier = Modifier.padding(top = 8.dp))
                        GenFloatRow("回答的随机程度（温度）", gen.temperature, 0.8f, GenerationFieldPolicy.TEMPERATURE_RANGE) {
                            vm.setGeneration(gen.copy(temperature = it))
                        }
                        GenFloatRow("用词范围（Top P）", gen.topP, 1f, GenerationFieldPolicy.TOP_P_RANGE) {
                            vm.setGeneration(gen.copy(topP = it))
                        }
                        GenFloatRow("重复用词控制（频率惩罚）", gen.frequencyPenalty, 0f, GenerationFieldPolicy.PENALTY_RANGE) {
                            vm.setGeneration(gen.copy(frequencyPenalty = it))
                        }
                        GenFloatRow("重复话题控制（存在惩罚）", gen.presencePenalty, 0f, GenerationFieldPolicy.PENALTY_RANGE) {
                            vm.setGeneration(gen.copy(presencePenalty = it))
                        }
                        GenIntRow(
                            "单次回复最多多少字",
                            GenerationBudget.clampMaxTokens(gen.maxTokens, gen.promptBudgetTokens),
                            800,
                            GenerationFieldPolicy.intRangeFor("max_tokens", gen.promptBudgetTokens),
                        ) { vm.setGeneration(gen.copy(maxTokens = it)) }
                        GenIntRow(
                            "一次能带多少内容",
                            gen.promptBudgetTokens,
                            GenerationBudget.DEFAULT_PROMPT_BUDGET_UI,
                            GenerationFieldPolicy.intRangeFor("prompt_budget_tokens", gen.promptBudgetTokens),
                        ) { v ->
                            // 调整预算时仍按 GenerationBudget 规则 clamp 最大回复长度；提示词放不下时由服务端自动扩容。
                            if (v != null) vm.setGeneration(GenerationFieldPolicy.applyPromptBudgetUpdate(gen, v))
                            else vm.setGeneration(gen.copy(promptBudgetTokens = null, maxTokens = GenerationBudget.clampMaxTokens(gen.maxTokens, null)))
                        }
                        GenIntRow("会参考最近多少条消息", gen.promptHistoryMax, 20, GenerationFieldPolicy.HISTORY_RANGE) {
                            vm.setGeneration(gen.copy(promptHistoryMax = it))
                        }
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
                    Text("快捷回复", fontSize = 13.5.sp, color = Wx.Text, fontWeight = FontWeight.SemiBold)
                    Spacer(Modifier.weight(1f))
                    Text("按角色管理", fontSize = 10.5.sp, color = Wx.Sub)
                    Text("›", fontSize = 18.sp, color = Wx.Sub, modifier = Modifier.padding(start = 4.dp))
                }
                HorizontalDivider(color = Color(0xFFF2F2F2))
                SetLinkRow("文字替换规则（正则）") { nav.navigate(Routes.REGEX_RULES) }
            }

            SectionText("外观")
            Column(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(14.dp))) {
                Row(Modifier.fillMaxWidth().clickable { appearOpen = !appearOpen }.padding(12.dp),
                    verticalAlignment = Alignment.CenterVertically) {
                    Text("文字和界面大小",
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
                        Text("以现在的默认大小为 100%，可以调到约 70%–130%。",
                            fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(bottom = 4.dp))
                        HorizontalDivider(color = Color(0xFFF2F2F2), modifier = Modifier.padding(vertical = 6.dp))
                        Text("主题色", fontSize = 13.5.sp, color = Wx.Text)
                        Text("默认绿色，可以点预设或自己选颜色；马上生效并保存在手机上。",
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
                                    placeholder = { Text("如 #3A8F6B", fontSize = 11.sp) }, singleLine = true,
                                    modifier = Modifier.weight(1f))
                                TextButton(onClick = {
                                    val raw = themeHexDraft.trim().removePrefix("#")
                                    val rgb = raw.takeIf { s ->
                                        s.length == 6 && s.all { it in '0'..'9' || it in 'a'..'f' || it in 'A'..'F' }
                                    }?.toLongOrNull(16)
                                    if (rgb != null) {
                                        val hex = (0xFF000000.toInt()) or rgb.toInt()
                                        ThemeManager.save(ctx, hex); themeColor = hex; themeCustomOpen = false
                                    } else vm.show("请填类似 #3A8F6B 的颜色代码")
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
                        Text("每次重新打开应用时验证一次；手机需要先录好指纹", fontSize = 10.5.sp, color = Wx.Sub)
                    }
                    Switch(checked = fpEnabled, onCheckedChange = { want ->
                        if (!want) vm.setFingerprintEnabled(false)
                        else if (!biometricAvailable(ctx)) vm.show("手机还没录指纹，或指纹用不了")
                        else {
                            val activity = ctx as? FragmentActivity
                            if (activity == null) vm.show("当前页面不能验证指纹")
                            else promptBiometric(activity, "开启指纹锁", "验证指纹后开启",
                                onSuccess = { vm.setFingerprintEnabled(true); vm.show("指纹锁已开启") },
                                onFailed = { msg -> vm.show(msg) })
                        }
                    })
                }
                HorizontalDivider(color = Color(0xFFF2F2F2))
                Row(Modifier.fillMaxWidth().padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text("后台保持运行", fontSize = 13.5.sp, color = Wx.Text)
                        Text(if (ignoringBattery) "已允许后台保持运行；系统清理时仍可能关闭应用"
                            else "还没允许后台保持运行，请按系统提示打开",
                            fontSize = 10.5.sp, color = Wx.Sub, lineHeight = 15.sp)
                        Row {
                            TextButton(onClick = {
                                RoleplayLog.log(ctx, "KEEPALIVE", "用户打开后台保持运行设置")
                                vm.show(BackgroundRunSettings.requestIgnoreBatteryOptimization(ctx))
                            }, contentPadding = PaddingValues(0.dp)) { Text("允许后台保持运行（忽略电池优化）", fontSize = 11.sp, color = Wx.Green) }
                            TextButton(onClick = { vm.show(BackgroundRunSettings.openAppDetails(ctx)) },
                                contentPadding = PaddingValues(0.dp)) { Text("系统设置里的自启动", fontSize = 11.sp, color = Wx.Green) }
                            TextButton(onClick = { ignoringBattery = BackgroundRunSettings.isIgnoringBatteryOptimizations(ctx) },
                                contentPadding = PaddingValues(0.dp)) { Text("刷新", fontSize = 11.sp, color = Wx.Sub) }
                        }
                    }
                }
                HorizontalDivider(color = Color(0xFFF2F2F2))
                Row(Modifier.fillMaxWidth().padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text("她主动发来的消息通知", fontSize = 13.5.sp, color = Wx.Text)
                        Text("打开通知后，后台每 15 分钟查看一次有没有她发来的新消息。", fontSize = 10.5.sp, color = Wx.Sub)
                    }
                    TextButton(onClick = {
                        if (Build.VERSION.SDK_INT >= 33 &&
                            ContextCompat.checkSelfPermission(ctx, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
                            notifPermission.launch(Manifest.permission.POST_NOTIFICATIONS)
                        } else vm.show("通知已可用")
                    }) { Text("打开通知", fontSize = 12.sp, color = Wx.Green) }
                }
                HorizontalDivider(color = Color(0xFFF2F2F2))
                SetLinkRow("诊断日志（给技术人员看）") { nav.navigate(Routes.LOGS) }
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
                    Text("深度内容", fontSize = 11.5.sp, color = Wx.Sub)
                    Spacer(Modifier.weight(1f))
                    Text(if (adultOpen) "⌃" else "⌄", fontSize = 14.sp, color = Wx.Sub)
                }
                if (adultOpen) {
                    HorizontalDivider(color = Color(0xFFF2F2F2))
                    Row(Modifier.fillMaxWidth().padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text("深度内容（全局）", fontSize = 13.5.sp, color = Wx.Text)
                            Text("关闭后，所有角色都只写普通内容；这个开关保存在服务器上。",
                                fontSize = 10.5.sp, color = Wx.Sub, lineHeight = 15.sp)
                        }
                        Switch(checked = globalNsfw, onCheckedChange = { v ->
                            val wasEnabled = globalNsfw
                            scope.launch {
                                when (val r = vm.api.patchSettings(nsfwGlobalEnabled = v)) {
                                    is ApiResult.Success -> {
                                        globalNsfw = v
                                        // 方案第7条：从开→关成功后收起深度内容设置区并重新锁定本机；再次修改需重新解锁。
                                        if (AdultModePolicy.shouldHideAfterGlobalDisabled(wasEnabled, v)) {
                                            adultOpen = false
                                            vm.setAdultUnlocked(false)
                                            vm.show(AdultModePolicy.GLOBAL_DISABLED_HIDDEN_MESSAGE)
                                        }
                                    }
                                    is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                                }
                            }
                        })
                    }
                    HorizontalDivider(color = Color(0xFFF2F2F2))
                    Column(Modifier.padding(horizontal = 12.dp, vertical = 8.dp)) {
                        Text("另一条成长阶段的显示名", fontSize = 13.5.sp, color = Wx.Text)
                        Text("只影响界面上显示的文字，不影响实际内容和进度。",
                            fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 2.dp, bottom = 6.dp))
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            listOf("默契").forEach { label ->
                                ModeChip(label, true) {
                                    scope.launch {
                                        when (val r = vm.api.patchSettings(adultTrainingLabel = label)) {
                                            is ApiResult.Success -> {
                                                adultTrainingLabel = label
                                                vm.refreshStageLabel()
                                            }
                                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                                        }
                                    }
                                }
                            }
                        }
                    }
                    HorizontalDivider(color = Color(0xFFF2F2F2))
                    Column(Modifier.padding(horizontal = 12.dp, vertical = 8.dp)) {
                        Text("表达强度", fontSize = 13.5.sp, color = Wx.Text)
                        Text("关闭＝不额外加设定，也不加入角色卡补充指令（PHI）；标准 / 强＝只在小剧场里按档位加设定；普通聊天不加这些设定。",
                            fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 2.dp, bottom = 6.dp))
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            listOf("off" to "关闭", "standard" to "标准", "strong" to "强").forEach { (mode, label) ->
                                ModeChip(label, jailbreakMode == mode) {
                                    scope.launch {
                                        when (val r = vm.api.patchSettings(nsfwJailbreakMode = mode)) {
                                            is ApiResult.Success -> jailbreakMode = mode
                                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                                        }
                                    }
                                }
                            }
                        }
                    }
                    HorizontalDivider(color = Color(0xFFF2F2F2))
                    LevelRow("描写程度", listOf("subtle" to "含蓄", "standard" to "标准", "card" to "按角色卡"),
                        sexDescription, onPick = { v ->
                            scope.launch {
                                when (val r = vm.api.patchSettings(sexDescription = v)) {
                                    is ApiResult.Success -> sexDescription = v
                                    is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                                }
                            }
                        })
                    HorizontalDivider(color = Color(0xFFF2F2F2))
                    LevelRow("场景用语", listOf("off" to "关闭", "light" to "轻度", "card" to "按角色卡"),
                        objectificationLevel, onPick = { v ->
                            scope.launch {
                                when (val r = vm.api.patchSettings(objectificationLevel = v)) {
                                    is ApiResult.Success -> objectificationLevel = v
                                    is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                                }
                            }
                        }, extraLabel = "场景用语词库", onExtra = {
                            lexiconOpen = true; lexiconDraft = objectificationWords
                        })
                    HorizontalDivider(color = Color(0xFFF2F2F2))
                    SetLinkRow("按角色管理", "管理每个角色的深度内容开关和角色卡补充指令（PHI）") {
                        nav.navigate(Routes.ADULT_CHARACTERS)
                    }
                    HorizontalDivider(color = Color(0xFFF2F2F2))
                    Column(Modifier.padding(horizontal = 12.dp, vertical = 8.dp)) {
                        Text("关闭全局深度内容开关并隐藏这台手机上的深度内容设置；不会删除角色、聊天、记忆或逐角色开关。",
                            fontSize = 10.5.sp, color = Wx.Sub, lineHeight = 15.sp)
                        TextButton(
                            enabled = !hidingAdult,
                            onClick = {
                                scope.launch {
                                    hidingAdult = true
                                    // 先成功关闭全局深度内容开关，再清除本机解锁状态；失败时保持现状并提示。
                                    when (val r = vm.api.patchSettings(nsfwGlobalEnabled = false)) {
                                        is ApiResult.Success -> {
                                            globalNsfw = false
                                            vm.setAdultUnlocked(false)
                                            adultOpen = false
                                            vm.show("已隐藏深度内容设置")
                                        }
                                        is ApiResult.Failure -> vm.show("关闭全局深度内容开关失败：${userErrorText(r.code, r.message)}")
                                    }
                                    hidingAdult = false
                                }
                            },
                            contentPadding = PaddingValues(0.dp),
                        ) { Text("隐藏深度内容设置", fontSize = 13.sp, color = Wx.Danger) }
                    }
                }
            }
            }
            Text("API Key 保存在服务器上（应用里填的优先于服务器原来的配置），手机上不会显示。",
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
            title = { Text("快捷回复") },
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

    if (lexiconOpen) {
        WxAlertDialog(
            onDismissRequest = { lexiconOpen = false },
            title = { Text("场景用语词库") },
            text = {
                Column {
                    Text("用分号隔开，例如“词一；词二；词三”，也可以换行，最多 400 字；只在小剧场且用词尺度为轻度时使用。",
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
                        val key = "nsfw_objectification_words"
                        val r = vm.api.patchSettings(objectificationWords = lexiconDraft)
                        when (r) {
                            is ApiResult.Success -> {
                                // 本地显示以服务器整理后的结果为准；响应不含词库字段时重新 GET 一次设置。
                                val fromPatch = lexiconFieldFromBody(r.body, key)
                                val fromRefresh = if (fromPatch == null) {
                                    (vm.api.settings() as? ApiResult.Success)?.let { lexiconFieldFromBody(it.body, key) }
                                } else null
                                val shown = resolvedLexiconAfterSave(fromPatch, fromRefresh, lexiconDraft)
                                objectificationWords = shown
                                lexiconDraft = shown
                                lexiconOpen = false; vm.show("已保存")
                            }
                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                        }
                    }
                }) { Text("保存", color = Wx.Green) }
            },
            dismissButton = {
                Row {
                    TextButton(onClick = {
                        scope.launch {
                            val r = vm.api.patchSettings(objectificationWords = "")
                            when (r) {
                                is ApiResult.Success -> {
                                    objectificationWords = ""
                                    lexiconDraft = ""; lexiconOpen = false; vm.show("已清空")
                                }
                                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                            }
                        }
                    }) { Text("清空", color = Wx.Danger) }
                    TextButton(onClick = { lexiconOpen = false }) { Text("取消", color = Wx.Sub) }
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
                    WxTextField(current, { current = it }, label = { Text("当前密码") }, singleLine = true,
                        visualTransformation = PasswordVisualTransformation(), modifier = Modifier.fillMaxWidth())
                    Spacer(Modifier.height(6.dp))
                    WxTextField(newPwd, { newPwd = it }, label = { Text("新密码（至少 8 位）") }, singleLine = true,
                        visualTransformation = PasswordVisualTransformation(), modifier = Modifier.fillMaxWidth())
                    Spacer(Modifier.height(6.dp))
                    WxTextField(confirm, { confirm = it }, label = { Text("再输一次新密码") }, singleLine = true,
                        visualTransformation = PasswordVisualTransformation(), modifier = Modifier.fillMaxWidth())
                    Text("修改成功后旧的登录会失效，需要用新密码重新登录。", fontSize = 11.sp, color = Wx.Sub,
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
                                        RoleplayLog.log(ctx, "LOCAL", "当前连接的是外部服务器，密码没有在这里同步，请用新密码重新登录。")
                                    }
                                    changePwdOpen = false
                                    vm.show("密码已修改，请重新登录")
                                    vm.logout()
                                    nav.navigate(Routes.LOGIN) { popUpTo(0) { inclusive = true } }
                                }
                                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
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
                            "服务版本：$version",
                            fontSize = 14.sp, color = Wx.Text, textAlign = TextAlign.Center,
                            modifier = Modifier.fillMaxWidth().padding(vertical = 6.dp),
                        )
                    }
                    // 仅 App 版本号这一行可连点；前 1–9 下不显示任何深度内容提示，第 10 下弹确认框。
                    Text(
                        "应用版本：${appVersion.ifBlank { "—" }}",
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
                    "深度内容仅限 18 岁以上使用，是否解锁？",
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
                    vm.show("深度内容已解锁")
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
private fun GenFloatRow(
    label: String, value: Float?, default: Float,
    range: ClosedFloatingPointRange<Float>, onChange: (Float?) -> Unit,
) {
    val current = (value ?: default).coerceIn(range.start, range.endInclusive)
    var draft by remember(label, current) { mutableStateOf(GenerationFieldPolicy.formatFloat(current)) }
    LaunchedEffect(current) { draft = GenerationFieldPolicy.formatFloat(current) }
    fun commit() {
        val parsed = GenerationFieldPolicy.parseClampedFloat(draft, range)
        if (parsed == null) draft = GenerationFieldPolicy.formatFloat(current)
        else {
            draft = GenerationFieldPolicy.formatFloat(parsed)
            onChange(parsed)
        }
    }
    Column(Modifier.padding(horizontal = 12.dp, vertical = 1.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(label, fontSize = 13.5.sp, color = Wx.Text)
            Spacer(Modifier.width(6.dp))
            Text("默认 ${GenerationFieldPolicy.formatFloat(default)}", fontSize = 10.5.sp, color = Wx.Sub)
            Spacer(Modifier.weight(1f))
            if (value != null) {
                Text("还原", fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.clickable {
                    draft = GenerationFieldPolicy.formatFloat(default)
                    onChange(null)
                }.padding(2.dp))
            }
        }
        Row(Modifier.fillMaxWidth().padding(top = 1.dp), verticalAlignment = Alignment.CenterVertically) {
            CompactGenSlider(
                value = current,
                range = range,
                onChange = { onChange(GenerationFieldPolicy.round2(it)) },
                modifier = Modifier.weight(1f).height(20.dp),
            )
            Spacer(Modifier.width(10.dp))
            GenNumberInput(draft, { draft = it }, { commit() }, decimal = true)
        }
    }
}

@Composable
private fun GenIntRow(
    label: String, value: Int?, default: Int, range: IntRange, onChange: (Int?) -> Unit,
) {
    val current = (value ?: default).coerceIn(range.first, range.last)
    var draft by remember(label, current) { mutableStateOf(current.toString()) }
    LaunchedEffect(current) { draft = current.toString() }
    fun commit() {
        val parsed = GenerationFieldPolicy.parseClampedInt(draft, range)
        if (parsed == null) draft = current.toString()
        else {
            draft = parsed.toString()
            onChange(parsed)
        }
    }
    Column(Modifier.padding(horizontal = 12.dp, vertical = 1.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(label, fontSize = 13.5.sp, color = Wx.Text)
            Spacer(Modifier.width(6.dp))
            Text("默认 $default · 范围 ${range.first}–${range.last}", fontSize = 10.5.sp, color = Wx.Sub)
            Spacer(Modifier.weight(1f))
            if (value != null) {
                Text("还原", fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.clickable {
                    draft = default.toString()
                    onChange(null)
                }.padding(2.dp))
            }
        }
        Row(Modifier.fillMaxWidth().padding(top = 1.dp), verticalAlignment = Alignment.CenterVertically) {
            CompactGenSlider(
                value = current.toFloat(),
                range = range.first.toFloat()..range.last.toFloat(),
                onChange = { onChange(it.roundToInt().coerceIn(range.first, range.last)) },
                modifier = Modifier.weight(1f).height(20.dp),
            )
            Spacer(Modifier.width(10.dp))
            GenNumberInput(draft, { draft = it }, { commit() }, decimal = false)
        }
    }
}

@Composable
private fun CompactGenSlider(
    value: Float, range: ClosedFloatingPointRange<Float>,
    onChange: (Float) -> Unit, modifier: Modifier = Modifier,
) {
    val density = LocalDensity.current
    val thumbRadius = with(density) { 6.dp.toPx() }
    val trackWidth = with(density) { 3.dp.toPx() }
    var widthPx by remember { mutableStateOf(0f) }
    val span = (range.endInclusive - range.start).coerceAtLeast(0.0001f)
    fun fractionFor(x: Float): Float {
        val start = thumbRadius
        val end = (widthPx - thumbRadius).coerceAtLeast(start + 1f)
        return ((x - start) / (end - start)).coerceIn(0f, 1f)
    }
    fun update(x: Float) {
        if (widthPx <= 0f) return
        onChange((range.start + fractionFor(x) * span).coerceIn(range.start, range.endInclusive))
    }
    Canvas(
        Modifier.then(modifier).height(20.dp)
            .onSizeChanged { widthPx = it.width.toFloat() }
            .pointerInput(range, widthPx) { detectTapGestures { update(it.x) } }
            .pointerInput(range, widthPx) {
                detectDragGestures { change, _ ->
                    change.consume()
                    update(change.position.x)
                }
            },
    ) {
        if (size.width <= 0f) return@Canvas
        val centerY = size.height / 2f
        val start = thumbRadius
        val end = (size.width - thumbRadius).coerceAtLeast(start + 1f)
        val fraction = ((value - range.start) / span).coerceIn(0f, 1f)
        val thumbX = start + (end - start) * fraction
        drawLine(Color(0xFFE5E5E5), Offset(start, centerY), Offset(end, centerY), strokeWidth = trackWidth, cap = StrokeCap.Round)
        drawLine(Wx.Green, Offset(start, centerY), Offset(thumbX, centerY), strokeWidth = trackWidth, cap = StrokeCap.Round)
        drawCircle(Wx.Green, radius = thumbRadius, center = Offset(thumbX, centerY))
    }
}

@Composable
private fun GenNumberInput(
    text: String, onTextChange: (String) -> Unit, onCommit: () -> Unit, decimal: Boolean,
) {
    val focusManager = LocalFocusManager.current
    var hadFocus by remember { mutableStateOf(false) }
    val keyboard = KeyboardOptions(
        keyboardType = if (decimal) KeyboardType.Decimal else KeyboardType.Number,
        imeAction = ImeAction.Done,
    )
    BasicTextField(
        value = text,
        onValueChange = { input ->
            // 允许数字、小数点和负号，其它字符不进入输入框。
            val filtered = input.filter { it.isDigit() || it == '.' || it == '-' }.take(10)
            onTextChange(filtered)
        },
        singleLine = true,
        textStyle = androidx.compose.ui.text.TextStyle(fontSize = 12.sp, color = Wx.Text, textAlign = TextAlign.End),
        keyboardOptions = keyboard,
        keyboardActions = KeyboardActions(onDone = {
            hadFocus = false
            onCommit()
            focusManager.clearFocus()
        }),
        modifier = Modifier.width(58.dp).height(26.dp)
            .onFocusChanged { state ->
                if (state.isFocused) hadFocus = true
                else if (hadFocus) {
                    hadFocus = false
                    onCommit()
                }
            }
            .border(1.dp, Color(0xFFDADADA), RoundedCornerShape(6.dp))
            .padding(horizontal = 6.dp),
        decorationBox = { inner ->
            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.CenterEnd) { inner() }
        },
    )
}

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
