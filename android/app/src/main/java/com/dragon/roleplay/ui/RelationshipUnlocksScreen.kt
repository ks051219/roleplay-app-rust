package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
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
import com.dragon.roleplay.data.UnlockInfo

@Composable
fun RelationshipUnlocksScreen(vm: AppViewModel, nav: NavHostController, cid: String) {
    var info by remember(cid) { mutableStateOf<UnlockInfo?>(null) }
    var loaded by remember(cid) { mutableStateOf(false) }
    LaunchedEffect(cid) {
        when (val r = vm.api.growthUnlocks(cid)) {
            is ApiResult.Success -> info = Models.unlocks(r.body)
            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
        }
        loaded = true
    }
    PageScaffold("感情阶段解锁", vm, nav) { modifier ->
        Column(modifier.fillMaxSize().background(Wx.Bg).verticalScroll(rememberScrollState())
            .padding(horizontal = 14.dp)) {
            val d = info
            if (d == null) {
                if (loaded) Text("暂时没有解锁信息。", fontSize = 12.sp, color = Wx.Sub,
                    modifier = Modifier.padding(20.dp))
            } else {
                Text("当前阶段：${StageLabels.relation(d.currentStage)}", fontSize = 16.sp, fontWeight = FontWeight.SemiBold,
                    color = Wx.Text, modifier = Modifier.padding(top = 12.dp))
                if (d.nextStage != null) {
                    Text("下一阶段：${d.nextStage?.let { StageLabels.relation(it) } ?: "无"} · 将解锁：${d.nextItems.joinToString("、")}",
                        fontSize = 12.sp, color = Wx.Sub, lineHeight = 18.sp,
                        modifier = Modifier.padding(top = 6.dp))
                }
                d.stages.forEach { stage ->
                    Surface(shape = RoundedCornerShape(10.dp),
                        color = if (stage.current) Wx.GreenSoft else Color.White,
                        modifier = Modifier.fillMaxWidth().padding(top = 8.dp)) {
                        Column(Modifier.padding(12.dp)) {
                            Text("${StageLabels.relation(stage.stage)}${if (stage.current) " · 当前" else if (stage.unlocked) " · 已解锁" else " · 未解锁"}",
                                fontSize = 13.sp, fontWeight = FontWeight.SemiBold,
                                color = if (stage.unlocked) Wx.GreenDark else Wx.Sub)
                            stage.items.forEach { item ->
                                Text("${if (stage.unlocked) "✓" else "·"} $item", fontSize = 12.sp,
                                    color = if (stage.unlocked) Wx.Text else Wx.Sub,
                                    modifier = Modifier.padding(top = 4.dp))
                            }
                        }
                    }
                }
                Text("感情阶段仍按聊天和互动自然推进；这里只是把每个阶段已经开放的内容列出来。",
                    fontSize = 10.5.sp, color = Wx.Sub, lineHeight = 16.sp,
                    modifier = Modifier.padding(top = 12.dp, bottom = 20.dp))
            }
        }
    }
}
