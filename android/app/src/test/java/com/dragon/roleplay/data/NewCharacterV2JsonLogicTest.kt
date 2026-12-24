package com.dragon.roleplay.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertNotNull
import org.junit.Test

class NewCharacterV2JsonLogicTest {
    @Test
    fun inspirationBuilderTrimsAndSanitizesFields() {
        val suggestion = buildInspirationSuggestion(
            name = " 林夏 ", age = 24, gender = " 女 ", relation = " 同事 ",
            personalities = listOf(" 慢热 ", "", "神秘", "慢热", "嘴硬心软", "直率", "高冷"),
            profession = " 古画修复师 ", supplement = " 话不多 ",
        )
        assertNotNull(suggestion)
        assertEquals("林夏", suggestion!!.name)
        assertEquals("女", suggestion.gender)
        assertEquals(listOf("慢热", "嘴硬心软", "直率"), suggestion.personalities)
        assertEquals("古画修复师", suggestion.profession)
        assertEquals("话不多", suggestion.supplement)
        assertNull(buildInspirationSuggestion("", 24, "女", "", emptyList(), "", ""))
        assertNull(buildInspirationSuggestion("林夏", 0, "女", "", emptyList(), "", ""))
        assertNull(buildInspirationSuggestion("林夏", 24, "未知", "", emptyList(), "", ""))
    }

    @Test
    fun seedFieldBuilderAcceptsValueOrTraitsAndRejectsEmpty() {
        val value = buildSeedFieldUpdate(" identity ", " 新的身份 ", null)
        assertEquals("identity", value?.field)
        assertEquals("新的身份", value?.value)
        assertNull(value?.traits)

        val traits = buildSeedFieldUpdate("traits", null, listOf(" 慢热 ", "", "慢热", "细心", "直率", "阳光", "高冷"))
        assertEquals("traits", traits?.field)
        assertEquals(listOf("慢热", "细心", "直率", "阳光", "高冷"), traits?.traits)
        assertNull(buildSeedFieldUpdate("", "值", null))
        assertNull(buildSeedFieldUpdate("identity", "   ", null))
        assertNull(buildSeedFieldUpdate("traits", null, emptyList()))
    }

    @Test
    fun sanitizeJsonStringsRemovesBlanksAndDuplicates() {
        assertEquals(listOf("慢热", "直率"), sanitizeJsonStrings(listOf(" 慢热 ", "", "慢热", "直率")))
    }

    @Test
    fun jsonEntryParsersHandleNamesInspirationsAndSeedUpdates() {
        assertEquals("林夏", parseGeneratedName("{\"name\":\"\\u6797\\u590f\"}"))
        assertNull(parseGeneratedName("not json"))
        assertNull(parseGeneratedName("{\"name\":\"   \"}"))

        val suggestions = parseInspirationSuggestions(
            "{\"items\":[{\"name\":\" 林夏 \",\"age\":24,\"gender\":\"女\"," +
                "\"relation\":\"同事\",\"personalities\":[\"慢热\",\"神秘\",\"直率\",\"高冷\"]," +
                "\"profession\":\"设计师\",\"supplement\":\"话少\"}]}"
        )
        assertEquals(1, suggestions.size)
        assertEquals("林夏", suggestions.single().name)
        assertEquals(24, suggestions.single().age)
        assertEquals(listOf("慢热", "直率", "高冷"), suggestions.single().personalities)
        assertEquals(emptyList<InspirationSuggestion>(), parseInspirationSuggestions("[]"))

        val valueUpdate = parseSeedFieldUpdate("{\"field\":\" identity \",\"value\":\" 新的身份 \"}")
        assertEquals("identity", valueUpdate?.field)
        assertEquals("新的身份", valueUpdate?.value)
        val traitUpdate = parseSeedFieldUpdate("{\"field\":\"traits\",\"values\":[\" 慢热 \",\"\",\"慢热\",\"细心\"]}")
        assertEquals(listOf("慢热", "细心"), traitUpdate?.traits)
        assertNull(parseSeedFieldUpdate("{\"field\":\"traits\",\"value\":null,\"traits\":[]}"))
        assertNull(parseSeedFieldUpdate("not json"))
    }
}
