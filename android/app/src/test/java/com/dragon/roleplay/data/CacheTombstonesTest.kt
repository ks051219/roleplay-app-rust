package com.dragon.roleplay.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * MessageCache 每角色“缓存已作废”纯逻辑测试（不依赖 SharedPreferences / SQLite / org.json）：
 * 覆盖先作废后读空、删除/写入失败仍作废、insert 成功解除、空 insert 不解除、按角色隔离与跨重启恢复。
 */
class CacheTombstonesTest {

    @Test
    fun invalidatedCharacterReadsEmpty() {
        val tombstones = CacheTombstones()
        // 未作废时正常读取
        assertEquals(listOf("old"), tombstones.readOrEmpty("chr_a") { listOf("old") })

        tombstones.invalidate("chr_a")
        var readCalled = false
        val rows = tombstones.readOrEmpty("chr_a") {
            readCalled = true
            listOf("old")
        }
        assertTrue(tombstones.isInvalidated("chr_a"))
        assertEquals(emptyList<String>(), rows)
        // 作废状态下绝不触碰底层的旧行读取
        assertFalse(readCalled)
    }

    @Test
    fun deleteFailureKeepsTombstone() {
        val tombstones = CacheTombstones()
        val token = tombstones.invalidate("chr_a")
        // 模拟 SQLite 删除抛异常：调用方进入 catch，不执行失败后的解除。
        var failed = false
        try {
            throw IllegalStateException("delete failed")
        } catch (e: IllegalStateException) {
            failed = true
        }
        assertTrue(failed)
        // 删除失败后作废标记必须保持，读取仍为空
        assertTrue(tombstones.isInvalidated("chr_a"))
        assertEquals(emptyList<String>(), tombstones.readOrEmpty("chr_a") { listOf("old") })

        // 之后重试删除成功，才按原令牌解除作废
        tombstones.onDeleteSucceeded("chr_a", token)
        assertFalse(tombstones.isInvalidated("chr_a"))
    }

    @Test
    fun insertFailureKeepsTombstone() {
        val tombstones = CacheTombstones()
        val invalidateToken = tombstones.invalidate("chr_a")
        val insertToken = tombstones.tokenForInsert("chr_a", hasMessages = true)
        assertEquals(invalidateToken, insertToken)

        // 模拟 insert 事务内 SQLite 异常：MessageCache.insert 捕获后不得调用 onInsertSucceeded，
        // 作废标记保持，读取继续为空。
        val result = runCatching { throw IllegalStateException("insert failed") }
        assertTrue(result.isFailure)
        assertTrue(tombstones.isInvalidated("chr_a"))
        assertEquals(emptyList<String>(), tombstones.readOrEmpty("chr_a") { listOf("old") })

        // 后续重试写入成功，才按原令牌解除作废。
        tombstones.onInsertSucceeded("chr_a", insertToken)
        assertFalse(tombstones.isInvalidated("chr_a"))
        assertEquals(listOf("new"), tombstones.readOrEmpty("chr_a") { listOf("new") })
    }

    @Test
    fun successfulInsertClearsTombstone() {
        val tombstones = CacheTombstones()
        val invalidateToken = tombstones.invalidate("chr_a")
        val insertToken = tombstones.tokenForInsert("chr_a", hasMessages = true)
        assertEquals(invalidateToken, insertToken)
        assertTrue(tombstones.isInvalidated("chr_a"))

        // 非空写入事务成功提交后才解除作废
        tombstones.onInsertSucceeded("chr_a", insertToken)
        assertFalse(tombstones.isInvalidated("chr_a"))
        assertEquals(listOf("new"), tombstones.readOrEmpty("chr_a") { listOf("new") })
    }

    @Test
    fun emptyInsertDoesNotClearTombstone() {
        val tombstones = CacheTombstones()
        tombstones.invalidate("chr_a")
        val insertToken = tombstones.tokenForInsert("chr_a", hasMessages = false)
        assertNull(insertToken)

        // 空列表写入不解除作废，旧行仍不可读
        tombstones.onInsertSucceeded("chr_a", insertToken)
        assertTrue(tombstones.isInvalidated("chr_a"))
        assertEquals(emptyList<String>(), tombstones.readOrEmpty("chr_a") { listOf("old") })
    }

    @Test
    fun tombstonesAreIsolatedPerCharacter() {
        val tombstones = CacheTombstones()
        val tokenA = tombstones.invalidate("chr_a")
        assertTrue(tombstones.isInvalidated("chr_a"))
        assertFalse(tombstones.isInvalidated("chr_b"))
        // b 未作废：正常读取旧缓存
        assertEquals(listOf("b-old"), tombstones.readOrEmpty("chr_b") { listOf("b-old") })

        val tokenB = tombstones.invalidate("chr_b")
        // 解除 a 不影响 b
        tombstones.onDeleteSucceeded("chr_a", tokenA)
        assertFalse(tombstones.isInvalidated("chr_a"))
        assertTrue(tombstones.isInvalidated("chr_b"))
        // 解除 b 后 b 恢复正常，a 仍可正常读取
        tombstones.onDeleteSucceeded("chr_b", tokenB)
        assertFalse(tombstones.isInvalidated("chr_b"))
        assertEquals(listOf("a-old"), tombstones.readOrEmpty("chr_a") { listOf("a-old") })
    }

    @Test
    fun staleTokenDoesNotClearNewerInvalidation() {
        val tombstones = CacheTombstones()
        val oldToken = tombstones.invalidate("chr_a")
        val newToken = tombstones.invalidate("chr_a")
        assertTrue(newToken != oldToken)

        // 旧删除/旧写入迟到完成，不能解除更新的作废标记
        tombstones.onDeleteSucceeded("chr_a", oldToken)
        tombstones.onInsertSucceeded("chr_a", oldToken)
        assertTrue(tombstones.isInvalidated("chr_a"))
        assertEquals(emptyList<String>(), tombstones.readOrEmpty("chr_a") { listOf("old") })

        tombstones.onInsertSucceeded("chr_a", newToken)
        assertFalse(tombstones.isInvalidated("chr_a"))
    }

    @Test
    fun persistedTombstoneSurvivesReload() {
        var saved: Set<String> = emptySet()
        val first = CacheTombstones(persist = { saved = it })
        first.invalidate("chr_a")
        first.invalidate("chr_b")
        assertEquals(setOf("chr_a", "chr_b"), saved)

        // 模拟跨进程重启：用已落盘集合重新构造状态
        val reloaded = CacheTombstones(initial = saved, persist = { saved = it })
        assertTrue(reloaded.isInvalidated("chr_a"))
        assertTrue(reloaded.isInvalidated("chr_b"))
        assertEquals(emptyList<String>(), reloaded.readOrEmpty("chr_a") { listOf("old") })

        // 重启后解除 a，只清除 a 的持久化标记，b 仍保持作废
        reloaded.onInsertSucceeded("chr_a", reloaded.tokenForInsert("chr_a", hasMessages = true))
        assertEquals(setOf("chr_b"), saved)
        assertFalse(reloaded.isInvalidated("chr_a"))
        assertTrue(reloaded.isInvalidated("chr_b"))
    }
}
