package com.dragon.roleplay.data

import org.junit.Assert.assertEquals
import org.junit.Test

/** MessageCache 每角色清空世代纯逻辑测试（不依赖 Android SQLite / org.json）。 */
class CacheClearVersionsTest {

    @Test
    fun startsAtZeroPerCharacter() {
        val versions = CacheClearVersions()
        assertEquals(0L, versions.version("chr_a"))
        assertEquals(0L, versions.version("chr_b"))
    }

    @Test
    fun bumpIsMonotonicAndIsolatedPerCharacter() {
        val versions = CacheClearVersions()
        assertEquals(1L, versions.bump("chr_a"))
        assertEquals(1L, versions.version("chr_a"))
        assertEquals(0L, versions.version("chr_b"))

        assertEquals(2L, versions.bump("chr_a"))
        assertEquals(2L, versions.version("chr_a"))

        assertEquals(1L, versions.bump("chr_b"))
        assertEquals(2L, versions.version("chr_a"))
        assertEquals(1L, versions.version("chr_b"))
    }

    @Test
    fun versionReadDoesNotAdvanceGeneration() {
        val versions = CacheClearVersions()
        versions.version("chr_a")
        versions.version("chr_a")
        assertEquals(0L, versions.version("chr_a"))
    }
}
