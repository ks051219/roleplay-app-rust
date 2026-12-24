package com.dragon.roleplay.data

import com.dragon.roleplay.core.ApiClient
import com.dragon.roleplay.core.ApiResult
import org.json.JSONArray
import org.json.JSONObject
import okhttp3.Call

internal fun growthCheckupPath(characterId: String): String =
    "/api/characters/$characterId/growth/checkup"

/** 唯一的网络出口：所有路径与 API.md v3.3 对齐；本层不做任何业务判定。 */
class Api(private val client: ApiClient) {
    private fun q(vararg pairs: Pair<String, String?>): String = pairs
        .filter { it.second != null }
        .joinToString("&", prefix = "?") { (k, v) -> "$k=${java.net.URLEncoder.encode(v, "UTF-8")}" }
        .let { if (it == "?") "" else it }

    suspend fun health(): ApiResult = client.execute("GET", "/health")

    suspend fun login(username: String, password: String): ApiResult = client.execute(
        "POST", "/api/auth/login", ApiClient.jsonBody("username" to username, "password" to password)
    )

    suspend fun characters(limit: Int = 50): ApiResult = client.execute("GET", "/api/characters?limit=$limit")

    /** 读取单个角色详情（含导入角色卡的作者、版本、全部标签与作者备注）。 */
    suspend fun character(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId")

    /** 读取角色卡后置指令（PHI）与年龄锁定状态。 */
    suspend fun postHistory(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/post-history")

    /** 保存角色卡后置指令原文（空串清空）；只改 PHI 独立字段。 */
    suspend fun patchPostHistory(characterId: String, postHistoryInstructions: String): ApiResult {
        val body = JSONObject().apply { put("post_history_instructions", postHistoryInstructions) }
        return client.execute("PATCH", "/api/characters/$characterId/post-history", body.toString())
    }

    /** 后端 POST /api/characters 必带 gender（女 / 男 / 其他）。 */
    suspend fun createCharacter(name: String, gender: String): ApiResult = client.execute(
        "POST", "/api/characters", ApiClient.jsonBody("name" to name, "gender" to gender)
    )

    suspend fun deleteCharacter(characterId: String): ApiResult =
        client.execute("DELETE", "/api/characters/$characterId")

    /** gender 为可选字段：为空时不写入 JSON，非空时原样带上。 */
    suspend fun seedDraft(description: String, relation: String = "", gender: String = ""): ApiResult {
        val body = JSONObject().apply {
            put("description", description)
            put("relation", relation)
            if (gender.isNotBlank()) put("gender", gender)
        }
        return client.execute("POST", "/api/characters/seed-draft", body.toString(), longRunning = true)
    }

    private fun seedJson(seed: SeedDraft): JSONObject = JSONObject().apply {
        put("identity", seed.identity)
        put("traits", JSONArray(seed.traits))
        put("speech_style", seed.speechStyle)
        put("boundaries", seed.boundaries)
        put("weakness", seed.weakness)
        put("initial_attitude", seed.initialAttitude)
        put("user_relation", seed.userRelation)
        put("anchors", JSONArray(seed.anchors))
    }

    suspend fun createCharacterWithSeed(name: String, age: Int, seed: SeedDraft, gender: String): ApiResult {
        val body = JSONObject().apply {
            put("name", name); put("age", age); put("seed", seedJson(seed)); put("gender", gender)
        }
        return client.execute("POST", "/api/characters", body.toString())
    }

    private fun structuredProfileBody(
        name: String, age: Int, gender: String, relation: String, profession: String,
        personalities: List<String>, supplement: String,
    ): JSONObject = JSONObject().apply {
        if (name.isNotBlank()) put("name", name.trim())
        if (age in 1..130) put("age", age)
        if (gender.isNotBlank()) put("gender", gender)
        put("relation", relation.trim())
        put("profession", profession.trim())
        put("personalities", JSONArray(personalities.map { it.trim() }.filter { it.isNotEmpty() }.distinct().take(3)))
        put("supplement", supplement.trim())
    }

    suspend fun seedDraftV2(
        name: String, age: Int, gender: String, relation: String, profession: String,
        personalities: List<String>, supplement: String,
    ): ApiResult = client.execute(
        "POST", "/api/characters/seed-draft",
        structuredProfileBody(name, age, gender, relation, profession, personalities, supplement).toString(),
        longRunning = true,
    )

    suspend fun generateSeedName(
        name: String, age: Int, gender: String, relation: String, profession: String,
        personalities: List<String>, supplement: String,
    ): ApiResult = client.execute(
        "POST", "/api/characters/seed-name",
        structuredProfileBody(name, age, gender, relation, profession, personalities, supplement).toString(),
        longRunning = true,
    )

    suspend fun seedInspirations(
        name: String, age: Int, gender: String, relation: String, profession: String,
        personalities: List<String>, supplement: String, count: Int = 3,
    ): ApiResult = client.execute(
        "POST", "/api/characters/seed-inspirations",
        structuredProfileBody(name, age, gender, relation, profession, personalities, supplement)
            .put("count", count.coerceIn(1, 3)).toString(),
        longRunning = true,
    )

    suspend fun regenerateSeedField(
        field: String, seed: SeedDraft, index: Int? = null, currentValue: String? = null,
    ): ApiResult {
        val body = JSONObject().apply {
            put("field", field)
            put("seed", seedJson(seed))
            if (index != null) put("index", index)
            if (!currentValue.isNullOrBlank()) put("current_value", currentValue)
        }
        return client.execute("POST", "/api/characters/seed-regenerate", body.toString(), longRunning = true)
    }

    suspend fun patchCharacter(characterId: String, nsfwEnabled: Boolean? = null, age: Int? = null): ApiResult {
        val body = JSONObject().apply {
            if (nsfwEnabled != null) put("nsfw_enabled", nsfwEnabled)
            if (age != null) put("age", age)
        }
        return client.execute("PATCH", "/api/characters/$characterId", body.toString())
    }

    suspend fun settings(): ApiResult = client.execute("GET", "/api/settings")

    suspend fun patchSettings(
        nsfwGlobalEnabled: Boolean? = null, nsfwJailbreakMode: String? = null,
        profanityLevel: String? = null, sexDescription: String? = null,
        objectificationLevel: String? = null, profanityWords: String? = null,
        objectificationWords: String? = null, autoIntimate: Boolean? = null,
        adultTrainingLabel: String? = null,
    ): ApiResult {
        val body = JSONObject().apply {
            if (nsfwGlobalEnabled != null) put("nsfw_global_enabled", nsfwGlobalEnabled)
            if (nsfwJailbreakMode != null) put("nsfw_jailbreak_mode", nsfwJailbreakMode)
            if (profanityLevel != null) put("nsfw_profanity_level", profanityLevel)
            if (sexDescription != null) put("nsfw_sex_description", sexDescription)
            if (objectificationLevel != null) put("nsfw_objectification_level", objectificationLevel)
            if (profanityWords != null) put("nsfw_profanity_words", profanityWords)
            if (objectificationWords != null) put("nsfw_objectification_words", objectificationWords)
            if (autoIntimate != null) put("auto_intimate_enabled", autoIntimate)
            if (adultTrainingLabel != null) put("adult_training_label", adultTrainingLabel)
        }
        return client.execute("PATCH", "/api/settings", body.toString())
    }

    suspend fun changePassword(currentPassword: String, newPassword: String): ApiResult =
        client.execute("POST", "/api/auth/change-password",
            ApiClient.jsonBody("current_password" to currentPassword, "new_password" to newPassword))

    suspend fun proactiveSettings(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/proactive")

    suspend fun patchProactiveSettings(characterId: String, body: String): ApiResult =
        client.execute("PATCH", "/api/characters/$characterId/proactive", body)

    suspend fun markProactiveRead(characterId: String): ApiResult =
        client.execute("POST", "/api/chat/$characterId/proactive/read")

    suspend fun userPersonas(): ApiResult = client.execute("GET", "/api/user-personas")

    suspend fun createUserPersona(name: String, description: String): ApiResult =
        client.execute("POST", "/api/user-personas",
            ApiClient.jsonBody("name" to name, "description" to description))

    suspend fun updateUserPersona(id: String, name: String?, description: String?): ApiResult {
        val body = JSONObject()
        if (name != null) body.put("name", name)
        if (description != null) body.put("description", description)
        return client.execute("PATCH", "/api/user-personas/$id", body.toString())
    }

    suspend fun deleteUserPersona(id: String): ApiResult =
        client.execute("DELETE", "/api/user-personas/$id")

    suspend fun characterPersona(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/user-persona")

    suspend fun setCharacterPersona(characterId: String, personaId: String?): ApiResult {
        val body = JSONObject().put("persona_id", personaId ?: JSONObject.NULL).toString()
        return client.execute("PUT", "/api/characters/$characterId/user-persona", body)
    }

    suspend fun setRelation(characterId: String, stage: String, userRelation: String): ApiResult {
        val body = JSONObject().apply {
            put("stage", stage)
            put("user_relation", userRelation)
        }
        return client.execute("POST", "/api/characters/$characterId/growth/relation", body.toString())
    }

    /** 只修改“与你的关系”标签，不传 stage，不会改动角色感情阶段或分数。 */
    suspend fun setUserRelation(characterId: String, userRelation: String): ApiResult {
        val body = JSONObject().apply {
            put("user_relation", userRelation)
        }
        return client.execute("POST", "/api/characters/$characterId/growth/relation", body.toString())
    }

    suspend fun clearChat(characterId: String, clearMemories: Boolean = false): ApiResult =
        client.execute("DELETE", "/api/characters/$characterId/chat" +
            (if (clearMemories) "?clear_memories=true" else ""))

    suspend fun conflicts(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/conflicts")

    suspend fun createConflict(characterId: String, title: String, detail: String): ApiResult =
        client.execute("POST", "/api/characters/$characterId/conflicts",
            ApiClient.jsonBody("title" to title, "detail" to detail))

    suspend fun updateConflict(characterId: String, conflictId: String, status: String,
                               resolution: String): ApiResult =
        client.execute("PATCH", "/api/characters/$characterId/conflicts/$conflictId",
            JSONObject().put("status", status).put("resolution", resolution).toString())

    suspend fun deleteConflict(characterId: String, conflictId: String): ApiResult =
        client.execute("DELETE", "/api/characters/$characterId/conflicts/$conflictId")

    suspend fun album(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/album")

    suspend fun createAlbum(characterId: String, title: String, content: String,
                            sourceMessageId: String? = null): ApiResult {
        val body = JSONObject().put("title", title).put("content", content)
        if (sourceMessageId != null) body.put("source_message_id", sourceMessageId)
        return client.execute("POST", "/api/characters/$characterId/album", body.toString())
    }

    suspend fun deleteAlbum(characterId: String, albumId: String): ApiResult =
        client.execute("DELETE", "/api/characters/$characterId/album/$albumId")

    suspend fun memoryReview(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/memories/review")

    suspend fun growthUnlocks(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/growth/unlocks")

    suspend fun aboutMe(): ApiResult = client.execute("GET", "/api/settings/about-me")

    suspend fun setAboutMe(fields: Map<String, String>): ApiResult {
        val body = JSONObject().apply { fields.forEach { (k, v) -> put(k, v) } }
        return client.execute("PUT", "/api/settings/about-me", body.toString())
    }

    suspend fun diaries(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/diaries")

    suspend fun createDiary(characterId: String, title: String, content: String, mood: String): ApiResult =
        client.execute("POST", "/api/characters/$characterId/diaries",
            JSONObject().put("title", title).put("content", content).put("mood", mood).toString())

    suspend fun updateDiary(characterId: String, diaryId: String, title: String, content: String,
                            mood: String): ApiResult =
        client.execute("PATCH", "/api/characters/$characterId/diaries/$diaryId",
            JSONObject().put("title", title).put("content", content).put("mood", mood).toString())

    suspend fun deleteDiary(characterId: String, diaryId: String): ApiResult =
        client.execute("DELETE", "/api/characters/$characterId/diaries/$diaryId")

    suspend fun generateDiary(characterId: String): ApiResult =
        client.execute("POST", "/api/characters/$characterId/diaries/generate", longRunning = true)

    suspend fun milestones(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/milestones")

    suspend fun createMilestone(characterId: String, title: String, date: String, recurring: Boolean,
                                note: String): ApiResult =
        client.execute("POST", "/api/characters/$characterId/milestones",
            JSONObject().put("title", title).put("date", date).put("recurring", recurring)
                .put("note", note).toString())

    suspend fun updateMilestone(characterId: String, milestoneId: String, title: String, date: String,
                                recurring: Boolean, note: String): ApiResult =
        client.execute("PATCH", "/api/characters/$characterId/milestones/$milestoneId",
            JSONObject().put("title", title).put("date", date).put("recurring", recurring)
                .put("note", note).toString())

    suspend fun deleteMilestone(characterId: String, milestoneId: String): ApiResult =
        client.execute("DELETE", "/api/characters/$characterId/milestones/$milestoneId")

    suspend fun invitations(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/invitations")

    suspend fun createInvitation(characterId: String, title: String, detail: String, kind: String): ApiResult =
        client.execute("POST", "/api/characters/$characterId/invitations",
            JSONObject().put("title", title).put("detail", detail).put("kind", kind).toString())

    suspend fun updateInvitation(characterId: String, invitationId: String, status: String): ApiResult =
        client.execute("PATCH", "/api/characters/$characterId/invitations/$invitationId",
            JSONObject().put("status", status).toString())

    suspend fun deleteInvitation(characterId: String, invitationId: String): ApiResult =
        client.execute("DELETE", "/api/characters/$characterId/invitations/$invitationId")

    suspend fun summaries(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/summaries")

    suspend fun createSummary(characterId: String, title: String, content: String): ApiResult =
        client.execute("POST", "/api/characters/$characterId/summaries",
            ApiClient.jsonBody("title" to title, "content" to content))

    suspend fun updateSummary(characterId: String, summaryId: String, title: String? = null,
                              content: String? = null): ApiResult {
        val body = JSONObject().apply {
            if (title != null) put("title", title)
            if (content != null) put("content", content)
        }
        return client.execute("PATCH", "/api/characters/$characterId/summaries/$summaryId", body.toString())
    }

    suspend fun deleteSummary(characterId: String, summaryId: String): ApiResult =
        client.execute("DELETE", "/api/characters/$characterId/summaries/$summaryId")

    suspend fun generateSummary(characterId: String): ApiResult =
        client.execute("POST", "/api/characters/$characterId/summaries/generate", longRunning = true)

    suspend fun characterState(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/state")

    /**
     * currentStatus 传空串表示清除手动覆盖，让服务端回到自动作息/聊天状态。
     * sendCurrentStatus=false 时请求省略 current_status，后端会保留原值与原时间戳。
     */
    suspend fun setCharacterState(characterId: String, currentStatus: String, lifeLine: String,
                                  emotion: String? = null, location: String? = null,
                                  activity: String? = null, energy: Int? = null,
                                  availability: String? = null, sendCurrentStatus: Boolean = true): ApiResult {
        val body = JSONObject().apply {
            if (sendCurrentStatus) put("current_status", currentStatus)
            put("life_line", lifeLine)
            if (emotion != null) put("emotion", emotion)
            if (location != null) put("location", location)
            if (activity != null) put("activity", activity)
            if (energy != null) put("energy", energy)
            if (availability != null) put("availability", availability)
        }
        return client.execute("PUT", "/api/characters/$characterId/state", body.toString())
    }

    suspend fun life(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/life")

    suspend fun saveLifeSchedule(characterId: String, items: JSONArray): ApiResult =
        client.execute("PUT", "/api/characters/$characterId/life/schedule", JSONObject().put("items", items).toString())

    suspend fun applyLifePreset(characterId: String, preset: String): ApiResult =
        client.execute("POST", "/api/characters/$characterId/life/preset", ApiClient.jsonBody("preset" to preset))

    suspend fun saveLifeOverride(characterId: String, date: String, activity: String,
                                 availability: String, allowProactive: Boolean, note: String): ApiResult =
        client.execute("PUT", "/api/characters/$characterId/life/override", JSONObject().apply {
            put("date", date); put("activity", activity); put("availability", availability)
            put("allow_proactive", allowProactive); put("note", note)
        }.toString())

    suspend fun relations(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/relations")

    suspend fun saveRelation(characterId: String, targetId: String, relationType: String,
                             familiarity: Double, trust: Double, closeness: Double,
                             tension: Double, summary: String): ApiResult =
        client.execute("POST", "/api/characters/$characterId/relations", JSONObject().apply {
            put("target_character_id", targetId); put("relation_type", relationType)
            put("familiarity", familiarity); put("trust", trust); put("closeness", closeness)
            put("tension", tension); put("summary", summary)
        }.toString())

    suspend fun deleteRelation(characterId: String, relationId: String): ApiResult =
        client.execute("DELETE", "/api/characters/$characterId/relations/$relationId")

    suspend fun growthAddresses(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/growth/addresses")

    suspend fun setGrowthAddresses(characterId: String, terms: Map<String, String>): ApiResult {
        val arr = JSONArray()
        terms.forEach { (stage, term) ->
            arr.put(JSONObject().put("stage", stage).put("term", term))
        }
        return client.execute("PUT", "/api/characters/$characterId/growth/addresses",
            JSONObject().put("terms", arr).toString())
    }

    suspend fun weeklyReport(characterId: String, days: Int = 7): ApiResult =
        client.execute("GET", "/api/characters/$characterId/growth/weekly-report?days=$days")

    suspend fun growthGoals(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/growth/goals")

    suspend fun createGrowthGoal(characterId: String, title: String, detail: String,
                                 status: String = "active", progress: Int = 0): ApiResult {
        val body = JSONObject().apply {
            put("title", title); put("detail", detail)
            put("status", status); put("progress", progress)
        }
        return client.execute("POST", "/api/characters/$characterId/growth/goals", body.toString())
    }

    suspend fun updateGrowthGoal(characterId: String, goalId: String, title: String? = null,
                                 detail: String? = null, status: String? = null,
                                 progress: Int? = null): ApiResult {
        val body = JSONObject().apply {
            if (title != null) put("title", title)
            if (detail != null) put("detail", detail)
            if (status != null) put("status", status)
            if (progress != null) put("progress", progress)
        }
        return client.execute("PATCH", "/api/characters/$characterId/growth/goals/$goalId", body.toString())
    }

    suspend fun deleteGrowthGoal(characterId: String, goalId: String): ApiResult =
        client.execute("DELETE", "/api/characters/$characterId/growth/goals/$goalId")

    suspend fun growthEvents(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/growth/events?limit=100")

    suspend fun createGrowthEvent(characterId: String, title: String, detail: String,
                                  kind: String = "milestone", saveMemory: Boolean = true): ApiResult {
        val body = JSONObject().apply {
            put("title", title); put("detail", detail)
            put("kind", kind); put("save_memory", saveMemory)
        }
        return client.execute("POST", "/api/characters/$characterId/growth/events", body.toString())
    }

    suspend fun growth(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/growth")

    /** 角色养成体检报告（只读，不触发模型生成）。 */
    suspend fun growthCheckup(characterId: String): ApiResult =
        client.execute("GET", growthCheckupPath(characterId))

    suspend fun storyTime(characterId: String, days: Double): ApiResult =
        client.execute("POST", "/api/characters/$characterId/growth/story-time",
            ApiClient.jsonBody("days" to days))

    suspend fun trainingEvents(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/growth/training-events?limit=50")

    suspend fun createTrainingEvent(characterId: String, body: String): ApiResult =
        client.execute("POST", "/api/characters/$characterId/growth/training-events", body)

    suspend fun setAnchor(characterId: String, field: String, value: String, locked: Boolean): ApiResult =
        client.execute("POST", "/api/characters/$characterId/growth/anchors",
            ApiClient.jsonBody("field" to field, "value" to value, "locked" to locked))

    suspend fun resetGrowth(characterId: String): ApiResult =
        client.execute("POST", "/api/characters/$characterId/growth/reset")

    suspend fun branchGrowth(characterId: String): ApiResult =
        client.execute("POST", "/api/characters/$characterId/growth/branch")

    suspend fun messageVersions(characterId: String, messageId: String): ApiResult =
        client.execute("GET", "/api/chat/$characterId/messages/$messageId/versions")

    suspend fun addMessageVersion(characterId: String, messageId: String, content: String): ApiResult =
        client.execute("POST", "/api/chat/$characterId/messages/$messageId/versions",
            ApiClient.jsonBody("content" to content))

    suspend fun regenerateMessage(characterId: String, messageId: String,
                                  generation: GenerationSettings? = null): ApiResult {
        val body = generation?.let {
            JSONObject().put("generation", generationJson(it)).toString()
        }
        return client.execute("POST", "/api/chat/$characterId/messages/$messageId/regenerate", body, longRunning = true)
    }

    suspend fun searchMessages(characterId: String, query: String): ApiResult =
        client.execute("GET", "/api/chat/$characterId/messages/search?q=${java.net.URLEncoder.encode(query, "UTF-8")}&limit=50")

    suspend fun history(characterId: String, limit: Int = 100, sessionId: String? = null, around: String? = null,
                        chatId: String? = null): ApiResult {
        val extra = buildString {
            if (sessionId != null) append("&session_id=${java.net.URLEncoder.encode(sessionId, "UTF-8")}")
            if (!around.isNullOrBlank()) append("&around=${java.net.URLEncoder.encode(around, "UTF-8")}")
            if (!chatId.isNullOrBlank()) append("&chat_id=${java.net.URLEncoder.encode(chatId, "UTF-8")}")
        }
        return client.execute("GET", "/api/chat/$characterId/history?limit=$limit$extra")
    }

    suspend fun messages(characterId: String, limit: Int = 50): ApiResult =
        client.execute("GET", "/api/chat/$characterId/messages?limit=$limit")

    /** 完整状态快照：舞台传 sessionId；普通聊天传正在查看的 chatId；都省略时后端回退 active_chat_id。 */
    suspend fun getState(characterId: String, sessionId: String? = null, chatId: String? = null): ApiResult {
        val path = StateSnapshotPath.build(characterId, sessionId, chatId)
        return client.execute("GET", path)
    }

    suspend fun theaterSessions(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/theater/sessions")

    suspend fun createTheaterSession(
        characterId: String,
        style: String = "默契",
        openingId: String? = null,
        openingContent: String? = null,
    ): ApiResult {
        val body = JSONObject().apply {
            put("style", style)
            // opening_id 与 opening_content 不并存；自定义开场只随本次请求发送，不写入开场白库。
            if (!openingId.isNullOrBlank()) put("opening_id", openingId)
            else if (!openingContent.isNullOrBlank()) put("opening_content", openingContent.trim())
        }
        return client.execute("POST", "/api/characters/$characterId/theater/sessions", body.toString())
    }

    suspend fun endTheaterSession(sessionId: String): ApiResult =
        client.execute("POST", "/api/theater/sessions/$sessionId/end", "{}")

    suspend fun openings(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/openings")

    suspend fun generateOpening(characterId: String): ApiResult =
        client.execute("POST", "/api/characters/$characterId/openings/generate", "{}", longRunning = true)

    suspend fun createOpening(characterId: String, title: String, content: String): ApiResult =
        client.execute("POST", "/api/characters/$characterId/openings",
            JSONObject().put("title", title).put("content", content).toString())

    suspend fun updateOpening(characterId: String, openingId: String, title: String? = null,
                              content: String? = null, sortOrder: Int? = null): ApiResult {
        val body = JSONObject().apply {
            if (title != null) put("title", title)
            if (content != null) put("content", content)
            if (sortOrder != null) put("sort_order", sortOrder)
        }
        return client.execute("PATCH", "/api/characters/$characterId/openings/$openingId", body.toString())
    }

    suspend fun deleteOpening(characterId: String, openingId: String): ApiResult =
        client.execute("DELETE", "/api/characters/$characterId/openings/$openingId")

    suspend fun examples(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/examples")

    suspend fun createExample(characterId: String, title: String, content: String,
                              enabled: Boolean = true): ApiResult =
        client.execute("POST", "/api/characters/$characterId/examples",
            JSONObject().put("title", title).put("content", content).put("enabled", enabled).toString())

    suspend fun updateExample(characterId: String, exampleId: String, title: String? = null,
                              content: String? = null, sortOrder: Int? = null,
                              enabled: Boolean? = null): ApiResult {
        val body = JSONObject().apply {
            if (title != null) put("title", title)
            if (content != null) put("content", content)
            if (sortOrder != null) put("sort_order", sortOrder)
            if (enabled != null) put("enabled", enabled)
        }
        return client.execute("PATCH", "/api/characters/$characterId/examples/$exampleId", body.toString())
    }

    suspend fun deleteExample(characterId: String, exampleId: String): ApiResult =
        client.execute("DELETE", "/api/characters/$characterId/examples/$exampleId")

    suspend fun stateDefs(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/state-defs")

    suspend fun upsertStateDef(characterId: String, body: String): ApiResult =
        client.execute("POST", "/api/characters/$characterId/state-defs", body)

    suspend fun deleteStateDef(characterId: String, defId: String): ApiResult =
        client.execute("DELETE", "/api/characters/$characterId/state-defs/$defId")

    suspend fun installStateTemplate(characterId: String): ApiResult =
        client.execute("POST", "/api/characters/$characterId/state-snapshot/template", "{}")

    private fun generationJson(g: GenerationSettings): JSONObject = JSONObject().apply {
        g.temperature?.let { put("temperature", it.toDouble()) }
        g.topP?.let { put("top_p", it.toDouble()) }
        g.frequencyPenalty?.let { put("frequency_penalty", it.toDouble()) }
        g.presencePenalty?.let { put("presence_penalty", it.toDouble()) }
        g.maxTokens?.let { put("max_tokens", it) }
        g.promptBudgetTokens?.let { put("prompt_budget_tokens", it) }
        g.promptHistoryMax?.let { put("prompt_history_max", it) }
    }

    fun sendMessageCall(characterId: String, content: String, clientMsgId: String,
                        trainingMode: Boolean = true, generation: GenerationSettings? = null,
                        mode: String = "chat", optionsEnabled: Boolean = false,
                        hookMode: String = "auto", sessionId: String? = null,
                        directives: List<String> = emptyList()): Call {
        val body = JSONObject().apply {
            put("content", content)
            if (sessionId != null) put("session_id", sessionId)
            put("client_msg_id", clientMsgId)
            put("training_mode", trainingMode)
            put("mode", mode)
            put("options_enabled", optionsEnabled)
            put("hook_mode", hookMode)
            if (generation != null) put("generation", generationJson(generation))
            // 舞台幕后指令（导演备注 / 自动快捷回复）：只在非空时带上，普通聊天不带。
            if (sessionId != null && directives.isNotEmpty()) put("directives", JSONArray(directives))
        }
        return client.newSseCall("/api/chat/$characterId/messages", body.toString())
    }

    suspend fun worldEntries(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/world-entries?limit=200")

    /** 导入酒馆角色卡（V1/V2 JSON，PNG 已在本地解析成 JSON）+ 可选世界书。gender 必填（女 / 男 / 其他）。 */
    suspend fun importTavernCard(
        card: JSONObject, gender: String, worldbook: JSONObject? = null,
        nameOverride: String? = null, age: Int = 25, nsfwEnabled: Boolean = false,
        replaceWorld: Boolean = false, worldMode: String = TavernImportPolicy.MODE_CARD,
    ): ApiResult {
        val overrides = JSONObject().apply {
            if (!nameOverride.isNullOrBlank()) put("name", nameOverride.trim())
            put("age", age)
            put("nsfw_enabled", nsfwEnabled)
        }
        val body = JSONObject().apply {
            put("card", card)
            put("gender", gender)
            if (worldbook != null) put("worldbook", worldbook)
            put("overrides", overrides)
            put("replace_world", replaceWorld)
            put("world_mode", TavernImportPolicy.effectiveWorldMode(worldMode, worldbook != null))
        }
        return client.execute("POST", "/api/characters/import", body.toString())
    }

    suspend fun worldEntry(characterId: String, entryId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/world-entries/$entryId")

    suspend fun createWorldEntry(characterId: String, body: String): ApiResult =
        client.execute("POST", "/api/characters/$characterId/world-entries", body)

    suspend fun patchWorldEntry(characterId: String, entryId: String, body: String): ApiResult =
        client.execute("PATCH", "/api/characters/$characterId/world-entries/$entryId", body)

    suspend fun deleteWorldEntry(characterId: String, entryId: String): ApiResult =
        client.execute("DELETE", "/api/characters/$characterId/world-entries/$entryId")

    suspend fun importWorldEntries(characterId: String, json: String, replace: Boolean): ApiResult =
        client.execute("POST", "/api/characters/$characterId/world-entries/import?replace=$replace", json)

    suspend fun previewWorldEntries(characterId: String, messages: List<String>): ApiResult =
        client.execute("POST", "/api/characters/$characterId/world-entries/preview",
            JSONObject().put("messages", JSONArray(messages)).toString())

    suspend fun exportWorldEntries(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/world-entries/export")

    suspend fun memories(
        characterId: String, type: String? = null, status: String? = null,
        q: String? = null, archived: Boolean? = null, conflict: Boolean? = null,
        forgotten: Boolean? = null, kind: String? = null,
    ): ApiResult = client.execute(
        "GET",
        "/api/characters/$characterId/memories?limit=100" +
            (type?.let { "&type=$it" } ?: "") +
            (status?.let { "&status=$it" } ?: "") +
            (q?.takeIf { it.isNotBlank() }?.let { "&q=${java.net.URLEncoder.encode(it, "UTF-8")}" } ?: "") +
            (archived?.let { "&archived=$it" } ?: "") +
            (conflict?.let { "&conflict=$it" } ?: "") +
            (forgotten?.let { "&forgotten=$it" } ?: "") +
            (kind?.let { "&kind=$it" } ?: ""),
    )

    suspend fun memory(memoryId: String): ApiResult = client.execute("GET", "/api/memories/$memoryId")

    /** C9：让她忘记（只标记遗忘，不删除记录）。 */
    suspend fun forgetMemory(memoryId: String): ApiResult =
        client.execute("POST", "/api/memories/$memoryId/forget")

    /** C9：恢复已遗忘的记忆/提醒。 */
    suspend fun restoreMemory(memoryId: String): ApiResult =
        client.execute("POST", "/api/memories/$memoryId/restore")

    /** C9：角色的提醒列表；默认返回全部（含已遗忘），可传 forgotten 过滤。 */
    suspend fun reminders(characterId: String, forgotten: Boolean? = null): ApiResult = client.execute(
        "GET", "/api/characters/$characterId/reminders" + (forgotten?.let { "?forgotten=$it" } ?: ""),
    )

    /** C9：提醒她一件事；成功直接返回 memory_object（不包裹）。 */
    suspend fun createReminder(characterId: String, content: String): ApiResult = client.execute(
        "POST", "/api/characters/$characterId/reminders", ApiClient.jsonBody("content" to content),
    )

    suspend fun versions(memoryId: String): ApiResult =
        client.execute("GET", "/api/memories/$memoryId/versions")

    suspend fun lockMemory(memoryId: String): ApiResult =
        client.execute("POST", "/api/memories/$memoryId/lock")

    suspend fun editMemory(memoryId: String, body: String): ApiResult =
        client.execute("PATCH", "/api/memories/$memoryId", body)

    suspend fun rollbackMemory(memoryId: String, version: Int): ApiResult = client.execute(
        "POST", "/api/memories/$memoryId/rollback", ApiClient.jsonBody("version" to version)
    )

    suspend fun persona(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/persona")

    suspend fun personaProfiles(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/persona/profiles")

    suspend fun personaProfile(profileId: String): ApiResult =
        client.execute("GET", "/api/persona-profiles/$profileId")

    suspend fun personaRebuild(characterId: String): ApiResult =
        client.execute("POST", "/api/characters/$characterId/persona/rebuild", longRunning = true)

    suspend fun personaRollback(characterId: String, version: Int): ApiResult = client.execute(
        "POST", "/api/characters/$characterId/persona/rollback",
        ApiClient.jsonBody("version" to version),
    )

    suspend fun providers(): ApiResult = client.execute("GET", "/api/providers")

    suspend fun patchProvider(channel: String, body: String): ApiResult =
        client.execute("PATCH", "/api/providers/$channel", body)

    suspend fun testProvider(channel: String, probe: String = "models"): ApiResult =
        client.execute("POST", "/api/providers/$channel/test" + q("probe" to probe), longRunning = true)

    suspend fun providerModels(channel: String): ApiResult =
        client.execute("POST", "/api/providers/$channel/models", longRunning = true)

    suspend fun selectProviderProfile(channel: String, name: String): ApiResult = client.execute(
        "POST", "/api/providers/$channel/select", ApiClient.jsonBody("name" to name)
    )

    private fun enc(s: String) = java.net.URLEncoder.encode(s, "UTF-8").replace("+", "%20")

    suspend fun createProviderProfile(body: String): ApiResult =
        client.execute("POST", "/api/providers/profiles", body)

    suspend fun updateProviderProfile(name: String, body: String): ApiResult =
        client.execute("PATCH", "/api/providers/profiles/${enc(name)}", body)

    suspend fun deleteProviderProfile(name: String): ApiResult =
        client.execute("DELETE", "/api/providers/profiles/${enc(name)}")

    suspend fun testProviderProfile(name: String, probe: String = "models"): ApiResult =
        client.execute("POST", "/api/providers/profiles/${enc(name)}/test" + q("probe" to probe), longRunning = true)

    suspend fun providerProfileModels(name: String): ApiResult =
        client.execute("POST", "/api/providers/profiles/${enc(name)}/models", longRunning = true)

    // 应用内添加/清除上游 key：key 只发给服务器，不在手机本地保存
    suspend fun setProfileKey(name: String, apiKey: String): ApiResult =
        client.execute("POST", "/api/providers/profiles/${enc(name)}/key",
            ApiClient.jsonBody("api_key" to apiKey))

    suspend fun clearProfileKey(name: String): ApiResult =
        client.execute("DELETE", "/api/providers/profiles/${enc(name)}/key")

    suspend fun setChannelKey(channel: String, apiKey: String): ApiResult =
        client.execute("POST", "/api/providers/$channel/key",
            ApiClient.jsonBody("api_key" to apiKey))

    suspend fun clearChannelKey(channel: String): ApiResult =
        client.execute("DELETE", "/api/providers/$channel/key")

    suspend fun jobs(characterId: String): ApiResult =
        client.execute("GET", "/api/jobs?character_id=$characterId")

    // ---- 单用户多角色群聊 ----
    suspend fun groups(): ApiResult = client.execute("GET", "/api/groups")
    suspend fun createGroup(name: String, characterIds: List<String>, replyMode: String): ApiResult {
        val body = JSONObject().apply {
            put("name", name)
            put("character_ids", JSONArray(characterIds))
            put("reply_mode", replyMode)
        }
        return client.execute("POST", "/api/groups", body.toString())
    }
    suspend fun group(groupId: String): ApiResult = client.execute("GET", "/api/groups/$groupId")
    suspend fun deleteGroup(groupId: String): ApiResult = client.execute("DELETE", "/api/groups/$groupId")
    suspend fun groupMessages(groupId: String): ApiResult = client.execute("GET", "/api/groups/$groupId/messages?limit=200")
    suspend fun sendGroupMessage(groupId: String, content: String, targetCharacterId: String? = null): ApiResult {
        val body = JSONObject().apply {
            put("content", content)
            if (targetCharacterId != null) put("target_character_id", targetCharacterId)
        }
        return client.execute("POST", "/api/groups/$groupId/messages", body.toString(), longRunning = true)
    }

    // ---- 心防与自动日记 ----
    suspend fun setHeartDefense(characterId: String, stage: String): ApiResult =
        client.execute("POST", "/api/characters/$characterId/growth/heart-defense",
            ApiClient.jsonBody("stage" to stage))
    suspend fun setGrowthAxes(characterId: String, axes: JSONObject): ApiResult =
        client.execute("POST", "/api/characters/$characterId/growth/axes",
            JSONObject().put("axes", axes).toString())
    suspend fun setGuideProgress(characterId: String, stage: String): ApiResult =
        client.execute("POST", "/api/characters/$characterId/growth/guide",
            ApiClient.jsonBody("stage" to stage))
    suspend fun diarySettings(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/diary-settings")
    suspend fun setDiarySettings(characterId: String, enabled: Boolean, readbackEnabled: Boolean? = null): ApiResult {
        val body = JSONObject().apply {
            put("auto_enabled", enabled)
            if (readbackEnabled != null) put("readback_enabled", readbackEnabled)
        }
        return client.execute("PATCH", "/api/characters/$characterId/diary-settings", body.toString())
    }
    suspend fun exportCharacter(characterId: String, format: String = "markdown"): ApiResult =
        client.execute("GET", "/api/characters/$characterId/export?format=$format")

    suspend fun exportGroup(groupId: String, format: String = "markdown"): ApiResult =
        client.execute("GET", "/api/groups/$groupId/export?format=$format")

    suspend fun backup(): ApiResult = client.execute("GET", "/api/backup")

    suspend fun restoreBackup(json: String): ApiResult =
        client.execute("POST", "/api/backup/restore", json)

    suspend fun globalSearch(query: String, kind: String = "", characterId: String = "", from: String = "", to: String = ""): ApiResult {
        val enc = { s: String -> java.net.URLEncoder.encode(s, "UTF-8") }
        val sb = StringBuilder("/api/search?q=${enc(query)}&limit=30")
        if (kind.isNotBlank()) sb.append("&kind=${enc(kind)}")
        if (characterId.isNotBlank()) sb.append("&character_id=${enc(characterId)}")
        if (from.isNotBlank()) sb.append("&from=${enc(from)}")
        if (to.isNotBlank()) sb.append("&to=${enc(to)}")
        return client.execute("GET", sb.toString())
    }

    suspend fun storySaves(characterId: String): ApiResult =
        client.execute("GET", "/api/characters/$characterId/story-saves")

    suspend fun createStorySave(characterId: String, name: String, note: String): ApiResult =
        client.execute("POST", "/api/characters/$characterId/story-saves",
            JSONObject().put("name", name).put("note", note).toString())

    suspend fun deleteStorySave(characterId: String, saveId: String): ApiResult =
        client.execute("DELETE", "/api/characters/$characterId/story-saves/$saveId")

    suspend fun restoreStorySave(characterId: String, saveId: String): ApiResult =
        client.execute("POST", "/api/characters/$characterId/story-saves/$saveId/restore", "{}")

    suspend fun triggerProactive(characterId: String): ApiResult =
        client.execute("POST", "/api/characters/$characterId/proactive/trigger", "{}", longRunning = true)
}



