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
import com.dragon.roleplay.data.Character
import com.dragon.roleplay.data.Models
import kotlinx.coroutines.launch
import org.json.JSONObject

/** 深度角色页的纯逻辑：供 JVM 单测直接验证锁定与保存映射。 */
internal fun phiLockedForCharacterAge(age: Int?): Boolean = age == null || age < 18

internal fun adultNsfwSwitchChecked(nsfwEnabled: Boolean, locked: Boolean): Boolean = !locked && nsfwEnabled

private val ORIGINAL_MACRO_REGEX = Regex("\\{\\{\\s*original\\s*\\}\\}", RegexOption.IGNORE_CASE)

/** 去掉酒馆 {{original}} 宏标记（大小写/花括号内空白容错），保留其余原文、换行和首尾空白。 */
internal fun stripOriginalMacroForDraft(text: String): String = ORIGINAL_MACRO_REGEX.replace(text, "")

/** 保存映射：去掉 {{original}} 标记，保留用户其余原文（含首尾空白/多行/空串清空），不做 trim。 */
internal fun phiDraftToSave(draft: String): String = stripOriginalMacroForDraft(draft)

internal fun phiCharCount(text: String): Int = text.codePointCount(0, text.length)

internal fun phiOverLimit(text: String, maxChars: Int): Boolean = phiCharCount(text) > maxChars

@Composable
fun AdultCharactersScreen(vm: AppViewModel, nav: NavHostController) {
    val adultUnlocked by vm.adultUnlocked.collectAsState()
    val scope = rememberCoroutineScope()
    val items = remember { mutableStateListOf<Character>() }
    var loading by remember { mutableStateOf(false) }
    var loadError by remember { mutableStateOf("") }

    suspend fun reload() {
        loading = true
        loadError = ""
        when (val r = vm.api.characters(limit = 200)) {
            is ApiResult.Success -> {
                items.clear()
                items.addAll(Models.characters(r.body))
            }
            is ApiResult.Failure -> loadError = "${userErrorText(r.code, r.message)}"
        }
        loading = false
    }

    LaunchedEffect(adultUnlocked) {
        if (adultUnlocked) reload() else { items.clear(); loadError = "" }
    }

    Column(Modifier.fillMaxSize().background(Wx.Bg)) {
        Box(Modifier.fillMaxWidth().height(48.dp).background(Wx.Bg)) {
            TextButton(onClick = { nav.popBackStack() }, modifier = Modifier.align(Alignment.CenterStart)) {
                Text("‹", fontSize = 30.sp, color = Wx.Text)
            }
            Text("按角色管理", fontWeight = FontWeight.SemiBold, fontSize = 16.sp, color = Wx.Text,
                modifier = Modifier.align(Alignment.Center))
        }
        if (!adultUnlocked) {
            Text("深度内容设置未解锁，请先返回设置页解锁后进入。", fontSize = 13.sp, color = Wx.Sub,
                modifier = Modifier.padding(16.dp))
        } else {
            Row(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                Text("管理每个角色的深度内容开关和角色卡补充指令（PHI）", fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.weight(1f))
                TextButton(onClick = { scope.launch { reload() } }, enabled = !loading) {
                    Text("刷新", fontSize = 12.sp, color = Wx.Sub)
                }
            }
            if (loadError.isNotBlank()) {
                Text("加载失败：$loadError", fontSize = 12.sp, color = Wx.Danger, modifier = Modifier.padding(horizontal = 14.dp, vertical = 4.dp))
            }
            if (loading && items.isEmpty()) {
                Box(Modifier.fillMaxWidth().padding(24.dp), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
            } else if (items.isEmpty() && !loading && loadError.isBlank()) {
                Text("还没有角色", fontSize = 12.sp, color = Wx.Sub, modifier = Modifier.padding(16.dp))
            } else {
                Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 12.dp, vertical = 6.dp)) {
                    items.forEach { c ->
                        AdultCharacterCard(
                            vm = vm,
                            c = c,
                            onNsfwSaved = { v ->
                                val idx = items.indexOfFirst { it.id == c.id }
                                if (idx >= 0) items[idx] = items[idx].copy(nsfwEnabled = v)
                                val vmIdx = vm.characters.indexOfFirst { it.id == c.id }
                                if (vmIdx >= 0) vm.characters[vmIdx] = vm.characters[vmIdx].copy(nsfwEnabled = v)
                                vm.growthCache.remove(c.id)
                                vm.invalidateCharacters()
                            },
                        )
                        Spacer(Modifier.height(10.dp))
                    }
                    Spacer(Modifier.height(20.dp))
                }
            }
        }
    }
}

private fun parsePhiResponse(body: String): Triple<String, Boolean, Int>? = try {
    val o = JSONObject(body)
    Triple(
        // 已有角色/旧服务端返回的 PHI 也不在编辑框显示 {{original}}。
        stripOriginalMacroForDraft(o.optString("post_history_instructions", "")),
        o.optBoolean("locked", false),
        o.optInt("max_chars", 20000),
    )
} catch (e: Exception) { null }

@Composable
private fun AdultCharacterCard(vm: AppViewModel, c: Character, onNsfwSaved: (Boolean) -> Unit) {
    val scope = rememberCoroutineScope()
    var lockedOnServer by remember(c.id) { mutableStateOf(false) }
    val locked = c.nsfwLocked || lockedOnServer || phiLockedForCharacterAge(c.age)
    var expanded by remember(c.id) { mutableStateOf(false) }
    var phiLoaded by remember(c.id) { mutableStateOf(false) }
    var phiLoading by remember(c.id) { mutableStateOf(false) }
    var phiSaving by remember(c.id) { mutableStateOf(false) }
    var phiError by remember(c.id) { mutableStateOf("") }
    var reloadTick by remember(c.id) { mutableStateOf(0) }
    var draft by remember(c.id) { mutableStateOf("") }
    var maxChars by remember(c.id) { mutableStateOf(20000) }

    LaunchedEffect(expanded, c.id, reloadTick, locked) {
        if (expanded && !locked && !phiLoaded) {
            phiLoading = true
            phiError = ""
            when (val r = vm.api.postHistory(c.id)) {
                is ApiResult.Success -> {
                    val parsed = parsePhiResponse(r.body)
                    if (parsed == null) {
                        phiError = "返回数据格式错误"
                    } else {
                        draft = parsed.first
                        lockedOnServer = parsed.second
                        maxChars = parsed.third
                        phiLoaded = true
                    }
                }
                is ApiResult.Failure -> phiError = "${userErrorText(r.code, r.message)}"
            }
            phiLoading = false
        }
    }

    Column(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(14.dp)).padding(12.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(c.name, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
                Text(
                    buildString {
                        append(c.age?.let { "$it 岁" } ?: "年龄未填")
                        if (locked) append(" · 未满 18 岁或未填年龄：深度内容开关与角色卡补充指令（PHI）已锁定")
                        else append(if (c.nsfwEnabled) " · 深度内容已允许" else " · 只写普通内容")
                    },
                    fontSize = 10.5.sp, color = Wx.Sub, lineHeight = 15.sp,
                )
            }
            Switch(
                checked = adultNsfwSwitchChecked(c.nsfwEnabled, locked),
                enabled = !locked,
                onCheckedChange = { v ->
                    scope.launch {
                        when (val r = vm.api.patchCharacter(c.id, nsfwEnabled = v)) {
                            is ApiResult.Success -> {
                                onNsfwSaved(v)
                                vm.show("已保存")
                            }
                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                        }
                    }
                },
            )
        }
        HorizontalDivider(color = Color(0xFFF2F2F2), modifier = Modifier.padding(vertical = 8.dp))
        TextButton(onClick = {
            val next = !expanded
            expanded = next
            if (next && !locked && !phiLoaded) {
                phiLoading = true
                phiError = ""
            }
        }, contentPadding = PaddingValues(0.dp)) {
            Text(if (expanded) "收起角色卡补充指令（PHI）" else "查看/编辑角色卡补充指令（PHI）", fontSize = 12.sp, color = Wx.Green)
        }
        if (expanded) {
            if (locked) {
                Text("角色卡补充指令（PHI）已锁定：未满 18 岁或未填写年龄，无法查看、编辑或保存。", fontSize = 11.sp, color = Wx.Sub)
            } else if (!phiLoaded) {
                if (phiError.isNotBlank() || !phiLoading) {
                    if (phiError.isNotBlank()) {
                        Text("读取角色卡补充指令失败：$phiError（未加载成功前不会显示编辑器，也不能保存）", fontSize = 11.sp, color = Wx.Danger, lineHeight = 16.sp)
                        TextButton(onClick = {
                            phiError = ""
                            phiLoading = true
                            reloadTick += 1
                        }) { Text("重试读取", fontSize = 12.sp, color = Wx.Green) }
                    } else {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp)
                            Spacer(Modifier.width(8.dp))
                            Text("正在读取角色卡补充指令…", fontSize = 11.sp, color = Wx.Sub)
                        }
                    }
                } else {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp)
                        Spacer(Modifier.width(8.dp))
                        Text("正在读取角色卡补充指令…", fontSize = 11.sp, color = Wx.Sub)
                    }
                }
            } else {
                val count = phiCharCount(draft)
                val overLimit = phiOverLimit(draft, maxChars)
                OutlinedTextField(
                    value = draft,
                    onValueChange = { draft = it },
                    modifier = Modifier.fillMaxWidth().heightIn(min = 140.dp, max = 320.dp),
                    placeholder = { Text("输入角色卡补充指令（PHI），可多行；留空保存即清空", fontSize = 12.sp) },
                    enabled = !phiSaving,
                )
                Row(Modifier.fillMaxWidth().padding(top = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text("$count 字 / 上限 $maxChars 字", fontSize = 10.5.sp, color = if (overLimit) Wx.Danger else Wx.Sub)
                        if (overLimit) Text("已超过字数上限，无法保存，请删减后再保存", fontSize = 10.5.sp, color = Wx.Danger)
                    }
                    if (phiSaving) {
                        CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp)
                        Spacer(Modifier.width(6.dp))
                        Text("保存中…", fontSize = 11.sp, color = Wx.Sub)
                    } else {
                        TextButton(
                            enabled = !overLimit,
                            onClick = {
                                if (overLimit) return@TextButton
                                scope.launch {
                                    phiSaving = true
                                    when (val r = vm.api.patchPostHistory(c.id, phiDraftToSave(draft))) {
                                        is ApiResult.Success -> {
                                            val parsed = parsePhiResponse(r.body)
                                            if (parsed != null) {
                                                draft = parsed.first
                                                lockedOnServer = parsed.second
                                                maxChars = parsed.third
                                            }
                                            vm.show("角色卡补充指令已保存，下一轮生效")
                                        }
                                        is ApiResult.Failure -> vm.show("保存补充指令失败：${userErrorText(r.code, r.message)}")
                                    }
                                    phiSaving = false
                                }
                            },
                        ) { Text("保存补充指令", fontSize = 12.sp, color = if (overLimit) Wx.Sub else Wx.Green) }
                    }
                }
            }
        }
    }
}
