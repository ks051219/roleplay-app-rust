package com.dragon.roleplay.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

private val commonEmojis = listOf(
    "😀", "😂", "🥹", "😊", "😍", "🥰", "😘", "😏",
    "😢", "😭", "😔", "😤", "🤔", "🙄", "😅", "😳",
    "🙈", "🥺", "🤗", "🤭", "😴", "😎", "🎉", "❤️",
)

@Composable
fun EmojiPickerPanel(
    onPick: (String) -> Unit,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 3.dp)
            .clip(RoundedCornerShape(12.dp)).background(Color.White).padding(10.dp)
    ) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text("常用表情", fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.weight(1f))
            Text(
                "收起", fontSize = 11.sp, color = Wx.Green,
                modifier = Modifier.clip(RoundedCornerShape(6.dp)).clickable { onClose() }
                    .padding(horizontal = 6.dp, vertical = 3.dp),
            )
        }
        Spacer(Modifier.height(4.dp))
        commonEmojis.chunked(8).forEach { row ->
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceEvenly) {
                row.forEach { emoji ->
                    Box(
                        Modifier.weight(1f).height(34.dp).clip(RoundedCornerShape(8.dp))
                            .clickable { onPick(emoji) },
                        contentAlignment = Alignment.Center,
                    ) { Text(emoji, fontSize = 21.sp) }
                }
                repeat(8 - row.size) { Spacer(Modifier.weight(1f)) }
            }
        }
    }
}
