package com.dragon.roleplay.data

/**
 * 成长体检专用纯 Kotlin JSON 解析器。
 * 仓库 JVM 单测里的 org.json 是 Android 桩、不会真正解析 JSON；这里让
 * Models.growthCheckup 在 Android 与本地 JVM 单测走同一套解析逻辑。
 */
internal object GrowthCheckupJson {
    fun parse(body: String): Any? {
        val parser = Parser(body)
        parser.skipWs()
        val value = parser.readValue(0)
        parser.skipWs()
        if (!parser.eof()) throw IllegalArgumentException("unexpected trailing content")
        return value
    }

    private class Parser(private val s: String) {
        private var index = 0

        fun eof(): Boolean = index >= s.length

        fun skipWs() {
            while (index < s.length && s[index].let { it == ' ' || it == '\t' || it == '\r' || it == '\n' }) {
                index++
            }
        }

        fun readValue(depth: Int): Any? {
            if (depth > 64) throw IllegalArgumentException("json too deep")
            skipWs()
            if (index >= s.length) throw IllegalArgumentException("unexpected end")
            return when (val c = s[index]) {
                '{' -> readObject(depth + 1)
                '[' -> readArray(depth + 1)
                '"' -> readString()
                't' -> { expectLiteral("true"); true }
                'f' -> { expectLiteral("false"); false }
                'n' -> { expectLiteral("null"); null }
                else -> if (c == '-' || c in '0'..'9') readNumber() else throw IllegalArgumentException("unexpected character")
            }
        }

        private fun readObject(depth: Int): Map<String, Any?> {
            index++ // '{'
            val out = LinkedHashMap<String, Any?>()
            skipWs()
            if (peek('}')) { index++; return out }
            while (true) {
                skipWs()
                if (index >= s.length || s[index] != '"') throw IllegalArgumentException("expected object key")
                val key = readString()
                skipWs()
                if (index >= s.length || s[index] != ':') throw IllegalArgumentException("expected ':'")
                index++
                out[key] = readValue(depth)
                skipWs()
                if (index >= s.length) throw IllegalArgumentException("unterminated object")
                when (s[index]) {
                    ',' -> {
                        index++
                        skipWs()
                        if (peek('}')) throw IllegalArgumentException("trailing comma")
                    }
                    '}' -> { index++; return out }
                    else -> throw IllegalArgumentException("expected ',' or '}'")
                }
            }
        }

        private fun readArray(depth: Int): List<Any?> {
            index++ // '['
            val out = ArrayList<Any?>()
            skipWs()
            if (peek(']')) { index++; return out }
            while (true) {
                out.add(readValue(depth))
                skipWs()
                if (index >= s.length) throw IllegalArgumentException("unterminated array")
                when (s[index]) {
                    ',' -> {
                        index++
                        skipWs()
                        if (peek(']')) throw IllegalArgumentException("trailing comma")
                    }
                    ']' -> { index++; return out }
                    else -> throw IllegalArgumentException("expected ',' or ']'")
                }
            }
        }

        private fun readString(): String {
            if (index >= s.length || s[index] != '"') throw IllegalArgumentException("expected string")
            index++
            val out = StringBuilder()
            while (index < s.length) {
                val c = s[index++]
                when (c) {
                    '"' -> return out.toString()
                    '\\' -> {
                        if (index >= s.length) throw IllegalArgumentException("unterminated escape")
                        when (val e = s[index++]) {
                            '"' -> out.append('"')
                            '\\' -> out.append('\\')
                            '/' -> out.append('/')
                            'b' -> out.append('\b')
                            'f' -> out.append('\u000C')
                            'n' -> out.append('\n')
                            'r' -> out.append('\r')
                            't' -> out.append('\t')
                            'u' -> {
                                if (index + 4 > s.length) throw IllegalArgumentException("bad unicode escape")
                                val code = s.substring(index, index + 4).toIntOrNull(16)
                                    ?: throw IllegalArgumentException("bad unicode escape")
                                out.append(code.toChar())
                                index += 4
                            }
                            else -> throw IllegalArgumentException("bad escape")
                        }
                    }
                    else -> {
                        if (c < ' ') throw IllegalArgumentException("control character in string")
                        out.append(c)
                    }
                }
            }
            throw IllegalArgumentException("unterminated string")
        }

        private fun readNumber(): Double {
            val start = index
            if (s[index] == '-') index++
            if (index >= s.length) throw IllegalArgumentException("bad number")
            if (s[index] == '0') {
                index++
            } else if (s[index] in '1'..'9') {
                while (index < s.length && s[index] in '0'..'9') index++
            } else {
                throw IllegalArgumentException("bad number")
            }
            if (index < s.length && s[index] == '.') {
                index++
                if (index >= s.length || s[index] !in '0'..'9') throw IllegalArgumentException("bad number")
                while (index < s.length && s[index] in '0'..'9') index++
            }
            if (index < s.length && (s[index] == 'e' || s[index] == 'E')) {
                index++
                if (index < s.length && (s[index] == '+' || s[index] == '-')) index++
                if (index >= s.length || s[index] !in '0'..'9') throw IllegalArgumentException("bad number")
                while (index < s.length && s[index] in '0'..'9') index++
            }
            return s.substring(start, index).toDouble()
        }

        private fun peek(c: Char): Boolean = index < s.length && s[index] == c

        private fun expectLiteral(literal: String) {
            if (!s.startsWith(literal, index)) throw IllegalArgumentException("bad literal")
            index += literal.length
        }
    }
}

internal fun normalizeGrowthCheckupStatus(raw: Any?): String =
    when ((raw as? String)?.trim()?.lowercase()) {
        "pass" -> "pass"
        "watch" -> "watch"
        "fail" -> "fail"
        else -> "watch"
    }

private fun Map<*, *>.checkupText(key: String): String = this[key] as? String ?: ""

private fun Map<*, *>.checkupInt(key: String): Int = when (val v = this[key]) {
    is Number -> v.toInt()
    is String -> v.trim().toIntOrNull() ?: 0
    else -> 0
}

private fun Map<*, *>.checkupDouble(key: String): Double = when (val v = this[key]) {
    is Number -> v.toDouble()
    is String -> v.trim().toDoubleOrNull() ?: 0.0
    else -> 0.0
}

internal fun parseGrowthCheckup(root: Map<*, *>): GrowthCheckup {
    val checks = (root["checks"] as? List<*>)?.mapNotNull { raw ->
        val m = raw as? Map<*, *> ?: return@mapNotNull null
        GrowthCheckupCheck(
            id = m.checkupText("id"),
            label = m.checkupText("label"),
            status = normalizeGrowthCheckupStatus(m["status"]),
            detail = m.checkupText("detail"),
            advice = m.checkupText("advice"),
        )
    }.orEmpty()
    val sm = root["stats"] as? Map<*, *>
    val stats = if (sm == null) GrowthCheckupStats() else GrowthCheckupStats(
        doneTurns = sm.checkupInt("done_turns"),
        normalDoneTurns = sm.checkupInt("normal_done_turns"),
        theaterDoneTurns = sm.checkupInt("theater_done_turns"),
        activeDays7d = sm.checkupInt("active_days_7d"),
        activeDays = sm.checkupDouble("active_days"),
        stateDefs = sm.checkupInt("state_defs"),
        stateChanges7d = sm.checkupInt("state_changes_7d"),
        memories = sm.checkupInt("memories"),
        memories7d = sm.checkupInt("memories_7d"),
        memoriesWithEvidence = sm.checkupInt("memories_with_evidence"),
        personaVersions = sm.checkupInt("persona_versions"),
        personaItems = sm.checkupInt("persona_items"),
        personaSeedItems = sm.checkupInt("persona_seed_items"),
        personaLearnedItems = sm.checkupInt("persona_learned_items"),
        personaConfirmedItems = sm.checkupInt("persona_confirmed_items"),
        relationScore = sm.checkupDouble("relation_score"),
        relationStage = sm.checkupText("relation_stage"),
        storyDays = sm.checkupDouble("story_days"),
    )
    val nextSteps = (root["next_steps"] as? List<*>)?.mapNotNull { it as? String }
        ?.filter { it.isNotBlank() }.orEmpty()
    return GrowthCheckup(
        generatedAt = root.checkupText("generated_at"),
        characterId = root.checkupText("character_id"),
        characterName = root.checkupText("character_name"),
        overall = normalizeGrowthCheckupStatus(root["overall"]),
        headline = root.checkupText("headline"),
        summary = root.checkupText("summary"),
        checks = checks,
        stats = stats,
        nextSteps = nextSteps,
    )
}
