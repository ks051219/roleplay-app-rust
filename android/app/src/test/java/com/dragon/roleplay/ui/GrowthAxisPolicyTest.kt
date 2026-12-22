package com.dragon.roleplay.ui

import com.dragon.roleplay.core.GrowthAxisPolicy
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class GrowthAxisPolicyTest {
    @Test
    fun customRelationAxisWorksWithoutAdultNsfwFlag() {
        // 导入卡默认关闭深度内容；只要保存了 5 阶段自定义感情轴就应生效。
        assertTrue(GrowthAxisPolicy.relationCustomActive(custom = true, stageCount = 5))
        assertFalse(GrowthAxisPolicy.relationCustomActive(custom = false, stageCount = 5))
        assertFalse("感情轴必须固定 5 个阶段", GrowthAxisPolicy.relationCustomActive(custom = true, stageCount = 4))
    }
}
