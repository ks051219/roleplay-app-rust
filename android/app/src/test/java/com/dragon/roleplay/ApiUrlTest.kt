package com.dragon.roleplay

import com.dragon.roleplay.core.TokenStore
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ApiUrlTest {
    @Test fun normalizesBaseUrl() {
        assertEquals("https://192.168.2.204:18787", TokenStore.normalizeBaseUrl("192.168.2.204:18787"))
        assertEquals("http://192.168.2.204:18787", TokenStore.normalizeBaseUrl(" http://192.168.2.204:18787/ "))
        assertEquals("https://example.com", TokenStore.normalizeBaseUrl("https://example.com/"))
        assertEquals("http://localhost:18788", TokenStore.normalizeBaseUrl("localhost:18788"))
        assertEquals("http://127.0.0.1:18788", TokenStore.normalizeBaseUrl("127.0.0.1:18788"))
        assertEquals("https://[::1]:18788", TokenStore.normalizeBaseUrl("[::1]:18788"))
        assertEquals("https://[::1]", TokenStore.normalizeBaseUrl("::1"))
        assertEquals("https://example.com", TokenStore.normalizeBaseUrl(" example.com/ "))
        // scheme 与 authority 主机名大小写统一，路径大小写保留。
        assertEquals("http://localhost:18788", TokenStore.normalizeBaseUrl("HTTP://LOCALHOST:18788/"))
        assertEquals("http://example.com/Path", TokenStore.normalizeBaseUrl("HTTP://EXAMPLE.COM/Path/"))
        assertEquals("https://[::1]:18788", TokenStore.normalizeBaseUrl("HTTPS://[::1]:18788/"))
        assertEquals(
            TokenStore.normalizeBaseUrl("http://127.0.0.1:18788"),
            TokenStore.normalizeBaseUrl("HTTP://127.0.0.1:18788"),
        )
        // scheme-only / 空 host 输入保留 scheme，不重复拼接 scheme。
        assertEquals("https://", TokenStore.normalizeBaseUrl("https://"))
        assertEquals("http://", TokenStore.normalizeBaseUrl("http://"))
        assertEquals("http://", TokenStore.normalizeBaseUrl("http:///"))
        assertEquals("https://", TokenStore.normalizeBaseUrl("HTTPS:///"))
    }

    @Test fun detectsInsecureRemoteHttp() {
        assertFalse(TokenStore.isInsecureRemoteHttp("http://127.0.0.1:18788"))
        assertFalse(TokenStore.isInsecureRemoteHttp("http://localhost:18788"))
        assertTrue(TokenStore.isInsecureRemoteHttp("http://[::1]:18788"))
        assertTrue(TokenStore.isInsecureRemoteHttp("http://192.168.2.204:18787"))
        assertTrue(TokenStore.isInsecureRemoteHttp("HTTP://example.com"))
        assertFalse(TokenStore.isInsecureRemoteHttp("https://example.com"))
        assertFalse(TokenStore.isInsecureRemoteHttp("192.168.2.204:18787"))
        assertFalse(TokenStore.isInsecureRemoteHttp("127.0.0.1:18788"))
        assertFalse(TokenStore.isInsecureRemoteHttp("https://[::1]:18788"))
        // 解析失败、无 host、非 http(s) 一律失败关闭。
        assertTrue(TokenStore.isInsecureRemoteHttp(""))
        assertTrue(TokenStore.isInsecureRemoteHttp("http://exa mple.com"))
        assertTrue(TokenStore.isInsecureRemoteHttp("https://"))
        assertTrue(TokenStore.isInsecureRemoteHttp("http://"))
        assertTrue(TokenStore.isInsecureRemoteHttp("http:///"))
        assertTrue(TokenStore.isInsecureRemoteHttp("ftp://example.com"))
    }

    @Test fun loopbackBaseUrlKeepsIpv6AutoLoginSemantics() {
        assertTrue(TokenStore.isLoopbackBaseUrl("http://127.0.0.1:18788"))
        assertTrue(TokenStore.isLoopbackBaseUrl("http://localhost:18788"))
        assertTrue(TokenStore.isLoopbackBaseUrl("https://[::1]:18788"))
        assertFalse(TokenStore.isLoopbackBaseUrl("https://example.com"))
    }
}
