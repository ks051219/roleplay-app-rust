package com.dragon.roleplay.data

import android.util.Base64
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.util.zip.DataFormatException
import java.util.zip.Inflater

/**
 * 读取酒馆角色卡（.json / .png）与世界书（.json）文件字节。
 * PNG 角色卡：tEXt（keyword "chara"，值 base64 JSON）或 iTXt（keyword "chara"，可压缩）。
 */
object TavernCardFile {
    private val PNG_SIG = byteArrayOf(0x89.toByte(), 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A)

    /** 供导入页判断是否显示“用卡面 PNG 作头像”。 */
    fun isPng(bytes: ByteArray): Boolean =
        bytes.size >= PNG_SIG.size && PNG_SIG.indices.all { bytes[it] == PNG_SIG[it] }

    private fun cleanText(bytes: ByteArray): String =
        String(bytes, Charsets.UTF_8).removePrefix("\uFEFF").trim()

    private fun cardDataObject(card: JSONObject): JSONObject {
        val data = card.optJSONObject("data")
        return if (data != null && (card.has("spec") || card.has("spec_version") || !card.has("name"))) data else card
    }

    /**
     * 解析角色卡 JSON 对象。失败抛 IllegalArgumentException，message 可直接展示给用户。
     */
    fun parseCard(bytes: ByteArray, fileName: String = ""): JSONObject {
        val png = isPng(bytes)
        val text = when {
            png -> extractChara(bytes) ?: throw IllegalArgumentException("这张 PNG 里没有找到酒馆角色卡数据（chara）")
            fileName.lowercase().endsWith(".png") -> throw IllegalArgumentException("这个 PNG 文件格式不对，读不出角色卡数据")
            else -> cleanText(bytes)
        }
        if (text.isBlank()) throw IllegalArgumentException("文件是空的")
        val obj = try {
            JSONObject(text)
        } catch (e: Exception) {
            throw IllegalArgumentException(if (png) "PNG 里的角色卡数据不是有效的 JSON" else "文件不是有效的角色卡 JSON")
        }
        if (obj.has("entries") && !obj.has("data") && !obj.has("first_mes") && !obj.has("description")) {
            throw IllegalArgumentException("这看起来是酒馆背景设定文件，请在第 2 步选择它")
        }
        val data = cardDataObject(obj)
        val looksLikeCard = data.has("name") || data.has("first_mes") || data.has("description") ||
            data.has("mes_example") || data.has("personality")
        if (!looksLikeCard) throw IllegalArgumentException("文件里没有找到角色卡内容（name / first_mes / description 等）")
        return obj
    }

    /**
     * 解析世界书 JSON 对象：顶层对象原样返回；顶层是数组时包成 {"entries": [...]}。
     */
    fun parseWorldbook(bytes: ByteArray): JSONObject {
        val text = cleanText(bytes)
        if (text.isBlank()) throw IllegalArgumentException("文件是空的")
        if (text.startsWith("[")) {
            return try {
                JSONObject().put("entries", JSONArray(text))
            } catch (e: Exception) {
                throw IllegalArgumentException("背景设定不是有效的 JSON")
            }
        }
        if (!text.startsWith("{")) throw IllegalArgumentException("背景设定文件不是有效的 JSON")
        val obj = try {
            JSONObject(text)
        } catch (e: Exception) {
            throw IllegalArgumentException("背景设定不是有效的 JSON")
        }
        if (!obj.has("entries")) throw IllegalArgumentException("背景设定里没有可用的设定内容")
        return obj
    }

    private fun extractChara(bytes: ByteArray): String? {
        var pos = PNG_SIG.size
        while (pos + 8 <= bytes.size) {
            val chunkLen = readInt(bytes, pos)
            if (chunkLen < 0) break
            val type = String(bytes, pos + 4, 4, Charsets.US_ASCII)
            val dataStart = pos + 8
            val dataEnd = dataStart + chunkLen
            if (dataEnd + 4 > bytes.size) break
            if (type == "tEXt" || type == "iTXt") {
                val kwEnd = indexOfZero(bytes, dataStart, dataEnd)
                if (kwEnd > dataStart) {
                    val keyword = String(bytes, dataStart, kwEnd - dataStart, Charsets.ISO_8859_1)
                    if (keyword == "chara") {
                        val raw = if (type == "tEXt") {
                            String(bytes, kwEnd + 1, dataEnd - kwEnd - 1, Charsets.ISO_8859_1)
                        } else {
                            decodeITxt(bytes, kwEnd + 1, dataEnd)
                        }
                        val decoded = try {
                            Base64.decode(raw.trim(), Base64.DEFAULT)
                        } catch (e: Exception) {
                            throw IllegalArgumentException("PNG 里的角色卡数据不是有效的 base64")
                        }
                        return String(decoded, Charsets.UTF_8).trim()
                    }
                }
            }
            if (type == "IEND") break
            pos = dataEnd + 4
        }
        return null
    }

    /** iTXt：keyword \0 compressionFlag(1) compressionMethod(1) languageTag \0 translatedKeyword \0 text */
    private fun decodeITxt(bytes: ByteArray, start: Int, end: Int): String {
        if (start + 2 > end) throw IllegalArgumentException("PNG 的 chara 数据损坏")
        val compFlag = bytes[start].toInt() and 0xFF
        var p = start + 2
        var z = indexOfZero(bytes, p, end)
        if (z < 0) throw IllegalArgumentException("PNG 的 chara 数据损坏")
        p = z + 1
        z = indexOfZero(bytes, p, end)
        if (z < 0) throw IllegalArgumentException("PNG 的 chara 数据损坏")
        val raw = bytes.copyOfRange(z + 1, end)
        val data = if (compFlag == 1) inflate(raw) else raw
        return String(data, Charsets.UTF_8)
    }

    private fun inflate(raw: ByteArray): ByteArray {
        val inflater = Inflater()
        val out = ByteArrayOutputStream()
        val buf = ByteArray(8192)
        try {
            inflater.setInput(raw)
            while (!inflater.finished()) {
                val n = inflater.inflate(buf)
                if (n > 0) out.write(buf, 0, n)
                else if (inflater.needsInput() || inflater.needsDictionary()) break
            }
        } catch (e: DataFormatException) {
            throw IllegalArgumentException("PNG 的 chara 数据解压失败")
        } finally {
            inflater.end()
        }
        return out.toByteArray()
    }

    private fun indexOfZero(bytes: ByteArray, start: Int, end: Int): Int {
        var i = start
        while (i < end) {
            if (bytes[i].toInt() == 0) return i
            i++
        }
        return -1
    }

    private fun readInt(b: ByteArray, off: Int): Int =
        ((b[off].toInt() and 0xFF) shl 24) or ((b[off + 1].toInt() and 0xFF) shl 16) or
            ((b[off + 2].toInt() and 0xFF) shl 8) or (b[off + 3].toInt() and 0xFF)
}
