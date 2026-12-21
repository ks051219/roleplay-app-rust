package com.dragon.roleplay.data

import android.content.ContentValues
import android.content.Context
import android.database.sqlite.SQLiteDatabase
import android.database.sqlite.SQLiteOpenHelper
import kotlinx.coroutines.CancellationException

/** 本地缓存每角色最近 200 条消息：只追加、按 message_id 去重；服务端为唯一事实来源。 */
class MessageCache(context: Context) : SQLiteOpenHelper(context, "roleplay_messages.db", null, 1) {

    /**
     * 每角色清空世代（仅内存）：清空后递增，旧 ChatViewModel 实例据此丢弃清空前发起、
     * 清空后才返回的缓存写入，并在重新拉取前丢弃旧内存状态。
     */
    private val clearVersions = CacheClearVersions()

    /** 作废标记独立持久化到 SharedPreferences，跨进程重启后仍生效。 */
    private val tombstonePrefs = (context.applicationContext ?: context)
        .getSharedPreferences(TOMBSTONE_PREFS, Context.MODE_PRIVATE)

    private val tombstones = CacheTombstones(
        initial = tombstonePrefs.getStringSet(KEY_TOMBSTONES, emptySet())?.toSet() ?: emptySet(),
        persist = { invalidated ->
            // 同步 commit 确保进程被杀前标记已落盘；只在清空/写入解除时触发，集合很小，性能影响可忽略。
            tombstonePrefs.edit().putStringSet(KEY_TOMBSTONES, HashSet(invalidated)).commit()
        },
    )

    /** 读取该角色当前清空世代；发起网络请求/合并本地消息/写缓存前比对。 */
    fun clearVersion(characterId: String): Long = clearVersions.version(characterId)

    /**
     * 同步作废该角色本地缓存并递增清空世代（只做内存标记 + 小量持久化，不执行 SQLite 删除/查询）。
     * 调用方在服务端清空 API 之前调用它：即使 API 返回后被取消/离开页面，旧缓存也不会再被读出。
     */
    fun invalidateCharacter(characterId: String) {
        markInvalidated(characterId)
    }

    private fun markInvalidated(characterId: String): Long {
        // 先同步落盘作废标记，再递增内存世代：即使随后进程被杀或删除失败，旧行也不会被读出/写回。
        val token = tombstones.invalidate(characterId)
        clearVersions.bump(characterId)
        return token
    }

    override fun onCreate(db: SQLiteDatabase) {
        db.execSQL(
            "CREATE TABLE IF NOT EXISTS cached_messages (" +
                "character_id TEXT NOT NULL, message_id TEXT NOT NULL, role TEXT NOT NULL, " +
                "content TEXT NOT NULL, created_at TEXT NOT NULL, " +
                "PRIMARY KEY(character_id, message_id))"
        )
        db.execSQL("CREATE INDEX IF NOT EXISTS idx_cached_char ON cached_messages(character_id, created_at)")
    }

    override fun onUpgrade(db: SQLiteDatabase, oldVersion: Int, newVersion: Int) {
        db.execSQL("DROP TABLE IF EXISTS cached_messages")
        onCreate(db)
    }

    fun insert(characterId: String, messages: List<Message>) {
        // 空列表直接返回：不解除作废、不写库；作废状态下 recent 仍返回空，不会留下旧行可读。
        if (messages.isEmpty()) return
        val insertToken = tombstones.tokenForInsert(characterId, hasMessages = true)
        try {
            val db = writableDatabase
            db.beginTransaction()
            try {
                if (insertToken != null) {
                    // 作废状态下写入：必须在同一事务中先删除该角色旧消息，再写入新消息，防止旧行与新行混合复活。
                    db.delete(TABLE, "character_id = ?", arrayOf(characterId))
                }
                messages.forEach { m ->
                    db.insertWithOnConflict(
                        TABLE, null,
                        ContentValues().apply {
                            put("character_id", characterId)
                            put("message_id", m.id)
                            put("role", m.role)
                            put("content", m.content)
                            put("created_at", m.createdAt)
                        },
                        SQLiteDatabase.CONFLICT_IGNORE,
                    )
                }
                // 仅保留该角色最近 200 条
                db.execSQL(
                    "DELETE FROM cached_messages WHERE character_id = ? AND message_id NOT IN " +
                        "(SELECT message_id FROM cached_messages WHERE character_id = ? " +
                        "ORDER BY created_at DESC, message_id DESC LIMIT $MAX_ROWS)",
                    arrayOf(characterId, characterId),
                )
                db.setTransactionSuccessful()
            } finally {
                db.endTransaction()
            }
        } catch (e: CancellationException) {
            // 协程取消语义保留传播；事务已在 finally 中结束并回滚。
            throw e
        } catch (e: Exception) {
            // 本地缓存只是服务端消息的副本：SQLite/数据库异常记录日志并正常返回，
            // 不解除作废标记（墓碑保持，recent 继续返回空），避免从 viewModelScope 协程向上传播崩溃。
            android.util.Log.w("Roleplay", "message cache insert failed: ${e.javaClass.simpleName}", e)
            return
        }
        // 仅在事务成功提交后才解除作废；若写入期间再次作废（令牌变化），不会误解新标记。
        tombstones.onInsertSucceeded(characterId, insertToken)
    }

    fun deleteCharacter(characterId: String) {
        // 先同步标记作废并递增世代，再删除：即使 SQLite 删除失败/抛异常，作废标记也持久保留，
        // 旧行不会被 recent 读出，旧实例在清空前发起的迟到写入也会被世代挡住。
        val token = markInvalidated(characterId)
        writableDatabase.delete(TABLE, "character_id = ?", arrayOf(characterId))
        // 仅在删除成功后解除作废（旧行已删）；失败时异常向上抛出，调用方捕获并提示，标记保持作废。
        tombstones.onDeleteSucceeded(characterId, token)
    }

    fun recent(characterId: String): List<Message> {
        // 作废状态下绝不读出 SQLite 旧行；正常角色维持原有查询路径。
        if (tombstones.isInvalidated(characterId)) return emptyList()
        val out = tombstones.readOrEmpty(characterId) { queryMessages(characterId) }
        // 查询期间若刚被作废（如清空入口先置标记），丢弃本次读到的旧数据。
        return if (tombstones.isInvalidated(characterId)) emptyList() else out
    }

    private fun queryMessages(characterId: String): List<Message> {
        val cursor = readableDatabase.query(
            TABLE, arrayOf("message_id", "role", "content", "created_at"),
            "character_id = ?", arrayOf(characterId), null, null,
            "created_at ASC, message_id ASC",
        )
        val out = mutableListOf<Message>()
        cursor.use {
            while (it.moveToNext()) {
                out.add(
                    Message(
                        it.getString(0), null, characterId, it.getString(1), it.getString(2),
                        null, null, it.getString(3),
                    )
                )
            }
        }
        return out
    }

    companion object {
        const val TABLE = "cached_messages"
        const val MAX_ROWS = 200
        /** 每角色缓存作废标记的独立 SharedPreferences 文件/键。 */
        private const val TOMBSTONE_PREFS = "roleplay_message_cache_tombstones"
        private const val KEY_TOMBSTONES = "invalidated_character_ids"

        /** 纯函数：合并服务端历史与本地缓存，按 message_id 去重、按时间升序（JVM 可测）。 */
        fun merge(local: List<Message>, remote: List<Message>): List<Message> {
            val byId = LinkedHashMap<String, Message>()
            local.forEach { if (it.id.isNotBlank()) byId[it.id] = it }
            // 服务端为唯一事实来源：同 id 时远端覆盖本地（时间/内容以远端为准）
            remote.forEach { if (it.id.isNotBlank()) byId[it.id] = it }
            return byId.values.sortedWith(compareBy<Message> { it.createdAt }.thenBy { it.id })
                .takeLast(MAX_ROWS)
        }
    }
}
