package com.dragon.roleplay.ui

import android.content.Context
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.basicMarquee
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
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavHostController
import com.dragon.roleplay.R
import com.dragon.roleplay.core.ApiResult
import com.dragon.roleplay.core.AvatarStore
import com.dragon.roleplay.data.CharacterState
import com.dragon.roleplay.data.GrowthState
import com.dragon.roleplay.data.GrowthAxis
import com.dragon.roleplay.data.Memory
import com.dragon.roleplay.data.Models
import com.dragon.roleplay.data.TrainingEvent
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

private data class GrowthFeature(val key: String, val title: String, val sub: String, val badge: String, val route: String)

private val GrowthFields = listOf(
    "traits" to "性格", "values" to "看重的东西", "fears" to "怕的东西",
    "habits" to "习惯", "speech_style" to "说话方式", "boundaries" to "底线",
    "relationships" to "关系", "goals" to "目标", "knowledge_limits" to "知识边界",
)

@Composable
fun GrowthScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    LaunchedEffect(cid) { vm.selectCharacter(cid) }
    LaunchedEffect(Unit) {
        if (vm.characters.isEmpty()) {
            when (val r = vm.api.characters()) {
                is ApiResult.Success -> {
                    val list = withContext(Dispatchers.Default) { Models.characters(r.body) }
                    vm.characters.clear(); vm.characters.addAll(list)
                }
                is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
            }
        }
    }
    key(cid) { GrowthContent(vm, nav, cid) }
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalFoundationApi::class)
@Composable
private fun GrowthContent(vm: AppViewModel, nav: NavHostController, cid: String) {
    var growth by remember { mutableStateOf<GrowthState?>(null) }
    val charName = vm.characterName(cid)
    var personaVersion by remember { mutableStateOf(0) }
    val memories = remember { mutableStateListOf<Memory>() }
    val events = remember { mutableStateListOf<TrainingEvent>() }
    var showTraining by remember { mutableStateOf(false) }
    var showReset by remember { mutableStateOf(false) }
    var showBranch by remember { mutableStateOf(false) }
    var showDelete by remember { mutableStateOf(false) }
    var showAvatar by rememberSaveable { mutableStateOf(false) }
    var showEvents by remember { mutableStateOf(false) }
    var relationEditOpen by remember { mutableStateOf(false) }
    var ageEditOpen by remember { mutableStateOf(false) }
    var ageEditText by remember { mutableStateOf("") }
    var editStage by remember { mutableStateOf("初识") }
    var editUserRelation by remember { mutableStateOf("") }
    var heartEditOpen by remember { mutableStateOf(false) }
    var guideEditOpen by remember { mutableStateOf(false) }
    var axisEditKey by remember { mutableStateOf<String?>(null) }
    var editAxisName by remember { mutableStateOf("") }
    var editAxisStages by remember { mutableStateOf(listOf<Pair<String, String>>()) }
    var favoriteOpen by remember { mutableStateOf(false) }
    var growthTab by rememberSaveable { mutableStateOf(0) }
    var axisPickerOpen by remember { mutableStateOf(false) }
    var userPersonaName by remember(cid) { mutableStateOf("对方") }
    var charState by remember(cid) { mutableStateOf(CharacterState()) }
    var diaryCount by remember(cid) { mutableStateOf(0) }
    val ctx = LocalContext.current
    val prefs = remember { ctx.getSharedPreferences("growth_ui", Context.MODE_PRIVATE) }
    var favorites by remember(cid) { mutableStateOf((prefs.getString("favorites", "goals,diary,summaries,world") ?: "goals,diary,summaries,world").split(",").filter { it.isNotBlank() }.toSet()) }
    val scope = rememberCoroutineScope()
    val nsfwActive = growth?.nsfwActive == true
    val customAxes = growth?.growthAxes
    val trainingAxis = customAxes?.training
    val heartAxis = customAxes?.heart
    val relationAxis = customAxes?.relation
    val relationCustom = nsfwActive && relationAxis?.custom == true && relationAxis.stages.size == 5
    val relationStagesDisplay = if (relationCustom) relationAxis!!.stages.map { it.name } else StageLabels.relationStages()
    val relationAxisName = if (relationCustom && relationAxis?.name?.isNotBlank() == true) relationAxis.name else StageLabels.RELATION_AXIS
    val relationIdx = (growth?.relationStageIndex ?: 0).coerceIn(0, 4)
    val relationDisplay = if (relationCustom) relationStagesDisplay.getOrElse(relationIdx) { growth?.relationStage ?: "初识" } else StageLabels.relation(growth?.relationStage ?: "初识")
    val trainingCustom = nsfwActive && trainingAxis?.custom == true && !trainingAxis.stages.isNullOrEmpty()
    val heartCustom = nsfwActive && heartAxis?.custom == true && !heartAxis.stages.isNullOrEmpty()
    val trainingStages = if (trainingCustom) trainingAxis!!.stages.map { it.name } else StageLabels.stages(vm.adultTrainingLabel, nsfwActive)
    val axisName = if (trainingCustom && trainingAxis?.name?.isNotBlank() == true) trainingAxis.name else StageLabels.axis(vm.adultTrainingLabel, nsfwActive)
    val trainingIdx = ((growth?.trainingStageIndex ?: 0).coerceIn(0, (trainingStages.size - 1).coerceAtLeast(0)))
    val trainDisplay = if (trainingCustom) trainingStages.getOrElse(trainingIdx) { growth?.trainingStage ?: "默契" } else StageLabels.stage(growth?.trainingStage ?: "未服", vm.adultTrainingLabel, nsfwActive)
    val guideAxis = customAxes?.guide
    val guideCustom = guideAxis?.custom == true && !guideAxis.stages.isNullOrEmpty()
    val heartStages = if (heartCustom) heartAxis!!.stages.map { it.name } else listOf("紧闭着", "留着缝", "试着打开", "暂不设防", "坦然敞开")
    val heartAxisName = if (heartCustom && heartAxis?.name?.isNotBlank() == true) heartAxis.name else "心门"
    val heartIdx = ((growth?.heartDefenseStageIndex ?: heartStages.indexOf(growth?.heartDefenseStage ?: "紧闭着").coerceAtLeast(0)).coerceIn(0, (heartStages.size - 1).coerceAtLeast(0)))
    val heartDisplay = if (heartCustom) heartStages.getOrElse(heartIdx) { growth?.heartDefenseStage ?: "紧闭着" } else heartStages.getOrElse(heartIdx) { growth?.heartDefenseStage ?: "紧闭着" }
    val guideStages = if (guideCustom) guideAxis!!.stages.map { it.name } else listOf("未动心", "留意", "心动", "失守", "主动靠近", "完全攻略")
    val guideAxisName = if (guideCustom && guideAxis?.name?.isNotBlank() == true) guideAxis.name else "攻略进度"
    val guideIdx = ((growth?.guideStageIndex ?: 0).coerceIn(0, (guideStages.size - 1).coerceAtLeast(0)))
    val guideDisplay = guideStages.getOrElse(guideIdx) { "未动心" }
    val featureCatalog = remember(cid, personaVersion, memories.size) { listOf(
        GrowthFeature("goals", "成长目标", "目标板", "目", Routes.growthGoals(cid)),
        GrowthFeature("weekly", "成长周报", "近 7 天", "报", Routes.weeklyReport(cid)),
        GrowthFeature("summaries", "前情提要", "章节摘要", "提", Routes.summaries(cid)),
        GrowthFeature("album", "名场面回忆册", "收藏", "藏", Routes.album(cid)),
        GrowthFeature("diary", "角色日记", "手账", "记", Routes.diaries(cid)),
        GrowthFeature("state", "状态与生活线", "编辑", "态", Routes.characterState(cid)),
        GrowthFeature("life", "此刻与生活线", "作息 / 当前状态", "活", Routes.life(cid)),
        GrowthFeature("relations", "角色关系网", "独立关系", "网", Routes.relations(cid)),
        GrowthFeature("statevars", "状态变量", "白名单", "量", Routes.stateVars(cid)),
        GrowthFeature("storysaves", "剧情存档", "分支 / 存档点", "存", Routes.storySaves(cid)),
        GrowthFeature("events", "成长事件", "时间线", "历", Routes.growthEvents(cid)),
        GrowthFeature("milestones", "共同纪念日", "里程碑", "念", Routes.milestones(cid)),
        GrowthFeature("invitations", "邀约与小事件", "主动提起", "邀", Routes.invitations(cid)),
        GrowthFeature("conflicts", "争执与和好", "记录", "争", Routes.conflicts(cid)),
        GrowthFeature("persona", "当前人格", "v$personaVersion", "格", Routes.persona(cid)),
        GrowthFeature("addresses", "称呼成长", "按阶段设置", "称", Routes.addressTerms(cid)),
        GrowthFeature("unlocks", "感情阶段解锁", "查看", "锁", Routes.relationUnlocks(cid)),
        GrowthFeature("memories", "记忆", "${memories.size} 条", "忆", Routes.memories(cid)),
        GrowthFeature("world", "世界书", "打开", "书", Routes.world(cid)),
        GrowthFeature("settings", "设置", "内容模式 / 模型", "设", Routes.SETTINGS),
    ) }

    fun openAxisEditor(key: String) {
        axisEditKey = key
        when (key) {
            "relation" -> {
                editAxisName = if (relationAxis?.custom == true) relationAxis.name else relationAxisName
                editAxisStages = if (relationAxis?.custom == true) relationAxis.stages.map { it.name to it.desc } else relationStagesDisplay.map { it to "" }
            }
            "training" -> {
                editAxisName = if (trainingAxis?.custom == true) trainingAxis.name else axisName
                editAxisStages = if (trainingAxis?.custom == true) trainingAxis.stages.map { it.name to it.desc } else trainingStages.map { it to "" }
            }
            "heart" -> {
                editAxisName = if (heartAxis?.custom == true) heartAxis.name else heartAxisName
                editAxisStages = if (heartAxis?.custom == true) heartAxis.stages.map { it.name to it.desc } else heartStages.map { it to "" }
            }
            else -> {
                editAxisName = if (guideAxis?.custom == true) guideAxis.name else guideAxisName
                editAxisStages = if (guideAxis?.custom == true) guideAxis.stages.map { it.name to it.desc } else guideStages.map { it to "" }
            }
        }
    }

    suspend fun reload() {
        coroutineScope {
            val gD = async { vm.api.growth(cid) }
            val pD = async { vm.api.persona(cid) }
            val mD = async { vm.api.memories(cid) }
            val eD = async { vm.api.trainingEvents(cid) }
            val pcD = async { vm.api.characterPersona(cid) }
            val upD = async { vm.api.userPersonas() }
            val amD = async { vm.api.aboutMe() }
            val csD = async { vm.api.characterState(cid) }
            val dD = async { vm.api.diaries(cid) }
            when (val r = gD.await()) {
                is ApiResult.Success -> {
                    val g = withContext(Dispatchers.Default) { Models.growth(r.body) }
                    growth = g; vm.growthCache[cid] = g
                }
                is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
            }
            when (val r = pD.await()) {
                is ApiResult.Success -> personaVersion =
                    withContext(Dispatchers.Default) { Models.persona(r.body).version }
                is ApiResult.Failure -> Unit
            }
            when (val r = mD.await()) {
                is ApiResult.Success -> {
                    val list = withContext(Dispatchers.Default) { Models.memories(r.body) }
                    memories.clear(); memories.addAll(list)
                }
                is ApiResult.Failure -> Unit
            }
            when (val r = eD.await()) {
                is ApiResult.Success -> {
                    val list = withContext(Dispatchers.Default) { Models.trainingEvents(r.body) }
                    events.clear(); events.addAll(list)
                }
                is ApiResult.Failure -> Unit
            }
            var resolvedName = ""
            when (val r = pcD.await()) {
                is ApiResult.Success -> resolvedName = withContext(Dispatchers.Default) {
                    Models.userPersona(r.body)?.name?.takeIf { it.isNotBlank() }.orEmpty()
                }
                is ApiResult.Failure -> Unit
            }
            if (resolvedName.isBlank()) {
                when (val r = upD.await()) {
                    is ApiResult.Success -> resolvedName = withContext(Dispatchers.Default) {
                        Models.userPersonas(r.body).firstOrNull()?.name?.takeIf { it.isNotBlank() }.orEmpty()
                    }
                    is ApiResult.Failure -> Unit
                }
            }
            if (resolvedName.isBlank()) {
                when (val r = amD.await()) {
                    is ApiResult.Success -> resolvedName = withContext(Dispatchers.Default) {
                        Models.aboutMe(r.body).fields["name"]?.takeIf { it.isNotBlank() }.orEmpty()
                    }
                    is ApiResult.Failure -> Unit
                }
            }
            userPersonaName = resolvedName.ifBlank { "对方" }
            when (val r = csD.await()) {
                is ApiResult.Success -> charState =
                    withContext(Dispatchers.Default) { Models.characterState(r.body) }
                is ApiResult.Failure -> Unit
            }
            when (val r = dD.await()) {
                is ApiResult.Success -> diaryCount =
                    withContext(Dispatchers.Default) { Models.diaries(r.body).size }
                is ApiResult.Failure -> Unit
            }
        }
    }
    LaunchedEffect(cid) { reload() }

    Column(Modifier.fillMaxSize().background(Wx.Bg)) {
        Row(Modifier.fillMaxWidth().height(48.dp), verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = { nav.popBackStack() }) { Text("‹", fontSize = 30.sp, color = Wx.Text) }
            Text("她的成长 · $charName", fontWeight = FontWeight.SemiBold, fontSize = 16.sp,
                color = Wx.Text, maxLines = 1, modifier = Modifier.weight(1f).padding(horizontal = 4.dp))
            var moreMenu by remember { mutableStateOf(false) }
            Box {
                TextButton(onClick = { moreMenu = true }) { Text("⋮", fontSize = 22.sp, color = Wx.Text) }
                DropdownMenu(expanded = moreMenu, onDismissRequest = { moreMenu = false }) {
                    if (nsfwActive) {
                        DropdownMenuItem(text = { Text("${axisName}记录") }, onClick = {
                            moreMenu = false; showEvents = true
                        })
                    }
                    DropdownMenuItem(text = { Text("另存人格分支") }, onClick = {
                        moreMenu = false; showBranch = true
                    })
                    DropdownMenuItem(text = { Text("重置人格", color = Wx.Danger) }, onClick = {
                        moreMenu = false; showReset = true
                    })
                    DropdownMenuItem(text = { Text("更换头像") }, onClick = {
                        moreMenu = false; showAvatar = true
                    })
                    DropdownMenuItem(text = { Text("删除角色", color = Wx.Danger) }, onClick = {
                        moreMenu = false; showDelete = true
                    })
                }
            }
        }
        // 概览 / 记录 / 设置 三个页签
        Row(Modifier.fillMaxWidth().background(Color.White)) {
            listOf("概览", "记录", "设置").forEachIndexed { idx, label ->
                Column(
                    Modifier.weight(1f).clickable { growthTab = idx }.padding(top = 10.dp, bottom = 8.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Text(
                        label, fontSize = 14.sp,
                        color = if (growthTab == idx) Wx.GreenDark else Wx.Sub,
                        fontWeight = if (growthTab == idx) FontWeight.SemiBold else FontWeight.Normal,
                    )
                    Spacer(Modifier.height(5.dp))
                    Box(Modifier.width(26.dp).height(3.dp).background(if (growthTab == idx) Wx.Green else Color.Transparent, RoundedCornerShape(2.dp)))
                }
            }
        }
        HorizontalDivider(color = Wx.Line)
        val pageScroll = rememberScrollState()
        LaunchedEffect(growthTab) { pageScroll.scrollTo(0) }
        Column(Modifier.weight(1f).verticalScroll(pageScroll).padding(horizontal = 12.dp)) {
            val g = growth
            when (growthTab) {
                1 -> {
                    // 她的生活（原始条目保留）
                    val manualParts = charState.currentStatus.split('·','、',',','，','/').map { it.trim() }.filter { it.isNotBlank() }
                    val autoParts = listOf(charState.emotion, charState.lifeStatus).filter { it.isNotBlank() }
                    val statusParts = (autoParts + manualParts).distinct()
                    Column(Modifier.fillMaxWidth().padding(top = 10.dp).background(Color.White, RoundedCornerShape(16.dp))
                        .clickable { nav.navigate(Routes.characterState(cid)) }.padding(12.dp)) {
                        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                            Text("她的生活", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text, modifier = Modifier.weight(1f))
                            Text("状态与生活线 ›", fontSize = 11.sp, color = Wx.Green)
                        }
                        Row(Modifier.padding(top = 6.dp).horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            (if (statusParts.isEmpty()) listOf("暂无状态") else statusParts).forEach { part ->
                                Surface(shape = RoundedCornerShape(12.dp), color = Wx.ChipBg) { Text(part, fontSize = 10.5.sp, color = Wx.Text, modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp)) }
                            }
                        }
                        if (charState.lifeLine.isNotBlank()) Text(charState.lifeLine.take(120), fontSize = 10.5.sp, color = Wx.Sub, maxLines = 2, modifier = Modifier.padding(top = 4.dp))
                    }
                    // 角色日记（原始条目保留）
                    Column(Modifier.fillMaxWidth().padding(top = 10.dp).background(Color.White, RoundedCornerShape(16.dp))
                        .clickable { nav.navigate(Routes.diaries(cid)) }.padding(12.dp)) {
                        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                            Text("角色日记", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text, modifier = Modifier.weight(1f))
                            Text("查看 ›", fontSize = 11.sp, color = Wx.Green)
                        }
                        Text(if (diaryCount > 0) "自动写日记 · 已有 $diaryCount 篇" else "自动写日记 · 还没有日记", fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 3.dp))
                    }

                    SectionTitle("记录")
                    val recordKeys = listOf("events", "state", "diary", "milestones", "invitations", "conflicts")
                    val recordFeatures = recordKeys.mapNotNull { key -> featureCatalog.firstOrNull { it.key == key } }
                    recordFeatures.chunked(2).forEach { pair ->
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            pair.forEach { feature ->
                                GrowthQuickTile(feature.title, feature.sub, feature.badge, Modifier.weight(1f)) { nav.navigate(feature.route) }
                            }
                            if (pair.size == 1) Spacer(Modifier.weight(1f))
                        }
                        Spacer(Modifier.height(8.dp))
                    }
                }
                2 -> {
                    SectionTitle("角色与阶段")
                    Column(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(16.dp))) {
                        LinkRow("角色年龄", g?.age?.let { "$it 岁" } ?: "未设置") {
                            ageEditText = g?.age?.toString().orEmpty()
                            ageEditOpen = true
                        }
                        LinkRow("成长阶段轴", "感情 / ${axisName} / ${if (nsfwActive) guideAxisName else heartAxisName}") {
                            axisPickerOpen = true
                        }
                        LinkRow("自定义常用显示", "") { favoriteOpen = true }
                    }
                    SectionTitle("更多功能")
                    val moreKeys = listOf("life", "relations", "statevars", "persona", "addresses", "unlocks", "memories", "world", "storysaves", "settings")
                    val moreFeatures = moreKeys.mapNotNull { key -> featureCatalog.firstOrNull { it.key == key } }
                    moreFeatures.chunked(2).forEach { pair ->
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            pair.forEach { feature ->
                                GrowthQuickTile(feature.title, feature.sub, feature.badge, Modifier.weight(1f)) { nav.navigate(feature.route) }
                            }
                            if (pair.size == 1) Spacer(Modifier.weight(1f))
                        }
                        Spacer(Modifier.height(8.dp))
                    }
                }
                else -> {
                    Row(
                        Modifier.fillMaxWidth().padding(top = 10.dp).background(Color.White, RoundedCornerShape(16.dp)).padding(12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        CharacterAvatar(
                            id = cid, name = charName, size = 54.dp, cornerRadius = 12.dp,
                            fontSize = 22.sp, fontWeight = FontWeight.Bold,
                        )
                        Column(Modifier.weight(1f).padding(start = 12.dp)) {
                            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                                Text(charName, fontSize = 18.sp, fontWeight = FontWeight.Bold, color = Wx.Text,
                                    maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                                Spacer(Modifier.width(6.dp))
                                Text(g?.userRelation?.takeIf { it.isNotBlank() } ?: "未设置",
                                    fontSize = 12.sp, color = Wx.Green, fontWeight = FontWeight.SemiBold,
                                    maxLines = 1, overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.widthIn(max = 64.dp))
                                if (nsfwActive) {
                                    Spacer(Modifier.width(6.dp))
                                    Image(
                                        painter = painterResource(R.drawable.ic_18plus_tm_red),
                                        contentDescription = "成人内容已开启",
                                        modifier = Modifier.size(40.dp),
                                        contentScale = ContentScale.Fit,
                                    )
                                }
                            }
                            Text(listOfNotNull(g?.age?.let { "${it} 岁" }, g?.seed?.identity?.takeIf { it.isNotBlank() })
                                .joinToString(" · ").ifBlank { "资料待补充" }, fontSize = 11.sp, color = Wx.Sub, maxLines = 1, modifier = Modifier.padding(top = 2.dp))
                        }
                        TextButton(onClick = { ageEditText = g?.age?.toString().orEmpty(); ageEditOpen = true }, contentPadding = PaddingValues(horizontal = 4.dp)) {
                            Text("年龄 ›", fontSize = 11.sp, color = Wx.Green)
                        }
                    }
                    // 感情阶段：原本的进度条模式，常驻展开、不折叠
                    Column(Modifier.fillMaxWidth().padding(top = 10.dp).background(Color.White, RoundedCornerShape(16.dp)).padding(12.dp)) {
                        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                            Text(relationAxisName, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text, modifier = Modifier.weight(1f))
                            Text("当前：$relationDisplay", fontSize = 12.sp, color = Wx.GreenDark, fontWeight = FontWeight.SemiBold)
                        }
                        CompactStageProgress(relationDisplay, relationStagesDisplay, Wx.Green)
                        Row(Modifier.fillMaxWidth().padding(top = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text(g?.userRelation?.takeIf { it.isNotBlank() } ?: "未设置",
                                fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.weight(1f).basicMarquee(), maxLines = 1)
                            Text("修改 ›", fontSize = 11.sp, color = Wx.Green, modifier = Modifier.clickable {
                                editStage = g?.relationStage ?: "初识"; editUserRelation = g?.userRelation.orEmpty(); relationEditOpen = true
                            })
                            Text("编辑阶段", fontSize = 11.sp, color = Wx.Green, modifier = Modifier.padding(start = 12.dp).clickable { openAxisEditor("relation") })
                        }
                    }
                    // 相处模式：原本的进度条模式，常驻展开、不折叠
                    Column(Modifier.fillMaxWidth().padding(top = 10.dp).background(Color.White, RoundedCornerShape(16.dp)).padding(12.dp)) {
                        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                            Text("${axisName}阶段", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text, modifier = Modifier.weight(1f))
                            Text("当前：$trainDisplay", fontSize = 12.sp, color = Wx.Purple, fontWeight = FontWeight.SemiBold)
                        }
                        CompactStageProgress(trainDisplay, trainingStages, Wx.Purple)
                        Row(Modifier.fillMaxWidth().padding(top = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text("最近 ${events.size} 条记录", fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.weight(1f))
                            TextButton(onClick = { openAxisEditor("training") },
                                contentPadding = PaddingValues(horizontal = 6.dp, vertical = 0.dp)) { Text("编辑阶段", fontSize = 12.sp, color = Wx.Green) }
                            TextButton(onClick = { showTraining = true }, contentPadding = PaddingValues(horizontal = 6.dp, vertical = 0.dp)) {
                                Text("推进阶段 ›", fontSize = 12.sp, color = Wx.Green)
                            }
                        }
                    }
                    if (nsfwActive) {
                        // 攻略进度（成人模式）：原本的进度条模式，常驻展开、不折叠
                        Column(Modifier.fillMaxWidth().padding(top = 10.dp).background(Color.White, RoundedCornerShape(16.dp)).padding(12.dp)) {
                            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                                Text(guideAxisName, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text, modifier = Modifier.weight(1f))
                                Text("当前：$guideDisplay", fontSize = 12.sp, color = Color(0xFFB4573E), fontWeight = FontWeight.SemiBold)
                            }
                            CompactStageProgress(guideDisplay, guideStages, Color(0xFFB4573E))
                            Row(Modifier.fillMaxWidth().padding(top = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                                Text("修改 ›", fontSize = 11.sp, color = Wx.Green, modifier = Modifier.clickable { guideEditOpen = true })
                                Text("编辑阶段", fontSize = 11.sp, color = Wx.Green, modifier = Modifier.padding(start = 12.dp).clickable { openAxisEditor("guide") })
                            }
                        }
                    } else {
                        // 心门（普通模式）：原本的进度条模式，常驻展开、不折叠
                        Column(Modifier.fillMaxWidth().padding(top = 10.dp).background(Color.White, RoundedCornerShape(16.dp)).padding(12.dp)) {
                            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                                Text(heartAxisName, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text, modifier = Modifier.weight(1f))
                                Text("当前：$heartDisplay", fontSize = 12.sp, color = Color(0xFF4B78B8), fontWeight = FontWeight.SemiBold)
                            }
                            CompactStageProgress(heartDisplay, heartStages, Color(0xFF4B78B8))
                            Row(Modifier.fillMaxWidth().padding(top = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                                Text("修改 ›", fontSize = 11.sp, color = Wx.Green, modifier = Modifier.clickable { heartEditOpen = true })
                                Text("编辑阶段", fontSize = 11.sp, color = Wx.Green, modifier = Modifier.padding(start = 12.dp).clickable { openAxisEditor("heart") })
                            }
                        }
                    }
                    // 常用：保留原来的常用入口和自定义显示
                    Row(Modifier.fillMaxWidth().padding(top = 14.dp, bottom = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                        Text("常用", fontSize = 12.sp, color = Wx.Sub, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
                        Text("自定义 ›", fontSize = 11.sp, color = Wx.Green, modifier = Modifier.clickable { favoriteOpen = true }.padding(4.dp))
                    }
                    val selectedFeatures = featureCatalog.filter { it.key in favorites }
                    if (selectedFeatures.isEmpty()) Text("常用还没有项目，点“自定义”选择。", fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(vertical = 8.dp))
                    selectedFeatures.chunked(2).forEach { pair ->
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            pair.forEach { feature -> GrowthQuickTile(feature.title, feature.sub, feature.badge, Modifier.weight(1f)) { nav.navigate(feature.route) } }
                            if (pair.size == 1) Spacer(Modifier.weight(1f))
                        }
                        Spacer(Modifier.height(8.dp))
                    }
                }
            }
            Spacer(Modifier.height(16.dp))
        }
    }

    if (axisPickerOpen) {
        WxAlertDialog(
            onDismissRequest = { axisPickerOpen = false },
            containerColor = Color.White,
            title = { Text("成长阶段轴") },
            text = {
                Column {
                    val axisEntries = mutableListOf(
                        Triple("relation", relationAxisName, relationDisplay),
                        Triple("training", "${axisName}阶段", trainDisplay),
                    )
                    if (nsfwActive) {
                        axisEntries.add(Triple("guide", guideAxisName, guideDisplay))
                    } else {
                        axisEntries.add(Triple("heart", heartAxisName, heartDisplay))
                    }
                    axisEntries.forEach { (key, title, current) ->
                        LinkRow(title, current) {
                            axisPickerOpen = false
                            openAxisEditor(key)
                        }
                    }
                }
            },
            confirmButton = { TextButton(onClick = { axisPickerOpen = false }) { Text("关闭", color = Wx.Green) } },
        )
    }

    // 常用自定义
    if (favoriteOpen) {
        var draft by remember { mutableStateOf(favorites) }
        WxAlertDialog(onDismissRequest = { favoriteOpen = false }, containerColor = Color.White,
            title = { Text("编辑常用显示") },
            text = {
                Column {
                    Text("勾选要显示在“常用”里的功能，可包含更多功能里的项目。", fontSize = 11.sp, color = Wx.Sub)
                    val moreKeys = setOf("persona", "addresses", "unlocks", "memories", "world", "settings")
                    featureCatalog.chunked(2).forEach { rowItems ->
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            rowItems.forEach { f ->
                                val checked = f.key in draft
                                Row(Modifier.weight(1f).padding(top = 4.dp).clickable {
                                    draft = if (checked) draft - f.key else draft + f.key
                                }, verticalAlignment = Alignment.CenterVertically) {
                                    Checkbox(checked = checked, onCheckedChange = null, modifier = Modifier.size(24.dp))
                                    Text(f.title + if (f.key in moreKeys) "（更多功能）" else "",
                                        fontSize = 12.sp, lineHeight = 16.sp, color = Wx.Text,
                                        modifier = Modifier.weight(1f).padding(start = 6.dp))
                                }
                            }
                            if (rowItems.size == 1) Spacer(Modifier.weight(1f))
                        }
                    }
                }
            },
            confirmButton = { TextButton(onClick = {
                favorites = draft
                prefs.edit().putString("favorites", draft.joinToString(",")).apply()
                favoriteOpen = false
            }) { Text("保存", color = Wx.Green) } },
            dismissButton = { TextButton(onClick = { favoriteOpen = false }) { Text("取消", color = Wx.Sub) } })
    }

    // 心防手动设置
    if (heartEditOpen) {
        WxAlertDialog(onDismissRequest = { heartEditOpen = false }, containerColor = Color.White,
            title = { Text("设置心防阶段") },
            text = {
                Column {
                    Text("${heartAxisName}阶段：${heartStages.joinToString(" → ")}", fontSize = 11.sp, color = Wx.Sub)
                    Row(Modifier.padding(top = 8.dp).horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                        heartStages.forEach { st ->
                            FilterChip(selected = heartDisplay == st, onClick = {
                                scope.launch {
                                    when (val r = vm.api.setHeartDefense(cid, st)) {
                                        is ApiResult.Success -> {
                                            val updated = withContext(Dispatchers.Default) { Models.growth(r.body) }
                                            growth = updated
                                            vm.growthCache[cid] = updated
                                            heartEditOpen = false
                                            vm.show("心防已更新")
                                        }
                                        is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                                    }
                                }
                            }, label = { Text(st, fontSize = 11.sp) })
                        }
                    }
                }
            },
            confirmButton = { TextButton(onClick = { heartEditOpen = false }) { Text("关闭", color = Wx.Green) } })
    }

    if (guideEditOpen) {
        WxAlertDialog(onDismissRequest = { guideEditOpen = false }, containerColor = Color.White,
            title = { Text("设置${guideAxisName}") },
            text = {
                Column {
                    Text("${guideAxisName}：${guideStages.joinToString(" → ")}", fontSize = 11.sp, color = Wx.Sub)
                    Row(Modifier.padding(top = 8.dp).horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                        guideStages.forEach { st ->
                            FilterChip(selected = guideDisplay == st, onClick = {
                                scope.launch {
                                    when (val r = vm.api.setGuideProgress(cid, st)) {
                                        is ApiResult.Success -> {
                                            val updated = withContext(Dispatchers.Default) { Models.growth(r.body) }
                                            growth = updated
                                            vm.growthCache[cid] = updated
                                            guideEditOpen = false
                                            vm.show("攻略进度已更新")
                                        }
                                        is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                                    }
                                }
                            }, label = { Text(st, fontSize = 11.sp) })
                        }
                    }
                }
            },
            confirmButton = { TextButton(onClick = { guideEditOpen = false }) { Text("关闭", color = Wx.Green) } })
    }

    if (axisEditKey != null) {
        val editingTraining = axisEditKey == "training"
        val editingHeart = axisEditKey == "heart"
        val editingRelation = axisEditKey == "relation"
        val editingGuide = axisEditKey == "guide"
        val titleName = if (editingTraining) axisName else if (editingHeart) heartAxisName else if (editingRelation) relationAxisName else guideAxisName
        val otherTraining = if (trainingAxis?.custom == true) trainingAxis else null
        val otherHeart = if (heartAxis?.custom == true) heartAxis else null
        fun axisObject(name: String, stages: List<Pair<String, String>>): JSONObject {
            val arr = JSONArray()
            stages.forEach { (n, d) -> arr.put(JSONObject().put("name", n.trim()).put("desc", d.trim())) }
            return JSONObject().put("name", name.trim()).put("stages", arr)
        }
        WxAlertDialog(onDismissRequest = { axisEditKey = null }, containerColor = Color.White,
            title = { Text("编辑${titleName}轴") },
            text = {
                Column {
                    Text("轴名称", fontSize = 11.sp, color = Wx.Sub)
                    WxTextField(editAxisName, { editAxisName = it }, singleLine = true,
                        modifier = Modifier.widthIn(max = dialogInputWidth("轴名称")))
                    editAxisStages.forEachIndexed { idx, (nm, ds) ->
                        Row(Modifier.fillMaxWidth().padding(top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text("${idx + 1}.", fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.width(24.dp))
                            WxTextField(nm, { newName ->
                                editAxisStages = editAxisStages.mapIndexed { i, old -> if (i == idx) newName to old.second else old }
                            }, singleLine = true, modifier = Modifier.weight(1f), label = { Text("阶段名称", fontSize = 10.sp) })
                            if (!editingRelation && editAxisStages.size > 2) TextButton(onClick = {
                                editAxisStages = editAxisStages.filterIndexed { i, _ -> i != idx }
                            }, contentPadding = PaddingValues(2.dp)) { Text("删", fontSize = 11.sp, color = Wx.Danger) }
                        }
                        WxTextField(ds, { newDesc ->
                            editAxisStages = editAxisStages.mapIndexed { i, old -> if (i == idx) old.first to newDesc else old }
                        }, modifier = Modifier.fillMaxWidth().padding(start = 24.dp, top = 2.dp), singleLine = false, maxLines = 2,
                            label = { Text("阶段说明（可选）", fontSize = 10.sp) })
                    }
                    if (!editingRelation && editAxisStages.size < 8) TextButton(onClick = { editAxisStages = editAxisStages + ("" to "") }) { Text("＋ 添加阶段", fontSize = 12.sp, color = Wx.Green) }
                    Text(if (editingRelation) "感情阶段固定 5 个阶段，只改显示名称和说明；阶段说明会进入提示词。" else "支持 2–8 个阶段；阶段说明会进入提示词，让模型理解当前阶段含义。", fontSize = 10.sp, color = Wx.Sub)
                }
            },
            confirmButton = { TextButton(onClick = {
                if (editAxisName.isBlank() || editAxisStages.size < 2 || editAxisStages.any { it.first.isBlank() }) {
                    vm.show("请填写轴名称和所有阶段名称"); return@TextButton
                }
                if (editingRelation && editAxisStages.size != 5) { vm.show("感情阶段固定 5 个阶段"); return@TextButton }
                val trainingPayload = if (editingTraining) axisObject(editAxisName, editAxisStages)
                    else if (trainingAxis?.custom == true) axisObject(trainingAxis.name, trainingAxis.stages.map { it.name to it.desc })
                    else axisObject(axisName, trainingStages.map { it to "" })
                val heartPayload = if (editingHeart) axisObject(editAxisName, editAxisStages)
                    else if (heartAxis?.custom == true) axisObject(heartAxis.name, heartAxis.stages.map { it.name to it.desc })
                    else axisObject(heartAxisName, heartStages.map { it to "" })
                val relationPayload = if (editingRelation) axisObject(editAxisName, editAxisStages)
                    else if (relationAxis?.custom == true) axisObject(relationAxis.name, relationAxis.stages.map { it.name to it.desc })
                    else axisObject(relationAxisName, relationStagesDisplay.map { it to "" })
                val guidePayload = if (editingGuide) axisObject(editAxisName, editAxisStages)
                    else if (guideAxis?.custom == true) axisObject(guideAxis.name, guideAxis.stages.map { it.name to it.desc })
                    else axisObject(guideAxisName, guideStages.map { it to "" })
                scope.launch {
                    when (val r = vm.api.setGrowthAxes(cid, JSONObject().put("training", trainingPayload).put("heart", heartPayload).put("relation", relationPayload).put("guide", guidePayload))) {
                        is ApiResult.Success -> { axisEditKey = null; vm.show("成长轴已保存"); reload() }
                        is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                    }
                }
            }) { Text("保存", color = Wx.Green) } },
            dismissButton = { TextButton(onClick = { axisEditKey = null }) { Text("取消", color = Wx.Sub) } })
    }

    if (ageEditOpen) {
        WxAlertDialog(
            onDismissRequest = { ageEditOpen = false },
            containerColor = Color.White,
            title = { Text("角色年龄") },
            text = {
                Column {
                    WxTextField(
                        value = ageEditText,
                        onValueChange = { ageEditText = it.filter { ch -> ch.isDigit() }.take(3) },
                        singleLine = true,
                        label = { Text("年龄（1–130）", fontSize = 12.sp) },
                        modifier = Modifier.widthIn(max = dialogInputWidth("年龄（1–130）")),
                    )
                    Text(
                        if (ageEditText.toIntOrNull()?.let { it in 1..17 } == true)
                            "未满 18 岁：只使用非成人内容，成人开关会锁定关闭。"
                        else "改回 18 岁及以上不会自动打开成人内容，需要你手动开启。",
                        fontSize = 11.sp, color = Wx.Sub,
                        modifier = Modifier.padding(top = 8.dp),
                    )
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    val age = ageEditText.toIntOrNull()
                    if (age == null || age !in 1..130) { vm.show("年龄填 1–130"); return@TextButton }
                    scope.launch {
                        when (val r = vm.api.patchCharacter(cid, age = age)) {
                            is ApiResult.Success -> {
                                ageEditOpen = false
                                vm.show("年龄已保存")
                                reload()
                            }
                            is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                        }
                    }
                }) { Text("保存", color = Wx.Green) }
            },
            dismissButton = {
                TextButton(onClick = { ageEditOpen = false }) { Text("取消", color = Wx.Sub) }
            },
        )
    }

    // 手动推进阶段
    if (relationEditOpen) {
        WxAlertDialog(
            onDismissRequest = { relationEditOpen = false },
            containerColor = Color.White,
            title = { Text("感情阶段与 $userPersonaName 的关系") },
            text = {
                Column {
                    Text("感情阶段", fontSize = 12.sp, color = Wx.Sub)
                    Row(
                        Modifier.fillMaxWidth().padding(top = 6.dp).horizontalScroll(rememberScrollState()),
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        listOf("初识", "熟悉", "亲近", "信任", "依赖").forEachIndexed { idx, s ->
                            FilterChip(
                                selected = editStage == s,
                                onClick = { editStage = s },
                                label = { Text(relationStagesDisplay.getOrElse(idx) { StageLabels.relation(s) }, fontSize = 11.sp) },
                            )
                        }
                    }
                    Spacer(Modifier.height(10.dp))
                    WxTextField(
                        value = editUserRelation,
                        onValueChange = { editUserRelation = it.take(80) },
                        label = { Text("与 $userPersonaName 的关系", fontSize = 12.sp) },
                        placeholder = { Text("如：同事、邻居、夫妻", fontSize = 12.sp) },
                        singleLine = true,
                        modifier = Modifier.widthIn(max = dialogInputWidth("与 $userPersonaName 的关系")),
                    )
                    Text("独立于感情阶段，互不联动；会写入提示词，供 AI 理解两人身份。",
                        fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 6.dp))
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    val stage = editStage
                    val relationText = editUserRelation.trim()
                    scope.launch {
                        when (val r = vm.api.setRelation(cid, stage, relationText)) {
                            is ApiResult.Success -> {
                                val updated = withContext(Dispatchers.Default) { Models.growth(r.body) }
                                growth = updated
                                vm.growthCache[cid] = updated
                                relationEditOpen = false
                                vm.show("已保存")
                            }
                            is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                        }
                    }
                }) { Text("保存", color = Wx.Green) }
            },
            dismissButton = {
                TextButton(onClick = { relationEditOpen = false }) { Text("取消", color = Wx.Sub) }
            },
        )
    }

    if (showTraining) {
        var field by remember { mutableStateOf("traits") }
        var value by remember { mutableStateOf("") }
        val evidence = remember { mutableStateListOf<String>() }
        var intensity by remember { mutableStateOf(2.0) }
        var submitting by remember { mutableStateOf(false) }
        ModalBottomSheet(onDismissRequest = { showTraining = false }, containerColor = Color(0xFFF7F7F7)) {
            Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState())
                .padding(horizontal = 16.dp).padding(bottom = 22.dp)) {
                Text("手动推进一次${axisName}", fontWeight = FontWeight.SemiBold, fontSize = 15.sp,
                    color = Wx.Text, modifier = Modifier.fillMaxWidth())
                Text("记录“她因为你的话或行为，真的变了”", fontSize = 11.sp, color = Wx.Sub,
                    modifier = Modifier.padding(bottom = 6.dp))
                Text("目标字段", fontSize = 12.sp, color = Wx.Sub)
                Row(Modifier.padding(vertical = 4.dp).horizontalScroll(rememberScrollState())) {
                    GrowthFields.forEach { (key, label) ->
                        Surface(shape = RoundedCornerShape(14.dp),
                            color = if (field == key) Wx.GreenSoft else Wx.ChipBg,
                            modifier = Modifier.padding(end = 6.dp).clickable { field = key }) {
                            Text(label, fontSize = 12.sp, color = if (field == key) Wx.GreenDark else Wx.Text,
                                modifier = Modifier.padding(horizontal = 9.dp, vertical = 4.dp))
                        }
                    }
                }
                Text("期望变化", fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(top = 6.dp, bottom = 3.dp))
                WxTextField(value = value, onValueChange = { value = it },
                    modifier = Modifier.widthIn(max = dialogInputWidth("期望变化")),
                    singleLine = true, shape = RoundedCornerShape(8.dp))
                Text("证据记忆（至少选 1 条）", fontSize = 12.sp, color = Wx.Sub,
                    modifier = Modifier.padding(top = 8.dp, bottom = 3.dp))
                memories.take(10).forEach { m ->
                    val checked = evidence.contains(m.id)
                    Row(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(8.dp))
                        .clickable { if (checked) evidence.remove(m.id) else evidence.add(m.id) }
                        .padding(horizontal = 10.dp, vertical = 7.dp), verticalAlignment = Alignment.Top) {
                        Box(Modifier.padding(top = 2.dp).size(17.dp).clip(CircleShape)
                            .background(if (checked) Wx.Green else Color(0xFFF0F0F0)),
                            contentAlignment = Alignment.Center) {
                            if (checked) Text("✓", color = Color.White, fontSize = 10.sp)
                        }
                        Text(m.content.take(52), fontSize = 12.sp, color = Wx.Text,
                            modifier = Modifier.padding(start = 8.dp))
                    }
                    Spacer(Modifier.height(4.dp))
                }
                if (memories.isEmpty()) Text("还没有记忆可用，先聊几轮。", fontSize = 11.sp, color = Wx.Sub)
                Text("强度", fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(top = 4.dp, bottom = 3.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    listOf(1.0 to "轻", 2.0 to "中", 4.0 to "强").forEach { (v, label) ->
                        Surface(shape = RoundedCornerShape(8.dp),
                            color = if (intensity == v) Wx.GreenSoft else Wx.ChipBg,
                            modifier = Modifier.weight(1f).clickable { intensity = v }) {
                            Text(label, fontSize = 12.sp, color = if (intensity == v) Wx.GreenDark else Wx.Text,
                                modifier = Modifier.fillMaxWidth().padding(vertical = 7.dp), textAlign = androidx.compose.ui.text.style.TextAlign.Center)
                        }
                    }
                }
                Text("关系不够会打回（关系门槛）；碰到锁定锚点会打回（锚点锁定）；被拒也会留下记录。",
                    fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 8.dp))
                Row(Modifier.padding(top = 10.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(onClick = { showTraining = false }, modifier = Modifier.weight(1f)) { Text("取消") }
                    Button(enabled = !submitting && value.isNotBlank() && evidence.isNotEmpty() && !value.trim().isEmpty(),
                        onClick = {
                            submitting = true
                            val body = JSONObject().apply {
                                put("source", "manual"); put("kind", "instruction")
                                put("field", field); put("value", value.trim())
                                put("evidence_memory_ids", JSONArray(evidence.toList()))
                                put("confidence", 0.8); put("intensity", intensity)
                            }
                            scope.launch {
                                when (val r = vm.api.createTrainingEvent(cid, body.toString())) {
                                    is ApiResult.Success -> {
                                        val o = JSONObject(r.body)
                                        val outcome = o.optString("outcome")
                                        val reason = o.optString("reason")
                                        vm.show(if (outcome == "accepted") "已接受这次推进" else "被打回：${reason.ifBlank { outcome }}")
                                        showTraining = false
                                        reload()
                                    }
                                    is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                                }
                                submitting = false
                            }
                        },
                        modifier = Modifier.weight(1f), colors = ButtonDefaults.buttonColors(containerColor = Wx.Green)
                    ) { Text(if (submitting) "提交中…" else "提交判定") }
                }
            }
        }
    }

    if (showReset) {
        WxAlertDialog(onDismissRequest = { showReset = false }, title = { Text("重置人格？", color = Wx.Danger) },
            text = { Text("会回到种子人格，并把「感情 / ${axisName}」阶段归回起点。\n\n聊天记录和记忆都会保留；旧人格版本仍留在成长时间线里，可以回滚找到。",
                fontSize = 13.sp, color = Wx.Sub, lineHeight = 20.sp) },
            confirmButton = { TextButton(onClick = {
                showReset = false
                scope.launch {
                    when (val r = vm.api.resetGrowth(cid)) {
                        is ApiResult.Success -> { vm.show("人格已重置"); reload() }
                        is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                    }
                }
            }) { Text("确认重置", color = Wx.Danger) } },
            dismissButton = { TextButton(onClick = { showReset = false }) { Text("取消", color = Wx.Sub) } })
    }
    if (showBranch) {
        WxAlertDialog(onDismissRequest = { showBranch = false }, title = { Text("另存人格分支？") },
            text = { Text("会复制：种子人格、当前人格快照、感情阶段、${axisName}阶段、剧情时间。\n不会复制：聊天记录、记忆、世界书、${axisName}事件历史。",
                fontSize = 13.sp, color = Wx.Sub, lineHeight = 20.sp) },
            confirmButton = { TextButton(onClick = {
                showBranch = false
                scope.launch {
                    when (val r = vm.api.branchGrowth(cid)) {
                        is ApiResult.Success -> {
                            val o = JSONObject(r.body); vm.show("已创建分支：${o.optString("name")}")
                        }
                        is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                    }
                }
            }) { Text("创建分支", color = Wx.Green) } },
            dismissButton = { TextButton(onClick = { showBranch = false }) { Text("取消", color = Wx.Sub) } })
    }
    if (showDelete) {
        WxAlertDialog(onDismissRequest = { showDelete = false }, title = { Text("删除角色？", color = Wx.Danger) },
            text = { Text("将永久删除「$charName」以及聊天、世界书、记忆、人格和成长数据，无法恢复。", fontSize = 13.sp, color = Wx.Sub, lineHeight = 20.sp) },
            confirmButton = { TextButton(onClick = {
                showDelete = false
                scope.launch {
                    when (val r = vm.api.deleteCharacter(cid)) {
                        is ApiResult.Success -> {
                            vm.characters.removeAll { it.id == cid }
                            vm.growthCache.remove(cid)
                            // 删除角色不是服务端清空聊天接口：只清理本地缓存；失败时已由 deleteCharacter 保持作废兜底，不中断删除流程。
                            try {
                                vm.cache.deleteCharacter(cid)
                            } catch (e: Exception) {
                                android.util.Log.w("Roleplay", "character delete cache clean failed: ${e.javaClass.simpleName}")
                            }
                            // 角色已删除：清掉它的本机头像文件（不存在时静默跳过）。
                            AvatarStore.delete(ctx, cid)
                            if (vm.characterId.value == cid) vm.clearCharacter()
                            vm.invalidateCharacters()
                            vm.show("已删除角色「$charName」")
                            nav.navigate(Routes.CHARACTERS) { popUpTo(Routes.CHARACTERS) { inclusive = false }; launchSingleTop = true }
                        }
                        is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                    }
                }
            }) { Text("永久删除", color = Wx.Danger) } },
            dismissButton = { TextButton(onClick = { showDelete = false }) { Text("取消", color = Wx.Sub) } })
    }
    if (showAvatar) {
        AvatarPickerDialog(
            characterId = cid,
            characterName = charName,
            onDismiss = { showAvatar = false },
            onMessage = { vm.show(it) },
        )
    }
    if (showEvents) {
        WxAlertDialog(onDismissRequest = { showEvents = false }, title = { Text("${axisName}记录") },
            text = {
                Column {
                    if (events.isEmpty()) Text("还没有${axisName}事件。", fontSize = 12.sp, color = Wx.Sub)
                    events.take(10).forEach { e ->
                        Text("${e.field}：${e.value} · ${if (e.outcome == "accepted") "已接受" else "被打回"}" +
                            (e.reason?.let { "（$it）" } ?: ""), fontSize = 12.sp, color = Wx.Text,
                            modifier = Modifier.padding(vertical = 3.dp))
                    }
                }
            },
            confirmButton = { TextButton(onClick = { showEvents = false }) { Text("关闭", color = Wx.Green) } })
    }
}

@Composable
private fun GrowthSectionLabel(text: String) {
    Text(text, fontSize = 12.sp, color = Wx.Sub, fontWeight = FontWeight.SemiBold,
        modifier = Modifier.padding(top = 14.dp, bottom = 6.dp, start = 2.dp))
}

@Composable
private fun GrowthQuickTile(title: String, subtitle: String, badge: String, modifier: Modifier = Modifier, onClick: () -> Unit) {
    Row(
        modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(16.dp))
            .clickable(onClick = onClick).padding(horizontal = 12.dp, vertical = 11.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(34.dp).clip(CircleShape).background(Wx.GreenSoft), contentAlignment = Alignment.Center) {
            Text(badge, fontSize = 12.sp, color = Wx.GreenDark, fontWeight = FontWeight.Bold)
        }
        Column(Modifier.weight(1f).padding(start = 8.dp)) {
            Text(title, fontSize = 13.5.sp, color = Wx.Text, fontWeight = FontWeight.SemiBold, maxLines = 1)
            Text(subtitle, fontSize = 10.5.sp, color = Wx.Sub, maxLines = 1)
        }
        Text("›", fontSize = 18.sp, color = Color(0xFFB8B8B8))
    }
}

@Composable
private fun GrowthRecordTile(title: String, subtitle: String, modifier: Modifier = Modifier, onClick: () -> Unit) {
    Row(
        modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(14.dp))
            .clickable(onClick = onClick).padding(horizontal = 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(title, fontSize = 13.sp, color = Wx.Text, fontWeight = FontWeight.SemiBold, maxLines = 1)
            Text(subtitle, fontSize = 10.sp, color = Wx.Sub, maxLines = 1)
        }
        Text("›", fontSize = 17.sp, color = Color(0xFFB8B8B8))
    }
}

@Composable
private fun CompactStageProgress(current: String, stages: List<String>, color: Color) {
    val idx = stages.indexOf(current).coerceAtLeast(0)
    Row(Modifier.fillMaxWidth().padding(top = 10.dp), verticalAlignment = Alignment.CenterVertically) {
        stages.forEachIndexed { i, stage ->
            Column(Modifier.weight(1f), horizontalAlignment = Alignment.CenterHorizontally) {
                Box(Modifier.size(if (i == idx) 12.dp else 8.dp).clip(CircleShape)
                    .background(if (i <= idx) color else Color(0xFFD9D9D9)))
                Text(stage, fontSize = 10.sp,
                    color = if (i == idx) color else if (i < idx) color.copy(alpha = 0.65f) else Color(0xFFA5A5A5),
                    fontWeight = if (i == idx) FontWeight.Bold else FontWeight.Normal,
                    modifier = Modifier.padding(top = 4.dp))
            }
        }
    }
}

@Composable
private fun SectionTitle(text: String) {
    Text(text, fontSize = 12.sp, color = Wx.Sub, fontWeight = FontWeight.SemiBold,
        modifier = Modifier.padding(top = 10.dp, bottom = 5.dp, start = 2.dp))
}

@Composable
private fun LinkRow(title: String, right: String, onClick: () -> Unit) {
    Row(Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 12.dp, vertical = 11.dp),
        verticalAlignment = Alignment.CenterVertically) {
        Text(title, fontSize = 13.sp, color = Wx.Text, modifier = Modifier.weight(1f))
        Text("$right ›", fontSize = 12.sp, color = Wx.Sub)
    }
    HorizontalDivider(color = Color(0xFFF2F2F2))
}

@Composable
private fun StageCard(title: String, current: String, stages: List<String>, color: Color,
                      curLabel: String, tip: String = "阶段只看名字，不给分数。",
                      onClick: (() -> Unit)? = null) {
    val idx = stages.indexOf(current).coerceAtLeast(0)
    val cardModifier = Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(10.dp)).padding(10.dp)
    Column(if (onClick != null) cardModifier.clickable(onClick = onClick) else cardModifier) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text(title, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text, modifier = Modifier.weight(1f))
            Text(curLabel, fontSize = 12.sp, color = color, fontWeight = FontWeight.SemiBold)
        }
        Row(Modifier.fillMaxWidth().padding(top = 8.dp), verticalAlignment = Alignment.Top) {
            stages.forEachIndexed { i, s ->
                Column(Modifier.weight(1f), horizontalAlignment = Alignment.CenterHorizontally) {
                    Box(Modifier.size(if (i == idx) 11.dp else 8.dp).clip(CircleShape)
                        .background(if (i <= idx) color else Color(0xFFD9D9D9)))
                    Text(s, fontSize = 10.sp,
                        color = if (i == idx) color else if (i < idx) color.copy(alpha = 0.65f) else Color(0xFFA5A5A5),
                        fontWeight = if (i == idx) FontWeight.Bold else FontWeight.Normal,
                        modifier = Modifier.padding(top = 4.dp))
                }
            }
        }
        Text(tip, fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 7.dp))
    }
    Spacer(Modifier.height(6.dp))
}
