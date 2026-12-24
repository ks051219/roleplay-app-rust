package com.dragon.roleplay.ui

import android.graphics.Bitmap
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.dragon.roleplay.core.AvatarStore
import kotlinx.coroutines.launch

/**
 * 统一角色头像：本机有头像就显示裁剪后的图，没有就保持原有的色块 + 首字。
 * 头像通过 AvatarStore.version 自动刷新；尺寸、圆角、字号、字重由调用处传入以保持原样式。
 */
@Composable
fun CharacterAvatar(
    id: String?,
    name: String,
    size: Dp,
    cornerRadius: Dp,
    fontSize: TextUnit = TextUnit.Unspecified,
    fontWeight: FontWeight? = null,
    seed: String = id ?: name,
    modifier: Modifier = Modifier,
) {
    val ctx = LocalContext.current
    val version by AvatarStore.version.collectAsState()
    var bitmap by remember(id) {
        mutableStateOf(if (id.isNullOrBlank()) null else AvatarStore.cached(id))
    }
    LaunchedEffect(id, version) {
        bitmap = if (id.isNullOrBlank()) null else AvatarStore.load(ctx, id)
    }
    val image = remember(bitmap) { bitmap?.asImageBitmap() }
    Box(
        modifier.size(size).clip(RoundedCornerShape(cornerRadius)),
        contentAlignment = Alignment.Center,
    ) {
        if (image != null) {
            Image(
                bitmap = image,
                contentDescription = name,
                contentScale = ContentScale.Crop,
                modifier = Modifier.fillMaxSize(),
            )
        } else {
            Box(
                Modifier.fillMaxSize().background(avatarColor(seed)),
                contentAlignment = Alignment.Center,
            ) {
                Text(name.take(1), color = Color.White, fontSize = fontSize, fontWeight = fontWeight)
            }
        }
    }
}

/**
 * 更换头像弹窗：从相册选择（SAF，不申请存储权限）或恢复默认头像。
 * 选图结果用 rememberLauncherForActivityResult 接收；图片只存本机。
 */
@Composable
fun AvatarPickerDialog(
    characterId: String,
    characterName: String,
    onDismiss: () -> Unit,
    onMessage: (String) -> Unit,
) {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val version by AvatarStore.version.collectAsState()
    val hasAvatar = remember(characterId, version) { AvatarStore.hasAvatar(ctx, characterId) }
    var busy by remember(characterId) { mutableStateOf(false) }

    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null && !busy) {
            busy = true
            scope.launch {
                when (AvatarStore.save(ctx, characterId, uri)) {
                    AvatarStore.SaveResult.SUCCESS -> {
                        busy = false
                        onMessage("已更换「$characterName」的头像")
                        onDismiss()
                    }
                    AvatarStore.SaveResult.TOO_LARGE -> {
                        busy = false
                        onMessage("图片太大，请选择 5 MB 以内的图片")
                    }
                    AvatarStore.SaveResult.DECODE_FAILED -> {
                        busy = false
                        onMessage("读取图片失败")
                    }
                    AvatarStore.SaveResult.WRITE_FAILED -> {
                        busy = false
                        onMessage("保存头像失败，请重试")
                    }
                }
            }
        }
    }

    WxAlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        containerColor = Color.White,
        title = { Text("更换头像") },
        text = {
            Column(Modifier.fillMaxWidth()) {
                Text("「$characterName」", fontSize = 13.sp, color = Wx.Sub, modifier = Modifier.padding(bottom = 8.dp))
                AvatarOption(
                    title = "从相册选择",
                    desc = if (busy) "正在处理图片…" else "选一张图，居中裁成正方形并缩放到 512×512",
                    enabled = !busy,
                ) { picker.launch(arrayOf("image/*")) }
                Spacer(Modifier.height(8.dp))
                AvatarOption(
                    title = "恢复默认头像",
                    desc = if (hasAvatar) "删除这张头像，回到原来的色块 + 首字" else "当前没有设置头像",
                    enabled = hasAvatar && !busy,
                ) {
                    if (!busy) {
                        busy = true
                        scope.launch {
                            val removed = AvatarStore.delete(ctx, characterId)
                            busy = false
                            if (removed) {
                                onMessage("已恢复默认头像")
                                onDismiss()
                            } else {
                                onMessage("恢复默认头像失败")
                            }
                        }
                    }
                }
                Spacer(Modifier.height(8.dp))
                Text("只保存在手机上，换手机或删除 App 后会消失。", fontSize = 11.sp, color = Wx.Sub)
            }
        },
        confirmButton = {
            TextButton(enabled = !busy, onClick = onDismiss) { Text("关闭", color = Wx.Sub) }
        },
    )
}

@Composable
private fun AvatarOption(title: String, desc: String, enabled: Boolean = true, onClick: () -> Unit) {
    Surface(
        shape = RoundedCornerShape(10.dp),
        color = Wx.ChipBg,
        modifier = Modifier.fillMaxWidth().clickable(enabled = enabled, onClick = onClick),
    ) {
        Column(Modifier.padding(horizontal = 12.dp, vertical = 10.dp)) {
            Text(title, fontSize = 14.sp, fontWeight = FontWeight.SemiBold,
                color = if (enabled) Wx.Text else Wx.Sub)
            Text(desc, fontSize = 11.sp, color = if (enabled) Wx.Sub else Wx.Sub.copy(alpha = 0.55f),
                modifier = Modifier.padding(top = 2.dp))
        }
    }
}
