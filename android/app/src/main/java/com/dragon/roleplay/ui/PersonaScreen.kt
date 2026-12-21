package com.dragon.roleplay.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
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
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavHostController
import com.dragon.roleplay.core.ApiResult
import com.dragon.roleplay.data.GrowthState
import com.dragon.roleplay.data.Models
import com.dragon.roleplay.data.PersonaChange
import com.dragon.roleplay.data.PersonaItem
import com.dragon.roleplay.data.PersonaProfile
import com.dragon.roleplay.data.PersonaProfileMeta
import kotlinx.coroutines.launch

private val FieldLabels = mapOf(
    "traits" to "性格", "values" to "看重的东西", "fears" to "怕的东西", "habits" to "习惯",
    "speech_style" to "说话方式", "boundaries" to "底线", "relationships" to "关系",
    "goals" to "目标", "knowledge_limits" to "知识边界", "*" to "整体",
)
private val OriginLabels = mapOf(
    "seed" to "种子", "observed" to "观察", "trained" to "训练", "self_grown" to "自发",
)
private val FieldOrder = listOf("traits", "values", "fears", "habits", "speech_style",
    "boundaries", "relationships", "goals", "knowledge_limits")

private val ChangeKindLabels = mapOf(
    "added" to "新增", "created" to "新增",
    "updated" to "更新", "modified" to "更新",
    "superseded" to "替代",
    "deprecated" to "废弃",
    "removed" to "移除", "deleted" to "删除",
    "rolled_back" to "回滚",
    "rebuilt" to "重算",
    "status_changed" to "状态变化",
    "merged" to "合并",
)
private val StatusLabels = mapOf(
    "observed" to "观察中", "locked" to "已锁定", "inferred" to "推断",
    "deprecated" to "已废弃", "active" to "生效中", "archived" to "已归档",
    "superseded" to "已被替代", "resolved" to "已裁决", "pending" to "待定",
    "seed" to "种子", "missing" to "缺失",
)

private fun originLabel(o: String): String = OriginLabels[o] ?: o
private fun fieldLabel(f: String): String = FieldLabels[f] ?: f
private fun changeKindLabel(k: String): String = ChangeKindLabels[k] ?: k.ifBlank { "变化" }
private fun statusLabel(s: String): String = if (s.isBlank()) "未知" else (StatusLabels[s] ?: s)
private fun fieldLine(field: String, text: String): String {
    val label = fieldLabel(field)
    return if (label.isBlank()) text else "$label：$text"
}
private fun timeText(s: String): String = s.take(16).replace('T', ' ')
private fun apiErrorText(r: ApiResult): String = when (r) {
    is ApiResult.Failure -> "${r.code}: ${r.message}"
    is ApiResult.Success -> "HTTP ${r.status}"
}
private fun personaValueText(item: PersonaItem): String =
    item.value.ifBlank { item.valueNormalized }.ifBlank { "（空）" }

private fun personaStatusText(s: String?): String = statusLabel(s.orEmpty())

internal fun changeValueLine(c: PersonaChange): String {
    val old = c.oldValue?.takeIf { it.isNotBlank() }
    val new = c.newValue?.takeIf { it.isNotBlank() }
    return when (c.kind) {
        "status_changed" -> when {
            old != null && new != null -> "${personaStatusText(old)} → ${personaStatusText(new)}"
            old != null -> "${personaStatusText(old)} → 未知"
            new != null -> "未知 → ${personaStatusText(new)}"
            else -> "（无状态变化）"
        }
        // 只有后端 updated / superseded 记录才展示「旧值 → 新值」。
        "updated", "superseded" -> when {
            old != null && new != null -> "$old → $new"
            old != null -> "$old → （无）"
            new != null -> "（无） → $new"
            else -> "（无值变化）"
        }
        "added", "created" -> (new ?: old)?.let { "新增：$it" } ?: "（无值变化）"
        "removed", "deleted" -> old?.let { "移除：$it" } ?: "（无值变化）"
        "deprecated" -> old?.let { "旧值：$it" } ?: "（无值变化）"
        "rolled_back" -> when {
            old != null && new != null -> "从 $old 回滚到 $new"
            old != null -> "从 $old 回滚"
            new != null -> "回滚到 $new"
            else -> "（无版本信息）"
        }
        "rebuilt" -> when {
            old != null && new != null -> "从 $old 重算为 $new"
            old != null -> "重算 $old"
            new != null -> "重算为 $new"
            else -> "（无版本信息）"
        }
        // 未知 kind 只展示类型标签，不使用旧值/新值暗示发生了替换。
        else -> "（无值变化）"
    }
}

private fun changeKindColor(kind: String): Color = when (kind) {
    "added", "created" -> Color(0xFFE8F7EF)
    "updated", "modified" -> Color(0xFFEAF2FF)
    "superseded" -> Color(0xFFF1EDFF)
    "deprecated", "removed", "deleted" -> Color(0xFFFDECEC)
    "rolled_back" -> Color(0xFFFFF4DF)
    else -> Color(0xFFF0F0F0)
}

private fun changeKindTextColor(kind: String): Color = when (kind) {
    "added", "created" -> Wx.Green
    "updated", "modified" -> Wx.Blue
    "superseded" -> Wx.Purple
    "deprecated", "removed", "deleted" -> Wx.Danger
    "rolled_back" -> Color(0xFF9B6300)
    else -> Wx.Sub
}

internal data class PersonaStatusChange(
    val field: String, val value: String, val oldStatus: String, val newStatus: String,
)
internal data class PersonaDiff(
    val added: List<PersonaItem> = emptyList(),
    val removed: List<PersonaItem> = emptyList(),
    val statusChanged: List<PersonaStatusChange> = emptyList(),
) {
    val isEmpty: Boolean
        get() = added.isEmpty() && removed.isEmpty() && statusChanged.isEmpty()
}

private data class PersonaCompareState(
    val fromVersion: Int = 0,
    val toVersion: Int = 0,
    val result: PersonaDiff? = null,
    val error: String? = null,
)

/** 匹配键只由 field + value_normalized 组成；归一化值为空时返回 null，不参与配对。 */
private fun personaCompareKey(item: PersonaItem): String? {
    val normalized = item.valueNormalized.trim()
    if (normalized.isEmpty()) return null
    return item.field + "\u0000" + normalized
}

/** 仅用于展示排序，不参与匹配判定。 */
private fun personaSortKey(item: PersonaItem): String =
    item.field + "\u0000" + item.valueNormalized.trim().ifEmpty { item.value.trim() }

/**
 * 选中版本（from）到当前版本（to）的只读对比：
 * 只按「字段 + value_normalized」完全匹配同一项；匹配项仅 status 不同时归「状态变化」。
 * 选中版本中未匹配的项归「移除」，当前版本中未匹配的项归「新增」。
 * 不在本地推断「旧值 → 新值」；该形式只展示后端 changes 中 updated / superseded 的记录。
 */
internal fun diffPersona(from: PersonaProfile, to: PersonaProfile): PersonaDiff {
    val added = mutableListOf<PersonaItem>()
    val removed = mutableListOf<PersonaItem>()
    val statusChanged = mutableListOf<PersonaStatusChange>()
    val fields = (from.items.map { it.field } + to.items.map { it.field }).distinct()
        .sortedWith(compareBy<String>(
            { f -> FieldOrder.indexOf(f).let { if (it >= 0) it else Int.MAX_VALUE } },
            { it },
        ))
    for (field in fields) {
        val oldByKey = LinkedHashMap<String, MutableList<PersonaItem>>()
        val newByKey = LinkedHashMap<String, MutableList<PersonaItem>>()
        val oldLeft = mutableListOf<PersonaItem>()
        val newLeft = mutableListOf<PersonaItem>()
        from.items.filter { it.field == field }.forEach { item ->
            val key = personaCompareKey(item)
            if (key == null) oldLeft.add(item)
            else oldByKey.getOrPut(key) { mutableListOf() }.add(item)
        }
        to.items.filter { it.field == field }.forEach { item ->
            val key = personaCompareKey(item)
            if (key == null) newLeft.add(item)
            else newByKey.getOrPut(key) { mutableListOf() }.add(item)
        }
        for ((key, olds) in oldByKey) {
            val news = newByKey[key]
            if (news == null) {
                oldLeft.addAll(olds)
                continue
            }
            val pairs = minOf(olds.size, news.size)
            for (i in 0 until pairs) {
                val o = olds[i]
                val n = news[i]
                if (o.status != n.status) {
                    statusChanged.add(PersonaStatusChange(field, personaValueText(n), o.status, n.status))
                }
            }
            if (olds.size > pairs) oldLeft.addAll(olds.subList(pairs, olds.size))
            if (news.size > pairs) newLeft.addAll(news.subList(pairs, news.size))
        }
        for ((key, news) in newByKey) {
            if (key !in oldByKey) newLeft.addAll(news)
        }
        removed.addAll(oldLeft.sortedBy { personaSortKey(it) })
        added.addAll(newLeft.sortedBy { personaSortKey(it) })
    }
    return PersonaDiff(added = added, removed = removed, statusChanged = statusChanged)
}

@Composable
private fun PersonaChangeEvidence(change: PersonaChange) {
    val changeTurns = change.sourceTurnIds.filter { it.isNotBlank() }
    val memoryIds = change.evidenceMemoryIds.filter { it.isNotBlank() }
    if (change.evidence.isNotEmpty()) {
        change.evidence.forEach { ev ->
            val content = ev.content.ifBlank { ev.memoryId.ifBlank { "暂无证据详情" } }
            Text(
                "证据：$content", fontSize = 12.sp, color = Wx.Text, lineHeight = 17.sp,
                modifier = Modifier.padding(top = 2.dp),
            )
            val turns = ev.sourceTurns.filter { it.isNotBlank() }.ifEmpty { changeTurns }
            val meta = buildString {
                append("证据状态：").append(statusLabel(ev.status))
                if (turns.isNotEmpty()) append(" · 来源轮次：").append(turns.joinToString("、"))
            }
            Text(meta, fontSize = 11.sp, color = Wx.Sub, lineHeight = 16.sp)
        }
    } else if (memoryIds.isNotEmpty()) {
        Text(
            "证据记忆：${memoryIds.joinToString("、")}",
            fontSize = 12.sp, color = Wx.Sub, lineHeight = 17.sp,
            modifier = Modifier.padding(top = 2.dp),
        )
        if (changeTurns.isNotEmpty()) {
            Text(
                "来源轮次：${changeTurns.joinToString("、")}",
                fontSize = 11.sp, color = Wx.Sub, lineHeight = 16.sp,
            )
        }
    } else {
        Text("暂无证据详情", fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(top = 2.dp))
        if (changeTurns.isNotEmpty()) {
            Text(
                "来源轮次：${changeTurns.joinToString("、")}",
                fontSize = 11.sp, color = Wx.Sub, lineHeight = 16.sp,
            )
        }
    }
}

@Composable
private fun PersonaChangeCard(change: PersonaChange, showEvidence: Boolean) {
    Column(
        Modifier.fillMaxWidth().padding(top = 6.dp)
            .background(Wx.Soft, RoundedCornerShape(8.dp)).padding(10.dp),
    ) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text(
                fieldLabel(change.field).ifBlank { "未标明字段" }, fontSize = 12.sp, color = Wx.Sub,
                modifier = Modifier.weight(1f),
            )
            Surface(shape = RoundedCornerShape(10.dp), color = changeKindColor(change.kind)) {
                Text(
                    changeKindLabel(change.kind), fontSize = 10.sp, color = changeKindTextColor(change.kind),
                    modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
                )
            }
        }
        Text(
            changeValueLine(change), fontSize = 13.sp, color = Wx.Text, fontWeight = FontWeight.Medium,
            lineHeight = 18.sp, modifier = Modifier.padding(top = 4.dp),
        )
        if (change.reason.isNotBlank()) {
            Text(
                "原因：${change.reason}", fontSize = 12.sp, color = Wx.Sub, lineHeight = 17.sp,
                modifier = Modifier.padding(top = 3.dp),
            )
        }
        if (showEvidence) {
            Spacer(Modifier.height(4.dp))
            PersonaChangeEvidence(change)
        }
    }
}

@Composable
private fun PersonaDiffGroup(title: String, color: Color, lines: List<String>) {
    if (lines.isEmpty()) return
    Text(
        title, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, color = color,
        modifier = Modifier.padding(top = 8.dp, bottom = 1.dp),
    )
    lines.forEach { line ->
        Text(
            "· $line", fontSize = 12.sp, color = Wx.Text, lineHeight = 17.sp,
            modifier = Modifier.padding(top = 2.dp),
        )
    }
}

@Composable
private fun PersonaCompareSection(
    compare: PersonaCompareState?,
    loading: Boolean,
    selectedVersion: Int,
    currentVersion: Int,
    onCompare: () -> Unit,
) {
    Column(
        Modifier.fillMaxWidth().padding(top = 10.dp)
            .background(Wx.Soft, RoundedCornerShape(8.dp)).padding(10.dp),
    ) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text(
                "与当前版本对比", fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text,
                modifier = Modifier.weight(1f),
            )
            TextButton(onClick = onCompare, enabled = !loading) {
                Text(
                    when {
                        loading -> "对比中…"
                        compare == null -> "开始对比"
                        else -> "重新对比"
                    },
                    fontSize = 12.sp, color = if (loading) Wx.Sub else Wx.Blue,
                )
            }
        }
        Text(
            "v$selectedVersion → 当前 v$currentVersion · 只读取，不修改数据",
            fontSize = 11.sp, color = Wx.Sub,
        )
        Text(
            "按「字段 + 归一化值」精确匹配；未匹配项只列为新增或移除，不推断「旧值→新值」。",
            fontSize = 11.sp, color = Wx.Sub, lineHeight = 16.sp,
        )
        val state = compare
        if (state != null) {
            val err = state.error
            if (err != null) {
                Text(
                    "对比失败：$err", fontSize = 12.sp, color = Wx.Danger, lineHeight = 17.sp,
                    modifier = Modifier.padding(top = 6.dp),
                )
            } else {
                val diff = state.result
                if (diff != null) {
                    if (diff.isEmpty) {
                        Text(
                            "两版人格条目与状态一致", fontSize = 12.sp, color = Wx.Sub,
                            modifier = Modifier.padding(top = 6.dp),
                        )
                    } else {
                        val fromV = if (state.fromVersion > 0) state.fromVersion else selectedVersion
                        val toV = if (state.toVersion > 0) state.toVersion else currentVersion
                        PersonaDiffGroup(
                            "新增（当前 v$toV 有、选中 v$fromV 没有）", Wx.Green,
                            diff.added.map { fieldLine(it.field, personaValueText(it)) },
                        )
                        PersonaDiffGroup(
                            "移除（选中 v$fromV 有、当前 v$toV 没有）", Wx.Danger,
                            diff.removed.map { fieldLine(it.field, personaValueText(it)) },
                        )
                        PersonaDiffGroup(
                            "状态变化（字段 + 归一化值相同，仅状态不同）", Wx.Purple,
                            diff.statusChanged.map {
                                fieldLine(
                                    it.field,
                                    "${it.value}（${statusLabel(it.oldStatus)} → ${statusLabel(it.newStatus)}）",
                                )
                            },
                        )
                    }
                }
            }
        } else if (!loading) {
            Text(
                "点击「开始对比」查看两版差异。", fontSize = 11.sp, color = Wx.Sub,
                modifier = Modifier.padding(top = 6.dp),
            )
        }
    }
}

@Composable
private fun PersonaVersionDialog(
    target: PersonaProfileMeta,
    isCurrent: Boolean,
    profile: PersonaProfile?,
    loading: Boolean,
    error: String?,
    compare: PersonaCompareState?,
    compareLoading: Boolean,
    showEvidence: Boolean,
    currentVersion: Int,
    onToggleEvidence: () -> Unit,
    onReload: () -> Unit,
    onCompare: () -> Unit,
    onRollback: () -> Unit,
    onClose: () -> Unit,
) {
    val dismissAction: @Composable (() -> Unit)? = if (isCurrent) null else {
        { TextButton(onClick = onRollback) { Text("回滚到此版本", fontSize = 13.sp, color = Wx.Blue) } }
    }
    WxAlertDialog(
        onDismissRequest = onClose,
        title = {
            Text(
                "人格 v${target.version}" + if (isCurrent) " · 当前" else "",
                fontWeight = FontWeight.SemiBold, fontSize = 16.sp, color = Wx.Text,
            )
        },
        text = {
            Column(Modifier.fillMaxWidth()) {
                Text(
                    "${target.itemCount} 条 · ${timeText(target.createdAt).ifBlank { "时间未知" }} · ${target.changeCount} 处变化",
                    fontSize = 11.sp, color = Wx.Sub,
                )
                if (loading) {
                    Text(
                        "正在加载版本详情…", fontSize = 13.sp, color = Wx.Sub,
                        modifier = Modifier.padding(top = 12.dp),
                    )
                } else {
                    if (error != null) {
                        Text(
                            "版本详情加载失败：$error", fontSize = 12.sp, color = Wx.Danger,
                            lineHeight = 17.sp, modifier = Modifier.padding(top = 8.dp),
                        )
                        TextButton(onClick = onReload) { Text("重试", fontSize = 12.sp, color = Wx.Blue) }
                    }
                    if (profile != null) {
                        if (isCurrent) {
                            Text(
                                "这是当前版本", fontSize = 11.sp, color = Wx.Sub,
                                modifier = Modifier.padding(top = 8.dp),
                            )
                        } else {
                            PersonaCompareSection(
                                compare = compare,
                                loading = compareLoading,
                                selectedVersion = target.version,
                                currentVersion = currentVersion,
                                onCompare = onCompare,
                            )
                        }
                        Text(
                            "本版变化记录（${profile.changes.size}）", fontSize = 13.sp,
                            fontWeight = FontWeight.SemiBold, color = Wx.Text,
                            modifier = Modifier.padding(top = 12.dp),
                        )
                        if (profile.changes.isEmpty()) {
                            Text(
                                "这个版本没有记录变化详情", fontSize = 12.sp, color = Wx.Sub,
                                modifier = Modifier.padding(top = 4.dp),
                            )
                        } else {
                            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                                Text(
                                    "共 ${profile.changes.size} 条变化", fontSize = 11.sp, color = Wx.Sub,
                                    modifier = Modifier.weight(1f),
                                )
                                TextButton(onClick = onToggleEvidence) {
                                    Text(if (showEvidence) "收起证据" else "展开证据", fontSize = 11.sp, color = Wx.Blue)
                                }
                            }
                            profile.changes.forEach { c -> PersonaChangeCard(c, showEvidence) }
                        }
                    }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = onClose) { Text("关闭", fontSize = 13.sp, color = Wx.Sub) }
        },
        dismissButton = dismissAction,
    )
}

@Composable
fun PersonaScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    val items = remember(cid) { mutableStateListOf<PersonaItem>() }
    val profiles = remember(cid) { mutableStateListOf<PersonaProfileMeta>() }
    var version by remember(cid) { mutableStateOf(0) }
    var tab by remember(cid) { mutableStateOf(0) }
    var growth by remember(cid) { mutableStateOf<GrowthState?>(null) }
    var rollbackTarget by remember(cid) { mutableStateOf<Int?>(null) }
    var anchorTarget by remember(cid) { mutableStateOf<Pair<PersonaItem, Boolean>?>(null) }
    var detailTarget by remember(cid) { mutableStateOf<PersonaProfileMeta?>(null) }
    var detailProfile by remember(cid) { mutableStateOf<PersonaProfile?>(null) }
    var detailLoading by remember(cid) { mutableStateOf(false) }
    var detailError by remember(cid) { mutableStateOf<String?>(null) }
    var detailReloadTick by remember(cid) { mutableStateOf(0) }
    var detailShowEvidence by remember(cid) { mutableStateOf(true) }
    var compareState by remember(cid) { mutableStateOf<PersonaCompareState?>(null) }
    var compareLoading by remember(cid) { mutableStateOf(false) }
    var compareToken by remember(cid) { mutableStateOf(0) }
    val scope = rememberCoroutineScope()

    fun closeDetail() {
        compareToken += 1
        detailTarget = null
        detailProfile = null
        detailError = null
        detailLoading = false
        detailShowEvidence = true
        compareState = null
        compareLoading = false
    }

    fun openDetail(meta: PersonaProfileMeta) {
        compareToken += 1
        detailTarget = meta
        detailProfile = null
        detailError = null
        detailLoading = true
        detailShowEvidence = true
        detailReloadTick = 0
        compareState = null
        compareLoading = false
    }

    suspend fun reload() {
        when (val r = vm.api.persona(cid)) {
            is ApiResult.Success -> {
                val p = Models.persona(r.body)
                version = p.version
                items.clear(); items.addAll(p.items)
            }
            is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
        }
        when (val r = vm.api.personaProfiles(cid)) {
            is ApiResult.Success -> { profiles.clear(); profiles.addAll(Models.profileMetas(r.body)) }
            is ApiResult.Failure -> Unit
        }
        when (val r = vm.api.growth(cid)) {
            is ApiResult.Success -> growth = Models.growth(r.body)
            is ApiResult.Failure -> Unit
        }
    }
    LaunchedEffect(cid) { reload() }

    // 某个版本的详情：只读取该版本快照与 changes，不修改数据。
    LaunchedEffect(detailTarget?.id, detailReloadTick) {
        val target = detailTarget ?: return@LaunchedEffect
        detailLoading = true
        detailError = null
        detailProfile = null
        when (val r = vm.api.personaProfile(target.id)) {
            is ApiResult.Success -> {
                detailProfile = Models.persona(r.body)
                detailLoading = false
            }
            is ApiResult.Failure -> {
                detailError = apiErrorText(r)
                detailLoading = false
                vm.show("${r.code}: ${r.message}")
            }
        }
    }

    // 与当前版本对比：重新拉取当前人格和选中版本快照，仅做本地对比展示。
    fun startCompare(target: PersonaProfileMeta) {
        if (compareLoading) return
        compareLoading = true
        compareState = null
        val token = ++compareToken
        scope.launch {
            val curResult = vm.api.persona(cid)
            if (token != compareToken) return@launch
            if (curResult is ApiResult.Failure) {
                compareState = PersonaCompareState(error = apiErrorText(curResult))
                compareLoading = false
                vm.show("${curResult.code}: ${curResult.message}")
                return@launch
            }
            val oldResult = vm.api.personaProfile(target.id)
            if (token != compareToken) return@launch
            if (oldResult is ApiResult.Failure) {
                compareState = PersonaCompareState(error = apiErrorText(oldResult))
                compareLoading = false
                vm.show("${oldResult.code}: ${oldResult.message}")
                return@launch
            }
            val curProfile = Models.persona((curResult as ApiResult.Success).body)
            val oldProfile = Models.persona((oldResult as ApiResult.Success).body)
            detailProfile = oldProfile
            compareState = PersonaCompareState(
                fromVersion = oldProfile.version,
                toVersion = curProfile.version,
                result = diffPersona(oldProfile, curProfile),
            )
            compareLoading = false
        }
    }

    Column(Modifier.fillMaxSize().background(Wx.Bg)) {
        Row(Modifier.fillMaxWidth().height(48.dp).background(Wx.Bg), verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = { nav.popBackStack() }) { Text("‹", fontSize = 30.sp, color = Wx.Text) }
            Text("人格", fontWeight = FontWeight.SemiBold, fontSize = 16.sp, color = Wx.Text,
                modifier = Modifier.weight(1f))
            Text("v$version", fontSize = 13.sp, color = Wx.Sub, modifier = Modifier.padding(end = 12.dp))
            TextButton(onClick = {
                scope.launch {
                    when (val r = vm.api.personaRebuild(cid)) {
                        is ApiResult.Success -> { vm.show("已重算人格"); reload() }
                        is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                    }
                }
            }) { Text("重算", fontSize = 12.sp, color = Wx.Blue) }
        }
        Row(Modifier.fillMaxWidth().background(Color.White)) {
            listOf("当前人格", "成长时间线").forEachIndexed { i, label ->
                Column(
                    Modifier.weight(1f).clickable { tab = i }.padding(vertical = 9.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Text(label, fontSize = 13.sp, color = if (tab == i) Wx.Green else Wx.Sub,
                        fontWeight = if (tab == i) FontWeight.Bold else FontWeight.Normal)
                    Box(Modifier.padding(top = 5.dp).width(54.dp).height(2.dp)
                        .background(if (tab == i) Wx.Green else Color.Transparent))
                }
            }
        }
        if (tab == 0) {
            Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(12.dp)) {
                val active = items.filter { it.status != "deprecated" }
                val grouped = active.groupBy { it.field }
                val order = FieldOrder + grouped.keys.filter { it !in FieldOrder }
                Column(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(10.dp)).padding(12.dp)) {
                    order.forEach { f ->
                        val list = grouped[f] ?: return@forEach
                        Row(Modifier.fillMaxWidth().padding(vertical = 6.dp), verticalAlignment = Alignment.Top) {
                            Text(fieldLabel(f), fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.width(72.dp))
                            Column(Modifier.weight(1f)) {
                                list.forEach { p ->
                                    Row(Modifier.fillMaxWidth().padding(bottom = 5.dp), verticalAlignment = Alignment.CenterVertically) {
                                        Text(
                                            (if (p.status == "locked") "★ " else "") + p.value,
                                            fontSize = 13.sp, color = Wx.Text, modifier = Modifier.weight(1f),
                                        )
                                        Surface(
                                            shape = RoundedCornerShape(10.dp),
                                            color = when (p.origin) {
                                                "seed" -> Wx.AmberSoft
                                                "trained" -> Color(0xFFEAF2FF)
                                                "self_grown" -> Color(0xFFF1EDFF)
                                                else -> Wx.ChipBg
                                            },
                                            modifier = Modifier.widthIn(min = 40.dp),
                                        ) {
                                            Box(Modifier.widthIn(min = 40.dp), contentAlignment = Alignment.Center) {
                                                Text(originLabel(p.origin), fontSize = 10.sp,
                                                    color = if (p.origin == "seed") Color(0xFF9B6300) else Wx.Sub,
                                                    textAlign = androidx.compose.ui.text.style.TextAlign.Center,
                                                    modifier = Modifier.padding(horizontal = 6.dp, vertical = 1.dp))
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        HorizontalDivider(color = Wx.Line)
                    }
                    if (active.isEmpty()) Text("还没有人格条目", fontSize = 12.sp, color = Wx.Sub)
                }
                Text("锚点管理", fontSize = 12.sp, color = Wx.Sub,
                    modifier = Modifier.padding(top = 12.dp, bottom = 5.dp, start = 2.dp))
                Column(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(10.dp)).padding(12.dp)) {
                    val seedItems = items.filter { it.origin == "seed" && it.status != "deprecated" }
                    seedItems.forEach { p ->
                        Row(Modifier.fillMaxWidth().padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text((if (p.status == "locked") "★ " else "☆ ") + p.value, fontSize = 13.sp,
                                color = Wx.Text, modifier = Modifier.weight(1f))
                            TextButton(onClick = {
                                if (p.status == "locked") anchorTarget = p to false
                                else anchorTarget = p to true
                            }) {
                                Text(if (p.status == "locked") "解锁" else "设为锚点", fontSize = 12.sp, color = Wx.Blue)
                            }
                        }
                    }
                    if (seedItems.isEmpty()) Text("没有种子条目可设为锚点", fontSize = 12.sp, color = Wx.Sub)
                    Text("锚点默认锁定，成长推进改不动；解锁后可被改写，也可以随时重新锁定。",
                        fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 4.dp))
                }
            }
        } else {
            Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(12.dp)) {
                Column(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(10.dp)).padding(12.dp)) {
                    profiles.sortedByDescending { it.version }.forEach { p ->
                        Row(Modifier.fillMaxWidth().padding(vertical = 5.dp), verticalAlignment = Alignment.CenterVertically) {
                            Column(
                                Modifier.weight(1f).clickable { openDetail(p) }.padding(vertical = 3.dp),
                            ) {
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                    Text("v${p.version}", fontWeight = FontWeight.SemiBold, fontSize = 13.sp, color = Wx.Text)
                                    if (p.version == version) {
                                        Text(
                                            "当前", fontSize = 11.sp, fontWeight = FontWeight.SemiBold,
                                            color = Wx.Green, modifier = Modifier.padding(start = 5.dp),
                                        )
                                    }
                                }
                                Text(
                                    "${p.itemCount} 条 · ${timeText(p.createdAt).ifBlank { "时间未知" }} · ${p.changeCount} 处变化",
                                    fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 1.dp),
                                )
                                Text(
                                    "查看变化详情 ›", fontSize = 11.sp, color = Wx.Blue,
                                    modifier = Modifier.padding(top = 1.dp),
                                )
                            }
                            if (p.version != version) {
                                TextButton(onClick = { rollbackTarget = p.version }) {
                                    Text("回滚到此版本", fontSize = 12.sp, color = Wx.Blue)
                                }
                            }
                        }
                        HorizontalDivider(color = Wx.Line)
                    }
                    if (profiles.isEmpty()) Text("还没有版本记录", fontSize = 12.sp, color = Wx.Sub)
                }
                Text("回滚会在成长时间线中新建一个版本，并保留全部旧版本历史。",
                    fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(8.dp, 8.dp))
            }
        }
    }

    val dt = detailTarget
    if (dt != null) {
        PersonaVersionDialog(
            target = dt,
            isCurrent = dt.version == version,
            profile = detailProfile,
            loading = detailLoading,
            error = detailError,
            compare = compareState,
            compareLoading = compareLoading,
            showEvidence = detailShowEvidence,
            currentVersion = version,
            onToggleEvidence = { detailShowEvidence = !detailShowEvidence },
            onReload = { detailReloadTick += 1 },
            onCompare = { startCompare(dt) },
            onRollback = {
                closeDetail()
                rollbackTarget = dt.version
            },
            onClose = { closeDetail() },
        )
    }

    val rt = rollbackTarget
    if (rt != null) {
        WxAlertDialog(onDismissRequest = { rollbackTarget = null },
            title = { Text("回滚到人格 v$rt？") },
            text = { Text("确认后会以人格 v$rt 的内容新建一个版本；当前人格 v$version 和全部旧版本历史都会保留在成长时间线里。",
                fontSize = 13.sp, color = Wx.Sub, lineHeight = 20.sp) },
            confirmButton = { TextButton(onClick = {
                rollbackTarget = null
                scope.launch {
                    when (val r = vm.api.personaRollback(cid, rt)) {
                        is ApiResult.Success -> { vm.show("已回滚到 v$rt"); reload() }
                        is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                    }
                }
            }) { Text("确认回滚", color = Wx.Green) } },
            dismissButton = { TextButton(onClick = { rollbackTarget = null }) { Text("取消", color = Wx.Sub) } })
    }
    val at = anchorTarget
    if (at != null) {
        val (item, locked) = at
        WxAlertDialog(onDismissRequest = { anchorTarget = null },
            title = { Text(if (locked) "设为锚点「${item.value}」？" else "解锁锚点「${item.value}」？") },
            text = { Text(if (locked) "设为锚点后会锁定，成长推进改不动它；可在人格页随时解锁。"
                else "解锁后，这个性格可以被成长推进改写。\n\n已经发生的成长不会被抹掉，但后续可能向别的方向发展。你随时可以在人格页重新锁定它。",
                fontSize = 13.sp, color = Wx.Sub, lineHeight = 20.sp) },
            confirmButton = { TextButton(onClick = {
                anchorTarget = null
                val currentAnchors = growth?.anchors?.size ?: 0
                if (locked && currentAnchors >= 9) { vm.show("最多 9 个锚点"); return@TextButton }
                scope.launch {
                    when (val r = vm.api.setAnchor(cid, item.field, item.value, locked)) {
                        is ApiResult.Success -> { vm.show(if (locked) "已锁定为锚点" else "已解锁"); reload() }
                        is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                    }
                }
            }) { Text(if (locked) "锁定" else "解锁", color = if (locked) Wx.Green else Wx.Danger) } },
            dismissButton = { TextButton(onClick = { anchorTarget = null }) { Text("取消", color = Wx.Sub) } })
    }
}
