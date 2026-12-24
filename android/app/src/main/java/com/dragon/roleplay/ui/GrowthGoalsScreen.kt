package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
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
import com.dragon.roleplay.data.GrowthGoal
import com.dragon.roleplay.data.Models
import kotlinx.coroutines.launch
import kotlin.math.roundToInt

private val GoalStatuses = listOf("active" to "进行中", "paused" to "暂停", "done" to "已完成")

@Composable
fun GrowthGoalsScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    val items = remember(cid) { mutableStateListOf<GrowthGoal>() }
    var loaded by remember(cid) { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    var editing by remember(cid) { mutableStateOf<GrowthGoal?>(null) }
    var showEditor by remember(cid) { mutableStateOf(false) }
    var deleting by remember(cid) { mutableStateOf<GrowthGoal?>(null) }

    suspend fun reload() {
        when (val r = vm.api.growthGoals(cid)) {
            is ApiResult.Success -> {
                items.clear(); items.addAll(Models.growthGoals(r.body)); loaded = true
            }
            is ApiResult.Failure -> { loaded = true; vm.show("${userErrorText(r.code, r.message)}") }
        }
    }
    LaunchedEffect(cid) { reload() }

    PageScaffold("她的目标", vm, nav, right = {
        TextButton(onClick = { editing = null; showEditor = true }) {
            Text("＋ 新目标", color = Wx.Green, fontSize = 12.sp)
        }
    }) { modifier ->
        Column(modifier.fillMaxSize().background(Wx.Bg)) {
            Text("给她定个成长方向，只作长期参考；不会自动完成，也不会影响你们现在的相处。",
                fontSize = 11.sp, color = Wx.Sub,
                modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp))
            LazyColumn(Modifier.weight(1f).fillMaxWidth().padding(horizontal = 12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
                contentPadding = PaddingValues(bottom = 16.dp)) {
                items(items, key = { it.id }) { goal ->
                    GoalCard(goal,
                        onEdit = { editing = goal; showEditor = true },
                        onDelete = { deleting = goal })
                }
                if (items.isEmpty() && loaded) {
                    item { Text("还没有目标，点右上角「＋ 新目标」记一条。",
                        fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(20.dp)) }
                }
            }
        }
    }

    if (showEditor) {
        GoalEditorDialog(goal = editing, onDismiss = { showEditor = false }, onSave = { title, detail, status, progress ->
            scope.launch {
                val r = if (editing == null) {
                    vm.api.createGrowthGoal(cid, title, detail, status, progress)
                } else {
                    vm.api.updateGrowthGoal(cid, editing!!.id, title, detail, status, progress)
                }
                when (r) {
                    is ApiResult.Success -> { showEditor = false; vm.show("目标已保存"); reload() }
                    is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                }
            }
        })
    }

    val del = deleting
    if (del != null) {
        WxAlertDialog(onDismissRequest = { deleting = null }, title = { Text("删除这个目标？") },
            text = { Text("「${del.title}」会从目标列表移除；已经写进记忆或发生过的重要事的内容不受影响。",
                fontSize = 13.sp, color = Wx.Sub, lineHeight = 20.sp) },
            confirmButton = { TextButton(onClick = {
                deleting = null
                scope.launch {
                    when (val r = vm.api.deleteGrowthGoal(cid, del.id)) {
                        is ApiResult.Success -> { vm.show("已删除"); reload() }
                        is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                    }
                }
            }) { Text("删除", color = Wx.Danger) } },
            dismissButton = { TextButton(onClick = { deleting = null }) { Text("取消", color = Wx.Sub) } })
    }
}

@Composable
private fun GoalCard(goal: GrowthGoal, onEdit: () -> Unit, onDelete: () -> Unit) {
    val statusLabel = GoalStatuses.firstOrNull { it.first == goal.status }?.second ?: goal.status
    val statusColor = when (goal.status) {
        "done" -> Wx.Green
        "paused" -> Wx.Sub
        else -> Wx.Blue
    }
    Card(colors = CardDefaults.cardColors(containerColor = Color.White),
        shape = RoundedCornerShape(10.dp), modifier = Modifier.fillMaxWidth().clickable(onClick = onEdit)) {
        Column(Modifier.padding(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(goal.title, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text,
                    modifier = Modifier.weight(1f))
                Surface(shape = RoundedCornerShape(10.dp), color = statusColor.copy(alpha = 0.12f)) {
                    Text(statusLabel, fontSize = 10.sp, color = statusColor,
                        modifier = Modifier.padding(horizontal = 7.dp, vertical = 3.dp))
                }
            }
            if (goal.detail.isNotBlank()) {
                Text(goal.detail, fontSize = 12.sp, color = Wx.Sub, lineHeight = 18.sp,
                    modifier = Modifier.padding(top = 5.dp))
            }
            Row(Modifier.fillMaxWidth().padding(top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                LinearProgressIndicator(progress = { goal.progress / 100f },
                    modifier = Modifier.weight(1f).height(7.dp),
                    color = statusColor, trackColor = Color(0xFFECECEC))
                Text("${goal.progress}%", fontSize = 11.sp, color = Wx.Sub,
                    modifier = Modifier.padding(start = 8.dp))
            }
            Row(Modifier.fillMaxWidth().padding(top = 4.dp), horizontalArrangement = Arrangement.End) {
                TextButton(onClick = onEdit) { Text("编辑", fontSize = 12.sp, color = Wx.Green) }
                TextButton(onClick = onDelete) { Text("删除", fontSize = 12.sp, color = Wx.Danger) }
            }
        }
    }
}

@Composable
private fun GoalEditorDialog(
    goal: GrowthGoal?, onDismiss: () -> Unit,
    onSave: (String, String, String, Int) -> Unit,
) {
    var title by remember(goal?.id) { mutableStateOf(goal?.title.orEmpty()) }
    var detail by remember(goal?.id) { mutableStateOf(goal?.detail.orEmpty()) }
    var status by remember(goal?.id) { mutableStateOf(goal?.status ?: "active") }
    var progress by remember(goal?.id) { mutableStateOf(goal?.progress ?: 0) }
    WxAlertDialog(onDismissRequest = onDismiss,
        containerColor = Color.White,
        title = { Text(if (goal == null) "新的目标" else "编辑目标") },
        text = {
            Column {
                WxTextField(value = title, onValueChange = { title = it.take(120) },
                    label = { Text("目标", fontSize = 12.sp) }, singleLine = true,
                    modifier = Modifier.widthIn(max = dialogInputWidth("目标")))
                WxTextField(value = detail, onValueChange = { detail = it.take(2000) },
                    label = { Text("说明（可选）", fontSize = 12.sp) }, minLines = 2,
                    modifier = Modifier.fillMaxWidth().padding(top = 8.dp))
                Text("状态", fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(top = 10.dp))
                Row(Modifier.horizontalScroll(rememberScrollState()).padding(top = 4.dp)) {
                    GoalStatuses.forEach { (key, label) ->
                        FilterChip(selected = status == key, onClick = { status = key },
                            label = { Text(label, fontSize = 11.sp) },
                            modifier = Modifier.padding(end = 4.dp))
                    }
                }
                Text("进度：$progress%", fontSize = 12.sp, color = Wx.Sub,
                    modifier = Modifier.padding(top = 8.dp))
                Slider(value = progress.toFloat(), onValueChange = { progress = it.roundToInt() },
                    valueRange = 0f..100f)
            }
        },
        confirmButton = {
            TextButton(enabled = title.isNotBlank(), onClick = {
                onSave(title.trim(), detail.trim(), status, progress)
            }) { Text("保存", color = Wx.Green) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("取消", color = Wx.Sub) } })
}
