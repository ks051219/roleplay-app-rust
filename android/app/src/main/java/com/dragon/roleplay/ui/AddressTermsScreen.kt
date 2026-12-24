package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavHostController
import com.dragon.roleplay.core.ApiResult
import com.dragon.roleplay.data.Models
import kotlinx.coroutines.launch

private val RelationStages = listOf("初识", "熟悉", "亲近", "信任", "依赖")

@Composable
fun AddressTermsScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    val terms = remember(cid) { mutableStateMapOf<String, String>() }
    var currentStage by remember(cid) { mutableStateOf("初识") }
    var currentTerm by remember(cid) { mutableStateOf("") }
    var loaded by remember(cid) { mutableStateOf(false) }
    var saving by remember(cid) { mutableStateOf(false) }
    val scope = rememberCoroutineScope()

    LaunchedEffect(cid) {
        when (val r = vm.api.growthAddresses(cid)) {
            is ApiResult.Success -> {
                val info = Models.addressInfo(r.body)
                terms.clear(); terms.putAll(info.terms)
                currentStage = info.currentStage; currentTerm = info.currentTerm
            }
            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
        }
        loaded = true
    }

    PageScaffold("称呼成长", vm, nav, right = {
        TextButton(enabled = loaded && !saving, onClick = {
            saving = true
            scope.launch {
                val payload = RelationStages.associateWith { terms[it].orEmpty().trim() }
                when (val r = vm.api.setGrowthAddresses(cid, payload)) {
                    is ApiResult.Success -> {
                        val info = Models.addressInfo(r.body)
                        currentStage = info.currentStage; currentTerm = info.currentTerm
                        vm.show("称呼已保存")
                    }
                    is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                }
                saving = false
            }
        }) { Text("保存", color = Wx.Green, fontSize = 13.sp) }
    }) { modifier ->
        Column(modifier.fillMaxSize().background(Wx.Bg).verticalScroll(rememberScrollState())
            .padding(horizontal = 14.dp)) {
            Text("她对你的称呼会随着关系阶段自动变化；某个阶段没填，就用最近一个填过的称呼。",
                fontSize = 11.sp, color = Wx.Sub, lineHeight = 17.sp,
                modifier = Modifier.padding(top = 10.dp, bottom = 4.dp))
            Surface(shape = MaterialTheme.shapes.medium, color = Wx.GreenSoft,
                modifier = Modifier.fillMaxWidth().padding(vertical = 6.dp)) {
                Text("当前阶段：${StageLabels.relation(currentStage)} ｜ 当前称呼：${currentTerm.ifBlank { "未设置" }}",
                    fontSize = 12.sp, color = Wx.GreenDark,
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 8.dp))
            }
            RelationStages.forEach { stage ->
                Row(verticalAlignment = androidx.compose.ui.Alignment.CenterVertically,
                    modifier = Modifier.padding(top = 4.dp)) {
                    Text(StageLabels.relation(stage), fontSize = 13.sp, fontWeight = if (stage == currentStage) FontWeight.Bold else FontWeight.Normal,
                        color = if (stage == currentStage) Wx.GreenDark else Wx.Text)
                    if (stage == currentStage) {
                        Text(" · 当前", fontSize = 10.sp, color = Wx.Green)
                    }
                }
                WxField("这一阶段她怎么称呼你", terms[stage].orEmpty(), { terms[stage] = it.take(30) },
                    placeholder = "留空就用上一个填过的称呼")
            }
            Text("留空并保存会清除该阶段单独设置的称呼。这些称呼会作为参考资料带给 AI，但不会让她每句话都这样叫你。",
                fontSize = 10.5.sp, color = Wx.Sub, lineHeight = 16.sp,
                modifier = Modifier.padding(top = 10.dp, bottom = 20.dp))
        }
    }
}
