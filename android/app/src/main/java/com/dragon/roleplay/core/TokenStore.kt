package com.dragon.roleplay.core

import android.content.Context
import androidx.security.crypto.EncryptedSharedPreferences
import androidx.security.crypto.MasterKey

/** 只存 baseUrl 与登录 token；绝不存任何上游 LLM 密钥。 */
class TokenStore(context: Context) {
    val appContext: Context = context.applicationContext
    private val masterKey = MasterKey.Builder(context)
        .setKeyScheme(MasterKey.KeyScheme.AES256_GCM)
        .build()

    private val prefs = EncryptedSharedPreferences.create(
        context,
        PREFS_NAME,
        masterKey,
        EncryptedSharedPreferences.PrefKeyEncryptionScheme.AES256_SIV,
        EncryptedSharedPreferences.PrefValueEncryptionScheme.AES256_GCM,
    )

    var baseUrl: String
        get() = prefs.getString(KEY_BASE_URL, DEFAULT_BASE_URL) ?: DEFAULT_BASE_URL
        set(value) { prefs.edit().putString(KEY_BASE_URL, normalizeBaseUrl(value)).commit() }

    /** 实际保存过的服务器地址；从未保存过为 null（baseUrl 的默认值无法区分是否保存过）。 */
    val savedBaseUrl: String?
        get() = prefs.getString(KEY_BASE_URL, null)?.takeIf { it.isNotBlank() }

    val token: String?
        get() = prefs.getString(KEY_TOKEN, null)?.takeIf { it.isNotBlank() }

    fun save(token: String, baseUrl: String) {
        prefs.edit()
            .putString(KEY_TOKEN, token.trim())
            .putString(KEY_BASE_URL, normalizeBaseUrl(baseUrl))
            .commit()
    }

    fun clearToken() { prefs.edit().remove(KEY_TOKEN).commit() }

    companion object {
        const val PREFS_NAME = "roleplay_secure"
        const val KEY_BASE_URL = "base_url"
        const val KEY_TOKEN = "token"
        const val DEFAULT_BASE_URL = "http://127.0.0.1:18788"

        /** 纯函数：URL 归一化，便于 JVM 单测；统一 scheme/host 大小写，无 scheme 时仅 localhost/127.0.0.1 补 http://。 */
        fun normalizeBaseUrl(raw: String): String {
            val trimmed = raw.trim()
            if (trimmed.isEmpty()) return trimmed
            // 必须在去尾斜杠前识别 scheme，避免 https:// / http:// / 被误当成无 scheme 文本。
            val schemeSep = trimmed.indexOf("://")
            if (schemeSep > 0) {
                val scheme = trimmed.substring(0, schemeSep).lowercase()
                val rest = trimmed.substring(schemeSep + 3).trimEnd('/')
                val authorityEnd = rest.indexOfFirst { it == '/' || it == '?' || it == '#' }
                    .let { if (it < 0) rest.length else it }
                val authority = rest.substring(0, authorityEnd)
                val suffix = rest.substring(authorityEnd)
                return "$scheme://${lowercaseAuthorityHost(authority)}$suffix"
            }
            val value = trimmed.trimEnd('/')
            if (value.isEmpty()) return value
            val authorityEnd = value.indexOfFirst { it == '/' || it == '?' || it == '#' }
                .let { if (it < 0) value.length else it }
            val authority = value.substring(0, authorityEnd)
            val suffix = value.substring(authorityEnd)
            val host = hostFromAuthority(authority)
            val canonicalAuthority = if (host == "::1" && authority == "::1") "[::1]"
                else lowercaseAuthorityHost(authority)
            return if (host != null && isPlaintextLoopbackHost(host)) {
                "http://$canonicalAuthority$suffix"
            } else {
                "https://$canonicalAuthority$suffix"
            }
        }

        /** 远程明文 HTTP 判定；仅 localhost/127.0.0.1 的 http 允许，解析失败/无 host/非 http(s) 按不安全处理。 */
        fun isInsecureRemoteHttp(raw: String): Boolean {
            val normalized = normalizeBaseUrl(raw)
            return try {
                val uri = java.net.URI(normalized)
                val scheme = uri.scheme?.lowercase()
                val host = uri.host
                when {
                    scheme != "http" && scheme != "https" -> true
                    host == null -> true
                    scheme == "http" -> !isPlaintextLoopbackHost(host)
                    else -> false
                }
            } catch (_: Exception) {
                true
            }
        }

        /** 是否为本机回环地址（内嵌服务或用户本机服务）；用于冷启动自动登录内嵌服务的判定。 */
        fun isLoopbackBaseUrl(raw: String): Boolean {
            val host = runCatching { java.net.URI(normalizeBaseUrl(raw)).host }.getOrNull()
            return isLoopbackHost(host)
        }

        private fun hostFromAuthority(authority: String): String? {
            val lower = authority.trim().lowercase()
            if (lower.isEmpty()) return null
            if (lower.startsWith("[")) {
                return lower.substringAfter('[').substringBefore(']', "").takeIf { it.isNotEmpty() }
            }
            if (lower == "::1") return "::1"
            if (lower.contains("::")) return null
            return lower.substringBefore(':').takeIf { it.isNotEmpty() }
        }

        private fun lowercaseAuthorityHost(authority: String): String {
            if (authority.isEmpty()) return authority
            val userInfoEnd = authority.lastIndexOf('@')
            val prefix = if (userInfoEnd >= 0) authority.substring(0, userInfoEnd + 1) else ""
            val hostPort = if (userInfoEnd >= 0) authority.substring(userInfoEnd + 1) else authority
            if (hostPort.startsWith("[")) {
                val close = hostPort.indexOf(']')
                if (close >= 0) {
                    return prefix + hostPort.substring(0, close + 1).lowercase() + hostPort.substring(close + 1)
                }
                return prefix + hostPort.lowercase()
            }
            val colon = hostPort.indexOf(':')
            return if (colon >= 0) {
                prefix + hostPort.substring(0, colon).lowercase() + hostPort.substring(colon)
            } else {
                prefix + hostPort.lowercase()
            }
        }

        private fun isLoopbackHost(host: String?): Boolean {
            val h = host?.trim()?.lowercase()?.removePrefix("[")?.removeSuffix("]") ?: return false
            return h == "localhost" || h == "127.0.0.1" || h == "::1"
        }

        private fun isPlaintextLoopbackHost(host: String?): Boolean {
            val h = host?.trim()?.lowercase()?.removePrefix("[")?.removeSuffix("]") ?: return false
            return h == "localhost" || h == "127.0.0.1"
        }
    }
}
