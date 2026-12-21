package com.dragon.roleplay.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** B2：富文本解析结果 LRU 缓存基础设施的纯 JVM 测试。 */
class BoundedLruCacheTest {

    @Test
    fun getOrPut_reusesCachedValueInsteadOfRecreating() {
        val cache = BoundedLruCache<String, String>(capacity = 2)
        var created = 0
        assertEquals("v1", cache.getOrPut("k1") { created++; "v1" })
        assertEquals("v1", cache.getOrPut("k1") { created++; "v2" })
        assertEquals(1, created)
        assertEquals(1, cache.size())
    }

    @Test
    fun evictsLeastRecentlyUsedEntry() {
        val cache = BoundedLruCache<String, String>(capacity = 2)
        cache.getOrPut("a") { "A" }
        cache.getOrPut("b") { "B" }
        cache.getOrPut("a") { "unused" } // 访问 a，使 b 成为最久未用
        cache.getOrPut("c") { "C" }
        assertEquals(2, cache.size())

        var recomputed = false
        assertEquals("A", cache.getOrPut("a") { recomputed = true; "A2" })
        assertEquals("C", cache.getOrPut("c") { recomputed = true; "C2" })
        assertFalse(recomputed)

        assertEquals("B2", cache.getOrPut("b") { recomputed = true; "B2" })
        assertTrue(recomputed)
    }

    @Test
    fun clear_removesAllEntries() {
        val cache = BoundedLruCache<String, String>(capacity = 2)
        cache.getOrPut("a") { "A" }
        cache.clear()
        assertEquals(0, cache.size())
        assertEquals("A2", cache.getOrPut("a") { "A2" })
    }
}
