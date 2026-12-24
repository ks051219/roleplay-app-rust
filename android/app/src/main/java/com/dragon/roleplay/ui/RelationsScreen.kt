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
import kotlinx.coroutines.launch
import org.json.JSONObject

@Composable
fun RelationsScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    val scope = rememberCoroutineScope()
    var items by remember { mutableStateOf<List<JSONObject>>(emptyList()) }
    var events by remember { mutableStateOf<List<JSONObject>>(emptyList()) }
    var addOpen by remember { mutableStateOf(false) }
    var editing by remember { mutableStateOf<JSONObject?>(null) }
    var targetId by remember { mutableStateOf("") }
    var relationType by remember { mutableStateOf("认识") }
    var summary by remember { mutableStateOf("") }
    var familiarity by remember { mutableStateOf("0") }
    var trust by remember { mutableStateOf("0") }
    var closeness by remember { mutableStateOf("0") }
    var tension by remember { mutableStateOf("0") }
    var busy by remember { mutableStateOf(false) }
    val others = vm.characters.filter { it.id != cid }

    fun reload() {
        scope.launch {
            when (val r = vm.api.relations(cid)) {
                is ApiResult.Success -> {
                    val o = JSONObject(r.body)
                    val a = o.optJSONArray("items"); items = (0 until (a?.length() ?: 0)).map { a!!.getJSONObject(it) }
                    val e = o.optJSONArray("events"); events = (0 until (e?.length() ?: 0)).map { e!!.getJSONObject(it) }
                }
                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
            }
        }
    }
    LaunchedEffect(cid) { reload() }
    fun fill(o: JSONObject) {
        editing = o
        targetId = o.optString("target_character_id")
        relationType = o.optString("relation_type", "认识")
        summary = o.optString("summary")
        familiarity = o.optDouble("familiarity", 0.0).toString()
        trust = o.optDouble("trust", 0.0).toString()
        closeness = o.optDouble("closeness", 0.0).toString()
        tension = o.optDouble("tension", 0.0).toString()
        addOpen = true
    }
    fun save() {
        if (busy) return
        if (targetId.isBlank()) { vm.show("请先选择对方角色"); return }
        if (others.isEmpty() && editing == null) { vm.show("还没有其他角色"); return }
        busy = true
        scope.launch {
            val r = vm.api.saveRelation(cid, targetId, relationType.trim().ifBlank { "认识" },
                familiarity.toDoubleOrNull() ?: 0.0, trust.toDoubleOrNull() ?: 0.0,
                closeness.toDoubleOrNull() ?: 0.0, tension.toDoubleOrNull() ?: 0.0, summary.trim())
            busy = false
            when (r) {
                is ApiResult.Success -> { addOpen = false; reload(); vm.show("关系已保存") }
                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
            }
        }
    }
    fun remove(o: JSONObject) {
        val id = o.optString("id"); if (id.isBlank()) return
        scope.launch {
            when (val r = vm.api.deleteRelation(cid, id)) {
                is ApiResult.Success -> reload()
                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
            }
        }
    }

    PageScaffold("她和其他人的关系", vm, nav, right = {
        TextButton(onClick = {
            editing = null; targetId = others.firstOrNull()?.id ?: ""; relationType = "认识"; summary = ""
            familiarity = "0"; trust = "0"; closeness = "0"; tension = "0"; addOpen = true
        }) { Text("新增", color = Wx.Green, fontSize = 12.sp) }
    }) { modifier ->
        Column(modifier.fillMaxSize().background(Wx.Bg).verticalScroll(rememberScrollState()).padding(12.dp)) {
            Text("这里记下她对别人的态度和经历，只是她自己的看法；聊天里出现明确依据时会自动更新，也可以手动修改。", fontSize = 11.5.sp, color = Wx.Sub, lineHeight = 18.sp)
            Spacer(Modifier.height(8.dp))
            if (items.isEmpty()) {
                Text("还没有关系记录。用普通聊天提到其他角色后会逐步补上。", fontSize = 12.sp, color = Wx.Sub)
            }
            items.forEach { o ->
                Column(Modifier.fillMaxWidth().padding(bottom = 8.dp).background(Color.White, RoundedCornerShape(14.dp)).clickable { fill(o) }.padding(12.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text("${o.optString("target_name")} · ${o.optString("relation_type", "认识")}", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text, modifier = Modifier.weight(1f))
                        TextButton(onClick = { remove(o) }) { Text("删除", fontSize = 11.sp, color = Wx.Danger) }
                    }
                    Text("熟悉 ${o.optDouble("familiarity", 0.0).toInt()} · 信任 ${o.optDouble("trust", 0.0).toInt()} · 亲近 ${o.optDouble("closeness", 0.0).toInt()} · 紧张 ${o.optDouble("tension", 0.0).toInt()}",
                        fontSize = 11.sp, color = Wx.Green)
                    if (o.optString("summary").isNotBlank()) Text(o.optString("summary"), fontSize = 12.sp, color = Wx.Text, modifier = Modifier.padding(top = 4.dp))
                }
            }
            Spacer(Modifier.height(8.dp))
            Text("变化记录", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
            if (events.isEmpty()) {
                Text("还没有变化记录。手动新增、调整关系或聊天里出现关系变化后，会显示在这里。",
                    fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(top = 6.dp))
            }
            events.take(30).forEachIndexed { index, e ->
                if (index > 0) HorizontalDivider(color = Wx.Line, modifier = Modifier.padding(top = 6.dp))
                Column(Modifier.fillMaxWidth().padding(top = 6.dp).background(Color.White, RoundedCornerShape(12.dp)).padding(10.dp)) {
                    Text("${e.optString("target_name")} · ${e.optString("relation_type").ifBlank { e.optString("kind") }}", fontSize = 12.sp, fontWeight = FontWeight.Medium, color = Wx.Text)
                    if (e.optString("summary").isNotBlank()) Text(e.optString("summary"), fontSize = 11.5.sp, color = Wx.Text, modifier = Modifier.padding(top = 2.dp))
                    Text(e.optString("created_at").take(16).replace("T", " "), fontSize = 10.sp, color = Wx.Sub, modifier = Modifier.padding(top = 2.dp))
                }
            }
            Spacer(Modifier.height(20.dp))
        }
    }

    if (addOpen) {
        WxAlertDialog(
            onDismissRequest = { addOpen = false }, containerColor = Color.White,
            title = { Text(if (editing == null) "新增角色关系" else "编辑角色关系") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    if (editing == null) {
                        Text("选择对方角色", fontSize = 11.sp, color = Wx.Sub)
                        Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                            others.forEach { c ->
                                TextButton(onClick = { targetId = c.id }, contentPadding = PaddingValues(4.dp)) {
                                    Text(c.name, fontSize = 12.sp, color = if (targetId == c.id) Wx.Green else Wx.Sub, fontWeight = if (targetId == c.id) FontWeight.SemiBold else FontWeight.Normal)
                                }
                            }
                        }
                    } else {
                        Text("对象：${editing?.optString("target_name")}", fontSize = 12.sp, color = Wx.Text)
                    }
                    WxTextField(relationType, { relationType = it }, label = { Text("关系类型") }, singleLine = true,
                        modifier = Modifier.widthIn(max = dialogInputWidth("关系类型")))
                    WxTextField(summary, { summary = it }, label = { Text("她怎么看对方 / 最近变化") }, minLines = 2)
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        WxTextField(familiarity, { familiarity = it.filter { c -> c.isDigit() || c == '.' } }, label = { Text("熟悉") }, singleLine = true, modifier = Modifier.weight(1f))
                        WxTextField(trust, { trust = it.filter { c -> c.isDigit() || c == '.' } }, label = { Text("信任") }, singleLine = true, modifier = Modifier.weight(1f))
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        WxTextField(closeness, { closeness = it.filter { c -> c.isDigit() || c == '.' } }, label = { Text("亲近") }, singleLine = true, modifier = Modifier.weight(1f))
                        WxTextField(tension, { tension = it.filter { c -> c.isDigit() || c == '.' } }, label = { Text("紧张") }, singleLine = true, modifier = Modifier.weight(1f))
                    }
                }
            },
            confirmButton = { TextButton(enabled = !busy, onClick = { save() }) { Text("保存", color = Wx.Green) } },
            dismissButton = { TextButton(onClick = { addOpen = false }) { Text("取消", color = Wx.Sub) } },
        )
    }
}
