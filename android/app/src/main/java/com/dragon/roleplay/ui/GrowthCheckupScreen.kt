package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavHostController
import com.dragon.roleplay.core.ApiResult
import com.dragon.roleplay.data.GrowthCheckup
import com.dragon.roleplay.data.GrowthCheckupCheck
import com.dragon.roleplay.data.GrowthCheckupStats
import com.dragon.roleplay.data.Models
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.time.Instant
import java.time.OffsetDateTime
import java.time.ZoneId
import java.time.format.DateTimeFormatter

private data class CheckupStatusUi(val label: String, val color: Color, val background: Color)

internal fun growthCheckupStatusText(status: String): String = when (status.trim().lowercase()) {
    "pass" -> "通过"
    "fail" -> "未通过"
    else -> "待观察"
}

private fun checkupStatusUi(status: String): CheckupStatusUi = when (status.trim().lowercase()) {
    "pass" -> CheckupStatusUi("通过", Color(0xFF07C160), Color(0xFFE7F7EE))
    "fail" -> CheckupStatusUi("未通过", Color(0xFFFA5151), Color(0xFFFFECEC))
    else -> CheckupStatusUi("待观察", Color(0xFFD97706), Color(0xFFFFF4DF))
}

private fun formatCheckupNumber(value: Double): String =
    if (value == value.toLong().toDouble()) value.toLong().toString() else value.toString()

internal const val CHECKUP_TOGETHER_DAYS_LABEL = "相处天数（按有聊天的日子算）"

internal fun checkupPersonaText(s: GrowthCheckupStats): String =
    "版本 ${s.personaVersions} · 初始 ${s.personaSeedItems} / 后天 ${s.personaLearnedItems}"

internal fun checkupFailureText(message: String): String =
    message.trim().ifBlank { "加载失败，请重试" }

/** ISO 时间按设备本地时区显示为 yyyy-MM-dd HH:mm；解析失败时原样返回。 */
internal fun formatCheckupGeneratedAt(raw: String, zone: ZoneId = ZoneId.systemDefault()): String {
    val text = raw.trim()
    if (text.isEmpty()) return raw
    val instant = runCatching { Instant.parse(text) }.getOrNull()
        ?: runCatching { OffsetDateTime.parse(text).toInstant() }.getOrNull()
        ?: return raw
    return runCatching {
        DateTimeFormatter.ofPattern("yyyy-MM-dd HH:mm").format(instant.atZone(zone))
    }.getOrDefault(raw)
}

/** 复制到剪贴板的纯文本报告；不包含任何密钥或凭据。 */
internal fun growthCheckupReportText(d: GrowthCheckup): String = buildString {
    appendLine("成长体检报告")
    if (d.characterName.isNotBlank()) appendLine("角色：${d.characterName}")
    appendLine("总体情况：${growthCheckupStatusText(d.overall)}")
    if (d.headline.isNotBlank()) appendLine("结论：${d.headline}")
    if (d.summary.isNotBlank()) appendLine("摘要：${d.summary}")
    if (d.generatedAt.isNotBlank()) appendLine("生成时间：${formatCheckupGeneratedAt(d.generatedAt)}")
    appendLine()
    appendLine("统计数据")
    val s = d.stats
    appendLine("完成对话：${s.doneTurns}（普通 ${s.normalDoneTurns} / 小剧场 ${s.theaterDoneTurns}）")
    appendLine("近 7 天活跃：${s.activeDays7d} 天")
    appendLine("状态项目：${s.stateDefs}；近 7 天变化：${s.stateChanges7d}")
    appendLine("记忆：${s.memories}；近 7 天新增：${s.memories7d}；有证据：${s.memoriesWithEvidence}")
    appendLine("性格：${checkupPersonaText(s)}")
    appendLine("关系：${s.relationStage.ifBlank { "未设置" }}；分数 ${formatCheckupNumber(s.relationScore)}")
    appendLine("$CHECKUP_TOGETHER_DAYS_LABEL：${formatCheckupNumber(s.activeDays)}")
    appendLine()
    appendLine("检查项目")
    if (d.checks.isEmpty()) {
        appendLine("暂无检查项")
    } else {
        d.checks.forEach { c ->
            val name = c.label.ifBlank { c.id.ifBlank { "检查项" } }
            appendLine("- $name【${growthCheckupStatusText(c.status)}】")
            if (c.detail.isNotBlank()) appendLine("  详情：${c.detail}")
            if (c.advice.isNotBlank()) appendLine("  建议：${c.advice}")
        }
    }
    appendLine()
    appendLine("下一步建议")
    if (d.nextSteps.isEmpty()) appendLine("暂无下一步建议") else d.nextSteps.forEach { appendLine("- $it") }
}.trimEnd()

@Composable
fun GrowthCheckupScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    var report by remember(cid) { mutableStateOf<GrowthCheckup?>(null) }
    var loading by remember(cid) { mutableStateOf(false) }
    var error by remember(cid) { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    val clipboard = LocalClipboardManager.current

    suspend fun reload() {
        if (loading) return
        loading = true
        error = null
        try {
            when (val r = vm.api.growthCheckup(cid)) {
                is ApiResult.Success -> {
                    report = withContext(Dispatchers.Default) { Models.growthCheckup(r.body) }
                }
                is ApiResult.Failure -> {
                    error = userErrorText(r.code, r.message)
                }
            }
        } finally {
            loading = false
        }
    }
    LaunchedEffect(cid) { reload() }

    PageScaffold("成长体检", vm, nav, right = {
        TextButton(enabled = !loading, onClick = { scope.launch { reload() } }) {
            Text("刷新", fontSize = 12.sp, color = if (loading) Wx.Sub else Wx.Green)
        }
    }) { modifier ->
        Column(
            modifier.fillMaxSize().background(Wx.Bg).verticalScroll(rememberScrollState())
                .padding(horizontal = 12.dp).padding(bottom = 18.dp),
        ) {
            Row(
                Modifier.fillMaxWidth().padding(top = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    "这里只查看报告，不会发消息，也不会消耗 AI 使用量。",
                    fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.weight(1f),
                )
                TextButton(
                    enabled = report != null,
                    contentPadding = PaddingValues(horizontal = 4.dp, vertical = 0.dp),
                    onClick = {
                        val d = report ?: return@TextButton
                        clipboard.setText(AnnotatedString(growthCheckupReportText(d)))
                        vm.show("报告已复制")
                    },
                ) {
                    Text("复制报告", fontSize = 12.sp, color = if (report != null) Wx.Green else Wx.Sub)
                }
            }
            if (loading || (report == null && error == null)) {
                LinearProgressIndicator(
                    modifier = Modifier.fillMaxWidth().padding(top = 6.dp),
                    color = Wx.Green, trackColor = Wx.Line,
                )
            }

            val d = report
            if (d == null) {
                val message = error
                if (message != null) {
                    Surface(
                        shape = RoundedCornerShape(12.dp), color = Color.White,
                        modifier = Modifier.fillMaxWidth().padding(top = 12.dp),
                    ) {
                        Column(
                            Modifier.fillMaxWidth().padding(16.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                        ) {
                            Text("加载失败", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Danger)
                            Text(
                                message, fontSize = 12.sp, color = Wx.Sub,
                                modifier = Modifier.padding(top = 4.dp),
                            )
                            TextButton(enabled = !loading, onClick = { scope.launch { reload() } }) {
                                Text("重试", color = Wx.Green)
                            }
                        }
                    }
                } else if (!loading) {
                    Text(
                        "正在体检…", fontSize = 12.sp, color = Wx.Sub,
                        modifier = Modifier.padding(top = 14.dp),
                    )
                }
            } else {
                if (error != null) {
                    Surface(
                        shape = RoundedCornerShape(10.dp), color = Color(0xFFFFECEC),
                        modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
                    ) {
                        Row(
                            Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 4.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                "刷新失败：${error ?: "加载失败，请重试"}", fontSize = 11.sp, color = Wx.Danger,
                                modifier = Modifier.weight(1f),
                            )
                            TextButton(enabled = !loading, onClick = { scope.launch { reload() } }) {
                                Text("重试", fontSize = 12.sp, color = Wx.Green)
                            }
                        }
                    }
                }
                CheckupOverallCard(d)
                CheckupStatsCard(d.stats)
                CheckupSectionTitle("检查项目")
                if (d.checks.isEmpty()) {
                    CheckupEmptyText("暂无检查项")
                } else {
                    d.checks.forEach { CheckupCheckCard(it) }
                }
                CheckupSectionTitle("下一步建议")
                CheckupNextSteps(d.nextSteps)
            }
        }
    }
}

@Composable
private fun CheckupBadge(status: String) {
    val ui = checkupStatusUi(status)
    Surface(shape = RoundedCornerShape(8.dp), color = ui.background) {
        Text(
            ui.label, fontSize = 11.sp, color = ui.color, fontWeight = FontWeight.SemiBold,
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
        )
    }
}

@Composable
private fun CheckupOverallCard(d: GrowthCheckup) {
    Surface(
        shape = RoundedCornerShape(16.dp), color = Color.White,
        modifier = Modifier.fillMaxWidth().padding(top = 10.dp),
    ) {
        Column(Modifier.fillMaxWidth().padding(14.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("总体情况", fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.weight(1f))
                CheckupBadge(d.overall)
            }
            Text(
                d.headline.ifBlank { growthCheckupStatusText(d.overall) },
                fontSize = 18.sp, fontWeight = FontWeight.Bold, color = Wx.Text,
                modifier = Modifier.padding(top = 8.dp),
            )
            Text(
                d.summary.ifBlank { "暂无摘要" },
                fontSize = 12.sp, color = Wx.Text, lineHeight = 19.sp,
                modifier = Modifier.padding(top = 6.dp),
            )
            Text(
                "生成时间：${formatCheckupGeneratedAt(d.generatedAt).ifBlank { "—" }}",
                fontSize = 11.sp, color = Wx.Sub,
                modifier = Modifier.padding(top = 8.dp),
            )
        }
    }
}

@Composable
private fun CheckupStatsCard(s: GrowthCheckupStats) {
    Surface(
        shape = RoundedCornerShape(12.dp), color = Color.White,
        modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
    ) {
        Column(Modifier.fillMaxWidth().padding(12.dp)) {
            Text("统计数据", fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
            CheckupStatLine("完成对话", "${s.doneTurns}（普通 ${s.normalDoneTurns} · 小剧场 ${s.theaterDoneTurns}）")
            CheckupStatLine("近 7 天活跃", "${s.activeDays7d} 天")
            CheckupStatLine("状态项目 / 近 7 天变化", "${s.stateDefs} / ${s.stateChanges7d}")
            CheckupStatLine("记忆", "${s.memories}（近 7 天 ${s.memories7d} · 有证据 ${s.memoriesWithEvidence}）")
            CheckupStatLine("性格", checkupPersonaText(s))
            CheckupStatLine("关系", "${s.relationStage.ifBlank { "未设置" }} · 分数 ${formatCheckupNumber(s.relationScore)}")
            CheckupStatLine(CHECKUP_TOGETHER_DAYS_LABEL, formatCheckupNumber(s.activeDays))
        }
    }
}

@Composable
private fun CheckupStatLine(label: String, value: String) {
    Row(Modifier.fillMaxWidth().padding(top = 5.dp), verticalAlignment = Alignment.Top) {
        Text(label, fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.width(116.dp))
        Text(value, fontSize = 12.sp, color = Wx.Text, lineHeight = 18.sp, modifier = Modifier.weight(1f))
    }
}

@Composable
private fun CheckupSectionTitle(text: String) {
    Text(
        text, fontSize = 12.sp, color = Wx.Sub, fontWeight = FontWeight.SemiBold,
        modifier = Modifier.padding(top = 14.dp, bottom = 2.dp, start = 2.dp),
    )
}

@Composable
private fun CheckupEmptyText(text: String) {
    Text(text, fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(top = 6.dp, start = 2.dp))
}

@Composable
private fun CheckupCheckCard(c: GrowthCheckupCheck) {
    Surface(
        shape = RoundedCornerShape(12.dp), color = Color.White,
        modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
    ) {
        Column(Modifier.fillMaxWidth().padding(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    c.label.ifBlank { c.id.ifBlank { "检查项" } },
                    fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text,
                    modifier = Modifier.weight(1f),
                )
                CheckupBadge(c.status)
            }
            if (c.detail.isNotBlank()) {
                Text(
                    c.detail, fontSize = 12.sp, color = Wx.Text, lineHeight = 18.sp,
                    modifier = Modifier.padding(top = 6.dp),
                )
            }
            if (c.advice.isNotBlank()) {
                Text(
                    "建议：${c.advice}", fontSize = 12.sp, color = Wx.Sub, lineHeight = 18.sp,
                    modifier = Modifier.padding(top = 4.dp),
                )
            }
        }
    }
}

@Composable
private fun CheckupNextSteps(steps: List<String>) {
    Surface(
        shape = RoundedCornerShape(12.dp), color = Color.White,
        modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
    ) {
        Column(Modifier.fillMaxWidth().padding(12.dp)) {
            if (steps.isEmpty()) {
                Text("暂无下一步建议", fontSize = 12.sp, color = Wx.Sub)
            } else {
                steps.forEachIndexed { i, step ->
                    Row(Modifier.fillMaxWidth().padding(top = if (i == 0) 0.dp else 6.dp)) {
                        Text(
                            "${i + 1}.", fontSize = 12.sp, color = Wx.GreenDark,
                            fontWeight = FontWeight.SemiBold,
                        )
                        Text(
                            step, fontSize = 12.sp, color = Wx.Text, lineHeight = 18.sp,
                            modifier = Modifier.weight(1f).padding(start = 6.dp),
                        )
                    }
                }
            }
        }
    }
}
