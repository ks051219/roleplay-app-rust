package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

import androidx.compose.foundation.clickable
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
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
import com.dragon.roleplay.data.UserPersona
import kotlinx.coroutines.launch

/** 用户身份（Persona）管理页：全局列表存服务端；每个角色在聊天页单独选择当前身份。 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun UserPersonaScreen(vm: AppViewModel, nav: NavHostController) {
    val items = remember { mutableStateListOf<UserPersona>() }
    var loaded by remember { mutableStateOf(false) }
    var showEditor by remember { mutableStateOf(false) }
    var editIndex by remember { mutableStateOf(-1) }
    var editName by remember { mutableStateOf("") }
    var editDesc by remember { mutableStateOf("") }
    var saving by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()

    suspend fun reload() {
        when (val r = vm.api.userPersonas()) {
            is ApiResult.Success -> {
                items.clear(); items.addAll(Models.userPersonas(r.body)); loaded = true
            }
            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
        }
    }

    LaunchedEffect(Unit) { reload() }

    PageScaffold("我的身份", vm, nav, right = {
        TextButton(onClick = {
            editIndex = -1; editName = ""; editDesc = ""; showEditor = true
        }) { Text("＋ 新建", color = Wx.Green) }
    }) { padding ->
        Column(padding.fillMaxSize().padding(12.dp)) {
            Text("全局身份列表；每个角色在聊天页输入框左侧按钮里单独切换，只影响之后的对话。",
                fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.padding(bottom = 8.dp))
            if (loaded && items.isEmpty()) {
                Text("还没有我的身份，点右上角「＋ 新建」", fontSize = 13.sp, color = Wx.Sub,
                    modifier = Modifier.padding(top = 24.dp))
            } else {
                LazyColumn(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    itemsIndexed(items, key = { _, p -> p.id }) { index, p ->
                        Card(
                            modifier = Modifier.animateItem().fillMaxWidth().clickable {
                                editIndex = index; editName = p.name; editDesc = p.description; showEditor = true
                            },
                        ) {
                            Column(Modifier.padding(12.dp)) {
                                Text(p.name, fontSize = 13.5.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
                                if (p.description.isNotBlank()) {
                                    Text(p.description, fontSize = 12.sp, color = Wx.Sub,
                                        maxLines = 3, modifier = Modifier.padding(top = 2.dp))
                                }
                                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                                    TextButton(onClick = {
                                        scope.launch {
                                            when (val r = vm.api.deleteUserPersona(p.id)) {
                                                is ApiResult.Success -> reload()
                                                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                                            }
                                        }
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
            onDismissRequest = { if (!saving) showEditor = false },
            containerColor = Color.White,
            title = { Text(if (editIndex >= 0) "编辑我的身份" else "新建我的身份") },
            text = {
                Column {
                    WxTextField(
                        value = editName, onValueChange = { editName = it },
                        label = { Text("名字（角色怎么称呼你）", fontSize = 12.sp) },
                        singleLine = true, modifier = Modifier.widthIn(max = dialogInputWidth("名字（角色怎么称呼你）")),
                    )
                    Spacer(Modifier.height(6.dp))
                    WxTextField(
                        value = editDesc, onValueChange = { editDesc = it },
                        label = { Text("身份设定（外貌、身份、与角色的关系等）", fontSize = 12.sp) },
                        minLines = 3, maxLines = 8, modifier = Modifier.fillMaxWidth(),
                    )
                }
            },
            confirmButton = {
                TextButton(enabled = editName.isNotBlank() && !saving, onClick = {
                    saving = true
                    scope.launch {
                        val r = if (editIndex >= 0) {
                            vm.api.updateUserPersona(items[editIndex].id, editName.trim(), editDesc.trim())
                        } else {
                            vm.api.createUserPersona(editName.trim(), editDesc.trim())
                        }
                        when (r) {
                            is ApiResult.Success -> { showEditor = false; reload() }
                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                        }
                        saving = false
                    }
                }) { Text("保存") }
            },
            dismissButton = {
                TextButton(enabled = !saving, onClick = { showEditor = false }) { Text("取消") }
            },
        )
    }
}
