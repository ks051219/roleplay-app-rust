package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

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
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavHostController
import com.dragon.roleplay.core.ApiResult
import com.dragon.roleplay.data.CharacterState
import com.dragon.roleplay.data.Models
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject
import java.time.ZoneId
import java.time.ZonedDateTime

private data class ScheduleDraft(
    val weekday: Int,
    val start: String,
    val end: String,
    val activity: String,
    val availability: String,
    val allowProactive: Boolean,
)

private val LifeDayLabels = listOf("", "周一", "周二", "周三", "周四", "周五", "周六", "周日")

private fun lifeDayLabel(weekday: Int): String = LifeDayLabels.getOrElse(weekday) { "周?" }

private fun lifeMinutes(hhmm: String): Int? {
    val m = Regex("^([01]\\d|2[0-3]):([0-5]\\d)$").matchEntire(hhmm.trim()) ?: return null
    return m.groupValues[1].toInt() * 60 + m.groupValues[2].toInt()
}

private fun lifeValidHhmm(hhmm: String): Boolean = lifeMinutes(hhmm) != null

private fun normalizeLifeEnd(end: String): String {
    val v = end.trim()
    return if (v == "24:00") "00:00" else v
}

private fun lifeIsNextDay(start: String, end: String): Boolean {
    val s = lifeMinutes(start) ?: return false
    val e = lifeMinutes(normalizeLifeEnd(end)) ?: return false
    return e < s
}

private fun lifeTimeRange(start: String, end: String): String =
    "$start–${normalizeLifeEnd(end)}" + if (lifeIsNextDay(start, end)) "（次日）" else ""

private fun lifeAvailabilityLabel(availability: String): String = when (availability) {
    "sleeping" -> "睡觉"
    "busy" -> "忙碌"
    else -> "空闲"
}

private fun parseLifeSchedule(life: JSONObject?): List<ScheduleDraft> {
    val arr = life?.optJSONArray("items") ?: return emptyList()
    val out = ArrayList<ScheduleDraft>(arr.length())
    for (i in 0 until arr.length()) {
        val o = arr.optJSONObject(i) ?: continue
        out.add(
            ScheduleDraft(
                weekday = o.optInt("weekday", 1).coerceIn(1, 7),
                start = o.optString("start_time").trim(),
                end = normalizeLifeEnd(o.optString("end_time")),
                activity = o.optString("activity"),
                availability = o.optString("availability", "free").let {
                    if (it in setOf("free", "busy", "sleeping")) it else "free"
                },
                allowProactive = o.optBoolean("allow_proactive", true),
            )
        )
    }
    return out
}

private fun validateLifeSchedule(items: List<ScheduleDraft>): String? {
    if (items.size > 60) return "一周最多 60 个时段"
    items.forEach { s ->
        val day = lifeDayLabel(s.weekday)
        val start = s.start.trim()
        val end = s.end.trim()
        if (!lifeValidHhmm(start) || !lifeValidHhmm(end)) {
            return "${day}：时间请按“09:00”这种格式填（00:00 到 23:59）"
        }
        if (start == end) return "${day}：开始和结束时间不能一样"
        if (s.activity.trim().isEmpty()) return "${day}：请填写活动"
        if (s.activity.trim().length > 80) return "${day}：活动最多 80 个字"
    }
    return null
}

private fun lifeScheduleJson(items: List<ScheduleDraft>): JSONArray {
    val arr = JSONArray()
    items.forEach { s ->
        arr.put(JSONObject().apply {
            put("weekday", s.weekday)
            put("start_time", s.start.trim())
            put("end_time", normalizeLifeEnd(s.end))
            put("activity", s.activity.trim())
            put("availability", s.availability)
            put("allow_proactive", s.allowProactive)
        })
    }
    return arr
}

@Composable
fun LifeScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    val scope = rememberCoroutineScope()
    var life by remember { mutableStateOf<JSONObject?>(null) }
    var state by remember { mutableStateOf(CharacterState()) }
    var mood by remember { mutableStateOf("平静") }
    var location by remember { mutableStateOf("") }
    var activity by remember { mutableStateOf("") }
    var energy by remember { mutableStateOf("60") }
    var availability by remember { mutableStateOf("free") }
    var overrideActivity by remember { mutableStateOf("") }
    var overrideAvailability by remember { mutableStateOf("free") }
    var overrideAllow by remember { mutableStateOf(true) }
    var overrideNote by remember { mutableStateOf("") }
    var todayOverride by remember { mutableStateOf<JSONObject?>(null) }
    var busy by remember { mutableStateOf(false) }
    var stateLoaded by remember(cid) { mutableStateOf(false) }
    var stateLoading by remember(cid) { mutableStateOf(false) }
    var stateLoadError by remember(cid) { mutableStateOf<String?>(null) }
    var stateReloadSeq by remember(cid) { mutableStateOf(0) }
    val bjZone = remember { ZoneId.of("Asia/Shanghai") }
    val todayWeekday = ZonedDateTime.now(bjZone).dayOfWeek.value
    var expandedDay by remember(cid) { mutableStateOf<Int?>(todayWeekday) }
    var editingDay by remember(cid) { mutableStateOf<Int?>(null) }
    var weekDraft by remember(cid) { mutableStateOf<List<ScheduleDraft>>(emptyList()) }
    var scheduleError by remember(cid) { mutableStateOf<String?>(null) }
    var savingSchedule by remember(cid) { mutableStateOf(false) }
    val schedule = remember(life) { parseLifeSchedule(life) }

    fun reload() {
        val seq = ++stateReloadSeq
        stateLoading = true
        stateLoadError = null
        scope.launch {
            try {
                when (val r = vm.api.life(cid)) {
                    is ApiResult.Success -> {
                        if (seq != stateReloadSeq) return@launch
                        val o = JSONObject(r.body); life = o
                        val s = o.optJSONObject("current_state")
                        if (s != null) {
                            val parsed = Models.characterState(s.toString())
                            state = parsed
                            stateLoaded = true
                            stateLoadError = null
                            mood = parsed.emotion.ifBlank { s.optString("mood", "平静") }
                            location = parsed.location
                            activity = s.optString("activity").ifBlank { parsed.activity }
                            energy = s.optInt("energy", 60).toString()
                            availability = s.optString("availability", "free")
                        } else {
                            stateLoaded = false
                            stateLoadError = "未获取到当前状态，请重试加载"
                        }
                        val ov = o.optJSONObject("today_override")
                        todayOverride = ov
                        if (ov != null) {
                            overrideActivity = ov.optString("activity")
                            overrideAvailability = ov.optString("availability", "free")
                            overrideAllow = ov.optBoolean("allow_proactive", true)
                            overrideNote = ov.optString("note")
                        }
                    }
                    is ApiResult.Failure -> {
                        if (seq != stateReloadSeq) return@launch
                        stateLoaded = false
                        val message = userErrorText(r.code, r.message)
                        stateLoadError = message
                        vm.show(message)
                    }
                }
            } finally {
                if (seq == stateReloadSeq) stateLoading = false
            }
        }
    }
    LaunchedEffect(cid) { reload() }

    fun openScheduleEditor(day: Int) {
        if (savingSchedule) return
        weekDraft = schedule
        scheduleError = null
        editingDay = day
    }

    fun closeScheduleEditor() {
        if (savingSchedule) return
        editingDay = null
        weekDraft = emptyList()
        scheduleError = null
    }

    fun saveScheduleWeek() {
        val day = editingDay ?: return
        if (savingSchedule) return
        val err = validateLifeSchedule(weekDraft)
        if (err != null) {
            scheduleError = err
            return
        }
        savingSchedule = true
        scheduleError = null
        scope.launch {
            try {
                when (val r = vm.api.saveLifeSchedule(cid, lifeScheduleJson(weekDraft))) {
                    is ApiResult.Success -> {
                        val o = runCatching { JSONObject(r.body) }.getOrNull()
                        if (o != null) life = o else reload()
                        expandedDay = day
                        editingDay = null
                        weekDraft = emptyList()
                        scheduleError = null
                        vm.show("${lifeDayLabel(day)} 的作息安排已保存")
                    }
                    is ApiResult.Failure -> {
                        scheduleError = "${userErrorText(r.code, r.message)}"
                        vm.show("${userErrorText(r.code, r.message)}")
                    }
                }
            } finally {
                savingSchedule = false
            }
        }
    }

    fun saveState() {
        if (busy || !stateLoaded || stateLoading) return
        busy = true
        scope.launch {
            // 心情/地点/活动保存不发送 current_status，避免后端把旧手动状态重新续期 8 小时。
            val r = vm.api.setCharacterState(cid, state.manualStatus, state.lifeLine, mood, location, activity,
                energy.toIntOrNull() ?: 60, availability, sendCurrentStatus = false)
            busy = false
            when (r) {
                is ApiResult.Success -> { vm.show("现在的状态已保存"); reload() }
                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
            }
        }
    }
    fun applyPreset(preset: String) {
        if (busy) return
        busy = true
        scope.launch {
            when (val r = vm.api.applyLifePreset(cid, preset)) {
                is ApiResult.Success -> { busy = false; reload(); vm.show("作息安排已应用") }
                is ApiResult.Failure -> { busy = false; vm.show("${userErrorText(r.code, r.message)}") }
            }
        }
    }
    fun saveOverride() {
        if (busy) return
        busy = true
        scope.launch {
            val r = vm.api.saveLifeOverride(cid, "", overrideActivity.trim(), overrideAvailability, overrideAllow, overrideNote.trim())
            busy = false
            when (r) {
                is ApiResult.Success -> { vm.show(if (overrideActivity.isBlank()) "已取消今天的调整" else "今天的调整已保存"); reload() }
                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
            }
        }
    }

    PageScaffold("此刻与近况", vm, nav) { modifier ->
        Column(modifier.fillMaxSize().background(Wx.Bg).verticalScroll(rememberScrollState()).padding(12.dp)) {
            Text("现在的状态", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
            if (stateLoading && !stateLoaded) {
                Text("正在加载现在的状态…", fontSize = 11.sp, color = Wx.Sub,
                    modifier = Modifier.padding(top = 6.dp))
            }
            stateLoadError?.let { message ->
                Column(
                    Modifier.fillMaxWidth().padding(top = 6.dp)
                        .background(Color.White, RoundedCornerShape(12.dp)).padding(12.dp),
                ) {
                    Text(message, fontSize = 12.sp, color = Wx.Danger, lineHeight = 18.sp)
                    TextButton(
                        enabled = !stateLoading,
                        contentPadding = PaddingValues(0.dp),
                        onClick = { reload() },
                    ) { Text(if (stateLoading) "正在重试…" else "重试加载", fontSize = 12.sp, color = Wx.Blue) }
                }
            }
            Column(Modifier.fillMaxWidth().padding(top = 6.dp).background(Color.White, RoundedCornerShape(14.dp)).padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text("这是她现在的状态，回复时会自然带入；不用每轮都提。", fontSize = 10.5.sp, color = Wx.Sub)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    WxTextField(mood, { mood = it }, label = { Text("心情", fontSize = 11.sp) }, singleLine = true, modifier = Modifier.weight(1f))
                    WxTextField(location, { location = it }, label = { Text("地点", fontSize = 11.sp) }, singleLine = true, modifier = Modifier.weight(1f))
                }
                WxTextField(activity, { activity = it }, label = { Text("正在做什么（不填就按作息）", fontSize = 11.sp) }, singleLine = true)
                WxTextField(energy, { energy = it.filter(Char::isDigit).take(3) }, label = { Text("精力（0–100）", fontSize = 11.sp) }, singleLine = true, modifier = Modifier.fillMaxWidth())
                Text("现在方便聊天吗", fontSize = 10.5.sp, color = Wx.Sub)
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    listOf("free" to "空闲", "busy" to "忙碌", "sleeping" to "睡觉").forEach { (v, l) ->
                        Surface(
                            shape = RoundedCornerShape(10.dp),
                            color = if (availability == v) Wx.Green else Wx.ChipBg,
                            modifier = Modifier.weight(1f).clickable { availability = v },
                        ) {
                            Text(l, fontSize = 12.sp, color = if (availability == v) Color.White else Wx.Text,
                                fontWeight = if (availability == v) FontWeight.SemiBold else FontWeight.Normal,
                                modifier = Modifier.padding(vertical = 8.dp).fillMaxWidth(), textAlign = androidx.compose.ui.text.style.TextAlign.Center)
                        }
                    }
                }
                Button(enabled = stateLoaded && !busy && !stateLoading, onClick = { saveState() }, modifier = Modifier.fillMaxWidth().height(40.dp), shape = RoundedCornerShape(10.dp), colors = ButtonDefaults.buttonColors(containerColor = Wx.Green)) {
                    Text("保存现在的状态", fontSize = 13.sp)
                }
            }

            Spacer(Modifier.height(12.dp))
            Text("作息安排", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
            Column(Modifier.fillMaxWidth().padding(top = 6.dp).background(Color.White, RoundedCornerShape(14.dp)).padding(12.dp)) {
                Text("按星期安排她什么时候睡觉、上班、空闲。没有设置时使用默认时间段。", fontSize = 10.5.sp, color = Wx.Sub)
                Row(Modifier.fillMaxWidth().padding(top = 6.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    listOf("office" to "上班族", "night" to "夜班", "freelance" to "自由职业", "student" to "学生").forEach { (p, l) ->
                        OutlinedButton(onClick = { applyPreset(p) }, enabled = !busy, contentPadding = PaddingValues(horizontal = 4.dp, vertical = 0.dp), modifier = Modifier.weight(1f).height(38.dp), shape = RoundedCornerShape(10.dp)) {
                            Text(l, fontSize = 10.5.sp)
                        }
                    }
                }
                TextButton(onClick = { applyPreset("none") }, enabled = !busy, contentPadding = PaddingValues(2.dp)) { Text("清空自定义作息安排（回到默认）", fontSize = 11.sp, color = Wx.Sub) }
                val todaySlots = schedule.filter { it.weekday == todayWeekday }
                    .sortedBy { lifeMinutes(it.start) ?: 0 }
                Text("今天的安排 · ${lifeDayLabel(todayWeekday)}（北京时间）", fontSize = 12.sp,
                    fontWeight = FontWeight.SemiBold, color = Wx.Text, modifier = Modifier.padding(top = 8.dp))
                Column(Modifier.fillMaxWidth().padding(top = 4.dp).background(Wx.Soft, RoundedCornerShape(10.dp)).padding(10.dp)) {
                    if (todaySlots.isEmpty()) {
                        Text("今天没有自定义作息段，使用默认时间段。", fontSize = 11.sp, color = Wx.Sub)
                    } else {
                        todaySlots.forEach { s ->
                            Text(
                                "${lifeTimeRange(s.start, s.end)} · ${s.activity} · ${lifeAvailabilityLabel(s.availability)}" +
                                    if (!s.allowProactive) " · 不主动" else "",
                                fontSize = 11.sp, color = Wx.Text, modifier = Modifier.padding(vertical = 2.dp),
                            )
                        }
                    }
                }
                if (schedule.isEmpty()) {
                    Text("当前没有自定义作息段，使用默认时间段。", fontSize = 11.sp, color = Wx.Sub,
                        modifier = Modifier.padding(top = 8.dp))
                }
                Spacer(Modifier.height(4.dp))
                for (day in 1..7) {
                    val daySlots = schedule.filter { it.weekday == day }.sortedBy { lifeMinutes(it.start) ?: 0 }
                    val isToday = day == todayWeekday
                    val expanded = expandedDay == day
                    Column(
                        Modifier.fillMaxWidth().background(
                            if (expanded) Wx.Soft else Color.Transparent,
                            RoundedCornerShape(10.dp),
                        ),
                    ) {
                        Row(
                            Modifier.fillMaxWidth().padding(horizontal = 6.dp, vertical = 2.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Row(
                                Modifier.weight(1f).clickable { expandedDay = if (expanded) null else day }
                                    .padding(vertical = 8.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(lifeDayLabel(day), fontSize = 12.5.sp,
                                    fontWeight = if (isToday) FontWeight.SemiBold else FontWeight.Normal,
                                    color = Wx.Text)
                                if (isToday) {
                                    Text("今天", fontSize = 10.sp, color = Color.White,
                                        modifier = Modifier.padding(start = 6.dp)
                                            .background(Wx.Green, RoundedCornerShape(8.dp))
                                            .padding(horizontal = 6.dp, vertical = 1.dp))
                                }
                                Text("  ${daySlots.size} 段", fontSize = 11.sp, color = Wx.Sub,
                                    modifier = Modifier.weight(1f))
                                Text(if (expanded) "收起" else "展开", fontSize = 10.5.sp, color = Wx.Sub)
                            }
                            TextButton(
                                onClick = { openScheduleEditor(day) },
                                contentPadding = PaddingValues(horizontal = 6.dp, vertical = 0.dp),
                                modifier = Modifier.height(36.dp),
                            ) { Text("编辑", fontSize = 11.5.sp, color = Wx.Blue) }
                        }
                        if (expanded) {
                            Column(Modifier.fillMaxWidth().padding(start = 6.dp, end = 6.dp, bottom = 8.dp)) {
                                if (daySlots.isEmpty()) {
                                    Text("这一天暂无时段，点「编辑」添加。", fontSize = 11.sp, color = Wx.Sub)
                                } else {
                                    daySlots.forEach { s ->
                                        Row(Modifier.fillMaxWidth().padding(vertical = 2.dp), verticalAlignment = Alignment.Top) {
                                            Text(lifeTimeRange(s.start, s.end), fontSize = 11.sp, color = Wx.Text,
                                                modifier = Modifier.width(110.dp))
                                            Text(
                                                s.activity + " · " + lifeAvailabilityLabel(s.availability) +
                                                    if (!s.allowProactive) " · 不主动" else "",
                                                fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.weight(1f),
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if (day < 7) HorizontalDivider(color = Wx.Line)
                }
            }

            Spacer(Modifier.height(12.dp))
            Text("今天的临时调整", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
            Column(Modifier.fillMaxWidth().padding(top = 6.dp).background(Color.White, RoundedCornerShape(14.dp)).padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text("今天临时生病、加班或休息时用；只影响今天。", fontSize = 10.5.sp, color = Wx.Sub)
                WxTextField(overrideActivity, { overrideActivity = it }, label = { Text("今天的活动（留空取消调整）", fontSize = 11.sp) }, singleLine = true)
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    listOf("free" to "空闲", "busy" to "忙碌", "sleeping" to "睡觉").forEach { (v, l) ->
                        Surface(
                            shape = RoundedCornerShape(10.dp),
                            color = if (overrideAvailability == v) Wx.Green else Wx.ChipBg,
                            modifier = Modifier.weight(1f).clickable { overrideAvailability = v },
                        ) {
                            Text(l, fontSize = 12.sp, color = if (overrideAvailability == v) Color.White else Wx.Text,
                                modifier = Modifier.padding(vertical = 8.dp).fillMaxWidth(), textAlign = androidx.compose.ui.text.style.TextAlign.Center)
                        }
                    }
                }
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text("可以主动发消息", fontSize = 12.sp, color = Wx.Text, modifier = Modifier.weight(1f))
                    Switch(checked = overrideAllow, onCheckedChange = { overrideAllow = it })
                }
                WxTextField(overrideNote, { overrideNote = it }, label = { Text("备注（可选）", fontSize = 11.sp) }, singleLine = true)
                Button(enabled = !busy, onClick = { saveOverride() }, modifier = Modifier.fillMaxWidth().height(40.dp), shape = RoundedCornerShape(10.dp), colors = ButtonDefaults.buttonColors(containerColor = Wx.Green)) {
                    Text(if (overrideActivity.isBlank()) "取消今天的调整" else "保存今天的调整", fontSize = 13.sp)
                }
            }
            Spacer(Modifier.height(20.dp))
        }
    }

    val editing = editingDay
    if (editing != null) {
        val daySlots = weekDraft.withIndex().filter { it.value.weekday == editing }
        WxAlertDialog(
            onDismissRequest = { closeScheduleEditor() },
            title = { Text("${lifeDayLabel(editing)} 的作息安排") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("按北京时间；结束时间早于开始时间表示跨到次日。每天可添加多个时段，一周最多 60 段。",
                        fontSize = 11.sp, color = Wx.Sub, lineHeight = 16.sp)
                    if (daySlots.isEmpty()) {
                        Text("这一天还没有时段，点下方「添加时段」。", fontSize = 11.sp, color = Wx.Sub)
                    }
                    daySlots.forEach { item ->
                        val index = item.index
                        val slot = item.value
                        ScheduleSlotEditor(
                            slot = slot,
                            enabled = !savingSchedule,
                            onUpdate = { updated ->
                                weekDraft = weekDraft.toMutableList().also { it[index] = updated }
                                scheduleError = null
                            },
                            onDelete = {
                                weekDraft = weekDraft.toMutableList().also { it.removeAt(index) }
                                scheduleError = null
                            },
                        )
                    }
                    OutlinedButton(
                        onClick = {
                            if (weekDraft.size >= 60) {
                                scheduleError = "一周最多 60 个时段"
                            } else {
                                weekDraft = weekDraft + ScheduleDraft(
                                    weekday = editing,
                                    start = "09:00",
                                    end = "10:00",
                                    activity = "",
                                    availability = "free",
                                    allowProactive = true,
                                )
                                scheduleError = null
                            }
                        },
                        enabled = !savingSchedule,
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(10.dp),
                        contentPadding = PaddingValues(vertical = 8.dp),
                    ) { Text("＋ 添加时段", fontSize = 12.sp) }
                    scheduleError?.let { Text(it, fontSize = 11.sp, color = Wx.Danger) }
                }
            },
            dismissButton = {
                TextButton(enabled = !savingSchedule, onClick = { closeScheduleEditor() }) {
                    Text("取消", color = Wx.Sub)
                }
            },
            confirmButton = {
                TextButton(enabled = !savingSchedule, onClick = { saveScheduleWeek() }) {
                    Text(if (savingSchedule) "保存中…" else "保存", color = Wx.Green)
                }
            },
        )
    }
}

@Composable
private fun ScheduleSlotEditor(
    slot: ScheduleDraft,
    enabled: Boolean,
    onUpdate: (ScheduleDraft) -> Unit,
    onDelete: () -> Unit,
) {
    Column(
        Modifier.fillMaxWidth().background(Wx.Soft, RoundedCornerShape(10.dp)).padding(8.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            WxTextField(
                value = slot.start,
                onValueChange = { onUpdate(slot.copy(start = it.take(5))) },
                label = { Text("开始", fontSize = 10.sp) },
                singleLine = true,
                enabled = enabled,
                modifier = Modifier.weight(1f),
                shape = RoundedCornerShape(8.dp),
                textStyle = androidx.compose.ui.text.TextStyle(fontSize = WxFieldStyle.TextSize, color = Wx.Text),
            )
            WxTextField(
                value = slot.end,
                onValueChange = { onUpdate(slot.copy(end = it.take(5))) },
                label = { Text("结束", fontSize = 10.sp) },
                singleLine = true,
                enabled = enabled,
                modifier = Modifier.weight(1f),
                shape = RoundedCornerShape(8.dp),
                textStyle = androidx.compose.ui.text.TextStyle(fontSize = WxFieldStyle.TextSize, color = Wx.Text),
            )
        }
        if (lifeIsNextDay(slot.start, slot.end)) {
            Text("结束时间在次日（${normalizeLifeEnd(slot.end)}）", fontSize = 10.sp, color = Wx.Sub)
        }
        WxTextField(
            value = slot.activity,
            onValueChange = { onUpdate(slot.copy(activity = it.take(80))) },
            label = { Text("活动（最多 80 字）", fontSize = 10.sp) },
            singleLine = true,
            enabled = enabled,
            modifier = Modifier.fillMaxWidth(),
            shape = RoundedCornerShape(8.dp),
            textStyle = androidx.compose.ui.text.TextStyle(fontSize = WxFieldStyle.TextSize, color = Wx.Text),
        )
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            listOf("free" to "空闲", "busy" to "忙碌", "sleeping" to "睡觉").forEach { (v, l) ->
                Surface(
                    shape = RoundedCornerShape(10.dp),
                    color = if (slot.availability == v) Wx.Green else Wx.ChipBg,
                    modifier = Modifier.weight(1f).clickable(enabled = enabled) {
                        onUpdate(slot.copy(availability = v))
                    },
                ) {
                    Text(
                        l,
                        fontSize = 11.5.sp,
                        color = if (slot.availability == v) Color.White else Wx.Text,
                        fontWeight = if (slot.availability == v) FontWeight.SemiBold else FontWeight.Normal,
                        modifier = Modifier.padding(vertical = 7.dp).fillMaxWidth(),
                        textAlign = TextAlign.Center,
                    )
                }
            }
        }
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text("可以主动发消息", fontSize = 11.5.sp, color = Wx.Text, modifier = Modifier.weight(1f))
            Switch(
                checked = slot.allowProactive,
                enabled = enabled,
                onCheckedChange = { onUpdate(slot.copy(allowProactive = it)) },
            )
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
            TextButton(
                onClick = onDelete,
                enabled = enabled,
                contentPadding = PaddingValues(horizontal = 6.dp, vertical = 0.dp),
            ) { Text("删除时段", fontSize = 11.5.sp, color = Wx.Danger) }
        }
    }
}
