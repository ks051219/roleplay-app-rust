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
import kotlinx.coroutines.launch

private val AboutFields = listOf(
    "name" to "称呼（她怎么叫你）", "age" to "年龄", "job" to "职业", "city" to "城市",
    "likes" to "喜欢的东西", "dislikes" to "不喜欢的东西", "notes" to "其他想让她知道的",
)

@Composable
fun AboutMeScreen(vm: AppViewModel, nav: NavHostController) {
    val fields = remember { mutableStateMapOf<String, String>() }
    var loaded by remember { mutableStateOf(false) }
    var saving by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(Unit) {
        when (val r = vm.api.aboutMe()) {
            is ApiResult.Success -> fields.putAll(Models.aboutMe(r.body).fields)
            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
        }
        loaded = true
    }
    PageScaffold("关于我", vm, nav, right = {
        TextButton(enabled = loaded && !saving, onClick = {
            saving = true
            scope.launch {
                val payload = AboutFields.associate { (k, _) -> k to fields[k].orEmpty().trim() }
                when (val r = vm.api.setAboutMe(payload)) {
                    is ApiResult.Success -> vm.show("关于我已保存")
                    is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                }
                saving = false
            }
        }) { Text("保存", color = Wx.Green, fontSize = 13.sp) }
    }) { modifier ->
        Column(modifier.fillMaxSize().background(Wx.Bg).verticalScroll(rememberScrollState())
            .padding(horizontal = 14.dp)) {
            Text("所有角色共用，会作为背景资料自然带给 AI；没有填写的部分不会被角色编造。",
                fontSize = 11.sp, color = Wx.Sub, lineHeight = 17.sp,
                modifier = Modifier.padding(top = 10.dp, bottom = 2.dp))
            AboutSection("基本资料")
            Column(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(16.dp))
                .padding(horizontal = 12.dp, vertical = 4.dp)) {
                // 2×2 四小格：称呼/年龄、职业/城市，每格等宽约 148dp，两列间距 8dp。
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    WxField("称呼", fields["name"].orEmpty(), { fields["name"] = it.take(40) },
                        placeholder = "阿龙", fitLabel = false, modifier = Modifier.weight(1f))
                    WxField("年龄", fields["age"].orEmpty(), { fields["age"] = it.take(20) },
                        placeholder = "可选", fitLabel = false, modifier = Modifier.weight(1f))
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    WxField("职业", fields["job"].orEmpty(), { fields["job"] = it.take(80) },
                        placeholder = "可选", fitLabel = false, modifier = Modifier.weight(1f))
                    WxField("城市", fields["city"].orEmpty(), { fields["city"] = it.take(80) },
                        placeholder = "可选", fitLabel = false, modifier = Modifier.weight(1f))
                }
            }
            AboutSection("偏好")
            Column(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(16.dp))
                .padding(horizontal = 12.dp, vertical = 4.dp)) {
                WxField("喜欢的东西", fields["likes"].orEmpty(), { fields["likes"] = it.take(300) },
                    placeholder = "旧书店、雨天、夜宵", singleLine = false, minLines = 2)
                WxField("不喜欢的东西", fields["dislikes"].orEmpty(), { fields["dislikes"] = it.take(300) },
                    placeholder = "被催促、太吵的地方", singleLine = false, minLines = 2)
            }
            AboutSection("备注")
            Column(Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(16.dp))
                .padding(horizontal = 12.dp, vertical = 4.dp)) {
                WxField("其他想让她知道的", fields["notes"].orEmpty(), { fields["notes"] = it.take(1000) },
                    placeholder = "比如：最近在忙什么，希望她记住的小习惯。", singleLine = false, minLines = 4)
            }
            Text("这些资料只作背景，不会自动替你做决定。", fontSize = 10.5.sp, color = Wx.Sub,
                modifier = Modifier.padding(top = 10.dp, bottom = 22.dp))
        }
    }

}

@Composable
private fun AboutSection(title: String) {
    Text(title, fontSize = 12.sp, color = Wx.Sub, fontWeight = FontWeight.SemiBold,
        modifier = Modifier.padding(top = 14.dp, bottom = 6.dp, start = 2.dp))
}
