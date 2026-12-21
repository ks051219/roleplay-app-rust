package com.dragon.roleplay

import com.dragon.roleplay.data.Message
import com.dragon.roleplay.data.MessageCache
import org.junit.Assert.assertEquals
import org.junit.Test

class CacheMergeTest {
    private fun m(id: String, text: String, t: String) =
        Message(id, null, "chr_a", "user", text, null, null, t)

    @Test fun dedupesAndKeepsServerAsTruth() {
        val local = listOf(m("m1", "本地", "2026-01-01T00:00:00.000Z"))
        val remote = listOf(m("m1", "服务端", "2026-01-01T00:00:00.000Z"),
                            m("m2", "新消息", "2026-01-01T00:00:01.000Z"))
        val merged = MessageCache.merge(local, remote)
        assertEquals(2, merged.size)
        assertEquals(listOf("m1", "m2"), merged.map { it.id })
        assertEquals("服务端", merged[0].content) // 服务端为唯一事实来源
    }

    @Test fun keepsAtMost200() {
        val many = (1..250).map { m("m$it", "x", "2026-01-01T00:00:00.${it.toString().padStart(3, '0')}Z") }
        assertEquals(200, MessageCache.merge(emptyList(), many).size)
        assertEquals("m250", MessageCache.merge(emptyList(), many).last().id)
    }
}
