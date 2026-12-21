package com.dragon.roleplay.data

/**
 * 舞台导演备注：只存本机，按舞台 chatId 分开。
 * persistent=true 表示持续到结束（不递减）；否则 remaining 是还会生效的轮数，发送成功后减一，减到 0 删除。
 */
data class DirectorNote(
    val id: String,
    val content: String,
    val remaining: Int,
    val persistent: Boolean = false,
)
