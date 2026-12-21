package com.dragon.roleplay.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.ExperimentalFoundationApi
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
import com.dragon.roleplay.data.applyRegexRules
import com.dragon.roleplay.data.compileRegexRule
import java.util.UUID

/** 正则规则管理页：按角色独立、本机、仅显示层生效。 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun RegexRulesScreen(vm: AppViewModel, nav: NavHostController) {
    val rules by vm.regexRules.collectAsState()
    val activeCid by vm.characterId.collectAsState()
    var showEditor by remember { mutableStateOf(false) }
    var editIndex by remember { mutableStateOf(-1) }
    var editName by remember { mutableStateOf("") }
    var editPattern by remember { mutableStateOf("") }
    var editReplacement by remember { mutableStateOf("") }
    var editScope by remember { mutableStateOf("assistant") }
    var previewText by remember { mutableStateOf("**测试** 「台词」\n第二行") }

    fun openEditor(index: Int, rule: RegexRule?) {
        editIndex = index
        editName = rule?.name ?: ""
        editPattern = rule?.pattern ?: ""
        editReplacement = rule?.replacement ?: ""
        editScope = rule?.scope ?: "assistant"
        showEditor = true
    }

    PageScaffold("正则规则", vm, nav, right = {
        TextButton(onClick = { openEditor(-1, null) }) { Text("＋ 新建", color = Wx.Green) }
    }) { padding ->
        Column(padding.fillMaxSize().padding(12.dp)) {
            Text("按顺序套用在所有可见文字（正文、场景、状态、心里话、悬念、选项）上；原文、发送内容与数据库不变。支持普通写法和 /正则/ims，替换支持 \$1、\${name}。",
                fontSize = 11.sp, color = Wx.Sub, lineHeight = 16.sp, modifier = Modifier.padding(bottom = 6.dp))
            WxTextField(
                value = previewText, onValueChange = { previewText = it },
                label = { Text("测试预览文字", fontSize = 11.sp) },
                modifier = Modifier.fillMaxWidth(), minLines = 1, maxLines = 3,
            )
            Text("预览效果：", fontSize = 10.5.sp, color = Wx.Sub, modifier = Modifier.padding(top = 4.dp))
            Text(
                applyRegexRules(previewText, "assistant", rules).ifBlank { "（空）" },
                fontSize = 12.sp, color = Wx.Text,
                modifier = Modifier.fillMaxWidth().padding(top = 2.dp, bottom = 8.dp)
                    .background(Color.White, RoundedCornerShape(8.dp)).padding(9.dp),
            )
            if (activeCid == null) {
                Text("先在角色列表里选中一个角色，再设置属于她的正则规则。", fontSize = 12.sp, color = Wx.Sub,
                    modifier = Modifier.padding(top = 12.dp))
            } else if (rules.isEmpty()) {
                Text("还没有规则，点右上角「＋ 新建」", fontSize = 13.sp, color = Wx.Sub,
                    modifier = Modifier.padding(top = 24.dp))
            } else {
                LazyColumn(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    itemsIndexed(rules, key = { _, r -> r.id }) { index, rule ->
                        Card(Modifier.animateItem().fillMaxWidth().clickable { openEditor(index, rule) }) {
                            Column(Modifier.padding(12.dp)) {
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                    Switch(checked = rule.enabled, onCheckedChange = { checked ->
                                        vm.setRegexRules(rules.toMutableList().also {
                                            it[index] = rule.copy(enabled = checked)
                                        })
                                    })
                                    Text(rule.name.ifBlank { "（未命名）" }, fontSize = 13.5.sp,
                                        fontWeight = FontWeight.SemiBold, color = Wx.Text,
                                        modifier = Modifier.padding(start = 6.dp))
                                    Spacer(Modifier.weight(1f))
                                    Text(if (rule.scope == "all") "全部消息" else "AI 回复",
                                        fontSize = 10.5.sp, color = Wx.Sub)
                                }
                                Text("${rule.pattern} → ${rule.replacement}", fontSize = 11.5.sp,
                                    color = Wx.Sub, maxLines = 2, modifier = Modifier.padding(top = 2.dp))
                                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                                    TextButton(enabled = index > 0, onClick = {
                                        vm.setRegexRules(rules.toMutableList().also {
                                            val prev = it[index - 1]; it[index - 1] = it[index]; it[index] = prev
                                        })
                                    }) { Text("上移", fontSize = 11.sp, color = Wx.Sub) }
                                    TextButton(enabled = index < rules.size - 1, onClick = {
                                        vm.setRegexRules(rules.toMutableList().also {
                                            val next = it[index + 1]; it[index + 1] = it[index]; it[index] = next
                                        })
                                    }) { Text("下移", fontSize = 11.sp, color = Wx.Sub) }
                                    TextButton(onClick = {
                                        vm.setRegexRules(rules.filterIndexed { i, _ -> i != index })
                                    }) { Text("删除", fontSize = 11.sp, color = Wx.Danger) }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if (showEditor) {
        WxAlertDialog(
            onDismissRequest = { showEditor = false },
            containerColor = Color.White,
            title = { Text(if (editIndex >= 0) "编辑正则规则" else "新建正则规则") },
            text = {
                Column {
                    WxTextField(
                        value = editName, onValueChange = { editName = it },
                        label = { Text("名称", fontSize = 12.sp) },
                        singleLine = true, modifier = Modifier.widthIn(max = dialogInputWidth("名称")),
                    )
                    Spacer(Modifier.height(6.dp))
                    WxTextField(
                        value = editPattern, onValueChange = { editPattern = it },
                        label = { Text("正则表达式（如 \\*\\*(.+?)\\*\\*）", fontSize = 12.sp) },
                        singleLine = true, modifier = Modifier.widthIn(max = dialogInputWidth("正则表达式（如 \\*\\*(.+?)\\*\\*）")),
                    )
                    Spacer(Modifier.height(6.dp))
                    WxTextField(
                        value = editReplacement, onValueChange = { editReplacement = it },
                        label = { Text("替换为（支持 \$1）", fontSize = 12.sp) },
                        minLines = 2, maxLines = 4, modifier = Modifier.fillMaxWidth(),
                    )
                    Spacer(Modifier.height(8.dp))
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        listOf("assistant" to "AI 回复", "all" to "全部消息").forEach { (scope, label) ->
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
                TextButton(enabled = editPattern.isNotBlank(), onClick = {
                    val pattern = editPattern.trim()
                    val compileError = runCatching { compileRegexRule(pattern) }.exceptionOrNull()
                    if (compileError != null) {
                        vm.show(compileError.message?.takeIf { it.startsWith("不支持") } ?: "正则表达式无效")
                        return@TextButton
                    }
                    val current = rules.toMutableList()
                    if (editIndex >= 0) {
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
                    vm.setRegexRules(current)
                    showEditor = false
                }) { Text("保存") }
            },
            dismissButton = { TextButton(onClick = { showEditor = false }) { Text("取消") } },
        )
    }
}
