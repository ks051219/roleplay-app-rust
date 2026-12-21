package com.dragon.roleplay.ui

import com.dragon.roleplay.data.MemoryExtractAlert

/**
 * 记忆整理连续失败时的提示文案（纯 Kotlin，不依赖 Android/Compose）。
 * 规则：
 * - 同一条记录（失败次数 + 作业编号）只提示一次，由调用方按 dedupKey 去重。
 * - 有已退回的对话时告诉用户会自动重试；没有退回时（不可重试的错误）如实说明不会自动重试。
 * - 错误码附在末尾，便于排查；不展示角色名等需要额外查询的信息。
 */
internal object ExtractAlertPolicy {

    fun dedupKey(alert: MemoryExtractAlert): String = "${alert.failCount}|${alert.lastJobId}"

    fun message(alert: MemoryExtractAlert): String? {
        if (alert.failCount <= 0) return null
        val head = "记忆整理连续失败 ${alert.failCount} 次"
        val body = if (alert.releasedTurns > 0) {
            "，${alert.releasedTurns} 轮对话还没整理成记忆，下次对话结束会自动重试"
        } else {
            "，这部分对话不会自动重试"
        }
        val code = alert.lastError.trim().takeIf { it.isNotEmpty() }?.let { "（$it）" }.orEmpty()
        return head + body + "。" + code
    }
}
