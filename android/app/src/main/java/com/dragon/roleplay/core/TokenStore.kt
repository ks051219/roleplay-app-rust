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

        /** 纯函数：URL 归一化，便于 JVM 单测。 */
        fun normalizeBaseUrl(raw: String): String {
            var value = raw.trim().trimEnd('/')
            if (value.isNotEmpty() && !value.startsWith("http://") && !value.startsWith("https://")) {
                value = "http://$value"
            }
            return value
        }

        /** 是否为本机回环地址（内嵌服务或用户本机服务）；用于冷启动自动登录内嵌服务的判定。 */
        fun isLoopbackBaseUrl(raw: String): Boolean {
            val host = runCatching { java.net.URI(normalizeBaseUrl(raw)).host?.lowercase() }.getOrNull()
                ?: return false
            return host == "127.0.0.1" || host == "localhost" || host == "::1" || host == "[::1]"
        }
    }
}
