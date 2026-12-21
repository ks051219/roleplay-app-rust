package com.dragon.roleplay

import com.dragon.roleplay.core.TokenStore
import org.junit.Assert.assertEquals
import org.junit.Test

class ApiUrlTest {
    @Test fun normalizesBaseUrl() {
        assertEquals("http://192.168.2.204:18787", TokenStore.normalizeBaseUrl("192.168.2.204:18787"))
        assertEquals("http://192.168.2.204:18787", TokenStore.normalizeBaseUrl(" http://192.168.2.204:18787/ "))
        assertEquals("https://example.com", TokenStore.normalizeBaseUrl("https://example.com/"))
    }
}
