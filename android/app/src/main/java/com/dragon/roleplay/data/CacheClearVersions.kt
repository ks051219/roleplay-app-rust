package com.dragon.roleplay.data

/**
 * 每角色缓存清空世代（仅内存，进程内有效）：清空/删除缓存时递增。
 * 抽成纯 Kotlin 类便于 JVM 单测；读写由 synchronized 保护。
 */
internal class CacheClearVersions {
    private val lock = Any()
    private val versions = HashMap<String, Long>()

    fun version(characterId: String): Long =
        synchronized(lock) { versions[characterId] ?: 0L }

    /** 递增并返回新世代；删除缓存前调用，即使随后的删除失败也先挡住旧实例的迟到写入。 */
    fun bump(characterId: String): Long =
        synchronized(lock) {
            val next = (versions[characterId] ?: 0L) + 1L
            versions[characterId] = next
            next
        }
}
