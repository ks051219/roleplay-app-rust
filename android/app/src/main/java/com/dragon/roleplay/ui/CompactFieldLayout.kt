package com.dragon.roleplay.ui

/**
 * 统一紧凑表单输入框的尺寸计算（纯 Kotlin，便于 JVM 单测）。
 * 单位均为 dp / sp 数值：单行整体 44dp；多行按最小行数正比紧凑（无额外 16dp 上下大内边距）。
 */
internal object CompactFieldLayout {
    const val MIN_SINGLE_LINE_HEIGHT_DP = 44f
    const val SINGLE_LINE_VERTICAL_PADDING_DP = 4f
    const val MULTI_LINE_VERTICAL_PADDING_DP = 8f
    const val SINGLE_MULTILINE_UNLABELED_VERTICAL_PADDING_DP = 12f
    const val LABEL_LINE_HEIGHT_DP = 15f
    const val LABEL_GAP_DP = 1f

    /**
     * 上下内边距：
     * - 单行 4dp；
     * - 多行且只要求 1 行时：带内置标签 4dp，无标签 12dp（让首行在 44dp 内视觉居中）；
     * - 多行（minLines≥2）8dp。
     */
    fun verticalPaddingDp(singleLine: Boolean, minLines: Int, hasEmbeddedLabel: Boolean): Float {
        if (singleLine) return SINGLE_LINE_VERTICAL_PADDING_DP
        val lines = minLines.coerceAtLeast(1)
        return when {
            lines <= 1 -> if (hasEmbeddedLabel) SINGLE_LINE_VERTICAL_PADDING_DP else SINGLE_MULTILINE_UNLABELED_VERTICAL_PADDING_DP
            else -> MULTI_LINE_VERTICAL_PADDING_DP
        }
    }

    /**
     * @param singleLine 是否单行
     * @param minLines 多行最小行数（单行时忽略）
     * @param lineHeightDp 实际文本行高（sp 数值，按 1sp≈1dp 计）
     * @param hasEmbeddedLabel 是否在框内带小标签（占一行 15dp + 1dp 间距）
     */
    fun minHeightDp(
        singleLine: Boolean,
        minLines: Int,
        lineHeightDp: Float,
        hasEmbeddedLabel: Boolean,
    ): Float {
        val lines = if (singleLine) 1 else minLines.coerceAtLeast(1)
        val verticalPadding = verticalPaddingDp(singleLine, minLines, hasEmbeddedLabel)
        val label = if (hasEmbeddedLabel) LABEL_LINE_HEIGHT_DP + LABEL_GAP_DP else 0f
        val content = verticalPadding * 2f + label + lines * lineHeightDp.coerceAtLeast(1f)
        return maxOf(MIN_SINGLE_LINE_HEIGHT_DP, content)
    }
}
