package com.dragon.roleplay.data

import com.dragon.roleplay.core.CHARACTER_PERSONALITY_OPTIONS

data class InspirationSuggestion(
    val name: String = "",
    val age: Int = 0,
    val gender: String = "",
    val relation: String = "",
    val personalities: List<String> = emptyList(),
    val profession: String = "",
    val supplement: String = "",
)

data class SeedFieldUpdate(
    val field: String = "",
    val value: String? = null,
    val traits: List<String>? = null,
)

internal fun sanitizeJsonStrings(values: List<String>): List<String> =
    values.map { it.trim() }.filter { it.isNotEmpty() }.distinct()

internal fun buildInspirationSuggestion(
    name: String, age: Int, gender: String, relation: String,
    personalities: List<String>, profession: String, supplement: String,
): InspirationSuggestion? {
    val cleanName = name.trim()
    val cleanGender = gender.trim()
    if (cleanName.isEmpty() || age !in 1..130 || cleanGender !in listOf("女", "男", "其他")) return null
    return InspirationSuggestion(
        name = cleanName,
        age = age,
        gender = cleanGender,
        relation = relation.trim(),
        // 展示与最终填入使用同一份已知性格列表，未知性格不占用名额。
        personalities = sanitizeJsonStrings(personalities)
            .filter { it in CHARACTER_PERSONALITY_OPTIONS }.distinct().take(3),
        profession = profession.trim(),
        supplement = supplement.trim(),
    )
}

internal fun buildSeedFieldUpdate(field: String, value: String?, traits: List<String>?): SeedFieldUpdate? {
    val cleanField = field.trim()
    if (cleanField.isEmpty()) return null
    val cleanValue = value?.trim()?.takeIf { it.isNotEmpty() }
    val cleanTraits = traits?.let { list ->
        sanitizeJsonStrings(list).take(5).takeIf { it.isNotEmpty() }
    }
    if (cleanValue == null && cleanTraits == null) return null
    return SeedFieldUpdate(cleanField, cleanValue, cleanTraits)
}

/**
 * V2 新接口只使用对象/数组/字符串/数字/布尔等基础 JSON 结构。
 * 这里自带一个轻量解析器，避免 JVM 单测里的 org.json 只是桩对象而无法覆盖真实 JSON 入口。
 */
private object MiniJson {
    fun parse(text: String): Any? = Parser(text).parseRoot()

    private class Parser(private val text: String) {
        private var pos = 0

        fun parseRoot(): Any? {
            val value = parseValue()
            skipWhitespace()
            if (pos != text.length) fail()
            return value
        }

        private fun parseValue(): Any? {
            skipWhitespace()
            if (pos >= text.length) fail()
            return when (text[pos]) {
                '{' -> parseObject()
                '[' -> parseArray()
                '"' -> parseString()
                't' -> { expectWord("true"); true }
                'f' -> { expectWord("false"); false }
                'n' -> { expectWord("null"); null }
                '-', in '0'..'9' -> parseNumber()
                else -> fail()
            }
        }

        private fun parseObject(): Map<String, Any?> {
            pos++
            skipWhitespace()
            val out = linkedMapOf<String, Any?>()
            if (peek('}')) { pos++; return out }
            while (true) {
                skipWhitespace()
                if (pos >= text.length || text[pos] != '"') fail()
                val key = parseString()
                skipWhitespace()
                if (pos >= text.length || text[pos] != ':') fail()
                pos++
                out[key] = parseValue()
                skipWhitespace()
                if (pos >= text.length) fail()
                when (text[pos]) {
                    ',' -> pos++
                    '}' -> { pos++; return out }
                    else -> fail()
                }
            }
        }

        private fun parseArray(): List<Any?> {
            pos++
            skipWhitespace()
            val out = mutableListOf<Any?>()
            if (peek(']')) { pos++; return out }
            while (true) {
                out.add(parseValue())
                skipWhitespace()
                if (pos >= text.length) fail()
                when (text[pos]) {
                    ',' -> pos++
                    ']' -> { pos++; return out }
                    else -> fail()
                }
            }
        }

        private fun parseString(): String {
            if (pos >= text.length || text[pos] != '"') fail()
            pos++
            val out = StringBuilder()
            while (pos < text.length) {
                val c = text[pos++]
                when (c) {
                    '"' -> return out.toString()
                    '\\' -> {
                        if (pos >= text.length) fail()
                        when (text[pos++]) {
                            '"' -> out.append('"')
                            '\\' -> out.append('\\')
                            '/' -> out.append('/')
                            'b' -> out.append('\b')
                            'f' -> out.append('\u000c')
                            'n' -> out.append('\n')
                            'r' -> out.append('\r')
                            't' -> out.append('\t')
                            'u' -> {
                                if (pos + 4 > text.length) fail()
                                val hex = text.substring(pos, pos + 4)
                                val code = hex.toIntOrNull(16) ?: fail()
                                out.append(code.toChar())
                                pos += 4
                            }
                            else -> fail()
                        }
                    }
                    else -> out.append(c)
                }
            }
            fail()
        }

        private fun parseNumber(): Any {
            val start = pos
            if (text[pos] == '-') pos++
            while (pos < text.length && text[pos].isDigit()) pos++
            if (pos < text.length && text[pos] == '.') {
                pos++
                while (pos < text.length && text[pos].isDigit()) pos++
            }
            if (pos < text.length && (text[pos] == 'e' || text[pos] == 'E')) {
                pos++
                if (pos < text.length && (text[pos] == '+' || text[pos] == '-')) pos++
                while (pos < text.length && text[pos].isDigit()) pos++
            }
            val token = text.substring(start, pos)
            token.toLongOrNull()?.let { return if (it in Int.MIN_VALUE..Int.MAX_VALUE) it.toInt() else it }
            return token.toDoubleOrNull() ?: fail()
        }

        private fun expectWord(word: String) {
            if (!text.startsWith(word, pos)) fail()
            pos += word.length
        }

        private fun peek(c: Char): Boolean = pos < text.length && text[pos] == c

        private fun skipWhitespace() {
            while (pos < text.length && text[pos].isWhitespace()) pos++
        }

        private fun fail(): Nothing = throw IllegalArgumentException("invalid json")
    }
}

private fun ageFromJson(value: Any?): Int = when (value) {
    is Number -> value.toInt()
    is String -> value.trim().toIntOrNull() ?: 0
    else -> 0
}

@Suppress("UNCHECKED_CAST")
private fun asJsonMap(value: Any?): Map<String, Any?>? = value as? Map<String, Any?>

private fun stringFromJson(value: Any?): String = when (value) {
    is String -> value
    null -> ""
    else -> ""
}

fun parseGeneratedName(body: String): String? = try {
    val root = asJsonMap(MiniJson.parse(body))
    stringFromJson(root?.get("name")).trim().takeIf { it.isNotEmpty() }
} catch (e: Exception) { null }

fun parseInspirationSuggestions(body: String): List<InspirationSuggestion> {
    return try {
        val root = asJsonMap(MiniJson.parse(body)) ?: return emptyList()
        val arr = root["items"] as? List<*> ?: return emptyList()
        arr.mapNotNull { raw ->
            val o = asJsonMap(raw) ?: return@mapNotNull null
            val personalities = (o["personalities"] as? List<*>)?.mapNotNull { it as? String } ?: emptyList()
            buildInspirationSuggestion(
                name = stringFromJson(o["name"]),
                age = ageFromJson(o["age"]),
                gender = stringFromJson(o["gender"]),
                relation = stringFromJson(o["relation"]),
                personalities = personalities,
                profession = stringFromJson(o["profession"]),
                supplement = stringFromJson(o["supplement"]),
            )
        }
    } catch (e: Exception) { emptyList() }
}

fun parseSeedFieldUpdate(body: String): SeedFieldUpdate? {
    return try {
        val o = asJsonMap(MiniJson.parse(body)) ?: return null
        val rawTraits = (o["values"] as? List<*>) ?: (o["traits"] as? List<*>)
        val value = if (o.containsKey("value") && o["value"] != null) {
            when (val v = o["value"]) { is String -> v; else -> v.toString() }
        } else null
        val traits = rawTraits?.map { it?.toString() ?: "" }
        buildSeedFieldUpdate(stringFromJson(o["field"]), value, traits)
    } catch (e: Exception) { null }
}
