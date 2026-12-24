package com.dragon.roleplay.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavHostController
import com.dragon.roleplay.data.RegexRule
import com.dragon.roleplay.data.RegexRulesLoadState
import com.dragon.roleplay.data.applyRegexRules
import com.dragon.roleplay.data.canEditRegexRules
import com.dragon.roleplay.data.compileRegexRule
import java.util.UUID

/** 正则规则管理页：全局规则对所有角色生效，当前角色规则只对当前角色生效；均只存本机、仅显示层生效。 */
@Composable
fun RegexRulesScreen(vm: AppViewModel, nav: NavHostController) {
    // 预览使用合并后的规则：全局规则在前、当前角色规则在后。
    val rules by vm.regexRules.collectAsState()
    val globalRules by vm.globalRegexRules.collectAsState()
    val characterRules by vm.characterRegexRules.collectAsState()
    val globalLoadState by vm.globalRegexLoadState.collectAsState()
    val characterLoadState by vm.characterRegexLoadState.collectAsState()
    val globalEditable = canEditRegexRules(globalLoadState)
    val characterEditable = canEditRegexRules(characterLoadState)
    val activeCid by vm.characterId.collectAsState()
    val characters = vm.characters
    val currentCharacterName = activeCid?.let { cid ->
        characters.firstOrNull { it.id == cid }?.name?.trim()?.takeIf { it.isNotEmpty() }
            ?: vm.characterName(cid).takeIf { it != "她" }
    }
    val currentCharacterLabel = currentCharacterName ?: activeCid ?: "未选择角色"

    var showEditor by remember { mutableStateOf(false) }
    var editGlobal by remember { mutableStateOf(false) }
    var editIndex by remember { mutableStateOf(-1) }
    var editName by remember { mutableStateOf("") }
    var editPattern by remember { mutableStateOf("") }
    var editReplacement by remember { mutableStateOf("") }
    var editScope by remember { mutableStateOf("assistant") }
    var previewText by remember { mutableStateOf("**测试** 「台词」\n第二行") }

    fun openEditor(isGlobal: Boolean, index: Int, rule: RegexRule?) {
        editGlobal = isGlobal
        editIndex = index
        editName = rule?.name ?: ""
        editPattern = rule?.pattern ?: ""
        editReplacement = rule?.replacement ?: ""
        editScope = rule?.scope ?: "assistant"
        showEditor = true
    }

    fun updateRuleList(isGlobal: Boolean, transform: (MutableList<RegexRule>) -> Unit) {
        val updated = (if (isGlobal) globalRules else characterRules).toMutableList().also(transform)
        if (isGlobal) vm.setGlobalRegexRules(updated) else vm.setCharacterRegexRules(updated)
    }

    PageScaffold("文字替换规则", vm, nav) { padding ->
        LazyColumn(
            modifier = Modifier.fillMaxSize().padding(padding),
            contentPadding = PaddingValues(start = 12.dp, end = 12.dp, top = 12.dp, bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            item {
                Text(
                    "规则按“全局规则在前、当前角色规则在后”的顺序替换屏幕上显示的文字（正文、场景、状态、心里话、悬念、选项）；只影响显示，不会改原文、发送内容和保存的数据。懂规则的话可以写成 /…/ 的形式，替换时可用 \$1、\${name} 代表原来的字。",
                    fontSize = 11.sp, color = Wx.Sub, lineHeight = 16.sp,
                )
            }
            item {
                Column {
                    WxTextField(
                        value = previewText, onValueChange = { previewText = it },
                        label = { Text("测试文字", fontSize = 11.sp) },
                        modifier = Modifier.fillMaxWidth(), minLines = 1, maxLines = 3,
                    )
                    Text("预览结果（全局规则 → 当前角色规则）：", fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 4.dp))
                    Text(
                        applyRegexRules(previewText, "assistant", rules).ifBlank { "（空）" },
                        fontSize = 12.sp, color = Wx.Text,
                        modifier = Modifier.fillMaxWidth().padding(top = 2.dp)
                            .background(Color.White, RoundedCornerShape(8.dp)).padding(9.dp),
                    )
                }
            }

            item {
                RegexSectionHeader(
                    title = "全局规则 · 对所有角色生效",
                    description = "对所有角色、所有聊天显示生效；初始为空，规则只存本机。",
                    addLabel = "＋ 全局规则",
                    addEnabled = globalEditable,
                    onAdd = { openEditor(true, -1, null) },
                )
            }
            when (globalLoadState) {
                RegexRulesLoadState.IDLE, RegexRulesLoadState.LOADING -> item {
                    RegexLoadHint("全局规则加载中…")
                }
                RegexRulesLoadState.FAILED -> item {
                    RegexLoadHint("全局规则加载失败，暂不能编辑。", onRetry = { vm.retryLoadGlobalRegexRules() })
                }
                RegexRulesLoadState.LOADED -> {
                    if (globalRules.isEmpty()) {
                        item {
                            Text("还没有全局规则，点「＋ 全局规则」新建。", fontSize = 12.sp, color = Wx.Sub,
                                modifier = Modifier.padding(top = 2.dp, bottom = 6.dp))
                        }
                    } else {
                        itemsIndexed(globalRules, key = { _, r -> "global:${r.id}" }) { index, rule ->
                            RegexRuleCard(
                                rule = rule, index = index, total = globalRules.size, isGlobal = true,
                                onEdit = { openEditor(true, index, rule) },
                                onToggle = { checked -> updateRuleList(true) { it[index] = rule.copy(enabled = checked) } },
                                onMoveUp = { updateRuleList(true) { val prev = it[index - 1]; it[index - 1] = it[index]; it[index] = prev } },
                                onMoveDown = { updateRuleList(true) { val next = it[index + 1]; it[index + 1] = it[index]; it[index] = next } },
                                onDelete = { updateRuleList(true) { it.removeAt(index) } },
                            )
                        }
                    }
                }
            }

            item {
                RegexSectionHeader(
                    title = "当前角色规则 · 只对当前角色生效",
                    description = if (activeCid == null) {
                        "先在角色列表里选中一个角色，再为当前角色新建或管理规则。"
                    } else {
                        "当前角色：$currentCharacterLabel（只影响当前角色；应用顺序排在全局规则之后）"
                    },
                    addLabel = "＋ 当前角色规则",
                    addEnabled = activeCid != null && characterEditable,
                    onAdd = { openEditor(false, -1, null) },
                )
            }
            if (activeCid == null) {
                item {
                    Text("未选中角色：可在上方查看和管理全局规则；选中角色后再管理当前角色规则。",
                        fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(top = 2.dp, bottom = 6.dp))
                }
            } else {
                when (characterLoadState) {
                    RegexRulesLoadState.IDLE, RegexRulesLoadState.LOADING -> item {
                        RegexLoadHint("当前角色规则加载中…")
                    }
                    RegexRulesLoadState.FAILED -> item {
                        RegexLoadHint("当前角色规则加载失败，暂不能编辑。", onRetry = { vm.retryLoadCharacterRegexRules() })
                    }
                    RegexRulesLoadState.LOADED -> {
                        if (characterRules.isEmpty()) {
                            item {
                                Text("还没有当前角色规则，点「＋ 当前角色规则」新建。", fontSize = 12.sp, color = Wx.Sub,
                                    modifier = Modifier.padding(top = 2.dp, bottom = 6.dp))
                            }
                        } else {
                            itemsIndexed(characterRules, key = { _, r -> "char:${r.id}" }) { index, rule ->
                                RegexRuleCard(
                                    rule = rule, index = index, total = characterRules.size, isGlobal = false,
                                    onEdit = { openEditor(false, index, rule) },
                                    onToggle = { checked -> updateRuleList(false) { it[index] = rule.copy(enabled = checked) } },
                                    onMoveUp = { updateRuleList(false) { val prev = it[index - 1]; it[index - 1] = it[index]; it[index] = prev } },
                                    onMoveDown = { updateRuleList(false) { val next = it[index + 1]; it[index + 1] = it[index]; it[index] = next } },
                                    onDelete = { updateRuleList(false) { it.removeAt(index) } },
                                )
                            }
                        }
                    }
                }
            }
        }
    }

    if (showEditor) {
        val editingGlobal = editGlobal
        val editingEditable = canEditRegexRules(if (editingGlobal) globalLoadState else characterLoadState)
        WxAlertDialog(
            onDismissRequest = { showEditor = false },
            containerColor = Color.White,
            title = {
                Text(when {
                    editingGlobal -> if (editIndex >= 0) "编辑全局规则" else "新建全局规则"
                    else -> if (editIndex >= 0) "编辑当前角色规则" else "新建当前角色规则"
                })
            },
            text = {
                Column {
                    Surface(
                        shape = RoundedCornerShape(8.dp), color = Wx.ChipBg,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text(
                            if (editingGlobal) "范围：全局规则 · 对所有角色生效"
                            else "范围：当前角色规则 · $currentCharacterLabel · 只对当前角色生效",
                            fontSize = 11.sp, color = Wx.Text,
                            modifier = Modifier.padding(horizontal = 9.dp, vertical = 6.dp),
                        )
                    }
                    Spacer(Modifier.height(6.dp))
                    WxTextField(
                        value = editName, onValueChange = { editName = it },
                        label = { Text("名称", fontSize = 12.sp) },
                        singleLine = true, modifier = Modifier.widthIn(max = dialogInputWidth("名称")),
                    )
                    Spacer(Modifier.height(6.dp))
                    WxTextField(
                        value = editPattern, onValueChange = { editPattern = it },
                        label = { Text("替换规则（例如把加粗符号换成别的）", fontSize = 12.sp) },
                        singleLine = true, modifier = Modifier.widthIn(max = dialogInputWidth("替换规则（例如把加粗符号换成别的）")),
                    )
                    Spacer(Modifier.height(6.dp))
                    WxTextField(
                        value = editReplacement, onValueChange = { editReplacement = it },
                        label = { Text("换成（可用 \$1）", fontSize = 12.sp) },
                        minLines = 2, maxLines = 4, modifier = Modifier.fillMaxWidth(),
                    )
                    Spacer(Modifier.height(8.dp))
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        listOf("assistant" to "AI 的回复", "all" to "所有消息").forEach { (scope, label) ->
                            Surface(
                                shape = RoundedCornerShape(12.dp),
                                color = if (editScope == scope) Wx.Green else Wx.ChipBg,
                                modifier = Modifier.clickable { editScope = scope },
                            ) {
                                Text(label, fontSize = 11.5.sp,
                                    color = if (editScope == scope) Color.White else Wx.Text,
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 5.dp))
                            }
                        }
                    }
                }
            },
            confirmButton = {
                TextButton(enabled = editPattern.isNotBlank() && editingEditable, onClick = {
                    val pattern = editPattern.trim()
                    val compileError = runCatching { compileRegexRule(pattern) }.exceptionOrNull()
                    if (compileError != null) {
                        vm.show("替换规则写错了，请检查括号和符号")
                        return@TextButton
                    }
                    if (!editingGlobal && activeCid == null) {
                        vm.show("先选择一个角色，再保存当前角色规则")
                        return@TextButton
                    }
                    val current = (if (editingGlobal) globalRules else characterRules).toMutableList()
                    if (editIndex >= 0) {
                        if (editIndex !in current.indices) {
                            vm.show("规则列表已变化，请重新打开编辑")
                            showEditor = false
                            return@TextButton
                        }
                        current[editIndex] = current[editIndex].copy(
                            name = editName.trim(), pattern = pattern,
                            replacement = editReplacement, scope = editScope,
                        )
                    } else {
                        current.add(RegexRule(
                            id = UUID.randomUUID().toString(), name = editName.trim(),
                            pattern = pattern, replacement = editReplacement, scope = editScope,
                        ))
                    }
                    // 未加载成功时 ViewModel 会拒绝保存并提示；此时保留弹窗，绝不能用空列表覆盖已有规则。
                    val saved = if (editingGlobal) vm.setGlobalRegexRules(current) else vm.setCharacterRegexRules(current)
                    if (saved) showEditor = false
                }) { Text("保存") }
            },
            dismissButton = { TextButton(onClick = { showEditor = false }) { Text("取消") } },
        )
    }
}

@Composable
private fun RegexLoadHint(text: String, onRetry: (() -> Unit)? = null) {
    Row(
        modifier = Modifier.fillMaxWidth().padding(top = 2.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(text, fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.weight(1f))
        if (onRetry != null) {
            TextButton(onClick = onRetry) { Text("重试", fontSize = 12.sp, color = Wx.Green) }
        }
    }
}

@Composable
private fun RegexSectionHeader(
    title: String,
    description: String,
    addLabel: String,
    addEnabled: Boolean = true,
    onAdd: () -> Unit,
) {
    Column(Modifier.fillMaxWidth().padding(top = 8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(title, fontSize = 13.5.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text,
                modifier = Modifier.weight(1f))
            TextButton(enabled = addEnabled, onClick = onAdd) {
                Text(addLabel, color = if (addEnabled) Wx.Green else Wx.Sub, fontSize = 12.sp)
            }
        }
        Text(description, fontSize = 11.sp, color = Wx.Sub, lineHeight = 16.sp)
    }
}

@Composable
private fun RegexRuleCard(
    rule: RegexRule,
    index: Int,
    total: Int,
    isGlobal: Boolean,
    onEdit: () -> Unit,
    onToggle: (Boolean) -> Unit,
    onMoveUp: () -> Unit,
    onMoveDown: () -> Unit,
    onDelete: () -> Unit,
) {
    val rangeLabel = if (isGlobal) "全局" else "当前角色"
    Card(Modifier.fillMaxWidth().clickable { onEdit() }) {
        Column(Modifier.padding(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Switch(checked = rule.enabled, onCheckedChange = onToggle)
                Text(rule.name.ifBlank { "（没有名字）" }, fontSize = 13.5.sp,
                    fontWeight = FontWeight.SemiBold, color = Wx.Text,
                    maxLines = 1, modifier = Modifier.padding(start = 6.dp).weight(1f))
            }
            Text("范围：$rangeLabel · ${if (rule.scope == "all") "所有消息" else "AI 的回复"}",
                fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 3.dp))
            Text("${rule.pattern} → ${rule.replacement}", fontSize = 11.5.sp,
                color = Wx.Sub, maxLines = 2, modifier = Modifier.padding(top = 2.dp))
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                TextButton(enabled = index > 0, onClick = onMoveUp) { Text("上移", fontSize = 11.sp, color = Wx.Sub) }
                TextButton(enabled = index < total - 1, onClick = onMoveDown) { Text("下移", fontSize = 11.sp, color = Wx.Sub) }
                TextButton(onClick = onDelete) { Text("删除", fontSize = 11.sp, color = Wx.Danger) }
            }
        }
    }
}
