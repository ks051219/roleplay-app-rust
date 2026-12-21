package com.dragon.roleplay.core

import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow
import okhttp3.Call
import okhttp3.Response
import org.json.JSONObject

private fun JSONObject.nullableString(key: String): String? =
    if (!has(key) || isNull(key)) null else optString(key).takeIf { it.isNotBlank() }

/** 一帧 SSE 的原始结构（纯数据，便于 JVM 单测）。 */
data class RawFrame(val event: String, val data: String)

/** 逐行状态机：event:/data: 累积，空行收帧；`:` 注释行忽略。 */
class SseParser {
    private var event = ""
    private val data = StringBuilder()

    fun feed(line: String): RawFrame? {
        if (line.isEmpty()) return flush()
        if (line.startsWith(":")) return null // 注释 / : hb 心跳
        if (line.startsWith("event:")) {
            event = line.removePrefix("event:").trim()
        } else if (line.startsWith("data:")) {
            if (data.isNotEmpty()) data.append('\n')
            data.append(line.removePrefix("data:").trimStart(' '))
        }
        return null
    }

    fun flush(): RawFrame? {
        if (event.isEmpty() && data.isEmpty()) return null
        val frame = RawFrame(event.ifEmpty { "message" }, data.toString())
        event = ""
        data.setLength(0)
        return frame
    }
}

sealed class SseEvent {
    data class TurnStart(val turnId: String, val userMessageId: String, val chatId: String) : SseEvent()
    data class Delta(val seq: Int, val text: String) : SseEvent()
    data class Done(
        val turnId: String, val messageId: String?, val extractionJobId: String?,
        val state: String? = null, val structuredJson: String? = null,
    ) : SseEvent()
    data class Error(val code: String, val message: String, val partialMessageId: String?) : SseEvent()
    data object Heartbeat : SseEvent()
    data class Unknown(val event: String, val data: String) : SseEvent()
}

object SseClient {
    /** 把 OkHttp Call 转成事件流；调用方 cancel() 即断线（不重发）。 */
    fun stream(call: Call): Flow<SseEvent> = flow {
        val response: Response = call.execute()
        if (!response.isSuccessful) {
            val text = response.body?.string().orEmpty()
            val (code, message) = ApiClient.parseError(text, response.code)
            emit(SseEvent.Error(code, message, null))
            response.close()
            return@flow
        }
        response.use { resp ->
            val source = resp.body?.source()
            if (source == null) {
                emit(SseEvent.Error("bad_response", "Empty SSE body", null))
                return@flow
            }
            val parser = SseParser()
            while (true) {
                val line = source.readUtf8Line() ?: break
                if (line.startsWith(":") && !line.startsWith("data:")) {
                    emit(SseEvent.Heartbeat)
                }
                val frame = parser.feed(line) ?: continue
                emit(mapFrame(frame))
            }
            parser.flush()?.let { emit(mapFrame(it)) }
        }
    }

    /** 纯函数式帧映射（org.json 解析）；失败帧降级 Unknown，不中断流。 */
    fun mapFrame(frame: RawFrame): SseEvent = try {
        val obj = if (frame.data.isBlank()) JSONObject() else JSONObject(frame.data)
        when (frame.event) {
            "turn_start" -> SseEvent.TurnStart(
                obj.optString("turn_id"), obj.optString("user_message_id"), obj.optString("chat_id")
            )
            "delta" -> SseEvent.Delta(obj.optInt("seq"), obj.optString("text"))
            "done" -> SseEvent.Done(
                obj.optString("turn_id"),
                obj.nullableString("message_id"),
                obj.nullableString("extraction_job_id"),
                obj.optJSONObject("state")?.toString(),
                obj.optJSONObject("structured")?.toString(),
            )
            "error" -> SseEvent.Error(
                obj.optString("code"), obj.optString("message"),
                obj.nullableString("partial_message_id"),
            )
            else -> SseEvent.Unknown(frame.event, frame.data)
        }
    } catch (e: Exception) {
        SseEvent.Unknown(frame.event, frame.data)
    }
}
