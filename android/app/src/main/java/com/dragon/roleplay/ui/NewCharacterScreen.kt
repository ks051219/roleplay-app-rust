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
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavHostController
import com.dragon.roleplay.core.ApiResult
import com.dragon.roleplay.data.Models
import com.dragon.roleplay.data.SeedDraft
import kotlinx.coroutines.launch

private fun splitTraits(text: String): List<String> =
    text.split(',', '，', '、', '\n').map { it.trim() }.filter { it.isNotEmpty() }.distinct()

/** 角色性别固定三选一，与后端合法值一致。 */
private val GENDER_OPTIONS = listOf("女", "男", "其他")

@Composable
fun NewCharacterScreen(vm: AppViewModel, nav: NavHostController) {
    var step by remember { mutableStateOf(1) }
    var name by remember { mutableStateOf("") }
    var ageText by remember { mutableStateOf("") }
    var gender by remember { mutableStateOf("") }
    var description by remember { mutableStateOf("") }
    var loading by remember { mutableStateOf(false) }
    var identity by remember { mutableStateOf("") }
    var traitsText by remember { mutableStateOf("") }
    var speech by remember { mutableStateOf("") }
    var boundaries by remember { mutableStateOf("") }
    var weakness by remember { mutableStateOf("") }
    var attitude by remember { mutableStateOf("") }
    var relation by remember { mutableStateOf("") }
    val anchors = remember { mutableStateListOf<String>() }
    var showHelp by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()

    fun toggleAnchor(value: String) {
        val v = value.trim()
        if (v.isEmpty()) return
        if (anchors.any { it.trim() == v }) {
            anchors.removeAll { it.trim() == v }
            return
        }
        if (anchors.size >= 9) { vm.show("最多选 9 个锚点"); return }
        anchors.add(v)
    }

    fun editAnchored(old: String, new: String) {
        val oldTrim = old.trim()
        val newTrim = new.trim()
        if (oldTrim.isEmpty() || anchors.none { it.trim() == oldTrim }) return
        anchors.removeAll { it.trim() == oldTrim }
        if (newTrim.isNotEmpty() && anchors.none { it.trim() == newTrim } && anchors.size < 9) {
            anchors.add(newTrim)
        }
    }

    Column(Modifier.fillMaxSize().background(Wx.Bg)) {
        Row(Modifier.fillMaxWidth().height(48.dp), verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = { if (step == 2) step = 1 else nav.popBackStack() }) {
                Text("‹", fontSize = 30.sp, color = Wx.Text)
            }
            Text(if (step == 1) "新建角色" else "确认种子人格", fontWeight = FontWeight.SemiBold,
                fontSize = 15.sp, color = Wx.Text, maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f).padding(horizontal = 8.dp))
            Text("$step/2", color = Wx.Sub, fontSize = 13.sp, modifier = Modifier.padding(end = 14.dp))
        }
        if (step == 1) {
            Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 14.dp)) {
                Row(Modifier.fillMaxWidth().padding(top = 2.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                    Box(Modifier.width(20.dp).height(4.dp).background(Wx.Green))
                    Spacer(Modifier.width(5.dp))
                    Box(Modifier.width(20.dp).height(4.dp).background(Color(0xFFD6D6D6)))
                }
                // 第一行：名字 + 年龄两列（名字宽、年龄窄）
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Column(Modifier.weight(2f)) {
                        FieldLabel("名字")
                        InlineField(name, { name = it }, "晚")
                    }
                    Column(Modifier.weight(1f)) {
                        FieldLabel("年龄（1–130）")
                        InlineField(ageText, { s -> ageText = s.filter { it.isDigit() } }, "24",
                            KeyboardOptions(keyboardType = KeyboardType.Number))
                    }
                }
                if (ageText.toIntOrNull()?.let { it in 1..17 } == true) {
                    Text("未满 18 岁：只使用非深度内容，深度内容开关会锁定关闭。",
                        fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(top = 4.dp))
                }
                // 第二行：角色性别下拉（女 ∨）+ 初始关系并排
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Column(Modifier.weight(1f)) {
                        FieldLabel("角色性别（必选）")
                        GenderDropdown(gender, { gender = it })
                    }
                    Column(Modifier.weight(1f)) {
                        FieldLabel("初始关系（与你的关系）")
                        InlineField(relation, { relation = it }, "如：同事、邻居")
                    }
                }
                FieldLabel("一句话描述角色")
                WxTextField(
                    value = description, onValueChange = { description = it },
                    placeholder = { Text("一个 24 岁的古画修复师，慢热，嘴硬心软，说话很短，不接受被命令。", fontSize = 13.sp) },
                    modifier = Modifier.fillMaxWidth().heightIn(min = 110.dp),
                    shape = RoundedCornerShape(8.dp), minLines = 4,
                    unfocusedBorderColor = Color.Transparent, focusedBorderColor = Wx.Green,
                )
                Text("AI 会据此拟一份初始人格草稿（身份、初始性格、说话方式、底线、软肋、初始态度与可选锚点），下一步你可以逐项改。你填的关系只作为身份，AI 会另外生成真实态度，不再原样复制。",
                    fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(vertical = 8.dp))
            }
            Button(
                onClick = {
                    val age = ageText.toIntOrNull() ?: 0
                    if (name.isBlank()) { vm.show("先填名字"); return@Button }
                    if (age !in 1..130) { vm.show("年龄填 1–130"); return@Button }
                    if (gender.isBlank()) { vm.show("先选角色性别"); return@Button }
                    if (description.isBlank()) { vm.show("写一句描述"); return@Button }
                    loading = true
                    scope.launch {
                        when (val r = vm.api.seedDraft(description, relation, gender)) {
                            is ApiResult.Success -> {
                                val seed = Models.seedDraft(r.body)
                                if (seed == null) {
                                    vm.show("草稿解析失败，请重试")
                                } else {
                                    identity = seed.identity
                                    val rawTraits = seed.traits.flatMap { splitTraits(it) }.distinct()
                                    val cleanTraits = rawTraits.take(5)
                                    if (rawTraits.size > 5) vm.show("AI 给了 ${rawTraits.size} 条性格，已保留前 5 条")
                                    traitsText = cleanTraits.joinToString("，")
                                    speech = seed.speechStyle
                                    boundaries = seed.boundaries
                                    weakness = seed.weakness
                                    attitude = seed.initialAttitude
                                    if (seed.userRelation.isNotBlank()) relation = seed.userRelation
                                    val allValues = (cleanTraits + listOf(speech, boundaries, weakness, seed.initialAttitude))
                                        .map { it.trim() }.filter { it.isNotEmpty() }
                                    val cleaned = LinkedHashSet<String>()
                                    seed.anchors.map { it.trim() }.filter { it.isNotEmpty() }.forEach { a ->
                                        if (a in allValues) cleaned.add(a)
                                        else a.split('，', ',', '、', ';', '；').map { it.trim() }
                                            .filter { it in allValues }.forEach { cleaned.add(it) }
                                    }
                                    if (cleaned.isEmpty()) { allValues.firstOrNull()?.let { cleaned.add(it) } }
                                    anchors.clear(); anchors.addAll(cleaned.take(9))
                                    step = 2
                                }
                            }
                            is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                        }
                        loading = false
                    }
                },
                enabled = !loading,
                modifier = Modifier.fillMaxWidth().padding(14.dp).height(44.dp),
                shape = RoundedCornerShape(8.dp),
                colors = ButtonDefaults.buttonColors(containerColor = Wx.Green),
            ) { Text(if (loading) "正在拟稿……" else "AI 拟初稿", fontSize = 15.sp) }
        } else {
            Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 14.dp)) {
                Row(Modifier.fillMaxWidth().padding(top = 2.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                    Box(Modifier.width(20.dp).height(4.dp).background(Wx.Green))
                    Spacer(Modifier.width(5.dp))
                    Box(Modifier.width(20.dp).height(4.dp).background(Wx.Green))
                    Spacer(Modifier.width(8.dp))
                    Text("点 ☆ 锁定 1–9 条设定（锚点）", fontSize = 11.sp, color = Wx.Sub)
                    Text("什么是锚点？", fontSize = 11.sp, color = Wx.Blue,
                        modifier = Modifier.padding(start = 6.dp).clickable { showHelp = true }.padding(horizontal = 2.dp, vertical = 4.dp))
                }
                Text("角色性别：$gender", fontSize = 12.sp, color = Wx.Sub,
                    modifier = Modifier.padding(bottom = 6.dp))
                Card(colors = CardDefaults.cardColors(containerColor = Color.White),
                    shape = RoundedCornerShape(10.dp), modifier = Modifier.fillMaxWidth()) {
                    Column(Modifier.padding(12.dp)) {
                        SeedField("身份", identity, { identity = it })
                        Text("初始性格（逗号分隔，1–5 个）", fontSize = 12.sp, color = Wx.Sub,
                            modifier = Modifier.padding(top = 8.dp, bottom = 4.dp))
                        WxTextField(
                            value = traitsText, onValueChange = { new ->
                                val old = splitTraits(traitsText)
                                val now = splitTraits(new)
                                if (old != now) {
                                    val oldSet = old.map { it.trim() }
                                    val nowSet = now.map { it.trim() }
                                    anchors.removeAll { it.trim() in oldSet && it.trim() !in nowSet }
                                }
                                traitsText = new
                            },
                            modifier = Modifier.fillMaxWidth(), singleLine = true,
                            shape = RoundedCornerShape(8.dp),
                        )
                        Row(
                            Modifier.padding(top = 8.dp).horizontalScroll(rememberScrollState()),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            splitTraits(traitsText).forEach { t ->
                                TraitChip(t, anchors.contains(t)) { toggleAnchor(t) }
                            }
                        }
                        AnchoredField("说话方式", speech, { old, new -> editAnchored(old, new); speech = new }, { toggleAnchor(it) }, anchors)
                        AnchoredField("底线", boundaries, { old, new -> editAnchored(old, new); boundaries = new }, { toggleAnchor(it) }, anchors)
                        AnchoredField("软肋", weakness, { old, new -> editAnchored(old, new); weakness = new }, { toggleAnchor(it) }, anchors)
                        SeedField("与你的关系（身份）", relation, { relation = it })
                        Text("关系只说明你们是谁（如同事、邻居、夫妻）；下面的初始态度写角色怎么对待你。",
                            fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 6.dp))
                        AnchoredField("初始态度", attitude, { old, new -> editAnchored(old, new); attitude = new }, { toggleAnchor(it) }, anchors)
                    }
                }
                Text("★ 锚点默认锁定，成长推进改不动；可在「她的成长 → 人格」里手动解锁。其余条目可以在相处中慢慢变化。",
                    fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(vertical = 8.dp))
                Text("已选锚点：${if (anchors.isEmpty()) "（无）" else anchors.joinToString("、")}",
                    fontSize = 11.sp, color = Wx.Sub)
            }
            Row(Modifier.fillMaxWidth().padding(14.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                OutlinedButton(onClick = { step = 1 }, modifier = Modifier.weight(0.3f).height(44.dp),
                    shape = RoundedCornerShape(8.dp)) { Text("重新拟", color = Wx.Text) }
                Button(
                    onClick = {
                        val age = ageText.toIntOrNull() ?: 0
                        val traits = splitTraits(traitsText)
                        if (name.isBlank()) { vm.show("先填名字"); return@Button }
                        if (age !in 1..130) { vm.show("年龄填 1–130"); return@Button }
                        if (gender.isBlank()) { vm.show("先选角色性别"); return@Button }
                        if (traits.isEmpty() || traits.size > 5) { vm.show("初始性格要 1–5 条"); return@Button }
                        val values = (traits + listOf(speech, boundaries, weakness, attitude))
                            .map { it.trim() }.filter { it.isNotEmpty() }
                        val cleanAnchors = anchors.map { it.trim() }
                            .filter { it.isNotEmpty() && it in values }.distinct().take(9)
                        if (cleanAnchors.isEmpty()) { vm.show("选 1–9 个锚点"); return@Button }
                        val seed = SeedDraft(identity.trim(), traits, speech.trim(), boundaries.trim(),
                            weakness.trim(), attitude.trim(), cleanAnchors, relation.trim())
                        loading = true
                        scope.launch {
                            when (val r = vm.api.createCharacterWithSeed(name.trim(), age, seed, gender)) {
                                is ApiResult.Success -> { vm.show("角色已创建"); vm.invalidateCharacters(); nav.popBackStack() }
                                is ApiResult.Failure -> vm.show("${r.code}: ${r.message}")
                            }
                            loading = false
                        }
                    },
                    enabled = !loading,
                    modifier = Modifier.weight(0.7f).height(44.dp),
                    shape = RoundedCornerShape(8.dp),
                    colors = ButtonDefaults.buttonColors(containerColor = Wx.Green),
                ) { Text(if (loading) "创建中……" else "创建角色", fontSize = 15.sp) }
            }
        }
    }

    if (showHelp) {
        WxAlertDialog(
            onDismissRequest = { showHelp = false },
            title = { Text("什么是锚点？", fontWeight = FontWeight.SemiBold) },
            text = {
                Text("锚点不是新的性格条目：它只是把上面已写好的某条内容（性格、说话方式、底线、软肋、初始态度）标记为“不会轻易改变”，最多选 9 个。\n\n默认锁定：成长推进改不动它；在「她的成长 → 人格 → 锚点管理」里可以手动解锁。\n\n没被锁定的条目会随聊天、观察慢慢变化。",
                    fontSize = 13.sp, color = Wx.Sub, lineHeight = 20.sp)
            },
            confirmButton = { TextButton(onClick = { showHelp = false }) { Text("知道了", color = Wx.Green) } },
        )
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
private fun SeedField(label: String, value: String, onChange: (String) -> Unit) {
    Column(Modifier.fillMaxWidth().padding(top = 8.dp)) {
        Text(label, fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(bottom = 4.dp))
        WxTextField(value = value, onValueChange = onChange, modifier = Modifier.fillMaxWidth(),
            minLines = 1, maxLines = 2, shape = RoundedCornerShape(8.dp))
    }
}

@Composable
private fun AnchoredField(label: String, value: String,
                          onChange: (String, String) -> Unit, onToggle: (String) -> Unit,
                          anchors: List<String>) {
    val selected = value.isNotBlank() && anchors.any { it.trim() == value.trim() }
    Column(Modifier.fillMaxWidth().padding(top = 10.dp)) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text(label, fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.weight(1f))
            TextButton(onClick = { if (value.isNotBlank()) onToggle(value) }, contentPadding = PaddingValues(horizontal = 4.dp, vertical = 0.dp)) {
                Text(if (selected) "★ 已选" else "☆ 设为锚点", fontSize = 11.sp,
                    color = if (selected) Color.White else Wx.Sub,
                    modifier = Modifier
                        .background(if (selected) Color(0xFFF0A020) else Wx.ChipBg, RoundedCornerShape(10.dp))
                        .padding(horizontal = 8.dp, vertical = 4.dp))
            }
        }
        WxTextField(
            value = value, onValueChange = { onChange(value, it) },
            modifier = Modifier.fillMaxWidth(), minLines = 2, maxLines = 4,
            shape = RoundedCornerShape(8.dp),
        )
    }
}

@Composable
private fun TraitChip(text: String, selected: Boolean, onClick: () -> Unit) {
    Surface(
        shape = RoundedCornerShape(14.dp),
        color = if (selected) Color(0xFFF0A020) else Wx.ChipBg,
        modifier = Modifier.padding(end = 6.dp, bottom = 6.dp).clickable(onClick = onClick),
    ) {
        Text((if (selected) "★ " else "☆ ") + text, fontSize = 12.sp,
            color = if (selected) Color.White else Wx.Text,
            modifier = Modifier.padding(horizontal = 9.dp, vertical = 4.dp))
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
            Text(
                text = value.ifBlank { "请选择" },
                fontSize = 14.sp,
                color = if (value.isBlank()) Wx.Sub else Wx.Text,
                maxLines = 1,
                modifier = Modifier.weight(1f),
            )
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
