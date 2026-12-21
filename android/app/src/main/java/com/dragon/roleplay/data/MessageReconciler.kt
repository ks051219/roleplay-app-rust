package com.dragon.roleplay.data

/**
 * 发送完成后台历史核对用的纯合并策略（不改 MessageCache.merge 的既有行为）。
 * 与 MessageCache.merge 一致：同 id 远端覆盖本地，按 created_at/id 升序取最近 200 条。
 */
internal object MessageReconciler {
    const val MAX_ROWS = 200

    /**
     * 合并后与 local 完全一致时返回 null，调用方无需刷新界面；
     * 未变化的条目沿用 local 原对象引用，减少整表重建。
     */
    fun mergeIfChanged(local: List<Message>, remote: List<Message>): List<Message>? {
        val byId = LinkedHashMap<String, Message>()
        local.forEach { if (it.id.isNotBlank()) byId[it.id] = it }
        remote.forEach { if (it.id.isNotBlank()) byId[it.id] = it }
        val ordered = byId.values
            .sortedWith(compareBy<Message> { it.createdAt }.thenBy { it.id })
            .takeLast(MAX_ROWS)
        val oldById = HashMap<String, Message>()
        local.forEach { if (it.id.isNotBlank()) oldById[it.id] = it }
        val result = ArrayList<Message>(ordered.size)
        for (m in ordered) {
            val old = oldById[m.id]
            result.add(if (old == m) old else m)
        }
        if (result.size == local.size && result.indices.all { result[it] == local[it] }) return null
        return result
    }
}
