package com.dragon.roleplay.core

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.Call
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import org.json.JSONObject
import java.util.concurrent.TimeUnit

sealed class ApiResult {
    data class Success(val status: Int, val body: String) : ApiResult()
    data class Failure(val status: Int, val code: String, val message: String) : ApiResult()
}

class ApiClient(private val tokenStore: TokenStore) {
    /** 401 时由 Activity 注入回登录页的动作。 */
    var onUnauthorized: (() -> Unit)? = null

    private val jsonType = "application/json; charset=utf-8".toMediaType()

    // 普通 GET 允许在「复用了已关闭的 keep-alive 连接」时重连；不涉及 SSE 计费重发
    private val normalClient = OkHttpClient.Builder()
        .connectTimeout(15, TimeUnit.SECONDS)
        .readTimeout(30, TimeUnit.SECONDS)
        .retryOnConnectionFailure(true)
        .build()

    // 写请求（POST/PATCH/PUT/DELETE）关闭连接失败自动重试，避免非幂等接口被重复执行。
    private val writeClient = normalClient.newBuilder()
        .retryOnConnectionFailure(false)
        .build()

    // 非 SSE 的长耗时生成/探测接口：读超时覆盖 provider 最长 120 秒（留余量到 180 秒），且不自动重试。
    private val longClient = normalClient.newBuilder()
        .readTimeout(180, TimeUnit.SECONDS)
        .retryOnConnectionFailure(false)
        .build()

    /** SSE：禁用读超时与隐式重试（心跳保活；重发会导致重复扣费）。 */
    private val sseClient = OkHttpClient.Builder()
        .connectTimeout(15, TimeUnit.SECONDS)
        .readTimeout(0, TimeUnit.MILLISECONDS)
        .callTimeout(0, TimeUnit.MILLISECONDS)
        .retryOnConnectionFailure(false)
        .build()

    val appContext get() = tokenStore.appContext

    /** 锁屏/切后台会静默断开 keep-alive；回前台清掉空闲连接，避免下一发复用死连接。 */
    fun resetConnections() {
        normalClient.connectionPool.evictAll()
        sseClient.connectionPool.evictAll()
    }

    fun url(path: String): String {
        val base = TokenStore.normalizeBaseUrl(tokenStore.baseUrl)
        return base + if (path.startsWith("/")) path else "/$path"
    }

    private fun buildRequest(method: String, path: String, body: String?): Request {
        val builder = Request.Builder().url(url(path))
        tokenStore.token?.let { builder.header("Authorization", "Bearer $it") }
        builder.header("Accept", "application/json")
        if (body != null) {
            val requestBody = body.toRequestBody(jsonType)
            when (method) {
                "POST" -> builder.post(requestBody)
                "PATCH" -> builder.patch(requestBody)
                "PUT" -> builder.put(requestBody)
                "DELETE" -> builder.delete(requestBody)
                else -> builder.method(method, requestBody)
            }
        } else {
            when (method) {
                "POST" -> builder.post("".toRequestBody(jsonType))
                "DELETE" -> builder.delete()
            }
        }
        return builder.build()
    }

    suspend fun execute(
        method: String,
        path: String,
        body: String? = null,
        longRunning: Boolean = false,
    ): ApiResult =
        withContext(Dispatchers.IO) {
            try {
                if (TokenStore.isInsecureRemoteHttp(tokenStore.baseUrl)) {
                    return@withContext ApiResult.Failure(0, "insecure_base_url", "远程服务器需要使用 HTTPS 地址。")
                }
                val request = buildRequest(method, path, body)
                android.util.Log.i("Roleplay", "api $method ${request.url}")
                val client = when {
                    longRunning -> longClient
                    method == "GET" -> normalClient
                    else -> writeClient
                }
                client.newCall(request).execute().use { resp ->
                    val text = resp.body?.string().orEmpty()
                    if (resp.isSuccessful) return@withContext ApiResult.Success(resp.code, text)
                    val (code, message) = parseError(text, resp.code)
                    if (resp.code == 401) onUnauthorized?.invoke()
                    return@withContext ApiResult.Failure(resp.code, code, message)
                }
            } catch (e: Exception) {
                android.util.Log.w("Roleplay", "api failed: ${e.javaClass.simpleName}", e)
                ApiResult.Failure(0, "network_error", e.javaClass.simpleName)
            }
        }

    fun newSseCall(path: String, body: String): Call =
        sseClient.newCall(buildRequest("POST", path, body))

    companion object {
        fun parseError(text: String, status: Int): Pair<String, String> = try {
            val err = JSONObject(text).optJSONObject("error")
            val c = err?.let { if (it.isNull("code")) null else it.optString("code").takeIf { v -> v.isNotBlank() } }
            val m = err?.let { if (it.isNull("message")) null else it.optString("message").takeIf { v -> v.isNotBlank() } }
            (c ?: "http_$status") to (m ?: "Request failed")
        } catch (e: Exception) {
            "http_$status" to "Request failed"
        }

        fun jsonBody(vararg pairs: Pair<String, Any?>): String = JSONObject().apply {
            pairs.forEach { (k, v) ->
                when (v) {
                    null -> put(k, JSONObject.NULL)
                    is List<*> -> put(k, org.json.JSONArray(v))
                    else -> put(k, v)
                }
            }
        }.toString()

        fun isSuccessful(result: ApiResult): Boolean = result is ApiResult.Success

        fun bodyOf(result: ApiResult): String? = (result as? ApiResult.Success)?.body

        fun errorOf(result: ApiResult): String = when (result) {
            is ApiResult.Failure -> userErrorText(result)
            is ApiResult.Success -> "HTTP ${result.status}"
        }
    }
}
