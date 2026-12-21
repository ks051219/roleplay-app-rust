package com.dragon.roleplay.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/**
 * JSON 显式 null 字段的归一化测试（chat_id / chat_kind 等可空字段）。
 *
 * 注意：JVM 单测开启了 `unitTests.isReturnDefaultValues = true`，Android 自带的
 * org.json 桩不会真正解析 JSON，因此这里直接验证字段读取决策与字符串归一化纯函数；
 * `JSONObject.nullableString` 先判断 has/isNull 再调用同一归一函数。
 * 目标：显式 JSON null（optString 可能得到 "null"）一律视为空，不能留下字符串 "null"。
 */
class JsonNullParsingTest {

    @Test
    fun explicitNullField_isTreatedAsEmpty() {
        // 模拟 {"chat_id": null} / {"chat_kind": null}：字段存在且 isNull=true。
        // 即使 optString 返回了字符串 "null"，也不能被当成真实 ID 或类型。
        assertNull(nullableJsonField(has = true, isNull = true, raw = "null"))
        assertNull(nullableJsonField(has = true, isNull = true, raw = null))
        assertNull(nullableJsonText("null"))
    }

    @Test
    fun missingOrBlankField_isTreatedAsEmpty() {
        assertNull(nullableJsonField(has = false, isNull = false, raw = null))
        assertNull(nullableJsonField(has = true, isNull = false, raw = ""))
        assertNull(nullableJsonField(has = true, isNull = false, raw = "   "))
        // 兜底：某些实现会把 JSON null 转成字符串 "null"，同样按空处理。
        assertNull(nullableJsonField(has = true, isNull = false, raw = "null"))
    }

    @Test
    fun realChatIdAndChatKind_arePreserved() {
        assertEquals("chat_123", nullableJsonField(has = true, isNull = false, raw = "chat_123"))
        assertEquals("normal", nullableJsonField(has = true, isNull = false, raw = "normal"))
        assertEquals("theater", nullableJsonField(has = true, isNull = false, raw = "theater"))
    }
}
