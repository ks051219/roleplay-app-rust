package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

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
import com.dragon.roleplay.data.Character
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
    "seed" to "初始设定", "observed" to "相处中看到", "trained" to "相处中形成", "self_grown" to "自己慢慢变化",
)
private val FieldOrder = listOf("traits", "values", "fears", "habits", "speech_style",
    "boundaries", "relationships", "goals", "knowledge_limits")

private val ChangeKindLabels = mapOf(
    "added" to "新增", "created" to "新增",
    "updated" to "更新", "modified" to "更新",
    "superseded" to "替换",
    "deprecated" to "不再使用",
    "removed" to "移除", "deleted" to "删除",
    "rolled_back" to "恢复",
    "rebuilt" to "重新整理",
    "status_changed" to "状态变化",
    "merged" to "合并",
)
private val StatusLabels = mapOf(
    "observed" to "观察中", "locked" to "已锁住", "inferred" to "推断",
    "deprecated" to "不再使用", "active" to "生效中", "archived" to "已收起",
    "superseded" to "已被替换", "resolved" to "已确认", "pending" to "待定",
    "seed" to "初始设定", "missing" to "没找到",
)

private fun originLabel(o: String): String = OriginLabels[o] ?: o
private fun fieldLabel(f: String): String = FieldLabels[f] ?: f
private fun changeKindLabel(k: String): String = ChangeKindLabels[k] ?: k.ifBlank { "变化" }

/** 把后端人格变化 reason 转成用户能读懂的中文说明；未知值统一给中性兜底。 */
internal fun personaReasonText(reason: String): String {
    val key = reason.trim()
    return when {
        key == "new_persona_item" || key == "persona_item_added" || key == "item_added" ->
            "聊天里出现了新的稳定表现，系统自动记入性格设定"
        key == "item_removed" || key == "persona_item_removed" -> "这项表现缺少新的依据，系统自动淡出"
        key == "evidence_threshold_met" -> "聊天依据积累够了，从推断变为已观察"
        key == "evidence_below_threshold" -> "近期依据不足，从已观察退回推断"
        key == "evidence_insufficient_or_superseded" -> "依据不足或被新的表现替换"
        key == "status_reactivated" -> "重新有了依据"
        key == "anchor_locked" -> "设为固定设定"
        key == "locked_anchor_changed" -> "固定设定被解开或改写"
        key == "value_display_updated" -> "同一性格条目的措辞自动调整"
        key == "conflict_superseded_by_higher_score" || key == "superseded" -> "被更有依据的新说法替换"
        key == "persona_rebuild" -> "你点了重新整理，按记忆重新生成"
        key.startsWith("rollback_to_version_") -> "恢复到旧版本"
        key == "rebuild_item_added" -> "重新整理性格时新加入的表现"
        key == "rebuild_item_removed" -> "重新整理性格时移除的表现"
        key == "rollback_item_added" -> "恢复旧版本后新加入的表现"
        key == "rollback_item_removed" -> "恢复旧版本后移除的表现"
        key == "reset_item_added" -> "重置性格后新加入的表现"
        key == "reset_item_removed" -> "重置性格后移除的表现"
        key == "stale_item_added" -> "清理过时内容时新加入的表现"
        key == "stale_item_removed" -> "清理过时内容时移除的表现"
        key == "evidence_merged_or_filtered" -> "重复或多余的依据已合并、过滤"
        key == "confidence_updated" -> "这条表现的可信程度有更新"
        key == "origin_updated" -> "这条表现的来源标记有更新"
        key == "stale_evidence" -> "依据随时间变旧，可信程度已下调"
        key == "stale_expired" -> "长期没有新依据，已收起为过时表现"
        key == "initial_profile" -> "根据初始设定生成性格"
        key == "status_changed" -> "这条表现的状态发生变化"
        else -> "系统根据聊天记录自动更新"
    }
}
private fun statusLabel(s: String): String = if (s.isBlank()) "未知" else (StatusLabels[s] ?: s)
private fun fieldLine(field: String, text: String): String {
    val label = fieldLabel(field)
    return if (label.isBlank()) text else "$label：$text"
}
private fun timeText(s: String): String = s.take(16).replace('T', ' ')
private fun apiErrorText(r: ApiResult): String = when (r) {
    is ApiResult.Failure -> "${userErrorText(r.code, r.message)}"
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
        "deprecated" -> old?.let { "不再使用：$it" } ?: "（无值变化）"
        "rolled_back" -> when {
            old != null && new != null -> "从 $old 恢复到 $new"
            old != null -> "从 $old 恢复"
            new != null -> "恢复到 $new"
            else -> "（没有旧版信息）"
        }
        "rebuilt" -> when {
            old != null && new != null -> "从 $old 重新整理为 $new"
            old != null -> "重新整理 $old"
            new != null -> "重新整理为 $new"
            else -> "（没有旧版信息）"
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
            val content = ev.content.ifBlank { ev.memoryId.ifBlank { "还没有依据详情" } }
            Text(
                "依据：$content", fontSize = 12.sp, color = Wx.Text, lineHeight = 17.sp,
                modifier = Modifier.padding(top = 2.dp),
            )
            val turns = ev.sourceTurns.filter { it.isNotBlank() }.ifEmpty { changeTurns }
            val meta = buildString {
                append("依据情况：").append(statusLabel(ev.status))
                if (turns.isNotEmpty()) append(" · 来自哪次对话：").append(turns.joinToString("、"))
            }
            Text(meta, fontSize = 11.sp, color = Wx.Sub, lineHeight = 16.sp)
        }
    } else if (memoryIds.isNotEmpty()) {
        Text(
            "依据的记忆：${memoryIds.joinToString("、")}",
            fontSize = 12.sp, color = Wx.Sub, lineHeight = 17.sp,
            modifier = Modifier.padding(top = 2.dp),
        )
        if (changeTurns.isNotEmpty()) {
            Text(
                "来自哪次对话：${changeTurns.joinToString("、")}",
                fontSize = 11.sp, color = Wx.Sub, lineHeight = 16.sp,
            )
        }
    } else {
        Text("还没有依据详情", fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(top = 2.dp))
        if (changeTurns.isNotEmpty()) {
            Text(
                "来自哪次对话：${changeTurns.joinToString("、")}",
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
                fieldLabel(change.field).ifBlank { "还没标明是哪一项" }, fontSize = 12.sp, color = Wx.Sub,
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
                "原因：${personaReasonText(change.reason)}", fontSize = 12.sp, color = Wx.Sub, lineHeight = 17.sp,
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
                "与当前这版对比", fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text,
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
            "第 $selectedVersion 版 → 当前第 $currentVersion 版 · 只读取，不修改数据",
            fontSize = 11.sp, color = Wx.Sub,
        )
        Text(
            "按内容是否一致来对应两版；对不上的只列为新增或移除，不猜测原来是改成了什么。",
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
                            "两版性格条目和状态一致", fontSize = 12.sp, color = Wx.Sub,
                            modifier = Modifier.padding(top = 6.dp),
                        )
                    } else {
                        val fromV = if (state.fromVersion > 0) state.fromVersion else selectedVersion
                        val toV = if (state.toVersion > 0) state.toVersion else currentVersion
                        PersonaDiffGroup(
                            "新增（当前第 $toV 版有、选中第 $fromV 版没有）", Wx.Green,
                            diff.added.map { fieldLine(it.field, personaValueText(it)) },
                        )
                        PersonaDiffGroup(
                            "移除（选中第 $fromV 版有、当前第 $toV 版没有）", Wx.Danger,
                            diff.removed.map { fieldLine(it.field, personaValueText(it)) },
                        )
                        PersonaDiffGroup(
                            "状态变化（内容相同，状态不同）", Wx.Purple,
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
        { TextButton(onClick = onRollback) { Text("恢复到这一版", fontSize = 13.sp, color = Wx.Blue) } }
    }
    WxAlertDialog(
        onDismissRequest = onClose,
        title = {
            Text(
                "第 ${target.version} 版性格设定" + if (isCurrent) " · 当前" else "",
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
                        "正在加载这一版的详情…", fontSize = 13.sp, color = Wx.Sub,
                        modifier = Modifier.padding(top = 12.dp),
                    )
                } else {
                    if (error != null) {
                        Text(
                            "这一版的详情加载失败：$error", fontSize = 12.sp, color = Wx.Danger,
                            lineHeight = 17.sp, modifier = Modifier.padding(top = 8.dp),
                        )
                        TextButton(onClick = onReload) { Text("重试", fontSize = 12.sp, color = Wx.Blue) }
                    }
                    if (profile != null) {
                        if (isCurrent) {
                            Text(
                                "这是当前这一版", fontSize = 11.sp, color = Wx.Sub,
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
                            "这一版的改动记录（${profile.changes.size}）", fontSize = 13.sp,
                            fontWeight = FontWeight.SemiBold, color = Wx.Text,
                            modifier = Modifier.padding(top = 12.dp),
                        )
                        if (profile.changes.isEmpty()) {
                            Text(
                                "这一版没有改动详情", fontSize = 12.sp, color = Wx.Sub,
                                modifier = Modifier.padding(top = 4.dp),
                            )
                        } else {
                            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                                Text(
                                    "共 ${profile.changes.size} 处改动", fontSize = 11.sp, color = Wx.Sub,
                                    modifier = Modifier.weight(1f),
                                )
                                TextButton(onClick = onToggleEvidence) {
                                    Text(if (showEvidence) "收起依据" else "展开依据", fontSize = 11.sp, color = Wx.Blue)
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
    var characterInfo by remember(cid) { mutableStateOf<Character?>(null) }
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
        when (val r = vm.api.character(cid)) {
            is ApiResult.Success -> characterInfo = Models.character(r.body)
            is ApiResult.Failure -> Unit
        }
        when (val r = vm.api.persona(cid)) {
            is ApiResult.Success -> {
                val p = Models.persona(r.body)
                version = p.version
                items.clear(); items.addAll(p.items)
            }
            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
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
                vm.show("${userErrorText(r.code, r.message)}")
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
                vm.show("${userErrorText(curResult.code, curResult.message)}")
                return@launch
            }
            val oldResult = vm.api.personaProfile(target.id)
            if (token != compareToken) return@launch
            if (oldResult is ApiResult.Failure) {
                compareState = PersonaCompareState(error = apiErrorText(oldResult))
                compareLoading = false
                vm.show("${userErrorText(oldResult.code, oldResult.message)}")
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
            Text("她的性格", fontWeight = FontWeight.SemiBold, fontSize = 16.sp, color = Wx.Text,
                modifier = Modifier.weight(1f))
            Text("第 $version 版", fontSize = 13.sp, color = Wx.Sub, modifier = Modifier.padding(end = 12.dp))
            TextButton(onClick = {
                scope.launch {
                    when (val r = vm.api.personaRebuild(cid)) {
                        is ApiResult.Success -> { vm.show("已重新整理性格"); reload() }
                        is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                    }
                }
            }) { Text("重新整理", fontSize = 12.sp, color = Wx.Blue) }
        }
        Row(Modifier.fillMaxWidth().background(Color.White)) {
            listOf("当前性格", "修改记录").forEachIndexed { i, label ->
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
        Text(
            "这里的性格表现是系统根据聊天记忆自动整理的，不是你手填的；觉得不对，可以到「修改记录」恢复到旧版，或点右上「重新整理」；最初的设定可以设为固定设定。",
            fontSize = 11.sp, color = Wx.Sub, lineHeight = 16.sp,
            modifier = Modifier.fillMaxWidth().background(Wx.Bg)
                .padding(horizontal = 14.dp, vertical = 8.dp),
        )
        if (tab == 0) {
            Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(12.dp)) {
                characterInfo?.let { info ->
                    if (info.creator.isNotBlank() || info.characterVersion.isNotBlank() ||
                        info.tags.isNotEmpty() || info.creatorNotes.isNotBlank()) {
                        Column(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(10.dp)).padding(12.dp)) {
                            Text("角色资料", fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
                            Text("作者：${info.creator.ifBlank { "未填写" }} · 版本：${info.characterVersion.ifBlank { "未填写" }}",
                                fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(top = 6.dp))
                            Text("标签：${info.tags.joinToString("、").ifBlank { "未填写" }}",
                                fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(top = 4.dp))
                            if (info.creatorNotes.isNotBlank()) {
                                Text("作者备注（只在资料里显示，不参与对话）", fontSize = 12.sp, color = Wx.Sub,
                                    modifier = Modifier.padding(top = 8.dp))
                                Text(info.creatorNotes, fontSize = 12.sp, color = Wx.Text,
                                    lineHeight = 18.sp, modifier = Modifier.padding(top = 4.dp))
                            }
                        }
                        Spacer(Modifier.height(10.dp))
                    }
                }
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
                    if (active.isEmpty()) Text("还没有性格条目", fontSize = 12.sp, color = Wx.Sub)
                }
                Text("固定设定管理", fontSize = 12.sp, color = Wx.Sub,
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
                                Text(if (p.status == "locked") "解开" else "设为固定", fontSize = 12.sp, color = Wx.Blue)
                            }
                        }
                    }
                    if (seedItems.isEmpty()) Text("没有初始设定条目可设为固定设定", fontSize = 12.sp, color = Wx.Sub)
                    Text("固定设定默认锁住，成长进度改不动；解开后可能会变，也可以随时重新锁上。",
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
                                    Text("第 ${p.version} 版", fontWeight = FontWeight.SemiBold, fontSize = 13.sp, color = Wx.Text)
                                    if (p.version == version) {
                                        Text(
                                            "当前", fontSize = 11.sp, fontWeight = FontWeight.SemiBold,
                                            color = Wx.Green, modifier = Modifier.padding(start = 5.dp),
                                        )
                                    }
                                }
                                Text(
                                    "${p.itemCount} 条 · ${timeText(p.createdAt).ifBlank { "时间未知" }} · ${p.changeCount} 处改动",
                                    fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 1.dp),
                                )
                                Text(
                                    "查看改动详情 ›", fontSize = 11.sp, color = Wx.Blue,
                                    modifier = Modifier.padding(top = 1.dp),
                                )
                            }
                            if (p.version != version) {
                                TextButton(onClick = { rollbackTarget = p.version }) {
                                    Text("恢复到这一版", fontSize = 12.sp, color = Wx.Blue)
                                }
                            }
                        }
                        HorizontalDivider(color = Wx.Line)
                    }
                    if (profiles.isEmpty()) Text("还没有修改记录", fontSize = 12.sp, color = Wx.Sub)
                }
                Text("恢复会在修改记录中新建一版，并保留全部旧版记录。",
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
            title = { Text("恢复到第 $rt 版？") },
            text = { Text("确认后会以第 $rt 版性格设定的内容新建一版；当前第 $version 版和全部旧版记录都会保留在修改记录里。",
                fontSize = 13.sp, color = Wx.Sub, lineHeight = 20.sp) },
            confirmButton = { TextButton(onClick = {
                rollbackTarget = null
                scope.launch {
                    when (val r = vm.api.personaRollback(cid, rt)) {
                        is ApiResult.Success -> { vm.show("已恢复到第 $rt 版"); reload() }
                        is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                    }
                }
            }) { Text("确认恢复", color = Wx.Green) } },
            dismissButton = { TextButton(onClick = { rollbackTarget = null }) { Text("取消", color = Wx.Sub) } })
    }
    val at = anchorTarget
    if (at != null) {
        val (item, locked) = at
        WxAlertDialog(onDismissRequest = { anchorTarget = null },
            title = { Text(if (locked) "设为固定设定「${item.value}」？" else "解开固定设定「${item.value}」？") },
            text = { Text(if (locked) "设为固定设定后会锁住，成长进度改不动它；可在性格页随时解开。"
                else "解开后，这个性格可以被成长进度改写。\n\n已经发生的成长不会被抹掉，但后续可能向别的方向发展。你随时可以在性格页重新锁住它。",
                fontSize = 13.sp, color = Wx.Sub, lineHeight = 20.sp) },
            confirmButton = { TextButton(onClick = {
                anchorTarget = null
                val currentAnchors = growth?.anchors?.size ?: 0
                if (locked && currentAnchors >= 9) { vm.show("最多 9 条固定设定"); return@TextButton }
                scope.launch {
                    when (val r = vm.api.setAnchor(cid, item.field, item.value, locked)) {
                        is ApiResult.Success -> { vm.show(if (locked) "已锁住为固定设定" else "已解开"); reload() }
                        is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                    }
                }
            }) { Text(if (locked) "锁住" else "解开", color = if (locked) Wx.Green else Wx.Danger) } },
            dismissButton = { TextButton(onClick = { anchorTarget = null }) { Text("取消", color = Wx.Sub) } })
    }
}
