package com.dragon.roleplay.core

import android.content.Context
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.ServerSocket
import java.net.URL
import java.security.SecureRandom

/** 在应用进程内启动 Rust 后端，并把配置和数据放到应用私有目录。 */
object LocalServer {
    data class Info(val baseUrl: String, val password: String)

    private const val EMBEDDED_PREFS = "embedded_server"
    private const val KEY_PASSWORD = "password"

    private external fun nativeStart(port: Int, rootDir: String, password: String): Int

    @Volatile
    private var cachedInfo: Info? = null

    /** 本进程内是否已启动内嵌服务（nativeStart 成功后写入缓存）；供后台任务判断服务是否可达。 */
    fun isRunningInProcess(): Boolean = cachedInfo != null

    /** 当前进程内缓存的内嵌服务地址；后台回环轮询用它核对保存地址是否仍是当前端口。 */
    @Synchronized
    fun currentBaseUrl(): String? = cachedInfo?.baseUrl

    /** 启动失败或健康检查超时后清除缓存，允许同一进程内再次调用 ensureStarted 重新启动。 */
    @Synchronized
    fun reset() {
        cachedInfo = null
    }

    /**
     * 仅清理由本次启动尝试写入的缓存：旋转/重建时旧 Activity 失败回调不会误清新 Activity 已建立的缓存。
     * info 为 null（ensureStarted 返回 null）时仅当当前缓存也为 null 才清空。
     */
    @Synchronized
    fun resetIfCurrent(info: Info?) {
        if (cachedInfo == info) cachedInfo = null
    }

    @Synchronized
    fun ensureStarted(context: Context): Info? {
        cachedInfo?.let { return it }
        val app = context.applicationContext
        val root = File(app.filesDir, "embedded").apply { mkdirs() }
        val dataDir = File(root, "data").apply { mkdirs() }
        val configDir = File(root, "config").apply { mkdirs() }
        val configNames = listOf(
            "providers.json", "retrieval_stopwords.json", "extract_stopwords.json",
            "persona_synonyms.json", "prompt_modes.json",
        )
        for (name in configNames) {
            val out = File(configDir, name)
            if (!out.exists()) {
                try {
                    app.assets.open("config/$name").use { input ->
                        out.outputStream().use { output -> input.copyTo(output) }
                    }
                } catch (_: Exception) {
                }
            }
        }
        val keys = File(dataDir, "provider_keys.json")
        if (!keys.exists()) keys.writeText("{}")
        val prefs = app.getSharedPreferences(EMBEDDED_PREFS, Context.MODE_PRIVATE)
        var password = prefs.getString(KEY_PASSWORD, null)
        if (password.isNullOrBlank()) {
            password = randomHex(16)
            prefs.edit().putString(KEY_PASSWORD, password).commit()
        }
        // 只有真正启动内嵌服务时才加载原生库，外部服务器配置不会触碰内嵌原生入口。
        System.loadLibrary("roleplay_server")
        val port = ServerSocket(0).use { it.localPort }
        val result = nativeStart(port, root.absolutePath, password)
        if (result != 0) return null
        val info = Info("http://127.0.0.1:$port", password)
        cachedInfo = info
        return info
    }

    fun waitHealthy(baseUrl: String, timeoutMs: Long = 15000): Boolean {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            try {
                val conn = URL("$baseUrl/health").openConnection() as HttpURLConnection
                conn.connectTimeout = 500
                conn.readTimeout = 1000
                if (conn.responseCode == 200) return true
                conn.disconnect()
            } catch (_: Exception) {
            }
            try { Thread.sleep(150) } catch (_: InterruptedException) { return false }
        }
        return false
    }

    /**
     * 内嵌服务修改密码成功后，同步本机保存的启动密码与缓存。
     * 仅当当前连接地址就是本进程已启动的内嵌服务时生效；连接外部服务器时不触碰内嵌配置。
     */
    @Synchronized
    fun syncPassword(context: Context, baseUrl: String, newPassword: String): Boolean {
        if (newPassword.isBlank()) return false
        val info = cachedInfo ?: return false
        if (TokenStore.normalizeBaseUrl(baseUrl) != TokenStore.normalizeBaseUrl(info.baseUrl)) return false
        val prefs = context.applicationContext.getSharedPreferences(EMBEDDED_PREFS, Context.MODE_PRIVATE)
        if (!prefs.edit().putString(KEY_PASSWORD, newPassword).commit()) return false
        cachedInfo = info.copy(password = newPassword)
        return true
    }

    fun login(baseUrl: String, password: String): String? {
        try {
            val conn = URL("$baseUrl/api/auth/login").openConnection() as HttpURLConnection
            conn.requestMethod = "POST"
            conn.connectTimeout = 3000
            conn.readTimeout = 5000
            conn.doOutput = true
            conn.setRequestProperty("Content-Type", "application/json")
            conn.outputStream.use { it.write(JSONObject(mapOf("username" to "admin", "password" to password)).toString().toByteArray(Charsets.UTF_8)) }
            if (conn.responseCode !in 200..299) return null
            val body = conn.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() }
            return JSONObject(body).optString("token").takeIf { it.isNotBlank() }
        } catch (_: Exception) {
            return null
        }
    }

    private fun randomHex(bytes: Int): String {
        val buf = ByteArray(bytes)
        SecureRandom().nextBytes(buf)
        return buf.joinToString("") { "%02x".format(it) }
    }
}
