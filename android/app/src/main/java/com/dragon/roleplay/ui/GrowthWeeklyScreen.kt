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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavHostController
import com.dragon.roleplay.core.ApiResult
import com.dragon.roleplay.data.Models
import com.dragon.roleplay.data.WeeklyReport
import kotlinx.coroutines.launch

private val EventKindLabels = mapOf(
    "milestone" to "重要时刻", "warmth" to "温暖", "conflict" to "争执",
    "change" to "变化", "other" to "其他",
)

@Composable
fun GrowthWeeklyScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    var report by remember(cid) { mutableStateOf<WeeklyReport?>(null) }
    var loaded by remember(cid) { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    suspend fun reload() {
        when (val r = vm.api.weeklyReport(cid)) {
            is ApiResult.Success -> report = Models.weeklyReport(r.body)
            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
        }
        loaded = true
    }
    LaunchedEffect(cid) { reload() }

    PageScaffold("成长周报", vm, nav, right = {
        TextButton(onClick = { scope.launch { reload() } }) { Text("刷新", color = Wx.Green, fontSize = 12.sp) }
    }) { modifier ->
        Column(modifier.fillMaxSize().background(Wx.Bg).verticalScroll(rememberScrollState())
            .padding(horizontal = 12.dp)) {
            val d = report
            if (d == null) {
                if (loaded) Text("暂时没有周报数据。", fontSize = 12.sp, color = Wx.Sub,
                    modifier = Modifier.padding(20.dp))
                else LinearProgressIndicator(Modifier.fillMaxWidth().padding(top = 20.dp))
            } else {
                Text("${vm.characterName(cid)} · 近 ${d.days} 天", fontSize = 16.sp,
                    fontWeight = FontWeight.SemiBold, color = Wx.Text,
                    modifier = Modifier.padding(top = 12.dp))
                Surface(shape = RoundedCornerShape(10.dp), color = Color.White,
                    modifier = Modifier.fillMaxWidth().padding(top = 8.dp)) {
                    Column(Modifier.padding(12.dp)) {
                        Text("当前感情阶段：${StageLabels.relation(d.relationStage)}", fontSize = 13.sp, color = Wx.Text)
                        if (d.trainingStage != null) {
                            Text("当前${StageLabels.axis(vm.adultTrainingLabel, vm.growthCache[cid]?.nsfwActive == true)}阶段：${StageLabels.stage(d.trainingStage, vm.adultTrainingLabel, vm.growthCache[cid]?.nsfwActive == true)}", fontSize = 13.sp, color = Wx.Text,
                                modifier = Modifier.padding(top = 4.dp))
                        }
                    }
                }
                Row(Modifier.fillMaxWidth().padding(top = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    WeeklyMetric("新增记忆", "${d.newMemoryCount}", Modifier.weight(1f))
                    WeeklyMetric("重要事件", "${d.eventCount}", Modifier.weight(1f))
                }
                Row(Modifier.fillMaxWidth().padding(top = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    WeeklyMetric("前情提要", "${d.newSummaryCount}", Modifier.weight(1f))
                    WeeklyMetric("进行中的目标", "${d.activeGoals}", Modifier.weight(1f))
                }
                if (d.highlights.isNotEmpty()) {
                    WeeklySectionTitle("这一周")
                    Surface(shape = RoundedCornerShape(10.dp), color = Color.White,
                        modifier = Modifier.fillMaxWidth()) {
                        Column(Modifier.padding(12.dp)) {
                            d.highlights.forEach { line ->
                                Text("· $line", fontSize = 12.sp, color = Wx.Text, lineHeight = 19.sp,
                                    modifier = Modifier.padding(bottom = 3.dp))
                            }
                        }
                    }
                }
                if (d.activeGoalItems.isNotEmpty()) {
                    WeeklySectionTitle("进行中的目标")
                    d.activeGoalItems.forEach { goal ->
                        Surface(shape = RoundedCornerShape(10.dp), color = Color.White,
                            modifier = Modifier.fillMaxWidth().padding(bottom = 6.dp)) {
                            Column(Modifier.padding(11.dp)) {
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                    Text(goal.title, fontSize = 13.sp, color = Wx.Text,
                                        modifier = Modifier.weight(1f))
                                    Text("${goal.progress}%", fontSize = 11.sp, color = Wx.Sub)
                                }
                                LinearProgressIndicator(progress = { goal.progress / 100f },
                                    modifier = Modifier.fillMaxWidth().height(6.dp).padding(top = 6.dp),
                                    color = Wx.Blue, trackColor = Color(0xFFECECEC))
                            }
                        }
                    }
                }
                if (d.events.isNotEmpty()) {
                    WeeklySectionTitle("最近发生的事")
                    d.events.forEach { event ->
                        Surface(shape = RoundedCornerShape(10.dp), color = Color.White,
                            modifier = Modifier.fillMaxWidth().padding(bottom = 6.dp)) {
                            Column(Modifier.padding(11.dp)) {
                                Text("${EventKindLabels[event.kind] ?: event.kind} · ${event.title}",
                                    fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
                                if (event.detail.isNotBlank()) {
                                    Text(event.detail, fontSize = 12.sp, color = Wx.Sub,
                                        lineHeight = 18.sp, modifier = Modifier.padding(top = 4.dp))
                                }
                                Text(event.createdAt.take(10), fontSize = 10.sp, color = Wx.Sub,
                                    modifier = Modifier.padding(top = 4.dp))
                            }
                        }
                    }
                }
                Text("周报只汇总已有成长记录，不会改动感情阶段、记忆或聊天。",
                    fontSize = 10.5.sp, color = Wx.Sub,
                    modifier = Modifier.padding(top = 8.dp, bottom = 20.dp))
            }
        }
    }
}

@Composable
private fun WeeklyMetric(label: String, value: String, modifier: Modifier = Modifier) {
    Surface(shape = RoundedCornerShape(10.dp), color = Color.White, modifier = modifier) {
        Column(Modifier.padding(11.dp)) {
            Text(value, fontSize = 20.sp, fontWeight = FontWeight.Bold, color = Wx.GreenDark)
            Text(label, fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 2.dp))
        }
    }
}

@Composable
private fun WeeklySectionTitle(text: String) {
    Text(text, fontSize = 12.sp, color = Wx.Sub, fontWeight = FontWeight.SemiBold,
        modifier = Modifier.padding(top = 12.dp, bottom = 5.dp, start = 2.dp))
}
