package com.dragon.roleplay.core

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import android.util.LruCache
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.withContext
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileOutputStream
import java.nio.file.Files
import java.nio.file.StandardCopyOption

/**
 * 角色本地头像：只存 App 私有目录 filesDir/avatars/<characterId>.png，不上传服务器。
 * 读取、保存、删除都在 IO 线程；保存先写临时文件再改名，失败时保留旧头像。
 */
object AvatarStore {
    enum class SaveResult { SUCCESS, TOO_LARGE, DECODE_FAILED, WRITE_FAILED }

    private const val DIR_NAME = "avatars"
    private const val OUT_SIZE = 512
    private const val MAX_INPUT_BYTES = 5L * 1024 * 1024
    private const val MAX_DECODE_PIXELS = 4_000_000L

    private val _version = MutableStateFlow(0)

    /** 每次保存/删除后 +1，界面据此自动刷新。 */
    val version: StateFlow<Int> = _version

    // 按角色 id 缓存解码后的位图，按 KB 计数，避免列表滚动反复解码。
    private val cache = object : LruCache<String, Bitmap>(24 * 1024) {
        override fun sizeOf(key: String, value: Bitmap): Int = maxOf(1, value.byteCount / 1024)
    }
    // 让「解码结果写缓存」与「保存/删除后的失效 + 版本号 +1」串行，避免旧解码回写覆盖新头像。
    private val cacheLock = Any()

    fun dir(context: Context): File = File(context.applicationContext.filesDir, DIR_NAME)

    fun file(context: Context, characterId: String): File = File(dir(context), fileName(characterId))

    fun hasAvatar(context: Context, characterId: String): Boolean =
        characterId.isNotBlank() && file(context, characterId).isFile

    /** 仅读内存缓存（不碰磁盘），供列表项首帧直接显示已解码的头像。 */
    fun cached(characterId: String): Bitmap? = cache.get(characterId)

    private fun fileName(characterId: String): String {
        val safe = characterId.replace(Regex("[^A-Za-z0-9._-]"), "_")
        return if (safe == characterId) "$characterId.png"
        else "${safe}_${Integer.toHexString(characterId.hashCode())}.png"
    }

    private fun bump() { _version.value = _version.value + 1 }

    /** 读取并解码头像；文件不存在或解码失败时返回 null。 */
    suspend fun load(context: Context, characterId: String): Bitmap? = withContext(Dispatchers.IO) {
        if (characterId.isBlank()) return@withContext null
        cache.get(characterId)?.let { return@withContext it }
        val startVersion = _version.value
        val f = file(context, characterId)
        if (!f.isFile) return@withContext null
        val bitmap = runCatching {
            BitmapFactory.decodeFile(f.absolutePath, BitmapFactory.Options().apply {
                inPreferredConfig = Bitmap.Config.ARGB_8888
            })
        }.getOrNull() ?: return@withContext null
        synchronized(cacheLock) {
            if (_version.value == startVersion) {
                cache.put(characterId, bitmap)
                bitmap
            } else {
                // 解码期间头像被保存或删除：丢弃旧结果，改用最新缓存（可能为 null）。
                cache.get(characterId)
            }
        }
    }

    /**
     * 从 SAF Uri 读取图片，居中裁剪成正方形并缩放到 512×512 的 PNG（保留透明底）。
     * maxInputBytes 默认 5MB；角色卡 PNG 自带卡面可放宽到导入文件上限（20MB）。
     */
    suspend fun save(context: Context, characterId: String, uri: Uri, maxInputBytes: Long = MAX_INPUT_BYTES): SaveResult = withContext(Dispatchers.IO) {
        if (characterId.isBlank()) return@withContext SaveResult.DECODE_FAILED
        val app = context.applicationContext
        val bytes = when (val input = readInput(app, uri, maxInputBytes)) {
            InputResult.TooLarge -> return@withContext SaveResult.TOO_LARGE
            InputResult.Failed -> return@withContext SaveResult.DECODE_FAILED
            is InputResult.Ok -> input.bytes
        }
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return@withContext SaveResult.DECODE_FAILED
        val decodeOptions = BitmapFactory.Options().apply {
            inSampleSize = sampleSize(bounds.outWidth, bounds.outHeight)
            inPreferredConfig = Bitmap.Config.ARGB_8888
        }
        val decoded = runCatching { BitmapFactory.decodeByteArray(bytes, 0, bytes.size, decodeOptions) }.getOrNull()
            ?: return@withContext SaveResult.DECODE_FAILED
        val side = minOf(decoded.width, decoded.height)
        if (side <= 0) return@withContext SaveResult.DECODE_FAILED
        val cropped = runCatching {
            if (decoded.width == side && decoded.height == side) decoded
            else Bitmap.createBitmap(decoded, (decoded.width - side) / 2, (decoded.height - side) / 2, side, side)
        }.getOrNull() ?: return@withContext SaveResult.DECODE_FAILED
        val output = runCatching {
            if (cropped.width == OUT_SIZE && cropped.height == OUT_SIZE) cropped
            else Bitmap.createScaledBitmap(cropped, OUT_SIZE, OUT_SIZE, true)
        }.getOrNull() ?: return@withContext SaveResult.DECODE_FAILED

        val dir = dir(app)
        if (!dir.isDirectory && !dir.mkdirs()) return@withContext SaveResult.WRITE_FAILED
        val name = fileName(characterId)
        val target = File(dir, name)
        val tmp = File(dir, "$name.tmp")
        val written = runCatching {
            val compressed = FileOutputStream(tmp).use { out ->
                output.compress(Bitmap.CompressFormat.PNG, 100, out)
            }
            if (!compressed) error("compress failed")
            // 同目录改名；目标已存在时用 Files.move 覆盖，避免写到一半留下半张图。
            if (!tmp.renameTo(target)) {
                Files.move(tmp.toPath(), target.toPath(), StandardCopyOption.REPLACE_EXISTING)
            }
            true
        }.getOrDefault(false)
        if (!written) {
            runCatching { tmp.delete() }
            return@withContext SaveResult.WRITE_FAILED
        }
        synchronized(cacheLock) {
            cache.remove(characterId)
            cache.put(characterId, output)
            bump()
        }
        SaveResult.SUCCESS
    }

    /** 删除本机头像文件（恢复默认色块），同时清掉内存缓存。 */
    suspend fun delete(context: Context, characterId: String): Boolean = withContext(Dispatchers.IO) {
        if (characterId.isBlank()) return@withContext false
        synchronized(cacheLock) {
            cache.remove(characterId)
            val removed = runCatching { file(context, characterId).delete() }.getOrDefault(false)
            if (removed) bump()
            removed
        }
    }

    /** 先按 2 的幂采样，裁出的正方形尽量不小于 512，同时限制解码总像素防 OOM。 */
    private fun sampleSize(width: Int, height: Int): Int {
        var sample = 1
        val minSide = minOf(width, height)
        while (minSide / (sample * 2) >= OUT_SIZE) sample *= 2
        while ((width.toLong() / sample) * (height.toLong() / sample) > MAX_DECODE_PIXELS) sample *= 2
        return sample
    }

    private sealed class InputResult {
        class Ok(val bytes: ByteArray) : InputResult()
        object TooLarge : InputResult()
        object Failed : InputResult()
    }

    private fun readInput(context: Context, uri: Uri, maxBytes: Long): InputResult {
        return try {
            val stream = context.contentResolver.openInputStream(uri) ?: return InputResult.Failed
            stream.use { input ->
                val out = ByteArrayOutputStream()
                val buf = ByteArray(16 * 1024)
                var total = 0L
                while (true) {
                    val n = input.read(buf)
                    if (n < 0) break
                    total += n
                    if (total > maxBytes) return InputResult.TooLarge
                    out.write(buf, 0, n)
                }
                InputResult.Ok(out.toByteArray())
            }
        } catch (e: Exception) {
            InputResult.Failed
        }
    }
}
