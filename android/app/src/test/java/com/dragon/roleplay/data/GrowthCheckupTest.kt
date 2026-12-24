package com.dragon.roleplay.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class GrowthCheckupTest {

    @Test
    fun growthCheckup_parsesFullContract() {
        val body = """
            {
              "generated_at": "2026-12-23T01:00:00Z",
              "character_id": "c1",
              "character_name": "阿甲",
              "overall": "pass",
              "headline": "检查通过",
              "summary": "第一行\n第二行",
              "checks": [
                {"id": "extractor", "label": "记忆提取", "status": "pass", "detail": "正常", "advice": ""},
                {"id": "relation", "label": "感情关系", "status": "watch", "detail": "变化较慢", "advice": "多聊聊"}
              ],
              "stats": {
                "done_turns": 12, "normal_done_turns": 9, "theater_done_turns": 3,
                "active_days_7d": 4, "active_days": 5.0, "state_defs": 6, "state_changes_7d": 8,
                "memories": 20, "memories_7d": 5, "memories_with_evidence": 7,
                "persona_versions": 2, "persona_items": 11,
                "persona_seed_items": 4, "persona_learned_items": 3, "persona_confirmed_items": 2,
                "relation_score": 18.5, "relation_stage": "亲近", "story_days": 3.5
              },
              "next_steps": ["继续保持聊天", "补充证据记忆"]
            }
        """.trimIndent()

        val d = Models.growthCheckup(body)
        assertEquals("2026-12-23T01:00:00Z", d.generatedAt)
        assertEquals("c1", d.characterId)
        assertEquals("阿甲", d.characterName)
        assertEquals("pass", d.overall)
        assertEquals("检查通过", d.headline)
        assertEquals("第一行\n第二行", d.summary)
        assertEquals(2, d.checks.size)
        assertEquals("extractor", d.checks[0].id)
        assertEquals("记忆提取", d.checks[0].label)
        assertEquals("pass", d.checks[0].status)
        assertEquals("正常", d.checks[0].detail)
        assertEquals("", d.checks[0].advice)
        assertEquals("relation", d.checks[1].id)
        assertEquals("watch", d.checks[1].status)
        assertEquals("多聊聊", d.checks[1].advice)
        val s = d.stats
        assertEquals(12, s.doneTurns)
        assertEquals(9, s.normalDoneTurns)
        assertEquals(3, s.theaterDoneTurns)
        assertEquals(4, s.activeDays7d)
        assertEquals(5.0, s.activeDays, 0.0)
        assertEquals(6, s.stateDefs)
        assertEquals(8, s.stateChanges7d)
        assertEquals(20, s.memories)
        assertEquals(5, s.memories7d)
        assertEquals(7, s.memoriesWithEvidence)
        assertEquals(2, s.personaVersions)
        assertEquals(11, s.personaItems)
        assertEquals(4, s.personaSeedItems)
        assertEquals(3, s.personaLearnedItems)
        assertEquals(2, s.personaConfirmedItems)
        assertEquals(18.5, s.relationScore, 0.0)
        assertEquals("亲近", s.relationStage)
        assertEquals(3.5, s.storyDays, 0.0)
        assertEquals(listOf("继续保持聊天", "补充证据记忆"), d.nextSteps)
    }

    @Test
    fun growthCheckup_missingFieldsFallBackToDefaults() {
        val d = Models.growthCheckup("{}")
        assertEquals("", d.generatedAt)
        assertEquals("", d.characterId)
        assertEquals("", d.characterName)
        assertEquals("watch", d.overall)
        assertEquals("", d.headline)
        assertEquals("", d.summary)
        assertTrue(d.checks.isEmpty())
        assertTrue(d.nextSteps.isEmpty())
        assertEquals(GrowthCheckupStats(), d.stats)

        val partial = Models.growthCheckup("""{"overall":"pass","checks":[{"id":"memories"}],"stats":{"done_turns":5}}""")
        assertEquals("pass", partial.overall)
        assertEquals(1, partial.checks.size)
        assertEquals("memories", partial.checks[0].id)
        assertEquals("", partial.checks[0].label)
        assertEquals("watch", partial.checks[0].status)
        assertEquals("", partial.checks[0].detail)
        assertEquals("", partial.checks[0].advice)
        assertEquals(5, partial.stats.doneTurns)
        assertEquals(0, partial.stats.memories)
        assertEquals(0.0, partial.stats.activeDays, 0.0)
        assertEquals(0, partial.stats.personaSeedItems)
        assertEquals(0, partial.stats.personaLearnedItems)
        assertEquals(0, partial.stats.personaConfirmedItems)
        assertEquals(0.0, partial.stats.relationScore, 0.0)
    }

    @Test
    fun growthCheckup_legacyStoryDaysDoesNotBecomeActiveDays() {
        val d = Models.growthCheckup("""{"stats":{"story_days":9.5}}""")
        assertEquals(9.5, d.stats.storyDays, 0.0)
        assertEquals(0.0, d.stats.activeDays, 0.0)
        assertEquals(0, d.stats.personaSeedItems)
        assertEquals(0, d.stats.personaLearnedItems)
        assertEquals(0, d.stats.personaConfirmedItems)
    }

    @Test
    fun growthCheckup_emptyChecksAndNextStepsAreSafe() {
        val d = Models.growthCheckup("""{"overall":"fail","headline":"需要处理","checks":[],"next_steps":[]}""")
        assertEquals("fail", d.overall)
        assertEquals("需要处理", d.headline)
        assertTrue(d.checks.isEmpty())
        assertTrue(d.nextSteps.isEmpty())
    }

    @Test
    fun growthCheckup_invalidJsonFallsBackSafely() {
        listOf("", "{not json", "{\"checks\":[}", "[]", "null", "\"text\"").forEach { body ->
            val d = Models.growthCheckup(body)
            assertEquals("watch", d.overall)
            assertTrue(d.checks.isEmpty())
            assertTrue(d.nextSteps.isEmpty())
            assertEquals(GrowthCheckupStats(), d.stats)
            assertEquals("", d.characterId)
        }
    }

    @Test
    fun growthCheckup_unknownStatusFallsBackToWatch() {
        val d = Models.growthCheckup(
            """{"overall":"unknown_overall","checks":[{"id":"a","label":"A","status":"bad"},{"id":"b","label":"B","status":"PASS"},{"id":"c","label":"C"}]}""",
        )
        assertEquals("watch", d.overall)
        assertEquals("watch", d.checks[0].status)
        assertEquals("pass", d.checks[1].status)
        assertEquals("watch", d.checks[2].status)
        // 未知/null/非对象元素与 null 列表均安全跳过
        val dirty = Models.growthCheckup("""{"checks":[null, {"status":null}], "next_steps":[null, "", "  ", "继续聊天"]}""")
        assertEquals(1, dirty.checks.size)
        assertEquals("watch", dirty.checks[0].status)
        assertEquals(listOf("继续聊天"), dirty.nextSteps)
    }

    @Test
    fun growthCheckupPath_matchesContract() {
        assertEquals("/api/characters/c1/growth/checkup", growthCheckupPath("c1"))
    }
}
