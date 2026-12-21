package com.dragon.roleplay.data

import java.net.URLEncoder

/**
 * GET /api/characters/:cid/state-snapshot 的请求路径构造（纯 Kotlin + URLEncoder，便于 JVM 单测）。
 * session_id（舞台）与 chat_id（普通聊天正在查看的会话）各自非空白才进 query，且都做 URL 编码。
 */
internal object StateSnapshotPath {
    fun build(characterId: String, sessionId: String? = null, chatId: String? = null): String {
        val query = ArrayList<String>(2)
        if (!sessionId.isNullOrBlank()) query.add("session_id=${encode(sessionId)}")
        if (!chatId.isNullOrBlank()) query.add("chat_id=${encode(chatId)}")
        val suffix = if (query.isEmpty()) "" else "?${query.joinToString("&")}"
        return "/api/characters/$characterId/state-snapshot$suffix"
    }

    private fun encode(value: String): String = URLEncoder.encode(value, "UTF-8")
}

/** 状态快照请求参数：stage 用 sessionId；普通聊天用当前查看的 chatId（null 表示未知/无，省略后后端回退 active）。 */
internal data class StateSnapshotParams(
    val sessionId: String?,
    val chatId: String?,
)

/**
 * 状态快照目标与响应归属判定纯逻辑（不依赖 org.json，便于 JVM 单测）。
 */
internal object StateSnapshotRules {
    /**
     * 决定本次状态快照请求带什么参数：
     * - 舞台（sessionId 非 null）：固定传 sessionId，不传 chatId（不改舞台 session 逻辑）；
     * - 普通聊天：传当前查看的 chatId；null/空白时省略，让后端回退 active_chat_id。
     */
    fun params(sessionId: String?, currentChatId: String?): StateSnapshotParams =
        if (sessionId != null) {
            StateSnapshotParams(sessionId = sessionId, chatId = null)
        } else {
            StateSnapshotParams(
                sessionId = null,
                chatId = currentChatId?.trim()?.takeIf { it.isNotEmpty() },
            )
        }

    /**
     * 普通聊天的状态快照响应是否属于当前查看目标：
     * - 发请求时的目标必须仍是当前目标（防止切换窗口后旧响应回写）；
     * - 发请求时目标未知（null，省略 chat_id 回退 active）：接受后端解析出的 active 结果；
     * - 已知目标：响应带 chat_id 字段时必须与目标一致；字段缺失按请求目标兼容接受。
     */
    fun acceptsNormal(
        requestedTarget: String?,
        currentTarget: String?,
        hasChatIdField: Boolean,
        serverChatId: String?,
    ): Boolean {
        if (requestedTarget != currentTarget) return false
        if (requestedTarget == null) return true
        if (!hasChatIdField) return true
        return serverChatId == requestedTarget
    }

    /**
     * SSE done 带回的状态快照是否可以直接覆盖当前快照（写入前先校验归属）：
     * - 舞台（sessionId 非 null）：保持按固定 sessionId 接受，不走普通聊天的 chat 归属规则；
     * - 普通聊天：当前处于旧消息只读窗口（oldWindow=true）一律拒收，避免 active 快照覆盖旧会话；
     *   当前查看目标已知时，响应 chat_id 必须与目标一致（缺字段按兼容规则接受）；
     *   当前查看目标未知时沿用 acceptsNormal 的兼容规则（省略 chat_id 回退 active，接受解析结果）。
     * 注意：oldWindow 拒收只用于 SSE 主动覆盖，loadStateSnapshot 在旧窗口定位成功后仍需按该窗口目标拉取快照。
     */
    fun acceptsServerState(
        oldWindow: Boolean,
        sessionId: String?,
        currentTarget: String?,
        hasChatIdField: Boolean,
        serverChatId: String?,
    ): Boolean {
        if (sessionId != null) return true
        if (oldWindow) return false
        val target = currentTarget?.trim()?.takeIf { it.isNotEmpty() }
        return acceptsNormal(
            requestedTarget = target,
            currentTarget = target,
            hasChatIdField = hasChatIdField,
            serverChatId = serverChatId,
        )
    }

    /** 成功响应对应的 chat 归属：响应带 chat_id 字段用服务端值，否则沿用请求目标（兼容无字段响应）。 */
    fun ownerOf(hasChatIdField: Boolean, serverChatId: String?, requestedTarget: String?): String? =
        if (hasChatIdField) serverChatId else requestedTarget

    /**
     * 普通聊天查看目标变化后，已有快照归属 owner 是否仍属于新目标：
     * 属于才保留；否则立即清空旧快照，避免继续显示 active 或旧窗口状态。
     */
    fun keepsSnapshot(owner: String?, newTarget: String?): Boolean = owner == newTarget
}
