package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.Alignment
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.painterResource
import com.dragon.roleplay.R
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.collectAsState
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.platform.LocalContext
import androidx.navigation.NavHostController
import com.dragon.roleplay.core.ApiClient
import com.dragon.roleplay.core.TokenStore
import com.dragon.roleplay.core.ProactivePolling
import com.dragon.roleplay.data.Models
import kotlinx.coroutines.launch

@Composable
fun LoginScreen(vm: AppViewModel, nav: NavHostController) {
    var baseUrl by remember { mutableStateOf(vm.tokenStore.baseUrl) }
    var username by remember { mutableStateOf("admin") }
    var password by remember { mutableStateOf("") }
    var directToken by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val ctx = LocalContext.current
    val authToken by vm.token.collectAsState()

    // 内嵌服务自动登录或外部登录把 token 写入后，登录页自身也负责离开登录页（AppNav 有同等兜底）。
    LaunchedEffect(authToken) {
        if (!authToken.isNullOrBlank() && nav.currentDestination?.route == Routes.LOGIN) {
            nav.navigate(Routes.CHARACTERS) { popUpTo(Routes.LOGIN) { inclusive = true } }
        }
    }

    fun enter(token: String) {
        if (token.isBlank()) { vm.show("请先填写登录凭据（token）"); return }
        vm.onLogin(token.trim(), baseUrl)
        ProactivePolling.schedule(ctx)
        nav.navigate(Routes.CHARACTERS) { popUpTo(Routes.LOGIN) { inclusive = true } }
    }

    Column(
        modifier = Modifier.fillMaxSize().padding(20.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp, alignment = androidx.compose.ui.Alignment.CenterVertically),
    ) {
        Image(
            painter = painterResource(R.drawable.logo_mask_dialogue),
            contentDescription = "面具 · 对话",
            contentScale = ContentScale.Crop,
            modifier = Modifier.size(88.dp).clip(RoundedCornerShape(20.dp)),
        )
        Text("面具 · 对话", style = MaterialTheme.typography.headlineSmall)
        WxTextField(value = baseUrl, onValueChange = { baseUrl = it },
            label = { Text("服务器地址（提供者给你的网址）") }, modifier = Modifier.fillMaxWidth(), singleLine = true)
        WxTextField(value = username, onValueChange = { username = it },
            label = { Text("用户名") }, modifier = Modifier.fillMaxWidth(), singleLine = true)
        WxTextField(value = password, onValueChange = { password = it },
            label = { Text("密码") }, modifier = Modifier.fillMaxWidth(), singleLine = true,
            visualTransformation = PasswordVisualTransformation())
        Button(
            enabled = !busy,
            modifier = Modifier.fillMaxWidth(),
            onClick = {
                busy = true
                vm.tokenStore.baseUrl = baseUrl
                scope.launch {
                    // 账号密码登录：token 只从服务端返回，本地不生成、不存密码
                    val result = vm.api.login(username, password)
                    busy = false
                    when (result) {
                        is com.dragon.roleplay.core.ApiResult.Success -> {
                            val token = Models.message(result.body, "token")
                            if (token.isBlank()) vm.show("服务器没有返回登录凭据，请检查账号和密码，或稍后再试")
                            else enter(token)
                        }
                        is com.dragon.roleplay.core.ApiResult.Failure ->
                            vm.show("${userErrorText(result.code, result.message)}")
                    }
                }
            },
        ) { Text(if (busy) "登录中…" else "登录") }

        HorizontalDivider()
        Text("或使用已有的登录凭据（token）", style = MaterialTheme.typography.labelMedium)
        WxTextField(value = directToken, onValueChange = { directToken = it },
            label = { Text("登录凭据") }, modifier = Modifier.fillMaxWidth(), singleLine = true)
        Button(modifier = Modifier.fillMaxWidth(), onClick = { enter(directToken) }) {
            Text("用登录凭据进入")
        }
        Text("手机上只保存服务器地址和登录凭据，不保存 AI 服务的 API Key。",
            style = MaterialTheme.typography.bodySmall)
    }
}
