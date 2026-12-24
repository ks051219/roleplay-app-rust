package com.dragon.roleplay.core

import android.content.Context
import java.util.Base64

const val CHARACTER_PERSONALITIES_MAX = 3
const val CHARACTER_TRAITS_MAX = 5
const val CHARACTER_ANCHORS_MAX = 9
const val CHARACTER_PROFESSION_AI = "让 AI 决定"
const val CHARACTER_PROFESSION_CUSTOM = "自己写"

val CHARACTER_PERSONALITY_OPTIONS = listOf("温柔", "慢热", "嘴硬心软", "直率", "高冷", "阳光", "理性", "爱开玩笑")
val CHARACTER_PROFESSION_OPTIONS = listOf("学生", "医生", "设计师", "咖啡师", "自由职业", CHARACTER_PROFESSION_AI, CHARACTER_PROFESSION_CUSTOM)

/** V2 新建角色的纯数据，便于 JVM 单测和 SharedPreferences 草稿恢复。 */
data class NewCharacterDraft(
    val step: Int = 1,
    val name: String = "",
    val ageText: String = "",
    val gender: String = "",
    val relation: String = "",
    val personalities: List<String> = emptyList(),
    val professionChoice: String = CHARACTER_PROFESSION_AI,
    val professionCustom: String = "",
    val supplement: String = "",
    val identity: String = "",
    val traits: List<String> = emptyList(),
    val speechStyle: String = "",
    val boundaries: String = "",
    val weakness: String = "",
    val initialAttitude: String = "",
    val anchors: List<String> = emptyList(),
)

object NewCharacterV2Policy {
    fun togglePersonality(selected: List<String>, item: String): List<String> {
        if (item !in CHARACTER_PERSONALITY_OPTIONS) return selected
        if (item in selected) return selected.filterNot { it == item }
        if (selected.size >= CHARACTER_PERSONALITIES_MAX) return selected
        return selected + item
    }

    fun cleanTraits(raw: List<String>): List<String> =
        raw.map { it.trim() }.filter { it.isNotEmpty() }.distinct().take(CHARACTER_TRAITS_MAX)

    /** 与服务端 boundary_parts 对齐：底线按中英文逗号/顿号/分号拆成可单独固定的片段。 */
    fun splitBoundaryParts(raw: String): List<String> =
        raw.split('；', ';', '、', ',', '，').map { it.trim() }.filter { it.isNotEmpty() }

    private val ANCHOR_SYNONYMS = mapOf(
        "慎重" to "谨慎", "小心" to "谨慎", "谨小慎微" to "谨慎",
        "寡言" to "沉默少言", "不爱说话" to "沉默少言", "话少" to "沉默少言",
        "胆怯" to "容易畏惧", "怕黑" to "容易畏惧",
        "心软" to "共情强", "善解人意" to "共情强",
        "嘴硬" to "口是心非", "傲娇" to "口是心非",
        "守时" to "重视约定", "不迟到" to "重视约定",
    )

    /** 与服务端 persona_norm_base/persona_normalize 同口径的轻量规范化（NFKC、空白折叠、小写、已知同义词）。 */
    fun normalizeAnchorText(raw: String): String {
        val base = java.text.Normalizer.normalize(raw, java.text.Normalizer.Form.NFKC)
            .trim().lowercase(java.util.Locale.ROOT).replace(Regex("\\s+"), " ").trim()
        return ANCHOR_SYNONYMS[base] ?: base
    }

    fun fullAnchorValues(
        traits: List<String>, speech: String, weakness: String, attitude: String,
    ): List<String> = (traits + listOf(speech, weakness, attitude))
        .map { it.trim() }.filter { it.isNotEmpty() }.distinct()

    fun anchorCandidates(traits: List<String>, speech: String, boundaries: String, weakness: String, attitude: String): List<String> =
        (traits + listOf(speech) + splitBoundaryParts(boundaries) + listOf(weakness, attitude))
            .map { it.trim() }.filter { it.isNotEmpty() }.distinct()

    /**
     * 字段感知匹配：先精确/规范化匹配完整候选（包括带逗号的说话方式、软肋、初始态度）；
     * 仅当完整候选匹配不到时，才把 anchors 片段按底线拆分规则匹配 boundaries 候选。
     */
    fun matchSeedAnchors(
        rawAnchors: List<String>, traits: List<String>, speech: String, boundaries: String,
        weakness: String, attitude: String,
    ): List<String> {
        val fullValues = fullAnchorValues(traits, speech, weakness, attitude)
        val boundaryValues = splitBoundaryParts(boundaries).distinct()
        val allValues = (traits + listOf(speech) + boundaryValues + listOf(weakness, attitude))
            .map { it.trim() }.filter { it.isNotEmpty() }.distinct()
        val allByNorm = allValues.groupBy { normalizeAnchorText(it) }
        val boundaryByNorm = boundaryValues.groupBy { normalizeAnchorText(it) }
        val out = mutableListOf<String>()
        fun add(value: String) { if (value !in out) out += value }
        for (raw in rawAnchors) {
            val text = raw.trim()
            if (text.isEmpty()) continue
            val whole = allValues.firstOrNull { it == text } ?: allByNorm[normalizeAnchorText(text)]?.firstOrNull()
            if (whole != null) { add(whole); continue }
            // 完整候选（特别是带逗号的 speech/weakness/attitude）已在上方精确命中；
            // 只有这里才拆片段，并且只允许命中底线候选。
            for (part in splitBoundaryParts(text)) {
                val matched = boundaryValues.firstOrNull { it == part }
                    ?: boundaryByNorm[normalizeAnchorText(part)]?.firstOrNull()
                if (matched != null) add(matched)
            }
        }
        return out.take(CHARACTER_ANCHORS_MAX)
    }

    /**
     * 编辑底线文本后同步已选锚点：移除已经不存在的旧片段，按规范化保留仍存在的新片段。
     * 非底线锚点（如带逗号的说话方式/软肋/态度）原样保留。
     */
    fun syncBoundaryAnchors(anchors: List<String>, oldBoundaries: String, newBoundaries: String): List<String> {
        val oldNorms = splitBoundaryParts(oldBoundaries).map { normalizeAnchorText(it) }.toSet()
        val newByNorm = splitBoundaryParts(newBoundaries).groupBy { normalizeAnchorText(it) }
        val out = mutableListOf<String>()
        for (anchor in anchors) {
            val text = anchor.trim()
            if (text.isEmpty()) continue
            val norm = normalizeAnchorText(text)
            if (norm in oldNorms) {
                val replacement = newByNorm[norm]?.firstOrNull() ?: continue
                if (replacement !in out) out += replacement
            } else if (text !in out) {
                out += text
            }
        }
        return out.take(CHARACTER_ANCHORS_MAX)
    }

    /** 灵感只允许落到界面可见的 8 个固定性格，未知值不会占用 3 个名额。 */
    fun sanitizeInspirationPersonalities(values: List<String>): List<String> =
        values.map { it.trim() }.filter { it in CHARACTER_PERSONALITY_OPTIONS }.distinct().take(CHARACTER_PERSONALITIES_MAX)

    /** “让 AI 决定”只是界面选项，不把占位文案当作职业发给服务端。 */
    fun resolvedProfession(choice: String, custom: String): String = when (choice) {
        CHARACTER_PROFESSION_CUSTOM -> custom.trim()
        CHARACTER_PROFESSION_AI -> ""
        else -> choice.trim()
    }

    fun validateBasic(
        name: String,
        ageText: String,
        gender: String,
        professionChoice: String,
        professionCustom: String,
        personalities: List<String>,
    ): String? {
        if (name.trim().isEmpty()) return "先填名字，或者点「让 AI 起名」"
        val age = ageText.trim().toIntOrNull()
        if (age == null || age !in 1..130) return "年龄要填 1–130 之间的数字"
        if (gender.trim().isEmpty()) return "先选她的性别"
        if (personalities.size > CHARACTER_PERSONALITIES_MAX) return "最多选 3 个性格气质"
        if (professionChoice == CHARACTER_PROFESSION_CUSTOM && professionCustom.trim().isEmpty()) {
            return "自己写职业时，请填上职业方向"
        }
        return null
    }

    fun validateSeed(
        name: String,
        ageText: String,
        gender: String,
        traits: List<String>,
        anchors: List<String>,
    ): String? {
        if (name.trim().isEmpty()) return "先填名字，或者点「让 AI 起名」"
        val age = ageText.trim().toIntOrNull()
        if (age == null || age !in 1..130) return "年龄要填 1–130 之间的数字"
        if (gender.trim().isEmpty()) return "先选她的性别"
        val clean = traits.map { it.trim() }.filter { it.isNotEmpty() }
        if (clean.isEmpty() || clean.size > CHARACTER_TRAITS_MAX) return "初始性格要填 1–5 个"
        if (clean.distinct().size != clean.size) return "初始性格不要重复"
        if (anchors.map { it.trim() }.filter { it.isNotEmpty() }.distinct().size > CHARACTER_ANCHORS_MAX) {
            return "最多选 9 个固定设定"
        }
        return null
    }
}

/** 只保存普通文本到本机，不保存 API Key、token 或任何服务端密钥。 */
class NewCharacterDraftStore(context: Context) {
    private val prefs = context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    fun load(): NewCharacterDraft? = runCatching {
        NewCharacterDraftCodec.decode(prefs.getString(KEY_DRAFT, null))
    }.getOrNull()

    fun save(draft: NewCharacterDraft) {
        prefs.edit().putString(KEY_DRAFT, NewCharacterDraftCodec.encode(draft)).apply()
    }

    fun clear() {
        prefs.edit().remove(KEY_DRAFT).apply()
    }

    private companion object {
        const val PREFS_NAME = "new_character_v2_draft"
        const val KEY_DRAFT = "draft"
    }
}

object NewCharacterDraftCodec {
    private const val VERSION = "v2"
    private const val PART_COUNT = 17
    private const val LIST_SEP = "\u001f"

    private fun enc(value: String): String =
        "x" + Base64.getUrlEncoder().withoutPadding().encodeToString(value.toByteArray(Charsets.UTF_8))

    private fun dec(value: String): String {
        if (!value.startsWith("x")) throw IllegalArgumentException("bad field")
        return String(Base64.getUrlDecoder().decode(value.substring(1)), Charsets.UTF_8)
    }

    private fun encList(values: List<String>): String = enc(values.joinToString(LIST_SEP))
    private fun decList(value: String): List<String> = dec(value).split(LIST_SEP).map { it.trim() }.filter { it.isNotEmpty() }

    fun encode(draft: NewCharacterDraft): String = listOf(
        VERSION,
        enc(draft.step.toString()),
        enc(draft.name),
        enc(draft.ageText),
        enc(draft.gender),
        enc(draft.relation),
        encList(draft.personalities),
        enc(draft.professionChoice),
        enc(draft.professionCustom),
        enc(draft.supplement),
        enc(draft.identity),
        encList(draft.traits),
        enc(draft.speechStyle),
        enc(draft.boundaries),
        enc(draft.weakness),
        enc(draft.initialAttitude),
        encList(draft.anchors),
    ).joinToString(".")

    fun decode(raw: String?): NewCharacterDraft? {
        if (raw.isNullOrBlank()) return null
        return runCatching {
            val parts = raw.split('.')
            if (parts.size != PART_COUNT || parts[0] != VERSION) return null
            NewCharacterDraft(
                step = dec(parts[1]).toIntOrNull()?.coerceIn(1, 2) ?: 1,
                name = dec(parts[2]),
                ageText = dec(parts[3]),
                gender = dec(parts[4]),
                relation = dec(parts[5]),
                personalities = decList(parts[6]),
                professionChoice = dec(parts[7]),
                professionCustom = dec(parts[8]),
                supplement = dec(parts[9]),
                identity = dec(parts[10]),
                traits = decList(parts[11]),
                speechStyle = dec(parts[12]),
                boundaries = dec(parts[13]),
                weakness = dec(parts[14]),
                initialAttitude = dec(parts[15]),
                anchors = decList(parts[16]),
            )
        }.getOrNull()
    }
}
