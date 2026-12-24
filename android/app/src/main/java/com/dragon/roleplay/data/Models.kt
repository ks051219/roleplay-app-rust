package com.dragon.roleplay.data

import org.json.JSONArray
import org.json.JSONObject

/** 仅 JSON 布尔 true 才视为开启；缺失、null、非布尔字符串/数字等一律 fail-closed。 */
internal fun strictTrueFlag(value: Any?): Boolean = value == true

data class Character(
    val id: String, val name: String, val unread: Int = 0, val lastProactiveId: String? = null,
    val hasChat: Boolean = false, val lastChatAt: String? = null, val gender: String = "",
    val age: Int? = null, val nsfwEnabled: Boolean = false, val nsfwLocked: Boolean = false,
    val creator: String = "", val characterVersion: String = "",
    val tags: List<String> = emptyList(), val creatorNotes: String = "",
)
data class UserPersona(val id: String, val name: String, val description: String)
data class AppSettings(
    val nsfwGlobalEnabled: Boolean = false,
    val nsfwJailbreakMode: String = "standard",
    val profanityLevel: String = "off",
    val sexDescription: String = "standard",
    val objectificationLevel: String = "off",
    val profanityWords: String = "",
    val objectificationWords: String = "",
    val autoIntimate: Boolean = true,
    val adultTrainingLabel: String = "默契",
    val memoryExtractAlert: MemoryExtractAlert? = null,
)

/** 记忆整理连续失败的记录；服务端在下一次整理成功后清除。releasedTurns 是已退回、等待重新整理的对话轮数。 */
data class MemoryExtractAlert(
    val failCount: Int = 0,
    val releasedTurns: Int = 0,
    val lastError: String = "",
    val lastJobId: String = "",
) {
    companion object {
        /** 字段读取后的判定（纯函数，便于 JVM 单测）：没有失败记录时返回 null。 */
        fun of(failCount: Int, releasedTurns: Int, lastError: String?, lastJobId: String?): MemoryExtractAlert? =
            if (failCount <= 0) null
            else MemoryExtractAlert(failCount, releasedTurns.coerceAtLeast(0), lastError.orEmpty(), lastJobId.orEmpty())
    }
}
data class ProactiveSettings(
    val characterId: String = "", val enabled: Boolean = false,
    val frequency: String = "normal", val quietStart: String = "23:00",
    val quietEnd: String = "08:00", val paused: Boolean = false, val unread: Int = 0,
)

/** 本机生成参数；字段为 null = 不覆盖，沿用服务端默认值。 */
data class GenerationSettings(
    val temperature: Float? = null,
    val topP: Float? = null,
    val frequencyPenalty: Float? = null,
    val presencePenalty: Float? = null,
    val maxTokens: Int? = null,
    val promptBudgetTokens: Int? = null,
    val promptHistoryMax: Int? = null,
)
data class ReplyStructured(
    val scene: String = "", val status: String = "", val thought: String = "",
    val actions: List<String> = emptyList(), val messages: List<String> = emptyList(),
    val options: List<String> = emptyList(), val hook: String = "",
    val intimate: Boolean = false, val afterglow: Boolean = false,
    val mode: String = "", val kind: String = "", val trigger: String = "",
)
data class Message(
    val id: String, val chatId: String?, val characterId: String, val role: String,
    val content: String, val turnId: String?, val clientMsgId: String?, val createdAt: String,
    val supersedes: String? = null, val versionGroup: String? = null, val versionNo: Int = 1,
    val structured: ReplyStructured? = null, val proactive: Boolean = false,
    val proactiveRead: Boolean = true, val chatKind: String? = null,
)
data class WorldEntry(
    val id: String, val uid: String, val keys: List<String>, val content: String,
    val constant: Boolean, val position: Int, val scanDepth: Int, val comment: String = "",
    val disabled: Boolean = false,
    val keysecondary: List<String> = emptyList(), val selective: Boolean = false,
    val selectiveLogic: Int = 0, val probability: Int = 100, val depth: Int = 4,
    val insertPosition: Int = 0, val group: String = "", val groupWeight: Int = 100,
)
data class Memory(
    val id: String, val type: String, val content: String, val keywords: List<String>,
    val aliases: List<String>, val evidence: String, val confidence: Double,
    val status: String, val importance: Double, val sourceTurns: List<String>,
    val supersedes: String?, val conflict: String?, val archived: Boolean,
    val independentEvidence: Int, val createdAt: String,
    val strengthWord: String = "", val perspective: String = "fact", val strength: Double = 1.0,
    val kind: String = "memory", val forgotten: Boolean = false, val forgottenAt: String? = null,
)
data class MemoryVersion(val id: String, val version: Int, val snapshot: String, val createdAt: String)
data class PersonaItem(
    val id: String, val field: String, val value: String, val valueNormalized: String,
    val status: String, val confidence: Double, val evidenceIds: List<String>,
    val origin: String = "observed",
)
data class SeedDraft(
    val identity: String = "", val traits: List<String> = emptyList(),
    val speechStyle: String = "", val boundaries: String = "", val weakness: String = "",
    val initialAttitude: String = "", val anchors: List<String> = emptyList(),
    val userRelation: String = "",
)
data class GrowthAxisStage(val name: String = "", val desc: String = "")
data class GrowthAxis(val name: String = "", val custom: Boolean = false, val stages: List<GrowthAxisStage> = emptyList())
data class GrowthAxes(val training: GrowthAxis = GrowthAxis(), val heart: GrowthAxis = GrowthAxis(), val relation: GrowthAxis = GrowthAxis(), val guide: GrowthAxis = GrowthAxis())

data class GrowthState(
    val characterId: String = "", val age: Int? = null, val nsfwEnabled: Boolean = false,
    val anchors: List<String> = emptyList(), val relationStage: String = "初识",
    val trainingStage: String = "未服", val heartDefenseStage: String = "戒备", val canSelfGrow: Boolean = false,
    val seed: SeedDraft = SeedDraft(), val storyDays: Double = 0.0,
    val userRelation: String = "",
    val nsfwActive: Boolean = false,
    val nsfwLocked: Boolean = false,
    val growthAxes: GrowthAxes = GrowthAxes(),
    val trainingStageIndex: Int? = null,
    val heartDefenseStageIndex: Int? = null,
    val relationStageIndex: Int? = null,
    val guideStageIndex: Int? = null,
)
data class GrowthCheckupCheck(
    val id: String = "", val label: String = "", val status: String = "watch",
    val detail: String = "", val advice: String = "",
)
data class GrowthCheckupStats(
    val doneTurns: Int = 0, val normalDoneTurns: Int = 0, val theaterDoneTurns: Int = 0,
    val activeDays7d: Int = 0, val activeDays: Double = 0.0,
    val stateDefs: Int = 0, val stateChanges7d: Int = 0,
    val memories: Int = 0, val memories7d: Int = 0, val memoriesWithEvidence: Int = 0,
    val personaVersions: Int = 0, val personaItems: Int = 0,
    val personaSeedItems: Int = 0, val personaLearnedItems: Int = 0, val personaConfirmedItems: Int = 0,
    val relationScore: Double = 0.0, val relationStage: String = "",
    val storyDays: Double = 0.0,
)
data class GrowthCheckup(
    val generatedAt: String = "", val characterId: String = "", val characterName: String = "",
    val overall: String = "watch", val headline: String = "", val summary: String = "",
    val checks: List<GrowthCheckupCheck> = emptyList(),
    val stats: GrowthCheckupStats = GrowthCheckupStats(),
    val nextSteps: List<String> = emptyList(),
)
data class ConflictEvent(
    val id: String, val title: String, val detail: String = "", val status: String = "open",
    val resolution: String = "", val createdAt: String = "",
)
data class AlbumEntry(
    val id: String, val title: String, val content: String, val createdAt: String = "",
)
data class ReviewPair(val a: String, val b: String, val note: String)
data class MemoryReview(
    val duplicates: List<ReviewPair> = emptyList(),
    val contradictions: List<ReviewPair> = emptyList(),
    val supersededGroups: Int = 0, val checked: Int = 0,
)
data class UnlockStage(
    val stage: String, val unlocked: Boolean, val current: Boolean, val items: List<String>,
)
data class UnlockInfo(
    val currentStage: String = "初识", val nextStage: String? = null,
    val nextItems: List<String> = emptyList(), val stages: List<UnlockStage> = emptyList(),
)
data class AboutMe(val fields: Map<String, String> = emptyMap())
data class DiaryEntry(
    val id: String, val title: String, val content: String, val mood: String = "",
    val source: String = "manual", val createdAt: String = "", val updatedAt: String = "",
    val autoGenerated: Boolean = false, val diaryDay: String = "",
)
data class Milestone(
    val id: String, val title: String, val date: String, val recurring: Boolean = true,
    val note: String = "", val nextDate: String = "", val daysUntil: Int = 0,
)
data class Invitation(
    val id: String, val title: String, val detail: String = "", val kind: String = "invite",
    val dueAt: String? = null, val status: String = "pending", val createdAt: String = "",
)
data class AddressInfo(
    val terms: Map<String, String> = emptyMap(),
    val currentStage: String = "初识", val currentTerm: String = "",
)
data class WeeklyEvent(
    val id: String, val title: String, val detail: String, val kind: String, val createdAt: String,
)
data class WeeklyReport(
    val days: Int = 7, val relationStage: String = "初识", val trainingStage: String? = null,
    val activeGoals: Int = 0, val pausedGoals: Int = 0, val doneGoals: Int = 0,
    val averageProgress: Double = 0.0, val newMemoryCount: Int = 0,
    val newSummaryCount: Int = 0, val eventCount: Int = 0,
    val events: List<WeeklyEvent> = emptyList(), val activeGoalItems: List<GrowthGoal> = emptyList(),
    val highlights: List<String> = emptyList(),
)
data class ChapterSummary(
    val id: String, val title: String, val content: String, val source: String = "manual",
    val createdAt: String = "", val updatedAt: String = "",
)
data class CharacterState(
    val currentStatus: String = "", val lifeLine: String = "", val updatedAt: String? = null,
    val emotion: String = "", val lifeStatus: String = "", val statusSource: String = "manual",
    val location: String = "", val activity: String = "", val energy: Int = 60,
    val availability: String = "free", val manualStatus: String = "",
)

data class StorySave(
    val id: String, val name: String, val note: String = "", val messageCount: Int = 0, val createdAt: String = "",
)
data class GrowthGoal(
    val id: String, val title: String, val detail: String = "",
    val status: String = "active", val progress: Int = 0,
    val createdAt: String = "", val updatedAt: String = "",
)
data class GrowthEvent(
    val id: String, val title: String, val detail: String = "",
    val kind: String = "milestone", val memoryId: String? = null,
    val createdAt: String = "",
)
data class TrainingEvent(
    val id: String, val source: String, val field: String, val value: String,
    val intensity: Double, val outcome: String, val reason: String?, val createdAt: String,
)
data class PersonaProfile(
    val characterId: String, val profileId: String?, val version: Int,
    val items: List<PersonaItem>, val createdAt: String?,
    val changes: List<PersonaChange> = emptyList(),
    val changeCount: Int = 0,
)
data class PersonaProfileMeta(
    val id: String, val version: Int, val createdAt: String, val itemCount: Int,
    val changeCount: Int = 0,
)
/** 人格版本的一条变化记录；旧值/新值可能为 null，evidence 可为空。 */
data class PersonaChange(
    val kind: String = "", val field: String = "",
    val oldValue: String? = null, val newValue: String? = null,
    val reason: String = "",
    val evidenceMemoryIds: List<String> = emptyList(),
    val sourceTurnIds: List<String> = emptyList(),
    val evidence: List<PersonaEvidence> = emptyList(),
)
data class PersonaEvidence(
    val memoryId: String = "", val content: String = "",
    val status: String = "", val sourceTurns: List<String> = emptyList(),
)
/** 备用中转站最多 3 个；顺序即切换（回退）顺序。 */
const val MAX_PROVIDER_FALLBACKS = 3

/**
 * 备用站归一化：按选择顺序保留，去掉空白、重复项和自身，最多 [limit] 个。
 * 解析服务端 JSON 与界面勾选共用这一份规则。
 */
fun normalizeFallbackProfiles(
    raw: List<String>, selfName: String? = null, limit: Int = MAX_PROVIDER_FALLBACKS,
): List<String> {
    val out = ArrayList<String>()
    for (item in raw) {
        val n = item.trim()
        if (n.isEmpty() || n == selfName || out.contains(n)) continue
        if (out.size >= limit) break
        out.add(n)
    }
    return out
}

/** 解析 fallback_profiles 的数组元素（已从 JSON 转成列表）：只取字符串，空白/重复/自身剔除，最多 3 个。 */
fun parseFallbackProfiles(raw: List<*>, selfName: String? = null): List<String> =
    normalizeFallbackProfiles(raw.filterIsInstance<String>(), selfName)

data class ProviderChannel(
    val channel: String, val type: String, val baseUrl: String, val apiKeyEnv: String,
    val defaultModel: String, val timeoutS: Double, val supportsJsonSchema: Boolean,
    val apiKeyConfigured: Boolean,
    val stream: Boolean = true,
    val maxTokensField: String = "max_tokens",
    val reasoningPassthrough: Boolean = false,
    val extraHeaders: String = "",
    val profile: String? = null,
    val fallbackProfiles: List<String> = emptyList(),
    val thinkingDisabled: Boolean = false,
)

data class ProviderProfile(
    val name: String, val type: String, val baseUrl: String, val apiKeyEnv: String,
    val defaultModel: String, val timeoutS: Double, val supportsJsonSchema: Boolean,
    val apiKeyConfigured: Boolean, val stream: Boolean, val maxTokensField: String,
    val reasoningPassthrough: Boolean, val extraHeaders: String,
    val fallbackProfiles: List<String> = emptyList(),
    val thinkingDisabled: Boolean = false,
)

/** 任意开关值兼容 bool / 0/1 / "true"/"1"，与后端 parse_flag 一致。 */
private fun flagValue(v: Any?): Boolean = when (v) {
    is Boolean -> v
    is Number -> v.toInt() != 0
    is String -> v.trim().lowercase() in setOf("true", "1", "yes")
    else -> false
}

private fun String.takeChars(n: Int): String {
    if (isEmpty() || n <= 0) return ""
    if (codePointCount(0, length) <= n) return this
    return substring(0, offsetByCodePoints(0, n))
}

private fun String.dropChars(n: Int): String {
    if (isEmpty() || n <= 0) return this
    if (codePointCount(0, length) <= n) return ""
    return substring(offsetByCodePoints(0, n))
}

data class TavernCardInfo(
    val name: String = "", val description: String = "", val personality: String = "",
    val scenario: String = "", val firstMes: String = "", val alternateGreetings: List<String> = emptyList(),
    val mesExample: String = "", val tags: List<String> = emptyList(),
    val postHistoryInstructions: String = "", val systemPrompt: String = "",
    val creatorNotes: String = "", val creator: String = "", val characterVersion: String = "",
    val depthPrompt: String = "", val depthPromptDepth: Int = 4, val depthPromptRole: String = "system",
    val characterBook: JSONObject? = null,
)
data class TavernWorldbookInfo(val entries: Int = 0, val disabled: Int = 0)
data class TavernImportResult(
    val characterId: String = "", val name: String = "", val openings: Int = 0,
    val examples: Int = 0, val worldEntries: Int = 0,
    val worldEntriesDisabled: Int = 0, val cardSetEntries: Int = 0,
)

private fun JSONArray.toStrings(): List<String> =
    (0 until length()).mapNotNull { optString(it).takeIf { s -> s.isNotBlank() } }

private fun JSONObject.strings(key: String): List<String> = optJSONArray(key)?.toStrings() ?: emptyList()
/**
 * JSON 可空字符串字段的归一化：显式 JSON null（org.json 的 optString 可能得到字符串 "null"）
 * 与空白串都视为空，不能把 "null" 当成真实 ID 或类型。
 */
internal fun nullableJsonText(raw: String?): String? =
    raw?.takeIf { it.isNotBlank() && it != "null" }

/** 可空字段读取决策：缺字段、显式 JSON null 一律为空，其余交给 [nullableJsonText] 归一。 */
internal fun nullableJsonField(has: Boolean, isNull: Boolean, raw: String?): String? =
    if (!has || isNull) null else nullableJsonText(raw)

/** 读取可空字符串字段：缺失字段与显式 JSON null 都返回 null，不会得到字符串 "null"。 */
internal fun JSONObject.nullableString(key: String): String? =
    if (!has(key) || isNull(key)) null else nullableJsonText(optString(key))

/** 读取字符串字段：缺失字段与显式 JSON null 都返回空串，不会得到字符串 "null"。 */
internal fun JSONObject.stringOrEmpty(key: String): String =
    nullableString(key).orEmpty()

data class GroupMember(val characterId: String, val name: String, val position: Int = 0)
data class GroupMessage(
    val id: String, val groupId: String, val role: String,
    val characterId: String? = null, val characterName: String? = null,
    val content: String = "", val createdAt: String = "",
)
data class ChatGroup(
    val id: String, val name: String, val replyMode: String = "round_robin",
    val lastSpeaker: String? = null, val members: List<GroupMember> = emptyList(),
    val lastMessage: GroupMessage? = null, val updatedAt: String = "",
)
data class TheaterSession(
    val id: String, val status: String = "", val style: String = "", val stage: String = "",
    val title: String = "", val endedAt: String? = null,
)
data class Opening(
    val id: String, val title: String = "", val content: String = "",
    val sortOrder: Int = 0, val source: String = "manual",
    val createdAt: String = "", val updatedAt: String = "",
)
data class DialogueExample(
    val id: String, val title: String = "", val content: String = "",
    val sortOrder: Int = 0, val enabled: Boolean = true, val source: String = "manual",
    val createdAt: String = "", val updatedAt: String = "",
)

/** 描写程度兼容归一：subtle/standard/card 原样；旧值 explicit/detailed 及非法值映射为 card；缺失/空默认 standard。 */
internal fun normalizeSexDescription(raw: String?): String {
    val v = raw?.trim()
    return when (v) {
        "subtle", "standard", "card" -> v ?: "standard"
        null, "" -> "standard"
        else -> "card"
    }
}

/** 场景用语兼容归一：off/light/card 原样；旧值 medium/heavy 及非法值映射为 card；缺失/空默认 off。 */
internal fun normalizeObjectificationLevel(raw: String?): String {
    val v = raw?.trim()
    return when (v) {
        "off", "light", "card" -> v ?: "off"
        null, "" -> "off"
        else -> "card"
    }
}

object Models {
    fun characters(body: String): List<Character> = try {
        val arr = JSONObject(body).optJSONArray("items") ?: JSONArray()
        (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            val age = if (o.has("age") && !o.isNull("age")) o.optInt("age") else null
            Character(o.optString("id"), o.optString("name"), o.optInt("unread", 0),
                o.nullableString("last_proactive_id"), o.optBoolean("has_chat", false),
                o.nullableString("last_chat_at"), o.stringOrEmpty("gender"),
                age, o.optBoolean("nsfw_enabled", false),
                o.optBoolean("nsfw_locked", age == null || age < 18))
        }
    } catch (e: Exception) { emptyList() }

    fun nextCursor(body: String): String? = try {
        JSONObject(body).optString("next_cursor").takeIf { it.isNotBlank() && it != "null" }
    } catch (e: Exception) { null }

    fun character(body: String): Character? = try {
        val o = JSONObject(body)
        val age = if (o.has("age") && !o.isNull("age")) o.optInt("age") else null
        Character(o.optString("id"), o.optString("name"), gender = o.stringOrEmpty("gender"),
            age = age, nsfwEnabled = o.optBoolean("nsfw_enabled", false),
            nsfwLocked = o.optBoolean("nsfw_locked", age == null || age < 18),
            creator = o.stringOrEmpty("creator"), characterVersion = o.stringOrEmpty("character_version"),
            tags = o.strings("tags"), creatorNotes = o.stringOrEmpty("creator_notes"))
    } catch (e: Exception) { null }

    fun messages(body: String): List<Message> = try {
        parseMessages(JSONObject(body))
    } catch (e: Exception) { emptyList() }

    /** 已解析的响应对象直接取消息，便于聊天历史与 chat_id 共用同一次 JSON 解析。 */
    fun messages(o: JSONObject): List<Message> = try {
        parseMessages(o)
    } catch (e: Exception) { emptyList() }

    private fun parseMessages(o: JSONObject): List<Message> {
        val arr = o.optJSONArray("items") ?: JSONArray()
        return (0 until arr.length()).mapNotNull { i ->
            val item = arr.optJSONObject(i) ?: return@mapNotNull null
            Message(
                item.optString("id"), item.nullableString("chat_id"),
                item.optString("character_id"), item.optString("role"), item.optString("content"),
                item.nullableString("turn_id"),
                item.nullableString("client_msg_id"),
                item.optString("created_at"),
                item.nullableString("supersedes"),
                item.nullableString("version_group"),
                if (item.has("version_no")) item.optInt("version_no") else 1,
                structured = parseStructured(item.optJSONObject("structured")),
                proactive = item.optBoolean("proactive", false),
                proactiveRead = if (item.has("proactive_read")) item.optBoolean("proactive_read", true) else true,
                chatKind = item.nullableString("chat_kind"),
            )
        }
    }

    fun parseStructured(o: JSONObject?): ReplyStructured? {
        if (o == null) return null
        return ReplyStructured(
            scene = o.optString("scene", ""), status = o.optString("status", ""),
            thought = o.optString("thought", ""), actions = o.strings("actions"),
            messages = o.strings("messages"), options = o.strings("options"),
            hook = o.optString("hook", ""), intimate = o.optBoolean("intimate", false),
            afterglow = o.optBoolean("afterglow", false),
            mode = o.optString("mode", ""), kind = o.optString("kind", ""),
            trigger = o.optString("trigger", ""),
        )
    }

    fun worldEntries(body: String): List<WorldEntry> = try {
        val arr = JSONObject(body).optJSONArray("items") ?: JSONArray()
        (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            WorldEntry(
                o.optString("id"), o.optString("uid"), o.strings("keys"), o.optString("content"),
                o.optBoolean("constant"), o.optInt("position"), o.optInt("scan_depth"),
                o.optString("comment"), flagValue(o.opt("disabled")),
                o.strings("keysecondary"), o.optBoolean("selective", false),
                o.optInt("selective_logic", 0), o.optInt("probability", 100), o.optInt("depth", 4),
                o.optInt("insert_position", 0), o.optString("group", ""), o.optInt("group_weight", 100),
            )
        }
    } catch (e: Exception) { emptyList() }

    fun worldEntry(body: String): WorldEntry? = worldEntries("{\"items\":[$body]}").firstOrNull()

    fun memories(body: String): List<Memory> = try {
        val arr = JSONObject(body).optJSONArray("items") ?: JSONArray()
        (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            Memory(
                o.optString("id"), o.optString("type"), o.optString("content"),
                o.strings("keywords"), o.strings("aliases"), o.optString("evidence"),
                o.optDouble("confidence"), o.optString("status"), o.optDouble("importance"),
                o.strings("source_turns"), o.nullableString("supersedes"),
                o.nullableString("conflict"),
                o.optBoolean("archived"), o.optInt("independent_evidence"), o.optString("created_at"),
                o.optString("strength_word"), o.optString("perspective", "fact"),
                o.optDouble("strength", 1.0),
                o.optString("kind").takeIf { it.isNotBlank() } ?: "memory",
                o.optBoolean("forgotten", false),
                o.nullableString("forgotten_at"),
            )
        }
    } catch (e: Exception) { emptyList() }

    fun memory(body: String): Memory? = memories("{\"items\":[$body]}").firstOrNull()

    fun versions(body: String): List<MemoryVersion> = try {
        val arr = JSONObject(body).optJSONArray("items") ?: JSONArray()
        (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            MemoryVersion(o.optString("id"), o.optInt("version"),
                o.optJSONObject("snapshot")?.toString().orEmpty(), o.optString("created_at"))
        }
    } catch (e: Exception) { emptyList() }

    /** 人格版本变化数量：缺失、显式 null 或非数字都默认 0，与接口契约一致。 */
    private fun JSONObject.countOrZero(key: String): Int =
        if (!has(key) || isNull(key)) 0 else try { optInt(key, 0) } catch (e: Exception) { 0 }

    /** 人格接口的字符串数组：缺字段、null 元素、空串都直接跳过。 */
    private fun personaStringList(arr: JSONArray?): List<String> {
        if (arr == null) return emptyList()
        return (0 until arr.length()).mapNotNull { i ->
            if (arr.isNull(i)) null else arr.optString(i).takeIf { it.isNotBlank() }
        }
    }

    fun personaItems(arr: JSONArray?): List<PersonaItem> {
        if (arr == null) return emptyList()
        return (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            val confidence = if (o.has("confidence") && !o.isNull("confidence")) {
                o.optDouble("confidence", 0.0)
            } else 0.0
            PersonaItem(
                o.stringOrEmpty("id"), o.stringOrEmpty("field"), o.stringOrEmpty("value"),
                o.stringOrEmpty("value_normalized"), o.stringOrEmpty("status"), confidence,
                personaStringList(o.optJSONArray("evidence_ids")),
                o.stringOrEmpty("origin").ifBlank { "observed" },
            )
        }
    }

    private fun personaEvidenceList(arr: JSONArray?): List<PersonaEvidence> {
        if (arr == null) return emptyList()
        return (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            PersonaEvidence(
                memoryId = o.stringOrEmpty("memory_id"),
                content = o.stringOrEmpty("content"),
                status = o.stringOrEmpty("status"),
                sourceTurns = personaStringList(o.optJSONArray("source_turns")),
            )
        }
    }

    fun personaChanges(arr: JSONArray?): List<PersonaChange> {
        if (arr == null) return emptyList()
        return (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            PersonaChange(
                kind = o.stringOrEmpty("kind"),
                field = o.stringOrEmpty("field"),
                oldValue = o.nullableString("old_value"),
                newValue = o.nullableString("new_value"),
                reason = o.stringOrEmpty("reason"),
                evidenceMemoryIds = personaStringList(o.optJSONArray("evidence_memory_ids")),
                sourceTurnIds = personaStringList(o.optJSONArray("source_turn_ids")),
                evidence = personaEvidenceList(o.optJSONArray("evidence")),
            )
        }
    }

    fun persona(body: String): PersonaProfile = try {
        val o = JSONObject(body)
        PersonaProfile(o.stringOrEmpty("character_id"), o.nullableString("profile_id"),
            o.optInt("version"), personaItems(o.optJSONArray("items")),
            o.nullableString("created_at"), personaChanges(o.optJSONArray("changes")),
            o.countOrZero("change_count"))
    } catch (e: Exception) { PersonaProfile("", null, 0, emptyList(), null) }

    fun profileMetas(body: String): List<PersonaProfileMeta> = try {
        val arr = JSONObject(body).optJSONArray("items") ?: JSONArray()
        (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            PersonaProfileMeta(o.stringOrEmpty("id"), o.optInt("version"),
                o.stringOrEmpty("created_at"), o.optInt("item_count"),
                o.countOrZero("change_count"))
        }
    } catch (e: Exception) { emptyList() }

    private fun headersText(o: JSONObject): String {
        val h = o.optJSONObject("extra_headers") ?: return ""
        return h.keys().asSequence().joinToString("\n") { k -> "$k: ${h.optString(k)}" }
    }

    /** 把 JSONArray 转成 List<Any?>，供 parseFallbackProfiles 等纯函数使用。 */
    private fun JSONArray.toAnyList(): List<Any?> = (0 until length()).map { if (isNull(it)) null else opt(it) }

    fun providers(body: String): List<ProviderChannel> = try {
        val arr = JSONObject(body).optJSONArray("items") ?: JSONArray()
        (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            ProviderChannel(o.optString("channel"), o.optString("type"), o.optString("base_url"),
                o.optString("api_key_env"), o.optString("default_model"), o.optDouble("timeout_s"),
                o.optBoolean("supports_json_schema"), o.optBoolean("api_key_configured"),
                o.optBoolean("stream", true), o.optString("max_tokens_field", "max_tokens"),
                o.optBoolean("reasoning_passthrough", false), headersText(o),
                o.nullableString("profile"),
                parseFallbackProfiles(o.optJSONArray("fallback_profiles")?.toAnyList().orEmpty()),
                o.optBoolean("thinking_disabled", false))
        }
    } catch (e: Exception) { emptyList() }

    fun profiles(body: String): List<ProviderProfile> = try {
        val arr = JSONObject(body).optJSONArray("profiles") ?: JSONArray()
        (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            val name = o.optString("name")
            ProviderProfile(name, o.optString("type"), o.optString("base_url"),
                o.optString("api_key_env"), o.optString("default_model"), o.optDouble("timeout_s"),
                o.optBoolean("supports_json_schema"), o.optBoolean("api_key_configured"),
                o.optBoolean("stream", true), o.optString("max_tokens_field", "max_tokens"),
                o.optBoolean("reasoning_passthrough", false), headersText(o),
                parseFallbackProfiles(o.optJSONArray("fallback_profiles")?.toAnyList().orEmpty(), name),
                o.optBoolean("thinking_disabled", false))
        }
    } catch (e: Exception) { emptyList() }

    fun activeProfiles(body: String): Map<String, String> = try {
        val o = JSONObject(body).optJSONObject("active") ?: JSONObject()
        o.keys().asSequence().associateWith { k -> o.optString(k) }
    } catch (e: Exception) { emptyMap() }

    fun models(body: String): List<String> = try {
        val arr = JSONObject(body).optJSONArray("models") ?: JSONArray()
        (0 until arr.length()).mapNotNull { i -> arr.optString(i).takeIf { it.isNotBlank() } }
    } catch (e: Exception) { emptyList() }

    fun profile(body: String): ProviderProfile? = try {
        val o = JSONObject(body).optJSONObject("profile") ?: return null
        val name = o.optString("name")
        ProviderProfile(name, o.optString("type"), o.optString("base_url"),
            o.optString("api_key_env"), o.optString("default_model"), o.optDouble("timeout_s"),
            o.optBoolean("supports_json_schema"), o.optBoolean("api_key_configured"),
            o.optBoolean("stream", true), o.optString("max_tokens_field", "max_tokens"),
            o.optBoolean("reasoning_passthrough", false), "", // 保存后由列表刷新，不在此解析 headers
            parseFallbackProfiles(o.optJSONArray("fallback_profiles")?.toAnyList().orEmpty(), name),
            o.optBoolean("thinking_disabled", false))
    } catch (e: Exception) { null }

    fun seed(obj: JSONObject?): SeedDraft {
        if (obj == null) return SeedDraft()
        return SeedDraft(
            obj.optString("identity"), obj.strings("traits"), obj.optString("speech_style"),
            obj.optString("boundaries"), obj.optString("weakness"),
            obj.optString("initial_attitude"), obj.strings("anchors"),
            obj.optString("user_relation", ""),
        )
    }

    private fun growthAxis(obj: JSONObject?): GrowthAxis {
        if (obj == null) return GrowthAxis()
        val arr = obj.optJSONArray("stages") ?: JSONArray()
        val stages = (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            GrowthAxisStage(o.optString("name", ""), o.optString("desc", ""))
        }
        return GrowthAxis(obj.optString("name", ""), obj.optBoolean("custom", false), stages)
    }

    private fun growthAxes(obj: JSONObject?): GrowthAxes {
        if (obj == null) return GrowthAxes()
        return GrowthAxes(growthAxis(obj.optJSONObject("training")), growthAxis(obj.optJSONObject("heart")), growthAxis(obj.optJSONObject("relation")), growthAxis(obj.optJSONObject("guide")))
    }

    fun growth(body: String): GrowthState = try {
        val o = JSONObject(body)
        val nsfwEnabled = o.optBoolean("nsfw_enabled", false)
        // MF-2：nsfw_active 缺失、null 或非布尔（字符串/数字等）一律 fail-closed 为 false，不回落到 nsfwEnabled。
        val nsfwActive = strictTrueFlag(o.opt("nsfw_active"))
        GrowthState(
            o.optString("character_id"),
            if (o.isNull("age")) null else o.optInt("age"),
            nsfwEnabled, o.strings("anchors"),
            o.optString("relation_stage", "初识"), o.optString("training_stage", "未服"),
            o.optString("heart_defense_stage", "戒备"), o.optBoolean("can_self_grow"), seed(o.optJSONObject("seed")),
            o.optDouble("story_days", 0.0), o.optString("user_relation", ""),
            nsfwActive, o.optBoolean("nsfw_locked", false),
            growthAxes(o.optJSONObject("growth_axes")),
            if (o.has("training_stage_index") && !o.isNull("training_stage_index")) o.optInt("training_stage_index") else null,
            if (o.has("heart_defense_stage_index") && !o.isNull("heart_defense_stage_index")) o.optInt("heart_defense_stage_index") else null,
            if (o.has("relation_stage_index") && !o.isNull("relation_stage_index")) o.optInt("relation_stage_index") else null,
            if (o.has("guide_stage_index") && !o.isNull("guide_stage_index")) o.optInt("guide_stage_index") else null,
        )
    } catch (e: Exception) { GrowthState() }

    /** 成长体检：缺字段/空数组/非法 JSON 安全兜底，未知 status 归一为 watch。 */
    fun growthCheckup(body: String): GrowthCheckup {
        return try {
            val parsed = GrowthCheckupJson.parse(body) as? Map<*, *>
            if (parsed == null) GrowthCheckup() else parseGrowthCheckup(parsed)
        } catch (e: Exception) {
            GrowthCheckup()
        }
    }

    fun conflicts(body: String): List<ConflictEvent> = try {
        val arr = JSONObject(body).optJSONArray("items") ?: JSONArray()
        (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            ConflictEvent(o.optString("id"), o.optString("title"), o.optString("detail"),
                o.optString("status", "open"), o.optString("resolution"), o.optString("created_at"))
        }
    } catch (e: Exception) { emptyList() }

    fun album(body: String): List<AlbumEntry> = try {
        val arr = JSONObject(body).optJSONArray("items") ?: JSONArray()
        (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            AlbumEntry(o.optString("id"), o.optString("title"), o.optString("content"),
                o.optString("created_at"))
        }
    } catch (e: Exception) { emptyList() }

    fun memoryReview(body: String): MemoryReview = try {
        val o = JSONObject(body)
        fun pairs(key: String): List<ReviewPair> {
            val arr = o.optJSONArray(key) ?: JSONArray()
            return (0 until arr.length()).mapNotNull { i ->
                val p = arr.optJSONObject(i) ?: return@mapNotNull null
                val a = p.optJSONObject("a")?.optString("content").orEmpty()
                val b = p.optJSONObject("b")?.optString("content").orEmpty()
                val note = if (key == "duplicates") "相似度 ${p.optDouble("similarity", 0.0)}"
                else "共同关键词：" + (p.optJSONArray("shared_keywords")?.let { kw ->
                    (0 until kw.length()).joinToString("、") { kw.optString(it) }
                } ?: "")
                ReviewPair(a, b, note)
            }
        }
        val groups = o.optJSONArray("superseded_groups")
        MemoryReview(pairs("duplicates"), pairs("contradictions"), groups?.length() ?: 0,
            o.optInt("checked"))
    } catch (e: Exception) { MemoryReview() }

    fun unlocks(body: String): UnlockInfo = try {
        val o = JSONObject(body)
        val arr = o.optJSONArray("stages") ?: JSONArray()
        val stages = (0 until arr.length()).mapNotNull { i ->
            val s = arr.optJSONObject(i) ?: return@mapNotNull null
            val items = s.optJSONArray("items") ?: JSONArray()
            UnlockStage(s.optString("stage"), s.optBoolean("unlocked"),
                s.optBoolean("current"), (0 until items.length()).map { items.optString(it) })
        }
        val nextItems = o.optJSONArray("next_items") ?: JSONArray()
        UnlockInfo(o.optString("current_stage", "初识"), o.nullableString("next_stage"),
            (0 until nextItems.length()).map { nextItems.optString(it) }, stages)
    } catch (e: Exception) { UnlockInfo() }

    fun aboutMe(body: String): AboutMe = try {
        val fields = JSONObject(body).optJSONObject("fields") ?: JSONObject()
        AboutMe(fields.keys().asSequence().associateWith { fields.optString(it) })
    } catch (e: Exception) { AboutMe() }

    fun diaries(body: String): List<DiaryEntry> = try {
        val arr = JSONObject(body).optJSONArray("items") ?: JSONArray()
        (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            DiaryEntry(o.optString("id"), o.optString("title"), o.optString("content"),
                o.optString("mood"), o.optString("source", "manual"),
                o.optString("created_at"), o.optString("updated_at"),
                o.optBoolean("auto_generated", false), o.optString("diary_day", ""))
        }
    } catch (e: Exception) { emptyList() }

    fun milestones(body: String): List<Milestone> = try {
        val arr = JSONObject(body).optJSONArray("items") ?: JSONArray()
        (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            Milestone(o.optString("id"), o.optString("title"), o.optString("date"),
                o.optBoolean("recurring", true), o.optString("note"),
                o.optString("next_date"), o.optInt("days_until"))
        }
    } catch (e: Exception) { emptyList() }

    fun invitations(body: String): List<Invitation> = try {
        val arr = JSONObject(body).optJSONArray("items") ?: JSONArray()
        (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            Invitation(o.optString("id"), o.optString("title"), o.optString("detail"),
                o.optString("kind", "invite"), o.nullableString("due_at"),
                o.optString("status", "pending"), o.optString("created_at"))
        }
    } catch (e: Exception) { emptyList() }

    fun addressInfo(body: String): AddressInfo = try {
        val o = JSONObject(body)
        val arr = o.optJSONArray("items") ?: JSONArray()
        val terms = mutableMapOf<String, String>()
        for (i in 0 until arr.length()) {
            val item = arr.optJSONObject(i) ?: continue
            val stage = item.optString("stage")
            if (stage.isNotBlank()) terms[stage] = item.optString("term")
        }
        AddressInfo(terms, o.optString("current_stage", "初识"), o.optString("current_term"))
    } catch (e: Exception) { AddressInfo() }

    fun weeklyReport(body: String): WeeklyReport = try {
        val o = JSONObject(body)
        val gc = o.optJSONObject("goal_counts") ?: JSONObject()
        val events = (o.optJSONArray("events") ?: JSONArray()).let { arr ->
            (0 until arr.length()).mapNotNull { i ->
                val e = arr.optJSONObject(i) ?: return@mapNotNull null
                WeeklyEvent(e.optString("id"), e.optString("title"), e.optString("detail"),
                    e.optString("kind"), e.optString("created_at"))
            }
        }
        val active = (o.optJSONArray("active_goals") ?: JSONArray()).let { arr ->
            (0 until arr.length()).mapNotNull { i ->
                val g = arr.optJSONObject(i) ?: return@mapNotNull null
                GrowthGoal(g.optString("id"), g.optString("title"), g.optString("detail"),
                    g.optString("status", "active"), g.optInt("progress", 0),
                    g.optString("created_at"), g.optString("updated_at"))
            }
        }
        WeeklyReport(
            o.optInt("days", 7), o.optString("relation_stage", "初识"),
            o.nullableString("training_stage"), gc.optInt("active"), gc.optInt("paused"),
            gc.optInt("done"), o.optDouble("average_active_goal_progress", 0.0),
            o.optInt("new_memory_count"), o.optInt("new_summary_count"), o.optInt("event_count"),
            events, active, o.optJSONArray("highlights").let { arr ->
                if (arr == null) emptyList() else (0 until arr.length()).map { arr.optString(it) }
            },
        )
    } catch (e: Exception) { WeeklyReport() }

    fun summaries(body: String): List<ChapterSummary> = try {
        val arr = JSONObject(body).optJSONArray("items") ?: JSONArray()
        (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            ChapterSummary(o.optString("id"), o.optString("title"), o.optString("content"),
                o.optString("source", "manual"), o.optString("created_at"), o.optString("updated_at"))
        }
    } catch (e: Exception) { emptyList() }

    fun characterState(body: String): CharacterState = try {
        val o = JSONObject(body)
        CharacterState(o.optString("current_status"), o.optString("life_line"),
            o.nullableString("updated_at"), o.optString("emotion"), o.optString("life_status"),
            o.optString("status_source", "manual"), o.optString("location"), o.optString("activity"),
            o.optInt("energy", 60), o.optString("availability", "free"),
            o.stringOrEmpty("manual_status"))
    } catch (e: Exception) { CharacterState() }

    fun growthGoals(body: String): List<GrowthGoal> = try {
        val arr = JSONObject(body).optJSONArray("items") ?: JSONArray()
        (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            GrowthGoal(o.optString("id"), o.optString("title"), o.optString("detail"),
                o.optString("status", "active"), o.optInt("progress", 0),
                o.optString("created_at"), o.optString("updated_at"))
        }
    } catch (e: Exception) { emptyList() }

    fun growthEvents(body: String): List<GrowthEvent> = try {
        val arr = JSONObject(body).optJSONArray("items") ?: JSONArray()
        (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            GrowthEvent(o.optString("id"), o.optString("title"), o.optString("detail"),
                o.optString("kind", "milestone"), o.nullableString("memory_id"),
                o.optString("created_at"))
        }
    } catch (e: Exception) { emptyList() }

    fun seedDraft(body: String): SeedDraft? = try {
        seed(JSONObject(body).optJSONObject("seed"))
    } catch (e: Exception) { null }

    fun trainingEvents(body: String): List<TrainingEvent> = try {
        val arr = JSONObject(body).optJSONArray("items") ?: JSONArray()
        (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            TrainingEvent(o.optString("id"), o.optString("source"), o.optString("target_field"),
                o.optString("target_value"), o.optDouble("intensity", 1.0),
                o.optString("outcome"), o.nullableString("reason"),
                o.optString("created_at"))
        }
    } catch (e: Exception) { emptyList() }

    fun messageFromBody(body: String): Message? = try {
        messages("{\"items\":[${body}]}").firstOrNull()
    } catch (e: Exception) { null }

    fun message(body: String, key: String): String = try {
        val o = JSONObject(body)
        if (!o.has(key) || o.isNull(key)) "" else o.optString(key)
    } catch (e: Exception) { "" }

    /** 读取 /health 响应的后端版本；缺失、为空或 JSON null 时返回 null（界面不显示该行）。 */
    fun healthVersion(body: String): String? = try {
        val o = JSONObject(body)
        if (!o.has("version") || o.isNull("version")) null
        else o.optString("version").trim().takeIf { it.isNotEmpty() && !it.equals("null", ignoreCase = true) }
    } catch (e: Exception) { null }

    fun appSettings(body: String): AppSettings = try {
        val o = JSONObject(body)
        AppSettings(
            o.optBoolean("nsfw_global_enabled", false),
            o.optString("nsfw_jailbreak_mode", "standard").ifBlank { "standard" },
            o.optString("nsfw_profanity_level", "off"),
            normalizeSexDescription(o.optString("nsfw_sex_description", "standard")),
            normalizeObjectificationLevel(o.optString("nsfw_objectification_level", "off")),
            o.optString("nsfw_profanity_words", ""),
            o.optString("nsfw_objectification_words", ""),
            o.optBoolean("auto_intimate_enabled", true),
            o.optString("adult_training_label", "默契").let { if (it in listOf("默契", "驯服", "臣服")) it else "默契" },
            o.optJSONObject("memory_extract_alert")?.let {
                MemoryExtractAlert.of(it.optInt("fail_count", 0), it.optInt("released_turns", 0), it.optString("last_error"), it.optString("last_job_id"))
            },
        )
    } catch (e: Exception) { AppSettings() }

    fun proactiveSettings(body: String): ProactiveSettings = try {
        val o = JSONObject(body)
        ProactiveSettings(o.optString("character_id"), o.optBoolean("enabled", false),
            o.optString("frequency", "normal"), o.optString("quiet_start", "23:00"),
            o.optString("quiet_end", "08:00"), o.optBoolean("paused", false),
            o.optInt("unread", 0))
    } catch (e: Exception) { ProactiveSettings() }

    fun storySaves(body: String): List<StorySave> = try {
        val arr = JSONObject(body).optJSONArray("items") ?: JSONArray()
        (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            StorySave(o.optString("id"), o.optString("name"), o.optString("note"),
                o.optInt("message_count", 0), o.optString("created_at"))
        }
    } catch (e: Exception) { emptyList() }

    fun triggerProactiveMessage(body: String): String = try {
        JSONObject(body).optString("content")
    } catch (e: Exception) { "" }

    private fun parseUserPersona(o: JSONObject?): UserPersona? {
        if (o == null) return null
        val id = o.optString("id")
        val name = o.optString("name")
        if (id.isBlank() || name.isBlank()) return null
        return UserPersona(id, name, o.optString("description"))
    }

    fun userPersonas(body: String): List<UserPersona> = try {
        val arr = JSONObject(body).optJSONArray("items") ?: JSONArray()
        (0 until arr.length()).mapNotNull { i -> parseUserPersona(arr.optJSONObject(i)) }
    } catch (e: Exception) { emptyList() }

    /** 解析 {"persona": {...} | null}：单条创建/更新、角色当前身份接口都用这个。 */
    fun userPersona(body: String): UserPersona? = try {
        parseUserPersona(JSONObject(body).optJSONObject("persona"))
    } catch (e: Exception) { null }

    private fun parseGroupMember(o: JSONObject?) = o?.let {
        GroupMember(it.optString("character_id"), it.optString("name"), it.optInt("position"))
    }
    private fun parseGroupMessage(o: JSONObject?) = o?.let {
        GroupMessage(it.optString("id"), it.optString("group_id"), it.optString("role"),
            it.nullableString("character_id"), it.nullableString("character_name"),
            it.optString("content"), it.optString("created_at"))
    }
    private fun parseGroup(o: JSONObject?): ChatGroup? {
        if (o == null) return null
        val id = o.optString("id"); if (id.isBlank()) return null
        val members = mutableListOf<GroupMember>()
        o.optJSONArray("members")?.let { arr -> for (i in 0 until arr.length()) parseGroupMember(arr.optJSONObject(i))?.let { members.add(it) } }
        val last = o.optJSONObject("last_message")?.let { parseGroupMessage(it) }
        return ChatGroup(id, o.optString("name", "群聊"), o.optString("reply_mode", "round_robin"),
            o.nullableString("last_speaker"), members, last, o.optString("updated_at"))
    }
    fun groups(body: String): List<ChatGroup> = try {
        val arr = JSONObject(body).optJSONArray("items") ?: JSONArray()
        (0 until arr.length()).mapNotNull { parseGroup(arr.optJSONObject(it)) }
    } catch (e: Exception) { emptyList() }
    fun group(body: String): ChatGroup? = try { parseGroup(JSONObject(body)) } catch (e: Exception) { null }
    fun groupFromSend(body: String): ChatGroup? = try { parseGroup(JSONObject(body).optJSONObject("group")) } catch (e: Exception) { null }
    fun groupMessages(body: String): List<GroupMessage> = try {
        val arr = JSONObject(body).optJSONArray("items") ?: JSONArray()
        (0 until arr.length()).mapNotNull { parseGroupMessage(arr.optJSONObject(it)) }
    } catch (e: Exception) { emptyList() }

    fun theaterSessions(body: String): List<TheaterSession> = try {
        val arr = JSONObject(body).optJSONArray("items") ?: JSONArray()
        (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            val id = o.optString("id")
            if (id.isBlank()) return@mapNotNull null
            TheaterSession(
                id, o.optString("theater_status"), o.optString("style"),
                o.optString("stage"), o.optString("title"),
                if (o.isNull("ended_at")) null else o.optString("ended_at").takeIf { it.isNotBlank() },
            )
        }
    } catch (e: Exception) { emptyList() }

    private fun parseOpening(o: JSONObject?): Opening? {
        if (o == null) return null
        val id = o.optString("id"); if (id.isBlank()) return null
        return Opening(
            id, o.optString("title"), o.optString("content"),
            o.optInt("sort_order", 0), o.optString("source", "manual"),
            o.optString("created_at"), o.optString("updated_at"),
        )
    }

    fun openings(body: String): List<Opening> = try {
        val arr = JSONObject(body).optJSONArray("items") ?: JSONArray()
        (0 until arr.length()).mapNotNull { i -> parseOpening(arr.optJSONObject(i)) }
    } catch (e: Exception) { emptyList() }

    fun opening(body: String): Opening? = try { parseOpening(JSONObject(body)) } catch (e: Exception) { null }

    private fun parseDialogueExample(o: JSONObject?): DialogueExample? {
        if (o == null) return null
        val id = o.optString("id"); if (id.isBlank()) return null
        // enabled 兼容后端返回 bool 或 0/1。
        val enabled = when (val raw = o.opt("enabled")) {
            is Boolean -> raw
            is Number -> raw.toInt() != 0
            is String -> raw.trim() == "1" || raw.trim().equals("true", ignoreCase = true)
            else -> true
        }
        return DialogueExample(
            id, o.optString("title"), o.optString("content"),
            o.optInt("sort_order", 0), enabled, o.optString("source", "manual"),
            o.optString("created_at"), o.optString("updated_at"),
        )
    }

    fun dialogueExamples(body: String): List<DialogueExample> = try {
        val arr = JSONObject(body).optJSONArray("items") ?: JSONArray()
        (0 until arr.length()).mapNotNull { i -> parseDialogueExample(arr.optJSONObject(i)) }
    } catch (e: Exception) { emptyList() }

    fun dialogueExample(body: String): DialogueExample? = try { parseDialogueExample(JSONObject(body)) } catch (e: Exception) { null }

    // ---- 酒馆角色卡 / 世界书导入（本地解析只用于预览；发请求时仍用原始 JSON 对象） ----

    private fun cardDataObject(card: JSONObject): JSONObject {
        val data = card.optJSONObject("data")
        return if (data != null && (card.has("spec") || card.has("spec_version") || !card.has("name"))) data else card
    }

    private fun rawString(o: JSONObject, key: String): String =
        if (!o.has(key) || o.isNull(key)) "" else o.optString(key, "").trim()

    private fun bookObject(raw: Any?): JSONObject? = when (raw) {
        is JSONObject -> raw
        is JSONArray -> JSONObject().put("entries", raw)
        else -> null
    }

    /** 解析角色卡（V2 的 data 或 V1 顶层字段），供导入预览与请求使用。 */
    fun tavernCardInfo(card: JSONObject): TavernCardInfo {
        val data = cardDataObject(card)
        fun strArray(key: String): List<String> = data.optJSONArray(key)?.let { arr ->
            (0 until arr.length()).mapNotNull { i ->
                if (arr.isNull(i)) null else arr.optString(i, "").trim().takeIf { it.isNotEmpty() }
            }
        } ?: emptyList()
        val depthObj = data.optJSONObject("extensions")?.optJSONObject("depth_prompt")
        return TavernCardInfo(
            name = rawString(data, "name"),
            description = rawString(data, "description"),
            personality = rawString(data, "personality"),
            scenario = rawString(data, "scenario"),
            firstMes = rawString(data, "first_mes"),
            alternateGreetings = strArray("alternate_greetings"),
            mesExample = rawString(data, "mes_example"),
            tags = strArray("tags"),
            postHistoryInstructions = rawString(data, "post_history_instructions"),
            systemPrompt = rawString(data, "system_prompt"),
            creatorNotes = rawString(data, "creator_notes"),
            creator = rawString(data, "creator"),
            characterVersion = rawString(data, "character_version"),
            depthPrompt = if (depthObj == null) "" else rawString(depthObj, "prompt"),
            depthPromptDepth = depthObj?.optInt("depth", 4) ?: 4,
            depthPromptRole = TavernImportPolicy.normalizeDepthRole(if (depthObj == null) "" else rawString(depthObj, "role")),
            characterBook = bookObject(data.opt("character_book")),
        )
    }

    /** 世界书条目数与停用数；entries 兼容 dict 与 array。 */
    fun tavernWorldbookInfo(book: JSONObject?): TavernWorldbookInfo {
        if (book == null) return TavernWorldbookInfo()
        val entriesRaw = book.opt("entries")
        val items: List<JSONObject> = when (entriesRaw) {
            is JSONObject -> entriesRaw.keys().asSequence().mapNotNull { entriesRaw.optJSONObject(it) }.toList()
            is JSONArray -> (0 until entriesRaw.length()).mapNotNull { entriesRaw.optJSONObject(it) }
            else -> emptyList()
        }
        val disabled = items.count { e ->
            val raw = if (e.has("disable")) e.opt("disable") else e.opt("disabled")
            flagValue(raw)
        }
        return TavernWorldbookInfo(items.size, disabled)
    }

    fun tavernCardOpeningCount(info: TavernCardInfo): Int =
        (if (info.firstMes.isBlank()) 0 else 1) + info.alternateGreetings.size

    fun tavernCardExampleCount(info: TavernCardInfo): Int {
        val raw = info.mesExample.trim()
        if (raw.isEmpty()) return 0
        return if (raw.contains("<START>")) raw.split("<START>").count { it.trim().isNotEmpty() } else 1
    }

    /** 与后端 split_card_set_chunks / 字段取舍保持一致，用于预览卡设定拆条数。 */
    fun tavernCardSetCount(card: JSONObject): Int {
        val info = tavernCardInfo(card)
        val rest = info.description.dropChars(600)
        // 仅“人物描述续写 + 场景”仍拆成关键词绿灯条目；作者备注只展示，系统提示常驻，深度提示单独深度插入。
        val sections = listOf(rest, info.scenario)
            .filter { it.trim().isNotEmpty() }
        return sections.sumOf { splitCardSetChunks(it, 800).size }
    }

    private fun splitCardSetChunks(text: String, maxChars: Int): List<String> {
        val chunks = ArrayList<String>()
        var cur = StringBuilder()
        var curLen = 0
        for (line in text.split('\n')) {
            val p = line.trim()
            if (p.isEmpty()) continue
            val plen = p.codePointCount(0, p.length)
            if (plen > maxChars) {
                if (curLen > 0) { chunks.add(cur.toString()); cur = StringBuilder(); curLen = 0 }
                var rest = p
                while (rest.isNotEmpty()) {
                    chunks.add(rest.takeChars(maxChars))
                    rest = rest.dropChars(maxChars)
                }
                continue
            }
            if (curLen == 0) { cur.append(p); curLen = plen }
            else if (curLen + 1 + plen <= maxChars) { cur.append('\n').append(p); curLen += 1 + plen }
            else { chunks.add(cur.toString()); cur = StringBuilder(); curLen = 0; cur.append(p); curLen = plen }
        }
        if (curLen > 0) chunks.add(cur.toString())
        return chunks
    }

    fun tavernImportResult(body: String): TavernImportResult? = try {
        val o = JSONObject(body)
        TavernImportResult(
            o.optString("character_id", ""), o.optString("name", ""),
            o.optInt("openings", 0), o.optInt("examples", 0),
            o.optInt("world_entries", 0), o.optInt("world_entries_disabled", 0),
            o.optInt("card_set_entries", 0),
        )
    } catch (e: Exception) { null }

}
