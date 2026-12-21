import com.dragon.roleplay.data.RegexResultCache
import com.dragon.roleplay.data.RegexRule
import com.dragon.roleplay.data.RegexRuleCache
import com.dragon.roleplay.data.applyRegexRules
import com.dragon.roleplay.data.compileRegexRule
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertSame
import org.junit.Test
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

class RegexRuleTest {
    @Test fun plainGlobalReplacementAndGroups() {
        val rules = listOf(RegexRule("1", "", "\\*\\*(.+?)\\*\\*", "<\$1>"))
        assertEquals("前<一>中<二>后", applyRegexRules("前**一**中**二**后", "assistant", rules))
    }

    @Test fun slashFlagsAndMultiline() {
        val r = RegexRule("2", "", "/ha/i", "换", "assistant", true)
        assertEquals("换\n换", applyRegexRules("Ha\nHA", "assistant", listOf(r)))
        val s = RegexRule("3", "", "/甲.*乙/s", "合并", "assistant", true)
        assertEquals("前合并后", applyRegexRules("前甲\n乙后", "assistant", listOf(s)))
    }

    @Test fun scopeDisabledAndOrder() {
        val rules = listOf(
            RegexRule("4", "", "猫", "狗", "assistant", true),
            RegexRule("5", "", "狗", "鸟", "assistant", false),
            RegexRule("6", "", "你", "我", "assistant", true),
        )
        assertEquals("狗", applyRegexRules("猫", "assistant", rules))
        assertEquals("你", applyRegexRules("你", "user", rules))
        assertEquals("我", applyRegexRules("你", "assistant", rules.drop(1)))
    }

    @Test fun invalidRegexIsSafelyIgnored() {
        val bad = RegexRule("7", "", "[", "x")
        assertEquals("原文", applyRegexRules("原文", "assistant", listOf(bad)))
        val error = runCatching { compileRegexRule("/x/z") }.exceptionOrNull()
        assertNotNull(error)
    }

    @Test fun compiledRegexIsReusedForRepeatedPattern() {
        RegexRuleCache.clear()
        try {
            // 同一 pattern 直接编译两次必须返回同一个 Regex 实例。
            val first = RegexRuleCache.compile("/ha/i")
            assertSame(first, RegexRuleCache.compile("/ha/i"))

            // 通过 applyRegexRules 套用同一 pattern 时仍复用该实例，替换语义不变。
            val rule = RegexRule("c1", "", "/ha/i", "换", "assistant", true)
            repeat(3) { assertEquals("换\n换", applyRegexRules("Ha\nHA", "assistant", listOf(rule))) }
            assertSame(first, RegexRuleCache.compile("/ha/i"))
            assertEquals(1, RegexRuleCache.size())
        } finally {
            RegexRuleCache.clear()
        }
    }

    @Test fun regexCacheCapacityIsBoundedAndEvictedPatternRecompiles() {
        RegexRuleCache.clear()
        try {
            // 填满容量：p0 最旧、p63 最新。
            val p0 = RegexRuleCache.compile("p0")
            val p1 = RegexRuleCache.compile("p1")
            for (i in 2 until RegexRuleCache.CAPACITY) RegexRuleCache.compile("p$i")
            assertEquals(RegexRuleCache.CAPACITY, RegexRuleCache.size())

            // 访问 p0：命中同一实例并刷新为最近使用，p1 成为最久未使用。
            assertSame(p0, RegexRuleCache.compile("p0"))

            // 再插入一个：p1 被淘汰，容量保持上限。
            val extra = RegexRuleCache.compile("extra")
            assertEquals(RegexRuleCache.CAPACITY, RegexRuleCache.size())
            assertNotNull(extra)

            // 被淘汰的 p1 重新编译得到新实例（未复用旧实例），pattern 与替换行为不变。
            val recompiled = RegexRuleCache.compile("p1")
            assertNotSame(p1, recompiled)
            assertEquals("p1", recompiled.pattern)
            assertEquals("X", recompiled.replace("p1", "X"))
            assertEquals(RegexRuleCache.CAPACITY, RegexRuleCache.size())

            // p0 未被淘汰（访问后仍命中同一实例）；重新编入的 p1 可再次复用，替换语义不变。
            assertSame(p0, RegexRuleCache.compile("p0"))
            assertSame(recompiled, RegexRuleCache.compile("p1"))
            val rule = RegexRule("again", "", "p1", "X")
            assertEquals("a X b", applyRegexRules("a p1 b", "assistant", listOf(rule)))
        } finally {
            RegexRuleCache.clear()
        }
    }

    @Test fun invalidPatternIsNotCached() {
        RegexRuleCache.clear()
        try {
            val bad = RegexRule("c2", "", "[", "x")
            repeat(2) { assertEquals("原文", applyRegexRules("原文", "assistant", listOf(bad))) }
            // 直接编译非法 pattern 同样抛错且不写入缓存。
            val error = runCatching { RegexRuleCache.compile("[") }.exceptionOrNull()
            assertNotNull(error)
            assertEquals(0, RegexRuleCache.size())
            // 再次编译仍抛错（非法 pattern 没有被缓存成可用结果）。
            assertNotNull(runCatching { RegexRuleCache.compile("[") }.exceptionOrNull())
        } finally {
            RegexRuleCache.clear()
        }
    }

    @Test fun regexCacheIsThreadSafe() {
        RegexRuleCache.clear()
        val pool = Executors.newFixedThreadPool(8)
        try {
            val ready = CountDownLatch(1)
            val rules = listOf(
                RegexRule("a", "", "/ab+c/i", "X"),
                RegexRule("b", "", "秒", "分"),
            )
            val futures = (0 until 8).map {
                pool.submit(Runnable {
                    ready.await()
                    repeat(200) { assertEquals("X\n分", applyRegexRules("ABBC\n秒", "assistant", rules)) }
                })
            }
            ready.countDown()
            futures.forEach { it.get(10, TimeUnit.SECONDS) }
            assertEquals(2, RegexRuleCache.size())
        } finally {
            pool.shutdownNow()
            RegexRuleCache.clear()
        }
    }

    @Test fun resultCacheReusesResultAndInvalidatesWhenRulesChange() {
        RegexRuleCache.clear()
        try {
            val rules = listOf(RegexRule("r1", "", "猫", "狗", "assistant", true))
            assertEquals("狗", applyRegexRules("猫", "assistant", rules))
            assertEquals(1, RegexResultCache.size())
            // 同文本、同角色、同规则：直接复用缓存结果。
            assertEquals("狗", applyRegexRules("猫", "assistant", rules))
            assertEquals(1, RegexResultCache.size())
            // 角色不同：结果不同，缓存 key 区分角色。
            assertEquals("猫", applyRegexRules("猫", "user", rules))
            assertEquals(2, RegexResultCache.size())

            // 规则替换内容变化：指纹变化，不复用旧结果。
            val changed = listOf(RegexRule("r1", "", "猫", "鸟", "assistant", true))
            assertEquals("鸟", applyRegexRules("猫", "assistant", changed))

            // 规则顺序不同：结果随顺序变化，指纹包含顺序。
            val first = listOf(
                RegexRule("a", "", "甲", "乙", "assistant", true),
                RegexRule("b", "", "乙", "丙", "assistant", true),
            )
            val reversed = first.reversed()
            assertEquals("丙", applyRegexRules("甲", "assistant", first))
            assertEquals("乙", applyRegexRules("甲", "assistant", reversed))
        } finally {
            RegexRuleCache.clear()
        }
    }

    @Test fun resultCacheCapacityIsBounded() {
        RegexRuleCache.clear()
        try {
            val rules = listOf(RegexRule("cap", "", "猫", "狗", "assistant", true))
            for (i in 0 until RegexResultCache.CAPACITY + 10) {
                assertEquals("狗$i", applyRegexRules("猫$i", "assistant", rules))
            }
            assertEquals(RegexResultCache.CAPACITY, RegexResultCache.size())
            // 再次访问最早的文本仍返回正确结果，容量保持上限。
            assertEquals("狗0", applyRegexRules("猫0", "assistant", rules))
            assertEquals(RegexResultCache.CAPACITY, RegexResultCache.size())
        } finally {
            RegexRuleCache.clear()
        }
    }

    @Test fun emptyRulesAndLongTextBypassResultCache() {
        RegexRuleCache.clear()
        try {
            val rules = listOf(RegexRule("long", "", "猫", "狗", "assistant", true))
            assertEquals("无", applyRegexRules("无", "assistant", emptyList()))
            assertEquals(0, RegexResultCache.size())

            val longText = "猫".repeat(RegexResultCache.MAX_TEXT_LENGTH + 1)
            val expected = "狗".repeat(RegexResultCache.MAX_TEXT_LENGTH + 1)
            assertEquals(expected, applyRegexRules(longText, "assistant", rules))
            assertEquals(0, RegexResultCache.size())
        } finally {
            RegexRuleCache.clear()
        }
    }

    @Test fun resultCacheIsThreadSafeForConcurrentApply() {
        RegexRuleCache.clear()
        val pool = Executors.newFixedThreadPool(4)
        try {
            val rules = listOf(RegexRule("thread", "", "猫", "狗", "assistant", true))
            val ready = CountDownLatch(1)
            val futures = (0 until 4).map {
                pool.submit(Runnable {
                    ready.await()
                    repeat(100) { assertEquals("狗", applyRegexRules("猫", "assistant", rules)) }
                })
            }
            ready.countDown()
            futures.forEach { it.get(10, TimeUnit.SECONDS) }
            assertEquals(1, RegexResultCache.size())
        } finally {
            pool.shutdownNow()
            RegexRuleCache.clear()
        }
    }
}
