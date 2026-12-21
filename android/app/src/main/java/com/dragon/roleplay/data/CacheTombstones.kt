package com.dragon.roleplay.data

/**
 * 每角色“缓存已作废”标记的纯逻辑状态机（不依赖 Android / SQLite / org.json，JVM 可测）。
 *
 * 语义：
 * - [invalidate]：先同步标记作废并返回本次作废令牌，随后才允许调用方发起删除或清空；
 * - [readOrEmpty]：作废状态下绝不调用 [read]，直接返回空，防止 SQLite 旧行复活；
 * - [tokenForInsert] / [onInsertSucceeded]：作废状态下的非空写入成功后才解除作废，
 *   空写入不解除；若写入期间再次作废（令牌变化），旧写入不会误解新标记；
 * - [onDeleteSucceeded]：仅在删除成功且期间没有新的作废时解除；删除失败不调用本方法，标记保持作废。
 *
 * 持久化通过 [persist] 回调完成（传入当前全部作废角色 id）；[initial] 为进程重启后加载的已落盘标记。
 */
internal class CacheTombstones(
    initial: Set<String> = emptySet(),
    private val persist: (Set<String>) -> Unit = {},
) {
    private val lock = Any()
    private var seq = 0L
    private val marks = HashMap<String, Long>()

    init {
        initial.forEach { marks[it] = ++seq }
    }

    /** 该角色当前是否处于“缓存已作废”状态。 */
    fun isInvalidated(characterId: String): Boolean =
        synchronized(lock) { marks.containsKey(characterId) }

    /**
     * 标记作废并返回本次作废令牌；重复作废会得到新令牌，使更早开始的删除/写入无法解除新标记。
     * 仅在“未作废 -> 作废”时触发持久化，避免重复写盘。
     */
    fun invalidate(characterId: String): Long =
        synchronized(lock) {
            val wasInvalidated = marks.containsKey(characterId)
            val token = ++seq
            marks[characterId] = token
            if (!wasInvalidated) persistLocked()
            token
        }

    /** 作废状态下读取必须返回空；正常状态才执行 [read]。 */
    fun <T> readOrEmpty(characterId: String, read: () -> List<T>): List<T> =
        if (isInvalidated(characterId)) emptyList() else read()

    /**
     * 非空写入前调用：作废状态下返回需要保护的令牌（调用方需在同一事务里先删该角色旧行再写入）；
     * 正常状态或空写入返回 null（正常状态保持原追加语义，空写入不解除作废）。
     */
    fun tokenForInsert(characterId: String, hasMessages: Boolean): Long? =
        if (!hasMessages) null else synchronized(lock) { marks[characterId] }

    /** 写入事务成功提交后调用；空写入（token 为 null）或令牌已过期时不解除作废。 */
    fun onInsertSucceeded(characterId: String, token: Long?) {
        if (token == null) return
        synchronized(lock) {
            if (marks[characterId] == token) {
                marks.remove(characterId)
                persistLocked()
            }
        }
    }

    /** 删除成功且期间没有新的作废时才解除标记；删除失败时不调用本方法，作废标记保持。 */
    fun onDeleteSucceeded(characterId: String, token: Long) {
        synchronized(lock) {
            if (marks[characterId] == token) {
                marks.remove(characterId)
                persistLocked()
            }
        }
    }

    private fun persistLocked() {
        persist(marks.keys.toSet())
    }
}
