package com.dragon.roleplay.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavHostController
import androidx.compose.foundation.text.KeyboardOptions
import com.dragon.roleplay.core.*
import com.dragon.roleplay.data.InspirationSuggestion
import com.dragon.roleplay.data.Models
import com.dragon.roleplay.data.SeedDraft
import com.dragon.roleplay.data.parseGeneratedName
import com.dragon.roleplay.data.parseInspirationSuggestions
import com.dragon.roleplay.data.parseSeedFieldUpdate
import kotlinx.coroutines.launch

private val GENDER_OPTIONS = listOf("女", "男", "其他")

private fun splitTraits(text: String): List<String> =
    text.split(',', '，', '、', '\n').map { it.trim() }.filter { it.isNotEmpty() }.distinct()

private fun suggestionSummary(s: InspirationSuggestion): String {
    val traits = s.personalities.joinToString("、")
    val profession = s.profession.trim()
    val relation = s.relation.trim()
    if (traits.isBlank() && profession.isBlank() && relation.isBlank()) return "一个${s.name}，${s.age} 岁"
    return buildString {
        append("一个")
        if (traits.isNotBlank()) append("$traits 的")
        append(profession)
        if (relation.isNotBlank()) append("，和你是$relation")
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun NewCharacterScreen(vm: AppViewModel, nav: NavHostController) {
    val draftStore = remember { NewCharacterDraftStore(vm.client.appContext) }
    var step by remember { mutableStateOf(1) }
    var name by remember { mutableStateOf("") }
    var ageText by remember { mutableStateOf("") }
    var gender by remember { mutableStateOf("") }
    var relation by remember { mutableStateOf("") }
    val personalities = remember { mutableStateListOf<String>() }
    var professionChoice by remember { mutableStateOf(CHARACTER_PROFESSION_AI) }
    var professionCustom by remember { mutableStateOf("") }
    var supplement by remember { mutableStateOf("") }

    var identity by remember { mutableStateOf("") }
    val traits = remember { mutableStateListOf<String>() }
    var speech by remember { mutableStateOf("") }
    var boundaries by remember { mutableStateOf("") }
    var weakness by remember { mutableStateOf("") }
    var attitude by remember { mutableStateOf("") }
    val anchors = remember { mutableStateListOf<String>() }
    var anchorsExpanded by remember { mutableStateOf(true) }

    var busy by remember { mutableStateOf(false) }
    var busyLabel by remember { mutableStateOf("") }
    var loadingName by remember { mutableStateOf(false) }
    var loadingAssist by remember { mutableStateOf(false) }
    var inspirationOpen by remember { mutableStateOf(false) }
    var inspirationLoading by remember { mutableStateOf(false) }
    var inspirationError by remember { mutableStateOf<String?>(null) }
    var inspirations by remember { mutableStateOf<List<InspirationSuggestion>>(emptyList()) }
    var restoredNotice by remember { mutableStateOf(false) }
    var showAddTrait by remember { mutableStateOf(false) }
    var newTrait by remember { mutableStateOf("") }
    val scope = rememberCoroutineScope()
    val aiBusy = busy || loadingName || loadingAssist || inspirationLoading

    fun resolvedProfession(): String =
        NewCharacterV2Policy.resolvedProfession(professionChoice, professionCustom)

    fun currentSeed(): SeedDraft = SeedDraft(
        identity = identity.trim(),
        traits = traits.map { it.trim() }.filter { it.isNotEmpty() }.distinct().take(CHARACTER_TRAITS_MAX),
        speechStyle = speech.trim(),
        boundaries = boundaries.trim(),
        weakness = weakness.trim(),
        initialAttitude = attitude.trim(),
        anchors = anchors.map { it.trim() }.filter { it.isNotEmpty() }.distinct().take(CHARACTER_ANCHORS_MAX),
        userRelation = relation.trim(),
    )

    fun currentDraft(): NewCharacterDraft = NewCharacterDraft(
        step = step, name = name, ageText = ageText, gender = gender, relation = relation,
        personalities = personalities.toList(), professionChoice = professionChoice,
        professionCustom = professionCustom, supplement = supplement, identity = identity,
        traits = traits.toList(), speechStyle = speech, boundaries = boundaries, weakness = weakness,
        initialAttitude = attitude, anchors = anchors.toList(),
    )

    fun applyDraft(d: NewCharacterDraft) {
        step = d.step.coerceIn(1, 2)
        name = d.name; ageText = d.ageText; gender = d.gender; relation = d.relation
        personalities.clear(); personalities.addAll(d.personalities.take(CHARACTER_PERSONALITIES_MAX))
        professionChoice = d.professionChoice.ifBlank { CHARACTER_PROFESSION_AI }
        professionCustom = d.professionCustom; supplement = d.supplement
        identity = d.identity
        traits.clear(); traits.addAll(d.traits.take(CHARACTER_TRAITS_MAX))
        speech = d.speechStyle; boundaries = d.boundaries; weakness = d.weakness
        attitude = d.initialAttitude
        anchors.clear(); anchors.addAll(d.anchors.take(CHARACTER_ANCHORS_MAX))
    }

    LaunchedEffect(Unit) {
        draftStore.load()?.let { d ->
            applyDraft(d)
            restoredNotice = true
        }
    }

    fun applySeed(seed: SeedDraft) {
        identity = seed.identity
        val cleanTraits = NewCharacterV2Policy.cleanTraits(seed.traits.flatMap { splitTraits(it) })
        traits.clear(); traits.addAll(cleanTraits)
        speech = seed.speechStyle
        boundaries = seed.boundaries
        weakness = seed.weakness
        attitude = seed.initialAttitude
        if (relation.isBlank() && seed.userRelation.isNotBlank()) relation = seed.userRelation
        anchors.clear()
        anchors.addAll(NewCharacterV2Policy.matchSeedAnchors(seed.anchors, cleanTraits, speech, boundaries, weakness, attitude))
    }

    fun applySuggestion(s: InspirationSuggestion) {
        name = s.name; ageText = s.age.toString(); gender = s.gender; relation = s.relation
        personalities.clear(); personalities.addAll(NewCharacterV2Policy.sanitizeInspirationPersonalities(s.personalities))
        val prof = s.profession.trim()
        when {
            prof.isBlank() || prof == CHARACTER_PROFESSION_AI -> {
                professionChoice = CHARACTER_PROFESSION_AI; professionCustom = ""
            }
            prof in CHARACTER_PROFESSION_OPTIONS && prof != CHARACTER_PROFESSION_CUSTOM -> {
                professionChoice = prof; professionCustom = ""
            }
            else -> {
                professionChoice = CHARACTER_PROFESSION_CUSTOM; professionCustom = prof
            }
        }
        supplement = s.supplement
    }

    fun updateAnchored(old: String, new: String, update: (String) -> Unit) {
        val oldTrim = old.trim()
        val newTrim = new.trim()
        val wasAnchored = oldTrim.isNotEmpty() && anchors.any { it == oldTrim }
        update(new)
        if (wasAnchored) {
            anchors.removeAll { it == oldTrim }
            if (newTrim.isNotEmpty() && anchors.none { it == newTrim } && anchors.size < CHARACTER_ANCHORS_MAX) {
                anchors.add(newTrim)
            }
        }
    }

    fun updateBoundaryAnchored(old: String, new: String, update: (String) -> Unit) {
        val oldAnchors = anchors.toList()
        update(new)
        val synced = NewCharacterV2Policy.syncBoundaryAnchors(oldAnchors, old, new)
        anchors.clear(); anchors.addAll(synced)
    }

    fun toggleAnchor(value: String) {
        val v = value.trim()
        if (v.isEmpty()) return
        if (v in anchors) { anchors.removeAll { it == v }; return }
        if (anchors.size >= CHARACTER_ANCHORS_MAX) { vm.show("最多选 9 个固定设定"); return }
        anchors.add(v)
    }

    fun saveDraft() {
        draftStore.save(currentDraft())
        vm.show("草稿已保存")
    }

    // 顶部标题与两步进度
    Column(Modifier.fillMaxSize().background(Wx.Bg)) {
        Row(Modifier.fillMaxWidth().height(48.dp).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = { if (step == 2) step = 1 else nav.popBackStack() }) {
                Text("‹", fontSize = 30.sp, color = Wx.Text)
            }
            Text(
                if (step == 1) "新建角色" else "确认角色初稿",
                fontWeight = FontWeight.SemiBold, fontSize = 16.sp, color = Wx.Text,
                maxLines = 1, overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f).padding(horizontal = 4.dp),
            )
            Text("第 $step 步，共 2 步", color = Wx.Sub, fontSize = 12.sp, modifier = Modifier.padding(end = 14.dp))
        }
        Row(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 4.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            Box(Modifier.weight(1f).height(4.dp).background(Wx.Green, RoundedCornerShape(2.dp)))
            Box(Modifier.weight(1f).height(4.dp).background(if (step >= 2) Wx.Green else Color(0xFFD6D6D6), RoundedCornerShape(2.dp)))
        }
        Row(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 4.dp)) {
            Text("1 基础信息", fontSize = 12.sp, color = if (step == 1) Wx.Text else Wx.Green,
                fontWeight = if (step == 1) FontWeight.SemiBold else FontWeight.Normal, modifier = Modifier.weight(1f))
            Text("2 角色初稿", fontSize = 12.sp, color = if (step == 2) Wx.Text else Wx.Sub,
                fontWeight = if (step == 2) FontWeight.SemiBold else FontWeight.Normal)
        }

        if (step == 1) {
            Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 14.dp)) {
                if (restoredNotice) {
                    Row(Modifier.fillMaxWidth().padding(top = 4.dp).background(Wx.GreenSoft, RoundedCornerShape(8.dp)).padding(horizontal = 10.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically) {
                        Text("已恢复上次没写完的草稿", fontSize = 11.sp, color = Wx.GreenDark, modifier = Modifier.weight(1f))
                        TextButton(onClick = {
                            draftStore.clear(); restoredNotice = false
                            step = 1; name = ""; ageText = ""; gender = ""; relation = ""
                            personalities.clear(); professionChoice = CHARACTER_PROFESSION_AI
                            professionCustom = ""; supplement = ""; identity = ""
                            traits.clear(); speech = ""; boundaries = ""; weakness = ""; attitude = ""
                            anchors.clear()
                        }) { Text("重新开始", fontSize = 11.sp, color = Wx.GreenDark) }
                    }
                }
                Surface(
                    color = Wx.GreenSoft, shape = RoundedCornerShape(10.dp),
                    modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
                ) {
                    Row(Modifier.padding(horizontal = 12.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                        Box(Modifier.size(5.dp).background(Wx.Green, RoundedCornerShape(3.dp)))
                        Text("不会写也没关系，选几个词也可以让 AI 起稿", fontSize = 12.sp, color = Wx.GreenDark,
                            modifier = Modifier.padding(start = 7.dp))
                    }
                }
                Row(Modifier.fillMaxWidth().padding(top = 8.dp), verticalAlignment = Alignment.Bottom) {
                    Column(Modifier.weight(1.6f)) {
                        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                            Text("名字", fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.weight(1f))
                            TextButton(
                                onClick = {
                                    if (aiBusy) return@TextButton
                                    val before = name
                                    loadingName = true
                                    scope.launch {
                                        val r = vm.api.generateSeedName(
                                            name = name.trim(), age = ageText.toIntOrNull() ?: 0, gender = gender,
                                            relation = relation.trim(), profession = resolvedProfession(),
                                            personalities = personalities.toList(), supplement = supplement.trim(),
                                        )
                                        when (r) {
                                            is ApiResult.Success -> {
                                                val generated = parseGeneratedName(r.body)
                                                if (generated == null) vm.show("AI 起名结果没看懂，请重试")
                                                else if (name == before) name = generated
                                                else vm.show("已保留你填的名字")
                                            }
                                            is ApiResult.Failure -> vm.show(userErrorText(r.code, r.message))
                                        }
                                        loadingName = false
                                    }
                                },
                                contentPadding = PaddingValues(horizontal = 4.dp, vertical = 0.dp),
                                enabled = !aiBusy,
                            ) { Text(if (loadingName) "起名中…" else "让 AI 起名", fontSize = 11.sp, color = Wx.Green) }
                        }
                        InlineField(name, { name = it }, "比如：林夏")
                    }
                    Spacer(Modifier.width(8.dp))
                    Column(Modifier.weight(1f)) {
                        FieldLabel("年龄")
                        InlineField(ageText, { s -> ageText = s.filter { it.isDigit() } }, "24",
                            KeyboardOptions(keyboardType = KeyboardType.Number))
                    }
                }
                if (ageText.toIntOrNull()?.let { it in 1..17 } == true) {
                    Text("未满 18 岁：只使用普通内容，深度内容开关会锁住、不能打开。",
                        fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 4.dp))
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Column(Modifier.weight(1f)) {
                        FieldLabel("性别")
                        GenderDropdown(gender, { gender = it })
                    }
                    Column(Modifier.weight(1f)) {
                        FieldLabel("与你的关系")
                        InlineField(relation, { relation = it }, "比如：同事、邻居、朋友")
                    }
                }
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Text("性格气质", fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text,
                        modifier = Modifier.padding(top = 12.dp).weight(1f))
                    Text("最多选 3 个", fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 12.dp))
                }
                Column(Modifier.padding(top = 6.dp)) {
                    CHARACTER_PERSONALITY_OPTIONS.chunked(4).forEach { rowItems ->
                        Row(Modifier.fillMaxWidth().padding(bottom = 6.dp), horizontalArrangement = Arrangement.spacedBy(7.dp)) {
                            rowItems.forEach { item ->
                                val selected = item in personalities
                                Surface(
                                    shape = RoundedCornerShape(18.dp),
                                    color = if (selected) Wx.GreenSoft else Color.White,
                                    border = BorderStroke(1.dp, if (selected) Wx.Green.copy(alpha = 0.45f) else Wx.Line),
                                    modifier = Modifier.clickable {
                                        if (item in personalities) {
                                            personalities.remove(item)
                                        } else if (personalities.size >= CHARACTER_PERSONALITIES_MAX) {
                                            vm.show("最多选 3 个性格气质")
                                        } else personalities.add(item)
                                    },
                                ) {
                                    Text((if (selected) "✓ " else "") + item, fontSize = 12.sp,
                                        color = if (selected) Wx.GreenDark else Wx.Text,
                                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp))
                                }
                            }
                        }
                    }
                }
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Text("职业方向", fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text, modifier = Modifier.weight(1f))
                    Text("选一个，也可自己写", fontSize = 11.sp, color = Wx.Sub)
                }
                Column(Modifier.padding(top = 6.dp)) {
                    CHARACTER_PROFESSION_OPTIONS.chunked(4).forEach { rowItems ->
                        Row(Modifier.fillMaxWidth().padding(bottom = 6.dp), horizontalArrangement = Arrangement.spacedBy(7.dp)) {
                            rowItems.forEach { item ->
                                val selected = professionChoice == item
                                Surface(
                                    shape = RoundedCornerShape(18.dp),
                                    color = if (selected) Wx.GreenSoft else Color.White,
                                    border = BorderStroke(1.dp, if (selected) Wx.Green.copy(alpha = 0.45f) else Wx.Line),
                                    modifier = Modifier.clickable { professionChoice = item },
                                ) {
                                    Text((if (selected) "✓ " else "") + item, fontSize = 12.sp,
                                        color = if (selected) Wx.GreenDark else Wx.Text,
                                        modifier = Modifier.padding(horizontal = 9.dp, vertical = 6.dp))
                                }
                            }
                        }
                    }
                    InlineField(
                        professionCustom,
                        { professionCustom = it; if (it.isNotBlank()) professionChoice = CHARACTER_PROFESSION_CUSTOM },
                        "或者自己写，比如：摄影师",
                    )
                }
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Text("补充描述（可选）", fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(top = 10.dp, bottom = 4.dp).weight(1f))
                    Text("想到什么就写什么", fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 10.dp, bottom = 4.dp))
                }
                WxTextField(
                    value = supplement, onValueChange = { supplement = it },
                    placeholder = { Text("比如：她话不多，嘴硬心软。\n总记得你随口提过的小事。", fontSize = 13.sp, color = Wx.Sub) },
                    modifier = Modifier.fillMaxWidth().heightIn(min = 100.dp), minLines = 4, maxLines = 6,
                    shape = RoundedCornerShape(8.dp), unfocusedBorderColor = Wx.Line, focusedBorderColor = Wx.Green,
                )
                Row(Modifier.fillMaxWidth().padding(top = 10.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button(
                        onClick = {
                            if (aiBusy) return@Button
                            inspirationOpen = true; inspirationLoading = true; inspirationError = null; inspirations = emptyList()
                            scope.launch {
                                val r = vm.api.seedInspirations(
                                    name = name.trim(), age = ageText.toIntOrNull() ?: 0, gender = gender,
                                    relation = relation.trim(), profession = resolvedProfession(),
                                    personalities = personalities.toList(), supplement = supplement.trim(), count = 3,
                                )
                                when (r) {
                                    is ApiResult.Success -> {
                                        val list = parseInspirationSuggestions(r.body)
                                        if (list.size < 3) inspirationError = "生成的灵感不够 3 条，请再试一次"
                                        else inspirations = list.take(3)
                                    }
                                    is ApiResult.Failure -> inspirationError = userErrorText(r.code, r.message)
                                }
                                inspirationLoading = false
                            }
                        },
                        enabled = !aiBusy,
                        modifier = Modifier.weight(1f).height(42.dp),
                        shape = RoundedCornerShape(8.dp),
                        colors = ButtonDefaults.buttonColors(containerColor = Wx.GreenSoft, contentColor = Wx.GreenDark),
                    ) { Text("给我几个灵感", fontSize = 13.sp) }
                    Button(
                        onClick = {
                            if (aiBusy) return@Button
                            loadingAssist = true
                            scope.launch {
                                val r = vm.api.seedInspirations(
                                    name = name.trim(), age = ageText.toIntOrNull() ?: 0, gender = gender,
                                    relation = relation.trim(), profession = resolvedProfession(),
                                    personalities = personalities.toList(), supplement = supplement.trim(), count = 1,
                                )
                                when (r) {
                                    is ApiResult.Success -> {
                                        val first = parseInspirationSuggestions(r.body).firstOrNull()
                                        if (first == null) vm.show("AI 返回的灵感没看懂，请重试")
                                        else { applySuggestion(first); vm.show("已填入基础信息，可以继续修改") }
                                    }
                                    is ApiResult.Failure -> vm.show(userErrorText(r.code, r.message))
                                }
                                loadingAssist = false
                            }
                        },
                        enabled = !aiBusy,
                        modifier = Modifier.weight(1f).height(42.dp),
                        shape = RoundedCornerShape(8.dp),
                        colors = ButtonDefaults.buttonColors(containerColor = Wx.GreenSoft, contentColor = Wx.GreenDark),
                    ) { Text(if (loadingAssist) "AI 正在编…" else "让 AI 帮我编", fontSize = 13.sp) }
                }
                Spacer(Modifier.height(8.dp))
            }
            Button(
                onClick = {
                    if (aiBusy) return@Button
                    val err = NewCharacterV2Policy.validateBasic(name, ageText, gender, professionChoice, professionCustom, personalities.toList())
                    if (err != null) { vm.show(err); return@Button }
                    busy = true; busyLabel = "正在拟初稿…"
                    scope.launch {
                        val r = vm.api.seedDraftV2(
                            name = name.trim(), age = ageText.toIntOrNull() ?: 0, gender = gender,
                            relation = relation.trim(), profession = resolvedProfession(),
                            personalities = personalities.toList(), supplement = supplement.trim(),
                        )
                        when (r) {
                            is ApiResult.Success -> {
                                val seed = Models.seedDraft(r.body)
                                if (seed == null) vm.show("AI 返回的内容没看懂，请重试")
                                else { applySeed(seed); step = 2 }
                            }
                            is ApiResult.Failure -> vm.show(userErrorText(r.code, r.message))
                        }
                        busy = false; busyLabel = ""
                    }
                },
                enabled = !aiBusy,
                modifier = Modifier.fillMaxWidth().padding(14.dp).height(48.dp),
                shape = RoundedCornerShape(10.dp),
                colors = ButtonDefaults.buttonColors(containerColor = Wx.Green),
            ) { Text(if (busy) busyLabel else "下一步，让 AI 拟初稿", fontSize = 15.sp) }
        } else {
            Column(Modifier.weight(1f).padding(horizontal = 14.dp)) {
                Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
                if (restoredNotice) {
                    Row(Modifier.fillMaxWidth().padding(top = 4.dp).background(Wx.GreenSoft, RoundedCornerShape(8.dp)).padding(horizontal = 10.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically) {
                        Text("已恢复上次没写完的草稿", fontSize = 11.sp, color = Wx.GreenDark, modifier = Modifier.weight(1f))
                        TextButton(onClick = { draftStore.clear(); restoredNotice = false }) {
                            Text("知道了", fontSize = 11.sp, color = Wx.GreenDark)
                        }
                    }
                }
                // 角色速览卡
                Card(colors = CardDefaults.cardColors(containerColor = Color.White), shape = RoundedCornerShape(12.dp),
                    modifier = Modifier.fillMaxWidth().padding(top = 8.dp)) {
                    Row(Modifier.padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                        Box(Modifier.size(46.dp).background(Wx.Green, RoundedCornerShape(10.dp)), contentAlignment = Alignment.Center) {
                            Text(name.trim().take(1).ifBlank { "她" }, color = Color.White, fontSize = 20.sp, fontWeight = FontWeight.SemiBold)
                        }
                        Column(Modifier.weight(1f).padding(start = 10.dp)) {
                            Text(name.ifBlank { "未命名角色" }, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
                            Text("${ageText.ifBlank { "?" }} 岁 · ${gender.ifBlank { "未选" }} · 与你的关系：${relation.ifBlank { "未填写" }}",
                                fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 3.dp))
                        }
                        Text("角色速览", fontSize = 11.sp, color = Wx.Sub)
                    }
                }
                // 可编辑初稿
                Card(colors = CardDefaults.cardColors(containerColor = Color.White), shape = RoundedCornerShape(12.dp),
                    modifier = Modifier.fillMaxWidth().padding(top = 10.dp)) {
                    Column(Modifier.padding(12.dp)) {
                        SeedEditField(
                            label = "身份", value = identity, onChange = { identity = it },
                            hint = "一句话说清她是谁", loading = busy && busyLabel == "身份",
                            onRegenerate = {
                                if (busy) return@SeedEditField
                                busy = true; busyLabel = "身份"
                                scope.launch {
                                    val r = vm.api.regenerateSeedField("identity", currentSeed())
                                    when (r) {
                                        is ApiResult.Success -> parseSeedFieldUpdate(r.body)?.value?.let { identity = it }
                                            ?: vm.show("AI 改写结果没看懂，请重试")
                                        is ApiResult.Failure -> vm.show(userErrorText(r.code, r.message))
                                    }
                                    busy = false; busyLabel = ""
                                }
                            },
                        )
                        Row(Modifier.fillMaxWidth().padding(top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text("初始性格（${traits.size}/5）", fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.weight(1f))
                            TextButton(onClick = {
                                if (traits.size >= CHARACTER_TRAITS_MAX) vm.show("最多 5 个性格")
                                else { newTrait = ""; showAddTrait = true }
                            }, contentPadding = PaddingValues(horizontal = 4.dp, vertical = 0.dp)) {
                                Text("+ 添加", fontSize = 11.sp, color = Wx.Green)
                            }
                        }
                        Column(Modifier.padding(top = 4.dp)) {
                            traits.chunked(2).forEach { rowTraits ->
                                Row(Modifier.fillMaxWidth().padding(bottom = 6.dp), horizontalArrangement = Arrangement.spacedBy(7.dp)) {
                                    rowTraits.forEach { trait ->
                                        val index = traits.indexOf(trait)
                                        Surface(
                                            shape = RoundedCornerShape(10.dp), color = Wx.ChipBg,
                                            modifier = Modifier.weight(1f),
                                        ) {
                                            Row(Modifier.padding(horizontal = 8.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                                                Text(trait, fontSize = 12.sp, color = Wx.Text, maxLines = 1, overflow = TextOverflow.Ellipsis,
                                                    modifier = Modifier.weight(1f))
                                                Text("换一个", fontSize = 10.sp, color = Wx.Green,
                                                    modifier = Modifier.clickable(enabled = !busy) {
                                                        if (busy) return@clickable
                                                        busy = true; busyLabel = trait
                                                        val current = currentSeed()
                                                        scope.launch {
                                                            val r = vm.api.regenerateSeedField("trait", current, index = index, currentValue = trait)
                                                            when (r) {
                                                                is ApiResult.Success -> {
                                                                    val update = parseSeedFieldUpdate(r.body)
                                                                    val v = update?.value
                                                                    if (v == null) vm.show("AI 改写结果没看懂，请重试")
                                                                    else if (v in traits) vm.show("AI 返回的性格和已有内容重复，请重试")
                                                                    else {
                                                                        val oldTrait = traits.getOrNull(index)
                                                                        if (index in traits.indices) traits[index] = v
                                                                        if (oldTrait != null && oldTrait in anchors) {
                                                                            anchors.removeAll { it == oldTrait }
                                                                            if (anchors.size < CHARACTER_ANCHORS_MAX) anchors.add(v)
                                                                        }
                                                                    }
                                                                }
                                                                is ApiResult.Failure -> vm.show(userErrorText(r.code, r.message))
                                                            }
                                                            busy = false; busyLabel = ""
                                                        }
                                                    }.padding(horizontal = 3.dp))
                                                Text("×", fontSize = 14.sp, color = Wx.Sub,
                                                    modifier = Modifier.clickable(enabled = !busy) {
                                                        if (busy) return@clickable
                                                        val removed = traits.removeAt(index)
                                                        anchors.removeAll { it == removed }
                                                    }.padding(horizontal = 4.dp))
                                            }
                                        }
                                    }
                                    if (rowTraits.size == 1) Spacer(Modifier.weight(1f))
                                }
                            }
                        }
                        Text("点 × 删掉，点「换一个」重拟，最多 5 个", fontSize = 10.5.sp, color = Wx.Sub)
                        SeedEditField(
                            label = "说话方式", value = speech,
                            onChange = { new -> updateAnchored(speech, new) { speech = it } },
                            hint = "她平时怎么开口说话", loading = busy && busyLabel == "说话方式",
                            onRegenerate = {
                                if (busy) return@SeedEditField
                                busy = true; busyLabel = "说话方式"
                                scope.launch {
                                    val r = vm.api.regenerateSeedField("speech_style", currentSeed())
                                    when (r) {
                                        is ApiResult.Success -> parseSeedFieldUpdate(r.body)?.value?.let { new ->
                                            val old = speech; updateAnchored(old, new) { speech = it }
                                        } ?: vm.show("AI 改写结果没看懂，请重试")
                                        is ApiResult.Failure -> vm.show(userErrorText(r.code, r.message))
                                    }
                                    busy = false; busyLabel = ""
                                }
                            },
                        )
                        SeedEditField(
                            label = "底线", value = boundaries,
                            onChange = { new -> updateBoundaryAnchored(boundaries, new) { boundaries = it } },
                            hint = "再亲近也不能越过的事", loading = busy && busyLabel == "底线",
                            onRegenerate = {
                                if (busy) return@SeedEditField
                                busy = true; busyLabel = "底线"
                                scope.launch {
                                    val r = vm.api.regenerateSeedField("boundaries", currentSeed())
                                    when (r) {
                                        is ApiResult.Success -> parseSeedFieldUpdate(r.body)?.value?.let { new ->
                                            val old = boundaries; updateBoundaryAnchored(old, new) { boundaries = it }
                                        } ?: vm.show("AI 改写结果没看懂，请重试")
                                        is ApiResult.Failure -> vm.show(userErrorText(r.code, r.message))
                                    }
                                    busy = false; busyLabel = ""
                                }
                            },
                        )
                        SeedEditField(
                            label = "软肋", value = weakness,
                            onChange = { new -> updateAnchored(weakness, new) { weakness = it } },
                            hint = "她最嘴硬心软的地方", loading = busy && busyLabel == "软肋",
                            onRegenerate = {
                                if (busy) return@SeedEditField
                                busy = true; busyLabel = "软肋"
                                scope.launch {
                                    val r = vm.api.regenerateSeedField("weakness", currentSeed())
                                    when (r) {
                                        is ApiResult.Success -> parseSeedFieldUpdate(r.body)?.value?.let { new ->
                                            val old = weakness; updateAnchored(old, new) { weakness = it }
                                        } ?: vm.show("AI 改写结果没看懂，请重试")
                                        is ApiResult.Failure -> vm.show(userErrorText(r.code, r.message))
                                    }
                                    busy = false; busyLabel = ""
                                }
                            },
                        )
                        SeedEditField(
                            label = "她对待你的方式", value = attitude,
                            onChange = { new -> updateAnchored(attitude, new) { attitude = it } },
                            hint = "也就是她一开始对你的态度", loading = busy && busyLabel == "她对待你的方式",
                            onRegenerate = {
                                if (busy) return@SeedEditField
                                busy = true; busyLabel = "她对待你的方式"
                                scope.launch {
                                    val r = vm.api.regenerateSeedField("initial_attitude", currentSeed())
                                    when (r) {
                                        is ApiResult.Success -> parseSeedFieldUpdate(r.body)?.value?.let { new ->
                                            val old = attitude; updateAnchored(old, new) { attitude = it }
                                        } ?: vm.show("AI 改写结果没看懂，请重试")
                                        is ApiResult.Failure -> vm.show(userErrorText(r.code, r.message))
                                    }
                                    busy = false; busyLabel = ""
                                }
                            },
                        )
                    }
                }
                // 固定设定（可选）
                Card(colors = CardDefaults.cardColors(containerColor = Color.White), shape = RoundedCornerShape(12.dp),
                    modifier = Modifier.fillMaxWidth().padding(top = 10.dp)) {
                    Column(Modifier.padding(12.dp)) {
                        Row(Modifier.fillMaxWidth().clickable { anchorsExpanded = !anchorsExpanded }, verticalAlignment = Alignment.CenterVertically) {
                            Text("不想让她变的部分", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
                            Text("（固定设定，可选）", fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.weight(1f))
                            Text(if (anchorsExpanded) "收起 ⌃" else "展开 ⌄", fontSize = 11.sp, color = Wx.Sub)
                        }
                        Text("选定后成长中不会被改掉，不选也能创建", fontSize = 10.5.sp, color = Wx.Sub,
                            modifier = Modifier.padding(top = 4.dp))
                        if (anchorsExpanded) {
                            val candidates = NewCharacterV2Policy.anchorCandidates(traits, speech, boundaries, weakness, attitude)
                            if (candidates.isEmpty()) {
                                Text("先写好性格、说话方式、底线、软肋或初始态度，这里就会出现可固定的内容。",
                                    fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 8.dp))
                            } else {
                                Column(Modifier.padding(top = 8.dp)) {
                                    candidates.chunked(2).forEach { rowCandidates ->
                                        Row(Modifier.fillMaxWidth().padding(bottom = 6.dp), horizontalArrangement = Arrangement.spacedBy(7.dp)) {
                                            rowCandidates.forEach { candidate ->
                                                val selected = candidate in anchors
                                                Surface(
                                                    shape = RoundedCornerShape(10.dp),
                                                    color = if (selected) Wx.GreenSoft else Wx.ChipBg,
                                                    modifier = Modifier.weight(1f).clickable { toggleAnchor(candidate) },
                                                ) {
                                                    Row(Modifier.padding(horizontal = 8.dp, vertical = 7.dp), verticalAlignment = Alignment.CenterVertically) {
                                                        Text(if (selected) "☑ " else "☐ ", fontSize = 12.sp, color = if (selected) Wx.GreenDark else Wx.Sub)
                                                        Text(candidate, fontSize = 11.sp, color = if (selected) Wx.GreenDark else Wx.Text,
                                                            maxLines = 1, overflow = TextOverflow.Ellipsis)
                                                    }
                                                }
                                            }
                                            if (rowCandidates.size == 1) Spacer(Modifier.weight(1f))
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                Text("固定设定默认锁住，成长进度改不动；可以在「她的成长 → 性格」里手动解开。其他设定会随着相处慢慢变化。",
                    fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(vertical = 8.dp))
                }
                Row(Modifier.fillMaxWidth().padding(top = 2.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(onClick = { if (!busy) saveDraft() }, enabled = !busy,
                        modifier = Modifier.weight(0.35f).height(42.dp), shape = RoundedCornerShape(8.dp)) {
                        Text("另存草稿", color = Wx.Text, fontSize = 13.sp)
                    }
                    OutlinedButton(onClick = {
                        if (busy) return@OutlinedButton
                        val err = NewCharacterV2Policy.validateBasic(name, ageText, gender, professionChoice, professionCustom, personalities.toList())
                        if (err != null) { vm.show(err); return@OutlinedButton }
                        busy = true; busyLabel = "正在重新拟稿…"
                        scope.launch {
                            val r = vm.api.seedDraftV2(
                                name = name.trim(), age = ageText.toIntOrNull() ?: 0, gender = gender,
                                relation = relation.trim(), profession = resolvedProfession(),
                                personalities = personalities.toList(), supplement = supplement.trim(),
                            )
                            when (r) {
                                is ApiResult.Success -> {
                                    val seed = Models.seedDraft(r.body)
                                    if (seed == null) vm.show("AI 返回的内容没看懂，请重试")
                                    else { applySeed(seed); vm.show("已重新拟好初稿") }
                                }
                                is ApiResult.Failure -> vm.show(userErrorText(r.code, r.message))
                            }
                            busy = false; busyLabel = ""
                        }
                    }, enabled = !busy, modifier = Modifier.weight(0.65f).height(42.dp), shape = RoundedCornerShape(8.dp)) {
                        Text("重新拟稿", color = Wx.Text, fontSize = 13.sp)
                    }
                }
                Button(
                    onClick = {
                        if (busy) return@Button
                        val err = NewCharacterV2Policy.validateSeed(name, ageText, gender, traits.toList(), anchors.toList())
                        if (err != null) { vm.show(err); return@Button }
                        val cleanTraits = NewCharacterV2Policy.cleanTraits(traits.toList())
                        val candidates = NewCharacterV2Policy.anchorCandidates(cleanTraits, speech, boundaries, weakness, attitude)
                        val cleanAnchors = anchors.map { it.trim() }.filter { it in candidates }.distinct().take(CHARACTER_ANCHORS_MAX)
                        val seed = SeedDraft(identity.trim(), cleanTraits, speech.trim(), boundaries.trim(),
                            weakness.trim(), attitude.trim(), cleanAnchors, relation.trim())
                        busy = true; busyLabel = "创建中……"
                        scope.launch {
                            when (val r = vm.api.createCharacterWithSeed(name.trim(), ageText.toIntOrNull() ?: 0, seed, gender)) {
                                is ApiResult.Success -> {
                                    draftStore.clear()
                                    vm.show("角色已创建"); vm.invalidateCharacters(); nav.popBackStack()
                                }
                                is ApiResult.Failure -> vm.show(userErrorText(r.code, r.message))
                            }
                            busy = false; busyLabel = ""
                        }
                    },
                    enabled = !busy,
                    modifier = Modifier.fillMaxWidth().padding(top = 8.dp, bottom = 12.dp).height(48.dp),
                    shape = RoundedCornerShape(10.dp),
                    colors = ButtonDefaults.buttonColors(containerColor = Wx.Green),
                ) { Text(if (busy && busyLabel == "创建中……") busyLabel else "创建角色", fontSize = 15.sp) }
            }
        }
    }

    if (showAddTrait) {
        WxAlertDialog(
            onDismissRequest = { showAddTrait = false },
            title = { Text("添加性格", fontWeight = FontWeight.SemiBold) },
            text = {
                WxTextField(
                    value = newTrait, onValueChange = { newTrait = it.take(30) },
                    placeholder = { Text("比如：细心", fontSize = 13.sp, color = Wx.Sub) },
                    singleLine = true, modifier = Modifier.fillMaxWidth(),
                )
            },
            confirmButton = {
                TextButton(enabled = newTrait.trim().isNotEmpty() && traits.size < CHARACTER_TRAITS_MAX, onClick = {
                    val v = newTrait.trim()
                    if (v.isEmpty()) return@TextButton
                    if (traits.size >= CHARACTER_TRAITS_MAX) { vm.show("最多 5 个性格"); return@TextButton }
                    if (v in traits) { vm.show("这个性格已经写过了"); return@TextButton }
                    traits.add(v); showAddTrait = false; newTrait = ""
                }) { Text("添加", color = Wx.Green) }
            },
            dismissButton = { TextButton(onClick = { showAddTrait = false }) { Text("取消", color = Wx.Sub) } },
        )
    }

    if (inspirationOpen) {
        ModalBottomSheet(
            onDismissRequest = { if (!inspirationLoading) inspirationOpen = false },
            containerColor = Color.White,
            shape = RoundedCornerShape(topStart = 20.dp, topEnd = 20.dp),
        ) {
            Column(
                Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).imePadding()
                    .padding(horizontal = 16.dp).padding(bottom = 24.dp),
            ) {
                Text("给我几个灵感", fontSize = 20.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
                Text("挑一句喜欢的，直接填进表单。", fontSize = 12.sp, color = Wx.Sub,
                    modifier = Modifier.padding(top = 4.dp, bottom = 12.dp))
                if (inspirationLoading) {
                    Text("正在想几个有趣的设定…", fontSize = 13.sp, color = Wx.Sub,
                        modifier = Modifier.fillMaxWidth().padding(vertical = 24.dp))
                } else if (inspirationError != null) {
                    Text(inspirationError.orEmpty(), fontSize = 13.sp, color = Wx.Danger,
                        modifier = Modifier.fillMaxWidth().padding(vertical = 16.dp))
                } else {
                    inspirations.forEach { s ->
                        Surface(
                            shape = RoundedCornerShape(12.dp), color = Wx.Sheet,
                            modifier = Modifier.fillMaxWidth().padding(bottom = 10.dp),
                        ) {
                            Row(Modifier.padding(horizontal = 12.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                                Column(Modifier.weight(1f)) {
                                    Text(suggestionSummary(s), fontSize = 13.sp, color = Wx.Text, lineHeight = 18.sp)
                                    if (s.name.isNotBlank()) Text("${s.name} · ${s.age} 岁 · ${s.gender}", fontSize = 10.5.sp, color = Wx.Sub,
                                        modifier = Modifier.padding(top = 3.dp))
                                }
                                Surface(shape = RoundedCornerShape(14.dp), color = Wx.GreenSoft) {
                                    TextButton(
                                        onClick = { applySuggestion(s); inspirationOpen = false },
                                        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 0.dp),
                                        modifier = Modifier.height(34.dp),
                                    ) { Text("用这个", fontSize = 12.sp, color = Wx.GreenDark) }
                                }
                            }
                        }
                    }
                }
                Row(Modifier.fillMaxWidth().padding(top = 4.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Button(
                        onClick = {
                            if (inspirations.isNotEmpty()) { applySuggestion(inspirations.random()); inspirationOpen = false }
                        },
                        enabled = inspirations.isNotEmpty() && !inspirationLoading,
                        modifier = Modifier.weight(1.4f).height(46.dp), shape = RoundedCornerShape(10.dp),
                        colors = ButtonDefaults.buttonColors(containerColor = Wx.Green),
                    ) { Text("随机来一个", fontSize = 14.sp) }
                    OutlinedButton(
                        onClick = { if (!inspirationLoading) inspirationOpen = false },
                        enabled = !inspirationLoading,
                        modifier = Modifier.weight(0.8f).height(46.dp), shape = RoundedCornerShape(10.dp),
                    ) { Text("关闭", color = Wx.Text, fontSize = 14.sp) }
                }
            }
        }
    }
}

@Composable
private fun FieldLabel(text: String) {
    Text(text, fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(top = 10.dp, bottom = 4.dp))
}

@Composable
private fun InlineField(value: String, onChange: (String) -> Unit, hint: String,
                        keyboard: KeyboardOptions = KeyboardOptions.Default) {
    WxTextField(
        value = value, onValueChange = onChange,
        placeholder = { Text(hint, fontSize = 14.sp, color = Wx.Sub) },
        modifier = Modifier.fillMaxWidth(), singleLine = true,
        keyboardOptions = keyboard, shape = RoundedCornerShape(8.dp),
        unfocusedBorderColor = Color.Transparent, focusedBorderColor = Wx.Green,
    )
}

@Composable
private fun SeedEditField(
    label: String, value: String, onChange: (String) -> Unit, hint: String,
    loading: Boolean, onRegenerate: () -> Unit,
) {
    Column(Modifier.fillMaxWidth().padding(top = 10.dp)) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(label, fontSize = 12.sp, color = Wx.Sub)
                Text(hint, fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 2.dp))
            }
            TextButton(onClick = onRegenerate, enabled = !loading,
                contentPadding = PaddingValues(horizontal = 4.dp, vertical = 0.dp)) {
                Text(if (loading) "换一个…" else "换一个", fontSize = 12.sp, color = Wx.Green)
            }
        }
        WxTextField(
            value = value, onValueChange = onChange,
            modifier = Modifier.fillMaxWidth().padding(top = 2.dp), minLines = 1, maxLines = 3,
            shape = RoundedCornerShape(8.dp),
        )
    }
}

@Composable
private fun GenderDropdown(value: String, onChange: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box(Modifier.fillMaxWidth()) {
        Row(
            Modifier.fillMaxWidth().height(44.dp)
                .background(Color.White, RoundedCornerShape(8.dp))
                .clickable { open = true }
                .padding(horizontal = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(value.ifBlank { "请选择" }, fontSize = 14.sp, color = if (value.isBlank()) Wx.Sub else Wx.Text,
                maxLines = 1, modifier = Modifier.weight(1f))
            Text("∨", fontSize = 13.sp, color = Wx.Sub)
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            GENDER_OPTIONS.forEach { g ->
                DropdownMenuItem(
                    text = { Text(g, fontSize = 14.sp, color = if (g == value) Wx.Green else Wx.Text) },
                    onClick = { onChange(g); open = false },
                )
            }
        }
    }
}
