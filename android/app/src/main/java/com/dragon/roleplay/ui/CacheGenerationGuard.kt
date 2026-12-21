package com.dragon.roleplay.ui

/**
 * 观察某角色 MessageCache 清空世代的“已见值”：
 * - 构造时记录基线（ChatViewModel 初始化时即记录该角色当前世代）；
 * - [consumeIfNewer] 判断当前世代是否比已见值新（说明缓存被外部清空/删除），
 *   并在返回新世代时同步推进已见值，保证同一世代只触发一次清理；
 * - [syncOwnClear] 用于本实例自己调用 clearChat / deleteCharacter 后同步基线，
 *   避免把自身清空误判成外部清空。
 *
 * 仅在主线程串行使用（ChatViewModel 的请求落地都在 viewModelScope 主线程）。
 */
internal class CacheGenerationGuard(private val readVersion: () -> Long) {
    private var seenVersion: Long = readVersion()

    /** 已见世代（只读，诊断/测试用）。 */
    val seen: Long get() = seenVersion

    /** 当前世代比已见值新时返回新世代并推进已见值；否则返回 null。 */
    fun consumeIfNewer(): Long? {
        val current = readVersion()
        if (current <= seenVersion) return null
        seenVersion = current
        return current
    }

    /** 本实例完成清空/删除后把已见值同步到当前世代。 */
    fun syncOwnClear() {
        val current = readVersion()
        if (current > seenVersion) seenVersion = current
    }
}
