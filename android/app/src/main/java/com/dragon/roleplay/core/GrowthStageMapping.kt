package com.dragon.roleplay.core

/** 成长轴阶段值（纯数据，供界面映射与 JVM 单测使用；不依赖 Android/JSON）。 */
data class GrowthAxisStageValue(val name: String, val desc: String = "")

/** 成长轴原始值：name/custom/stages 保持接口返回或用户编辑后的内容。 */
data class GrowthAxisValue(
    val name: String = "",
    val custom: Boolean = false,
    val stages: List<GrowthAxisStageValue> = emptyList(),
)

data class GrowthAxesValue(
    val training: GrowthAxisValue = GrowthAxisValue(),
    val heart: GrowthAxisValue = GrowthAxisValue(),
    val relation: GrowthAxisValue = GrowthAxisValue(),
    val guide: GrowthAxisValue = GrowthAxisValue(),
)

/**
 * 成长轴显示文案与接口/存储值的严格映射。
 * 默认轴的存储值仍使用服务端默认阶段名；新文案只用于展示，保存时再按索引映射回真实阶段名。
 */
object GrowthStageMapping {
    private val DEFAULT_AXIS_NAMES = mapOf(
        "training" to "相处模式",
        "heart" to "心门",
        "guide" to "攻略进度",
        "relation" to "感情阶段",
    )

    private val DISPLAY_AXIS_NAMES = mapOf(
        "training" to "默契",
        "heart" to "心里话",
        "guide" to "关系进展",
        "relation" to "感情阶段",
    )

    private val DEFAULT_STAGES = mapOf(
        "training" to listOf("客客气气", "试探着来", "摸清脾气", "能接上话", "互相照应", "不用多话"),
        "heart" to listOf("紧闭着", "留着缝", "试着打开", "暂不设防", "坦然敞开"),
        "guide" to listOf("未动心", "留意", "心动", "失守", "主动靠近", "完全攻略"),
        "relation" to listOf("初见心动", "试探靠近", "暧昧亲近", "信任交付", "依赖相守"),
    )

    private val DISPLAY_STAGES = mapOf(
        "training" to listOf("还没默契", "还不想说", "偶尔说一点", "愿意试试看", "比较放松", "愿意都说"),
        "heart" to listOf("还不想说", "偶尔说一点", "愿意试试看", "比较放松", "愿意都说"),
        "guide" to listOf("还没动心", "开始留意", "心动了", "放下戒备", "主动靠近", "彼此交心"),
        "relation" to listOf("初见心动", "试探靠近", "暧昧亲近", "信任交付", "依赖相守"),
    )

    /** 旧版存储值 → 索引，用来兼容数据库里历史上的未服/戒备/初识等值。 */
    private val LEGACY_INDEX = mapOf(
        "training" to mapOf(
            "未服" to 0, "陌生" to 0, "生疏" to 0, "未驯" to 0, "未臣" to 0, "试探" to 1, "松动" to 2,
            "磨合" to 2, "依从" to 3, "合拍" to 3, "习惯" to 4, "自发" to 5, "自如" to 5,
        ),
        "heart" to mapOf("戒备" to 0, "试探" to 1, "松动" to 2, "放下" to 3, "交心" to 4),
        "guide" to emptyMap<String, Int>(),
        "relation" to mapOf("初识" to 0, "熟悉" to 1, "亲近" to 2, "信任" to 3, "依赖" to 4),
    )

    fun canonicalStages(axis: String): List<String> = DEFAULT_STAGES[axis].orEmpty()

    fun canonicalAxisName(axis: String): String = DEFAULT_AXIS_NAMES[axis] ?: axis

    /** 当前轴内真实阶段名；服务端返回了 stages 就原样使用，没有才回退默认 canonical。 */
    fun actualStages(axis: String, axisValue: GrowthAxisValue?): List<String> {
        val stages = axisValue?.stages
        return if (!stages.isNullOrEmpty()) stages.map { it.name } else canonicalStages(axis)
    }

    /**
     * 服务端保存全部四轴时会把输入轴归一成 custom=true；未编辑的默认轴（名称/阶段仍是 canonical）
     * 仍按默认轴显示，避免保存其他轴后界面文案跳回旧词。
     */
    private fun isCanonicalDefault(axis: String, axisValue: GrowthAxisValue?): Boolean {
        if (axisValue == null || axisValue.stages.isEmpty()) return true
        if (axisValue.stages.map { it.name } != canonicalStages(axis)) return false
        return axisValue.name.isBlank() || axisValue.name == canonicalAxisName(axis)
    }

    /** 仅用于展示的阶段文案；自定义轴显示用户保存的名称，默认轴按索引映射成新显示文案。 */
    fun displayStages(axis: String, axisValue: GrowthAxisValue?): List<String> {
        val actual = actualStages(axis, axisValue)
        if (axisValue?.custom == true && !isCanonicalDefault(axis, axisValue)) return actual
        val labels = DISPLAY_STAGES[axis].orEmpty()
        return actual.mapIndexed { index, name -> labels.getOrElse(index) { name } }
    }

    /** 仅用于展示的轴名；默认轴用界面新叫法，自定义轴保留服务端返回的用户名称。 */
    fun displayAxisName(axis: String, axisValue: GrowthAxisValue?): String =
        if (axisValue?.custom == true && !isCanonicalDefault(axis, axisValue) && axisValue.name.isNotBlank()) axisValue.name
        else DISPLAY_AXIS_NAMES[axis] ?: canonicalAxisName(axis)

    fun defaultAxis(axis: String): GrowthAxisValue =
        GrowthAxisValue(
            name = canonicalAxisName(axis),
            custom = false,
            stages = canonicalStages(axis).map { GrowthAxisStageValue(it) },
        )

    /** 编辑弹窗预填真实存储值（name/stages/desc），绝不用界面显示文案充当存储值。 */
    fun editorSeed(axis: String, axisValue: GrowthAxisValue?): GrowthAxisValue {
        if (axisValue == null || axisValue.stages.isEmpty()) return defaultAxis(axis)
        return axisValue.copy(name = axisValue.name.ifBlank { canonicalAxisName(axis) })
    }

    /** 当前阶段索引：优先用服务端索引，否则按真实阶段名/旧存储值/默认显示文案依次兜底。 */
    fun currentIndex(
        axis: String,
        axisValue: GrowthAxisValue?,
        raw: String,
        suppliedIndex: Int?,
    ): Int {
        val actual = actualStages(axis, axisValue)
        if (suppliedIndex != null && suppliedIndex in actual.indices) return suppliedIndex
        val byName = actual.indexOf(raw)
        if (byName >= 0) return byName
        val legacy = LEGACY_INDEX[axis]?.get(raw)
        if (legacy != null && legacy in actual.indices) return legacy
        if (axisValue?.custom != true) {
            val byDisplay = DISPLAY_STAGES[axis].orEmpty().indexOf(raw)
            if (byDisplay >= 0 && byDisplay in actual.indices) return byDisplay
        }
        return 0
    }

    fun displayValue(
        axis: String,
        axisValue: GrowthAxisValue?,
        raw: String,
        suppliedIndex: Int?,
    ): String {
        val actual = actualStages(axis, axisValue)
        val known = actual.contains(raw) || LEGACY_INDEX[axis]?.containsKey(raw) == true ||
            (axisValue?.custom != true && DISPLAY_STAGES[axis].orEmpty().contains(raw))
        if (!known && suppliedIndex == null && raw.isNotBlank()) return raw
        val index = currentIndex(axis, axisValue, raw, suppliedIndex)
        return displayStages(axis, axisValue).getOrElse(index) { raw }
    }

    /**
     * 手动设置某个阶段时，按界面显示项索引取回当前轴的真实阶段名（默认 canonical 或自定义轴名称）。
     * 显示项与真实阶段一一按索引对应，避免把显示文案发给 set_heart_defense / set_guide_progress。
     */
    fun manualStageValue(axis: String, axisValue: GrowthAxisValue?, displayIndex: Int): String? =
        actualStages(axis, axisValue).getOrNull(displayIndex)

    /**
     * 构造 set_growth_axes 的完整四轴载荷：
     * - 正在编辑的轴使用用户输入，并标为 custom；
     * - 未编辑的轴优先原样保留当前服务端对象（name/custom/stages/desc），没有时回退 canonical 默认轴。
     */
    fun buildAxesPayload(
        current: GrowthAxesValue?,
        editedAxis: String,
        editedName: String,
        editedStages: List<GrowthAxisStageValue>,
    ): GrowthAxesValue {
        fun forAxis(axis: String, currentAxis: GrowthAxisValue?): GrowthAxisValue {
            if (axis == editedAxis) {
                return GrowthAxisValue(
                    name = editedName.trim(),
                    custom = true,
                    stages = editedStages.map { it.copy(name = it.name.trim(), desc = it.desc.trim()) },
                )
            }
            return if (currentAxis != null && currentAxis.stages.isNotEmpty()) currentAxis
            else defaultAxis(axis)
        }
        return GrowthAxesValue(
            training = forAxis("training", current?.training),
            heart = forAxis("heart", current?.heart),
            relation = forAxis("relation", current?.relation),
            guide = forAxis("guide", current?.guide),
        )
    }
}
