package com.dragon.roleplay.ui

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
    if (items.size > 60) return "全周最多 60 个时段"
    items.forEach { s ->
        val day = lifeDayLabel(s.weekday)
        val start = s.start.trim()
        val end = s.end.trim()
        if (!lifeValidHhmm(start) || !lifeValidHhmm(end)) {
            return "${day}：时间格式应为 HH:MM（00:00–23:59）"
        }
        if (start == end) return "${day}：开始时间和结束时间不能相同"
        if (s.activity.trim().isEmpty()) return "${day}：活动不能为空"
        if (s.activity.trim().length > 80) return "${day}：活动不能超过 80 字"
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
    val bjZone = remember { ZoneId.of("Asia/Shanghai") }
    val todayWeekday = ZonedDateTime.now(bjZone).dayOfWeek.value
    var expandedDay by remember(cid) { mutableStateOf<Int?>(todayWeekday) }
    var editingDay by remember(cid) { mutableStateOf<Int?>(null) }
    var weekDraft by remember(cid) { mutableStateOf<List<ScheduleDraft>>(emptyList()) }
    var scheduleError by remember(cid) { mutableStateOf<String?>(null) }
    var savingSchedule by remember(cid) { mutableStateOf(false) }
    val schedule = remember(life) { parseLifeSchedule(life) }

    fun reload() {
        scope.launch {
            when (val r = vm.api.life(cid)) {
                is ApiResult.Success -> {
                    val o = JSONObject(r.body); life = o
                    val s = o.optJSONObject("current_state")
                    if (s != null) {
                        state = Models.characterState(s.toString())
                        mood = state.emotion.ifBlank { s.optString("mood", "平静") }
                        location = state.location
                        activity = s.optString("activity").ifBlank { state.activity }
                        energy = s.optInt("energy", 60).toString()
                        availability = s.optString("availability", "free")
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
                is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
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
                        vm.show("${lifeDayLabel(day)} 作息已保存")
                    }
                    is ApiResult.Failure -> {
                        scheduleError = "${r.code}: ${r.message}"
                        vm.show("${r.code}: ${r.message}")
                    }
                }
            } finally {
                savingSchedule = false
            }
        }
    }

    fun saveState() {
        if (busy) return
        busy = true
        scope.launch {
            val r = vm.api.setCharacterState(cid, state.currentStatus, state.lifeLine, mood, location, activity,
                energy.toIntOrNull() ?: 60, availability)
            busy = false
            when (r) {
                is ApiResult.Success -> { vm.show("此刻状态已保存"); reload() }
                is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
            }
        }
    }
    fun applyPreset(preset: String) {
        if (busy) return
        busy = true
        scope.launch {
            when (val r = vm.api.applyLifePreset(cid, preset)) {
                is ApiResult.Success -> { busy = false; reload(); vm.show("作息模板已应用") }
                is ApiResult.Failure -> { busy = false; vm.show("${r.code}: ${r.message}") }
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
                is ApiResult.Success -> { vm.show(if (overrideActivity.isBlank()) "已清除今日覆盖" else "今日覆盖已保存"); reload() }
                is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
            }
        }
    }

    PageScaffold("此刻与生活", vm, nav) { modifier ->
        Column(modifier.fillMaxSize().background(Wx.Bg).verticalScroll(rememberScrollState()).padding(12.dp)) {
            Text("此刻状态", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
            Column(Modifier.fillMaxWidth().padding(top = 6.dp).background(Color.White, RoundedCornerShape(14.dp)).padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text("这是她现在的状态，回复时会自然带入；不用每轮都提。", fontSize = 10.5.sp, color = Wx.Sub)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    WxTextField(mood, { mood = it }, label = { Text("心情", fontSize = 11.sp) }, singleLine = true, modifier = Modifier.weight(1f))
                    WxTextField(location, { location = it }, label = { Text("地点", fontSize = 11.sp) }, singleLine = true, modifier = Modifier.weight(1f))
                }
                WxTextField(activity, { activity = it }, label = { Text("正在做什么（留空跟随作息）", fontSize = 11.sp) }, singleLine = true)
                WxTextField(energy, { energy = it.filter(Char::isDigit).take(3) }, label = { Text("精力 0-100", fontSize = 11.sp) }, singleLine = true, modifier = Modifier.fillMaxWidth())
                Text("是否方便聊天", fontSize = 10.5.sp, color = Wx.Sub)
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
                Button(enabled = !busy, onClick = { saveState() }, modifier = Modifier.fillMaxWidth().height(40.dp), shape = RoundedCornerShape(10.dp), colors = ButtonDefaults.buttonColors(containerColor = Wx.Green)) {
                    Text("保存此刻状态", fontSize = 13.sp)
                }
            }

            Spacer(Modifier.height(12.dp))
            Text("作息模板", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
            Column(Modifier.fillMaxWidth().padding(top = 6.dp).background(Color.White, RoundedCornerShape(14.dp)).padding(12.dp)) {
                Text("按星期安排她什么时候睡觉、上班、空闲。没有设置时使用默认时间段。", fontSize = 10.5.sp, color = Wx.Sub)
                Row(Modifier.fillMaxWidth().padding(top = 6.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    listOf("office" to "上班族", "night" to "夜班", "freelance" to "自由职业", "student" to "学生").forEach { (p, l) ->
                        OutlinedButton(onClick = { applyPreset(p) }, enabled = !busy, contentPadding = PaddingValues(horizontal = 4.dp, vertical = 0.dp), modifier = Modifier.weight(1f).height(38.dp), shape = RoundedCornerShape(10.dp)) {
                            Text(l, fontSize = 10.5.sp)
                        }
                    }
                }
                TextButton(onClick = { applyPreset("none") }, enabled = !busy, contentPadding = PaddingValues(2.dp)) { Text("清空自定义作息（回到默认）", fontSize = 11.sp, color = Wx.Sub) }
                val todaySlots = schedule.filter { it.weekday == todayWeekday }
                    .sortedBy { lifeMinutes(it.start) ?: 0 }
                Text("今日摘要 · ${lifeDayLabel(todayWeekday)}（北京时间）", fontSize = 12.sp,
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
            Text("今日临时覆盖", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
            Column(Modifier.fillMaxWidth().padding(top = 6.dp).background(Color.White, RoundedCornerShape(14.dp)).padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text("今天临时生病、加班、休息时用；只影响今天。", fontSize = 10.5.sp, color = Wx.Sub)
                WxTextField(overrideActivity, { overrideActivity = it }, label = { Text("今天的活动（留空清除覆盖）", fontSize = 11.sp) }, singleLine = true)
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
                    Text("允许主动消息", fontSize = 12.sp, color = Wx.Text, modifier = Modifier.weight(1f))
                    Switch(checked = overrideAllow, onCheckedChange = { overrideAllow = it })
                }
                WxTextField(overrideNote, { overrideNote = it }, label = { Text("备注（可选）", fontSize = 11.sp) }, singleLine = true)
                Button(enabled = !busy, onClick = { saveOverride() }, modifier = Modifier.fillMaxWidth().height(40.dp), shape = RoundedCornerShape(10.dp), colors = ButtonDefaults.buttonColors(containerColor = Wx.Green)) {
                    Text(if (overrideActivity.isBlank()) "清除覆盖" else "保存今日覆盖", fontSize = 13.sp)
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
            title = { Text("${lifeDayLabel(editing)} 作息") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("按北京时间；结束时间早于开始时间表示跨到次日。每天可添加多个时段，全周最多 60 段。",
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
                                scheduleError = "全周最多 60 个时段"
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
            Text("允许主动消息", fontSize = 11.5.sp, color = Wx.Text, modifier = Modifier.weight(1f))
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
