package com.dragon.roleplay.ui

import com.dragon.roleplay.data.PersonaChange
import com.dragon.roleplay.data.PersonaItem
import com.dragon.roleplay.data.PersonaProfile
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 人格版本对比与变化记录的纯函数测试。
 * 只验证展示/匹配逻辑，不依赖 Compose 运行时或 Android 设备。
 */
class PersonaScreenLogicTest {

    private fun item(
        id: String,
        field: String = "traits",
        value: String,
        valueNormalized: String = value,
        status: String = "active",
    ): PersonaItem = PersonaItem(
        id = id,
        field = field,
        value = value,
        valueNormalized = valueNormalized,
        status = status,
        confidence = 1.0,
        evidenceIds = emptyList(),
    )

    private fun profile(vararg items: PersonaItem): PersonaProfile = PersonaProfile(
        characterId = "char-1",
        profileId = "profile-1",
        version = 1,
        items = items.toList(),
        createdAt = "2026-12-20T00:00:00Z",
    )

    private fun change(
        kind: String,
        oldValue: String? = null,
        newValue: String? = null,
    ): PersonaChange = PersonaChange(
        kind = kind,
        field = "traits",
        oldValue = oldValue,
        newValue = newValue,
    )

    // ---- diffPersona：只按 field + value_normalized 精确匹配 ----

    @Test
    fun diffPersona_sameFieldAndNormalizedValue_matchesEvenWhenRawValueDiffers() {
        val from = profile(item("old", value = "冷静", valueNormalized = "冷静"))
        val to = profile(item("new", value = "冷静、克制", valueNormalized = "冷静"))

        val diff = diffPersona(from, to)

        assertTrue(diff.isEmpty)
    }

    @Test
    fun diffPersona_sameFieldDifferentNormalizedValue_isRemovedAndAddedNotChanged() {
        val oldItem = item("old", value = "冷静", valueNormalized = "冷静")
        val newItem = item("new", value = "冲动", valueNormalized = "冲动")

        val diff = diffPersona(profile(oldItem), profile(newItem))

        assertEquals(listOf(oldItem), diff.removed)
        assertEquals(listOf(newItem), diff.added)
        assertTrue(diff.statusChanged.isEmpty())
    }

    @Test
    fun diffPersona_sameFieldAndNormalizedValueDifferentStatus_isStatusChanged() {
        val oldItem = item("old", value = "冷静", valueNormalized = "冷静", status = "observed")
        val newItem = item("new", value = "冷静", valueNormalized = "冷静", status = "locked")

        val diff = diffPersona(profile(oldItem), profile(newItem))

        assertTrue(diff.added.isEmpty())
        assertTrue(diff.removed.isEmpty())
        assertEquals(
            listOf(PersonaStatusChange("traits", "冷静", "observed", "locked")),
            diff.statusChanged,
        )
    }

    @Test
    fun diffPersona_sameNormalizedValueDifferentField_doesNotMatch() {
        val oldItem = item("old", field = "traits", value = "冷静", valueNormalized = "冷静")
        val newItem = item("new", field = "habits", value = "冷静", valueNormalized = "冷静")

        val diff = diffPersona(profile(oldItem), profile(newItem))

        assertEquals(listOf(oldItem), diff.removed)
        assertEquals(listOf(newItem), diff.added)
        assertTrue(diff.statusChanged.isEmpty())
    }

    @Test
    fun diffPersona_blankNormalizedValue_neverParticipatesInMatching() {
        val oldItem = item("old", value = "冷静", valueNormalized = "  ")
        val newItem = item("new", value = "冷静", valueNormalized = "")

        val diff = diffPersona(profile(oldItem), profile(newItem))

        assertEquals(listOf(oldItem), diff.removed)
        assertEquals(listOf(newItem), diff.added)
        assertTrue(diff.statusChanged.isEmpty())
    }

    // ---- changeValueLine：只有 updated/superseded 显示旧值 → 新值 ----

    @Test
    fun changeValueLine_updatedAndSuperseded_showOldToNew() {
        assertEquals("冷静 → 冲动", changeValueLine(change("updated", "冷静", "冲动")))
        assertEquals("冷静 → 冲动", changeValueLine(change("superseded", "冷静", "冲动")))
        assertEquals("冷静 → （无）", changeValueLine(change("updated", oldValue = "冷静")))
        assertEquals("（无） → 冲动", changeValueLine(change("superseded", newValue = "冲动")))
        assertEquals("（无值变化）", changeValueLine(change("updated")))
        assertEquals("（无值变化）", changeValueLine(change("superseded")))
    }

    @Test
    fun changeValueLine_unknownKind_doesNotLeakOldOrNewValue() {
        val line = changeValueLine(change("mystery", "旧内容", "新内容"))

        assertEquals("（无值变化）", line)
        assertFalse(line.contains("旧内容"))
        assertFalse(line.contains("新内容"))
    }

    @Test
    fun changeValueLine_nonReplaceKinds_neverShowOldToNewArrow() {
        // modified / merged / 空 kind 不在 updated/superseded 白名单内，不得暗示旧值被新值替换。
        assertEquals("（无值变化）", changeValueLine(change("modified", "旧内容", "新内容")))
        assertEquals("（无值变化）", changeValueLine(change("merged", "旧内容", "新内容")))
        assertEquals("（无值变化）", changeValueLine(change("", "旧内容", "新内容")))
    }

    @Test
    fun changeValueLine_confirmedKinds_keepAgreedSemantics() {
        assertEquals("生效中 → 不再使用", changeValueLine(change("status_changed", "active", "deprecated")))
        assertEquals("没找到 → 已锁住", changeValueLine(change("status_changed", "missing", "locked")))
        assertEquals("mystery → 没找到", changeValueLine(change("status_changed", "mystery", "missing")))
        assertEquals("新增：冲动", changeValueLine(change("added", newValue = "冲动")))
        assertEquals("移除：冷静", changeValueLine(change("removed", oldValue = "冷静")))
        assertEquals("不再使用：冷静", changeValueLine(change("deprecated", oldValue = "冷静")))
        assertEquals("从 v1 恢复到 v2", changeValueLine(change("rolled_back", "v1", "v2")))
        assertEquals("从 v1 重新整理为 v2", changeValueLine(change("rebuilt", "v1", "v2")))
    }
}
