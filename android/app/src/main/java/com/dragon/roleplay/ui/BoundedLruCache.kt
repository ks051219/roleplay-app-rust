package com.dragon.roleplay.ui

/** 线程安全的有界 LRU 缓存（纯 Kotlin，便于 JVM 单测）；值不允许为 null。 */
internal class BoundedLruCache<K : Any, V : Any>(private val capacity: Int) {
    init {
        require(capacity > 0) { "capacity must be > 0" }
    }

    private val lock = Any()
    private val entries = object : LinkedHashMap<K, V>(16, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<K, V>?): Boolean =
            size > capacity
    }

    fun getOrPut(key: K, create: () -> V): V {
        synchronized(lock) { entries[key]?.let { return it } }
        val created = create()
        synchronized(lock) {
            entries[key]?.let { return it }
            entries[key] = created
            return created
        }
    }

    fun size(): Int = synchronized(lock) { entries.size }

    fun clear() = synchronized(lock) { entries.clear() }
}
