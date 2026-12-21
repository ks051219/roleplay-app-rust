package com.dragon.roleplay.core

import android.content.ContentValues
import android.content.Context
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import android.util.Log
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/** 本地诊断日志：先写应用内部文件（必定成功），可手动导出到 下载/DSH-Go；不清空旧日志。 */
object RoleplayLog {
    private const val MAX_MEMORY = 500
    private val lock = Any()
    private val buffer = ArrayDeque<String>()

    private fun nowText(): String =
        SimpleDateFormat("MM-dd HH:mm:ss", Locale.getDefault()).format(Date())

    private fun dayText(): String =
        SimpleDateFormat("yyyy-MM-dd", Locale.getDefault()).format(Date())

    private fun logDir(context: Context) = File(context.filesDir, "logs")

    private fun logFile(context: Context, day: String = dayText()) =
        File(logDir(context), "roleplay-log-$day.txt")

    fun log(context: Context, tag: String, message: String, error: Throwable? = null) {
        val app = context.applicationContext
        val text = buildString {
            append(nowText()).append(" [").append(tag).append("] ").append(message)
            if (error != null) {
                append('\n').append(Log.getStackTraceString(error).trimEnd())
            }
        }
        synchronized(lock) {
            buffer.addLast(text)
            while (buffer.size > MAX_MEMORY) buffer.removeFirst()
            runCatching {
                val dir = logDir(app)
                if (!dir.exists()) dir.mkdirs()
                logFile(app).appendText(text + "\n", Charsets.UTF_8)
            }
        }
    }

    fun recent(context: Context, limit: Int = 200): List<String> {
        val app = context.applicationContext
        val fileLines = runCatching {
            val f = logFile(app)
            if (f.exists()) f.readLines(Charsets.UTF_8) else emptyList()
        }.getOrDefault(emptyList())
        if (fileLines.isNotEmpty()) return fileLines.takeLast(limit)
        return synchronized(lock) { buffer.toList() }.takeLast(limit)
    }

    fun clear(context: Context) {
        val app = context.applicationContext
        synchronized(lock) {
            buffer.clear()
            runCatching { logFile(app).delete() }
        }
    }

    /** 用户手动导出：写入 下载/DSH-Go/roleplay-log-日期-时分秒.txt；返回文件名。 */
    fun exportToDownload(context: Context): String? {
        val app = context.applicationContext
        if (Build.VERSION.SDK_INT < 29) return null
        val text = runCatching { recent(app, 1000).joinToString("\n") }.getOrNull().orEmpty()
        if (text.isBlank()) return null
        return runCatching {
            val stamp = SimpleDateFormat("HHmmss", Locale.getDefault()).format(Date())
            val name = "roleplay-log-${dayText()}-$stamp.txt"
            val values = ContentValues().apply {
                put(MediaStore.Downloads.DISPLAY_NAME, name)
                put(MediaStore.Downloads.MIME_TYPE, "text/plain")
                put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/DSH-Go")
            }
            val resolver = app.contentResolver
            val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
                ?: return@runCatching null
            val stream = resolver.openOutputStream(uri) ?: return@runCatching null
            stream.use { it.write(text.toByteArray(Charsets.UTF_8)) }
            name
        }.getOrNull()
    }
}
