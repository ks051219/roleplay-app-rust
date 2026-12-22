package com.dragon.roleplay.data

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class StrictTrueFlagTest {
    @Test
    fun onlyExplicitBooleanTrueIsAccepted() {
        assertTrue(strictTrueFlag(true))
        assertFalse(strictTrueFlag(false))
        assertFalse("缺失/null 必须 fail-closed", strictTrueFlag(null))
        assertFalse("字符串 true 不得当布尔 true", strictTrueFlag("true"))
        assertFalse("数字 1 不得当布尔 true", strictTrueFlag(1))
        assertFalse("非布尔对象不得当布尔 true", strictTrueFlag(object {}))
    }
}
