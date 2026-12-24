package com.dragon.roleplay.ui

import androidx.biometric.BiometricPrompt
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Button
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.fragment.app.FragmentActivity

@Composable
fun LockScreen(vm: AppViewModel) {
    val context = LocalContext.current
    var error by remember { mutableStateOf<String?>(null) }

    fun launch() {
        val activity = context as? FragmentActivity
        if (activity == null) {
            error = "当前页面不能验证指纹，请稍后再试"
            return
        }
        error = null
        promptBiometric(
            activity, "解锁面具 · 对话", "验证指纹后进入",
            onSuccess = { vm.unlock() },
            onFailed = { message ->
                // 用户主动取消也回到“点击验证”状态，不退出应用
                if (message.isNotBlank()) error = message
            },
        )
    }

    LaunchedEffect(Unit) { launch() }

    Column(
        Modifier.fillMaxSize().background(Wx.Bg).padding(24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Box(
            Modifier.size(72.dp).clip(CircleShape).background(Wx.Green),
            contentAlignment = Alignment.Center,
        ) {
            Text("锁", color = Color.White, fontSize = 26.sp, fontWeight = FontWeight.SemiBold)
        }
        Spacer(Modifier.height(16.dp))
        Text("应用已锁定", fontSize = 18.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text)
        Spacer(Modifier.height(6.dp))
        Text(error ?: "请验证指纹解锁（这次打开只需验证一次）",
            fontSize = 12.sp, color = Wx.Sub)
        Spacer(Modifier.height(16.dp))
        Button(onClick = { launch() }) { Text("验证指纹") }
    }
}
