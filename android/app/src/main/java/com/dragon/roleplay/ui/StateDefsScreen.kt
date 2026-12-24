package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.horizontalScroll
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
import org.json.JSONArray
import org.json.JSONObject

private fun stateKindLabel(k: String): String = when (k) {
    "string" -> "文字"
    "int" -> "整数"
    "number" -> "小数"
    "bool" -> "是/否"
    "enum" -> "单选"
    "list" -> "多行列表"
    else -> k
}

@Composable
fun StateDefsScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    val scope = rememberCoroutineScope()
    var defs by remember { mutableStateOf<List<JSONObject>>(emptyList()) }
    var addOpen by remember { mutableStateOf(false) }
    var name by remember { mutableStateOf("") }
    var label by remember { mutableStateOf("") }
    var kind by remember { mutableStateOf("string") }
    var options by remember { mutableStateOf("") }
    var minText by remember { mutableStateOf("") }
    var maxText by remember { mutableStateOf("") }
    var initial by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var templateBusy by remember { mutableStateOf(false) }
    var editingId by remember { mutableStateOf<String?>(null) }
    var enabled by remember { mutableStateOf(true) }

    fun reload() {
        scope.launch {
            when (val r = vm.api.stateDefs(cid)) {
                is ApiResult.Success -> {
                    val arr = JSONObject(r.body).optJSONArray("items")
                    defs = (0 until (arr?.length() ?: 0)).map { arr!!.getJSONObject(it) }
                }
                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
            }
        }
    }
    LaunchedEffect(cid) { reload() }

    fun submit() {
        if (busy) return
        if (name.trim().isBlank()) { vm.show("请填写项目名称"); return }
        busy = true
        scope.launch {
            val body = JSONObject().apply {
                editingId?.let { put("id", it) }
                put("name", name.trim()); put("label", label.trim().ifBlank { name.trim() }); put("kind", kind); put("enabled", enabled)
                if (kind == "enum") put("options", JSONArray(options.split(',', '，').map { it.trim() }.filter { it.isNotBlank() }))
                if (kind == "int" || kind == "number") {
                    minText.trim().toDoubleOrNull()?.let { put("min", it) }
                    maxText.trim().toDoubleOrNull()?.let { put("max", it) }
                }
                if (kind == "string" && initial.isNotBlank()) put("initial", initial.trim())
                if (kind == "int") initial.trim().toLongOrNull()?.let { put("initial", it) }
                if (kind == "number") initial.trim().toDoubleOrNull()?.let { put("initial", it) }
                if (kind == "bool") put("initial", initial.trim().lowercase() in listOf("true","1","是","开"))
            }
            when (val r = vm.api.upsertStateDef(cid, body.toString())) {
                is ApiResult.Success -> { busy = false; addOpen = false; reload() }
                is ApiResult.Failure -> { busy = false; vm.show("${userErrorText(r.code, r.message)}") }
            }
        }
    }

    Column(Modifier.fillMaxSize().background(Wx.Bg)) {
        Row(Modifier.fillMaxWidth().height(52.dp).padding(horizontal = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = { nav.popBackStack() }, contentPadding = PaddingValues(0.dp)) {
                Text("‹", fontSize = 30.sp, color = Wx.Text)
            }
            Text("当前状态项目", fontWeight = FontWeight.SemiBold, fontSize = 16.sp, color = Wx.Text, modifier = Modifier.weight(1f))
            TextButton(onClick = { editingId = null; name = ""; label = ""; kind = "string"; options = ""; minText = ""; maxText = ""; initial = ""; enabled = true; addOpen = true }) { Text("新增", color = Wx.Green) }
        }
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(12.dp)) {
            Text("这里设置聊天里能显示哪些当前状态；聊天里只显示，AI 只能按这里的设置更新。", fontSize = 12.sp, color = Wx.Sub, lineHeight = 18.sp)
            Row(Modifier.padding(top = 10.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedButton(enabled = !templateBusy, onClick = {
                    if (!templateBusy) {
                        templateBusy = true
                        scope.launch {
                            try {
                                when (val r = vm.api.installStateTemplate(cid)) {
                                    is ApiResult.Success -> reload()
                                    is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                                }
                            } finally {
                                templateBusy = false
                            }
                        }
                    }
                }) { Text(if (templateBusy) "载入中…" else "载入默认项目", fontSize = 12.sp) }
                OutlinedButton(onClick = { reload() }) { Text("刷新", fontSize = 12.sp) }
            }
            Spacer(Modifier.height(10.dp))
            if (defs.isEmpty()) Text("还没有当前状态项目，可以点“载入默认项目”或新增。", fontSize = 12.sp, color = Wx.Sub)
            defs.forEach { d ->
                val id = d.optString("id"); val n = d.optString("name"); val lb = d.optString("label").ifBlank { n }
                val k = d.optString("kind"); val itemEnabled = d.optBoolean("enabled", true)
                Row(Modifier.fillMaxWidth().padding(vertical = 4.dp).background(Color.White, RoundedCornerShape(10.dp)).clickable {
                    editingId = id; name = n; label = lb; kind = k
                    options = d.optJSONArray("options")?.let { a -> (0 until a.length()).joinToString(",") { a.optString(it) } } ?: ""
                    minText = d.opt("min")?.takeIf { it != JSONObject.NULL }?.toString() ?: ""
                    maxText = d.opt("max")?.takeIf { it != JSONObject.NULL }?.toString() ?: ""
                    initial = d.opt("initial")?.takeIf { it != JSONObject.NULL }?.toString() ?: ""
                    enabled = itemEnabled
                    addOpen = true
                }.padding(12.dp),
                    verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text(lb, fontSize = 14.sp, color = Wx.Text, fontWeight = FontWeight.Medium)
                        Text("$n · ${stateKindLabel(k)}" + if (!itemEnabled) " · 已停用" else "", fontSize = 11.sp, color = Wx.Sub)
                    }
                    TextButton(onClick = {
                        scope.launch {
                            when (val r = vm.api.deleteStateDef(cid, id)) {
                                is ApiResult.Success -> reload()
                                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                            }
                        }
                    }) { Text("删除", fontSize = 12.sp, color = Wx.Danger) }
                }
            }
        }
    }

    if (addOpen) {
        WxAlertDialog(
            onDismissRequest = { addOpen = false }, containerColor = Color.White,
            title = { Text(if (editingId == null) "新增当前状态项目" else "编辑当前状态项目") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    WxTextField(name, { name = it }, label = { Text("项目名称（内部用，不用管）") }, singleLine = true,
                        modifier = Modifier.widthIn(max = dialogInputWidth("项目名称（内部用，不用管）")))
                    WxTextField(label, { label = it }, label = { Text("显示给用户看的名字") }, singleLine = true,
                        modifier = Modifier.widthIn(max = dialogInputWidth("显示名称")))
                    Text("内容类型", fontSize = 12.sp, color = Wx.Sub)
                    Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        listOf("string" to "文字", "int" to "整数", "number" to "小数", "bool" to "是/否", "enum" to "单选", "list" to "多行列表").forEach { (v, l) ->
                            TextButton(onClick = { kind = v }, contentPadding = PaddingValues(2.dp)) { Text(l, color = if (kind == v) Wx.Green else Wx.Sub, fontSize = 12.sp) }
                        }
                    }
                    if (kind == "enum") WxTextField(options, { options = it }, label = { Text("可选值，用逗号分开") }, singleLine = true,
                        modifier = Modifier.widthIn(max = dialogInputWidth("可选值，用逗号分开")))
                    if (kind == "int" || kind == "number") {
                        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            WxTextField(minText, { minText = it }, label = { Text("最小值") }, singleLine = true, modifier = Modifier.weight(1f))
                            WxTextField(maxText, { maxText = it }, label = { Text("最大值") }, singleLine = true, modifier = Modifier.weight(1f))
                        }
                    }
                    if (kind != "list") WxTextField(initial, { initial = it }, label = { Text("初始值（可选）") }, singleLine = true,
                        modifier = Modifier.widthIn(max = dialogInputWidth("初始值（可选）")))
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text("启用", fontSize = 12.sp, color = Wx.Text, modifier = Modifier.weight(1f))
                        Switch(checked = enabled, onCheckedChange = { enabled = it })
                    }
                }
            },
            confirmButton = { TextButton(enabled = !busy, onClick = { submit() }) { Text("保存", color = Wx.Green) } },
            dismissButton = { TextButton(onClick = { addOpen = false }) { Text("取消", color = Wx.Sub) } },
        )
    }
}
