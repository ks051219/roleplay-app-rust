package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

import android.os.SystemClock
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.dragon.roleplay.core.ApiResult
import com.dragon.roleplay.core.RoleplayLog
import com.dragon.roleplay.core.SseClient
import com.dragon.roleplay.core.SseEvent
import com.dragon.roleplay.core.TokenStore
import com.dragon.roleplay.data.Message
import com.dragon.roleplay.data.MessageCache
import com.dragon.roleplay.data.MessageReconciler
import com.dragon.roleplay.data.GrowthState
import com.dragon.roleplay.data.Models
import com.dragon.roleplay.data.StateSnapshotParams
import com.dragon.roleplay.data.StateSnapshotRules
import com.dragon.roleplay.data.nullableString
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import okhttp3.Call
import org.json.JSONObject
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.TimeZone
import java.util.UUID

/** B5：发送完成后的后台历史核对延迟；先让本地结果立即上屏，再静默校验差异。 */
private const val POST_SEND_RECONCILE_DELAY_MS = 600L

/** 回合结束后多久去查记忆整理的失败记录；留出后台整理一轮所需的时间，查不到就等下一轮或下次启动再查。 */
private const val EXTRACT_ALERT_CHECK_DELAY_MS = 5_000L

class ChatViewModel(
    private val root: AppViewModel,
    private val characterId: String,
    private val sessionId: String? = null,
) : ViewModel() {
    private val _messages = MutableStateFlow<List<Message>>(emptyList())
    val messages: StateFlow<List<Message>> = _messages
    private val _partial = MutableStateFlow("")
    val partial: StateFlow<String> = _partial
    private val _disconnected = MutableStateFlow(false)
    val disconnected: StateFlow<Boolean> = _disconnected
    private val _error = MutableStateFlow<String?>(null)
    val error: StateFlow<String?> = _error
    /** 校验类错误的错误条需要跨 reconnect 保留，避免重连成功清掉中文原因。 */
    private var errorSticky = false
    private val _busy = MutableStateFlow(false)
    val busy: StateFlow<Boolean> = _busy
    /** 重新生成请求进行中：防止长按菜单重复发起多个 regenerate POST。 */
    private val _regenerating = MutableStateFlow(false)
    val regenerating: StateFlow<Boolean> = _regenerating
    private val _growth = MutableStateFlow<GrowthState?>(null)
    val growth: StateFlow<GrowthState?> = _growth
    private val _stateSnapshot = MutableStateFlow<String?>(null)
    val stateSnapshot: StateFlow<String?> = _stateSnapshot
    /** 状态快照请求进行中（首次/切换聊天/延迟刷新）；界面在无可用值时显示「同步中…」。 */
    private val _stateLoading = MutableStateFlow(true)
    val stateLoading: StateFlow<Boolean> = _stateLoading
    private val _historyLoaded = MutableStateFlow(false)
    val historyLoaded: StateFlow<Boolean> = _historyLoaded
    /** 当前消息窗口实际来自哪个 chat（普通聊天为 active_chat_id 或旧普通会话，舞台为 session_id）。 */
    private val _currentChatId = MutableStateFlow<String?>(sessionId)
    val currentChatId: StateFlow<String?> = _currentChatId
    /** 当前消息窗口是否为 around 旧消息查看窗口（普通会话/舞台一视同仁只读）。 */
    private val _oldWindow = MutableStateFlow(false)
    val oldWindow: StateFlow<Boolean> = _oldWindow
    /** 当前舞台是否已结束（只读查看，不是 around 窗口；查不到或网络失败保持 false，由服务端兜底拦写）。 */
    private val _stageEnded = MutableStateFlow(false)
    val stageEnded: StateFlow<Boolean> = _stageEnded
    /** 「查看最新」加载中状态由 ViewModel 统一维护，避免 UI 本地状态因请求被取消而永久卡住。 */
    private val _latestLoading = MutableStateFlow(false)
    val latestLoading: StateFlow<Boolean> = _latestLoading

    private val isoNow = SimpleDateFormat("yyyy-MM-dd'T'HH:mm:ss.SSS'Z'", Locale.US).apply {
        timeZone = TimeZone.getTimeZone("UTC")
    }

    private fun nowIso(): String = isoNow.format(Date())

    /** 切换/重新进入查看页面时清除旧窗口标记，由后续定位结果重新决定是否只读。 */
    fun resetOldWindow() {
        if (disposed) return
        _oldWindow.value = false
    }

    /** 解析响应里的 chat_id：hasChatId=false 表示字段缺失/JSON 无法解析；显式 null 得到 hasChatId=true, chatId=null。 */
    private fun parseChatId(body: String): Pair<Boolean, String?> {
        val o = runCatching { JSONObject(body) }.getOrNull() ?: return false to null
        // 接口固定返回 chat_id；显式 JSON null 表示当前没有聊天，必须置空而不是留下字符串 "null"。
        if (!o.has("chat_id")) return false to null
        return true to o.nullableString("chat_id")?.trim()?.takeIf { it.isNotEmpty() }
    }

    /** 后台解析结果：历史消息与 chat_id 一起返回，避免主线程再次全量解析 JSON。 */
    private data class ParsedHistory(
        val remote: List<Message>,
        val hasChatId: Boolean,
        val chatId: String?,
    )

    private fun parseHistory(body: String): ParsedHistory {
        // 消息列表与 chat_id 共用同一次 JSONObject 解析，避免整段历史被重复解析。
        val o = runCatching { JSONObject(body) }.getOrNull()
            ?: return ParsedHistory(emptyList(), false, null)
        val remote = Models.messages(o)
        val hasChatId = o.has("chat_id")
        val chatId = o.nullableString("chat_id")?.trim()?.takeIf { it.isNotEmpty() }
        return ParsedHistory(remote, hasChatId, chatId)
    }

    private fun applyChatId(hasChatId: Boolean, newValue: String?) {
        if (!hasChatId) return
        val oldValue = _currentChatId.value
        _currentChatId.value = newValue
        if (sessionId != null || newValue == oldValue) return
        // 普通聊天切换了正在查看的 chat：不属于新目标的旧快照立即清掉，不能继续显示 active/旧窗口状态。
        if (_stateSnapshot.value != null && !StateSnapshotRules.keepsSnapshot(stateSnapshotOwner, newValue)) {
            _stateSnapshot.value = null
            stateSnapshotOwner = null
        }
        // 目标已变化：作废针对旧目标/未知目标的在途请求，由调用方随后调用的 loadStateSnapshot() 拉新目标。
        cancelPendingStateRequest()
        // 旧快照被清掉时立即进入同步态，避免切换聊天瞬间闪出「暂无」；保留旧快照则继续展示已有值。
        _stateLoading.value = _stateSnapshot.value == null
    }

    private var streamJob: Job? = null
    private var locateJob: Job? = null
    private var loadLatestJob: Job? = null
    private var reconnectJob: Job? = null
    private var stateLoadJob: Job? = null
    private var stateLoadParams: StateSnapshotParams? = null
    private var stateRefreshJob: Job? = null
    /** 状态快照请求令牌：旧响应不能覆盖更新的快照（含 SSE done 带回的快照）。 */
    private var stateRequestSeq = 0L
    /** 普通聊天最近一次成功快照实际所属的 chat（null 表示无聊天/未知），切换查看目标时用于判断旧快照能否保留。 */
    private var stateSnapshotOwner: String? = null
    /** 窗口请求序号/令牌：locate 与 loadLatest 互相取消后，旧响应不能覆盖新动作。 */
    private var windowRequestSeq = 0L
    /** 重连请求令牌：重复 reconnect 时只允许最后一次成功/失败落地，旧失败不能覆盖新成功。 */
    private var reconnectSeq = 0L
    private var currentCall: Call? = null
    private var intentionallyCancelled = false
    /** 发送流令牌：新发送、手动停止、清空或关闭都会递增，旧流的收尾不得改动新流状态。 */
    private var streamSeq = 0L
    /** 重新生成令牌：清空重置或关闭后，旧请求的收尾不得改动新的重新生成状态。 */
    private var regenerateSeq = 0L
    /** B1：流式回复增量缓冲与节流刷新任务（每秒最多刷新约 10 次，终态前强制补齐）。 */
    private val partialBuffer = StreamingPartialBuffer()
    private var partialFlushJob: Job? = null
    /** B5：发送完成后的后台差异核对任务；新发送/清空/关闭或切换窗口时作废。 */
    private var postSendReconcileJob: Job? = null
    /** 初始化时记录该角色缓存清空世代；发现世代变新说明缓存已被外部清空/删除。 */
    private val cacheGeneration = CacheGenerationGuard { root.cache.clearVersion(characterId) }
    /** 显式生命周期关闭：关闭后不再启动请求，迟到响应/缓存写一律丢弃。 */
    @Volatile private var disposed = false

    init {
        // 进入普通聊天/舞台时主动拉一次对应会话的完整状态快照，不阻塞历史加载。
        loadStateSnapshot()
        val sid = sessionId
        if (sid != null) {
            viewModelScope.launch {
                when (val r = root.api.theaterSessions(characterId)) {
                    is ApiResult.Success -> {
                        if (disposed) return@launch
                        val current = withContext(Dispatchers.Default) {
                            Models.theaterSessions(r.body).firstOrNull { it.id == sid }
                        }
                        if (disposed) return@launch
                        // 新创建的 active 空舞台可能查不到：查不到保持 false，避免误判已结束。
                        if (current != null && current.status != "active") {
                            _stageEnded.value = true
                            // 舞台已结束：同时取消尚未触发的状态延迟刷新，避免结束后继续请求。
                            cancelStateRefresh()
                        }
                    }
                    is ApiResult.Failure -> Unit
                }
            }
        }
    }

    /**
     * 读取本地缓存（最多 200 条）。
     * B3 起首屏由 openChat 在同一协程里把缓存与服务端历史合并后一次提交；本方法保留为
     * 首屏网络失败时回退显示缓存（保持离线可读旧历史）及外部调用的兼容入口。
     */
    suspend fun loadCache() {
        if (disposed) return
        // 若缓存已被外部清空/删除，先丢弃旧内存/快照/窗口；此时不信任本地缓存（删除也可能失败），
        // 直接留空，由随后的 reconnect 从服务端拉取清空后的新历史。
        val externallyCleared = consumeExternalCacheClear()
        if (sessionId != null || externallyCleared) {
            _messages.value = emptyList()
            return
        }
        // 读取在后台进行：记录读取前的窗口/重连令牌与缓存世代，期间有新的窗口请求、重连或外部清空时，
        // 本次读到的旧缓存不再落地，避免覆盖后续结果或把已清空的缓存写回界面。
        val windowToken = windowRequestSeq
        val reconnectToken = reconnectSeq
        val cacheVersion = root.cache.clearVersion(characterId)
        val cached = try {
            withContext(Dispatchers.IO) { root.cache.recent(characterId) }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            android.util.Log.w("Roleplay", "loadCache failed: ${e.javaClass.simpleName}")
            emptyList()
        }
        if (disposed) return
        // 读取期间缓存被外部清空：丢弃本次读到的结果并重置旧状态，由随后的 reconnect 拉取新历史。
        if (consumeExternalCacheClear()) {
            _messages.value = emptyList()
            return
        }
        // 读取期间已有新的窗口/重连请求或缓存世代变化：旧缓存不能覆盖后续结果。
        if (windowToken != windowRequestSeq || reconnectToken != reconnectSeq ||
            cacheVersion != root.cache.clearVersion(characterId)) return
        _messages.value = cached
    }

    /** B1：丢弃流式增量缓冲并停止待执行的节流刷新（不改当前 _partial 显示文本）。 */
    private fun clearPartialBuffer() {
        partialFlushJob?.cancel()
        partialFlushJob = null
        partialBuffer.clear()
    }

    /** 立即取出缓冲中剩余的增量（Done 等终态前调用，保证最终文本完整）。 */
    private fun drainPartialBuffer(token: Long) {
        partialFlushJob?.cancel()
        partialFlushJob = null
        if (disposed || token != streamSeq) return
        val chunk = partialBuffer.takeReady(SystemClock.elapsedRealtime(), force = true)
        if (!chunk.isNullOrEmpty()) _partial.value += chunk
    }

    /** 已到节流时间：把缓冲的新增文字追加到 _partial；若仍有积压则安排下一次刷新。 */
    private fun schedulePartialFlush(token: Long) {
        if (partialFlushJob?.isActive == true) return
        partialFlushJob = viewModelScope.launch {
            delay(StreamingPartialBuffer.DEFAULT_MIN_INTERVAL_MS)
            partialFlushJob = null
            if (disposed || token != streamSeq) return@launch
            val chunk = partialBuffer.takeReady(SystemClock.elapsedRealtime(), force = true)
            if (!chunk.isNullOrEmpty()) _partial.value += chunk
            if (partialBuffer.hasPending() && !disposed && token == streamSeq) schedulePartialFlush(token)
        }
    }

    /** 收到一段流式增量：立即首刷，100ms 内的后续增量合并到下一次刷新，避免每个 delta 刷新整页。 */
    private fun appendPartialDelta(delta: String, token: Long) {
        if (disposed || token != streamSeq) return
        partialBuffer.append(delta)
        if (partialFlushJob?.isActive == true) return
        val chunk = partialBuffer.takeReady(SystemClock.elapsedRealtime())
        if (!chunk.isNullOrEmpty()) _partial.value += chunk
        if (partialBuffer.hasPending()) schedulePartialFlush(token)
    }

    /** 作废所有在途窗口请求（定位 / 查看最新 / 重连），清空记录时也复用。 */
    private fun cancelPendingWindowRequests() {
        windowRequestSeq++
        reconnectSeq++
        cancelPostSendReconcile()
        locateJob?.cancel()
        locateJob = null
        loadLatestJob?.cancel()
        loadLatestJob = null
        reconnectJob?.cancel()
        reconnectJob = null
        _latestLoading.value = false
    }

    private fun cancelStateRefresh() {
        stateRefreshJob?.cancel()
        stateRefreshJob = null
    }

    /** 作废在途状态快照请求：取消并递增令牌，旧响应不能再落地；同时取消旧的延迟刷新。 */
    private fun cancelPendingStateRequest() {
        stateRequestSeq++
        stateLoadJob?.cancel()
        stateLoadJob = null
        stateLoadParams = null
        cancelStateRefresh()
    }

    /**
     * 清空后重置本实例内存状态：取消在途窗口/状态/流请求，丢弃旧消息、旧窗口、旧目标与状态快照。
     * 普通聊天 _currentChatId 置空；舞台回到固定 sessionId。成长与舞台结束标记不属于聊天内容，保留。
     */
    private fun resetChatStateAfterClear() {
        cancelPendingWindowRequests()
        cancelPendingStateRequest()
        intentionallyCancelled = true
        streamSeq++
        regenerateSeq++
        clearPartialBuffer()
        streamJob?.cancel()
        streamJob = null
        currentCall?.cancel()
        currentCall = null
        _messages.value = emptyList()
        _partial.value = ""
        _disconnected.value = false
        _error.value = null
        errorSticky = false
        _busy.value = false
        _regenerating.value = false
        _stateSnapshot.value = null
        stateSnapshotOwner = null
        _stateLoading.value = false
        _historyLoaded.value = false
        _oldWindow.value = false
        _currentChatId.value = sessionId
        _latestLoading.value = false
    }

    /**
     * 检测当前缓存世代是否比初始化/上次同步时更新（外部清空或删除角色聊天缓存）。
     * 发现后丢弃旧内存消息/窗口/快照并作废在途请求，再推进已见世代；同一世代只处理一次。
     */
    private fun consumeExternalCacheClear(): Boolean {
        if (cacheGeneration.consumeIfNewer() == null) return false
        resetChatStateAfterClear()
        return true
    }

    /**
     * 拉取当前查看窗口的完整状态快照（GET /api/characters/:cid/state-snapshot）：
     * - 舞台：带当前 sessionId（沿用舞台 session 逻辑）；
     * - 普通聊天：带正在查看的 chat_id（_currentChatId：active 或定位到的旧普通会话）；
     *   未知/空白时省略参数，让后端回退 active_chat_id。
     * 成功需通过请求令牌与（普通聊天）chat 归属校验才覆盖；失败/不匹配不写入、不读旧 character_states 兜底。
     * 切换查看目标时旧目标快照已在 applyChatId 清掉，等待这里拉到新目标快照。
     * 同一参数已有在途请求时直接复用，避免初始进入舞台时重复请求。
     * 在 viewModelScope 中异步执行，不阻塞历史加载。
     */
    fun loadStateSnapshot() {
        if (disposed) return
        // 外部清空后旧目标/旧快照已作废；先重置，再用清空后的目标参数拉新快照。
        consumeExternalCacheClear()
        val requestedChatId = _currentChatId.value?.trim()?.takeIf { it.isNotEmpty() }
        val params = StateSnapshotRules.params(sessionId, requestedChatId)
        if (stateLoadJob?.isActive == true && stateLoadParams == params) return
        val requestId = ++stateRequestSeq
        stateLoadJob?.cancel()
        stateLoadParams = params
        _stateLoading.value = true
        stateLoadJob = viewModelScope.launch {
            when (val r = root.api.getState(characterId, sessionId = params.sessionId, chatId = params.chatId)) {
                is ApiResult.Success -> {
                    if (disposed || requestId != stateRequestSeq) return@launch
                    // 请求期间缓存被外部清空：旧响应可能属于清空前目标，丢弃并按新世代重新拉取。
                    if (consumeExternalCacheClear()) {
                        loadStateSnapshot()
                        return@launch
                    }
                    val body = r.body
                    if (sessionId == null) {
                        // 完整 JSON 解析放到后台；解析是挂起点，返回后重新核对关闭/令牌/清空世代。
                        val (hasChatIdField, serverChatId) = withContext(Dispatchers.Default) { parseChatId(body) }
                        if (disposed || requestId != stateRequestSeq) return@launch
                        if (consumeExternalCacheClear()) {
                            loadStateSnapshot()
                            return@launch
                        }
                        val currentTarget = _currentChatId.value?.trim()?.takeIf { it.isNotEmpty() }
                        if (!StateSnapshotRules.acceptsNormal(
                                requestedTarget = requestedChatId,
                                currentTarget = currentTarget,
                                hasChatIdField = hasChatIdField,
                                serverChatId = serverChatId,
                            )
                        ) {
                            _stateLoading.value = false
                            return@launch
                        }
                        stateSnapshotOwner = StateSnapshotRules.ownerOf(
                            hasChatIdField = hasChatIdField,
                            serverChatId = serverChatId,
                            requestedTarget = requestedChatId,
                        )
                    }
                    _stateSnapshot.value = body
                    _stateLoading.value = false
                }
                is ApiResult.Failure -> {
                    if (disposed || requestId != stateRequestSeq) return@launch
                    _stateLoading.value = false
                }
            }
        }
    }

    /**
     * SSE done 带回的最新快照：先校验归属，接受后才作废在途拉取并覆盖；拒绝时不改令牌/不取消拉取。
     * 完整 JSON 解析放到后台；解析是挂起点，返回后重新核对关闭/缓存世代/查看目标与只读窗口。
     */
    private suspend fun applyServerState(raw: String) {
        val (hasChatIdField, serverChatId) = withContext(Dispatchers.Default) { parseChatId(raw) }
        if (disposed) throw CancellationException("ChatViewModel disposed")
        if (consumeExternalCacheClear()) {
            reconnect()
            throw CancellationException("cache cleared")
        }
        val currentTarget = _currentChatId.value?.trim()?.takeIf { it.isNotEmpty() }
        if (!StateSnapshotRules.acceptsServerState(
                oldWindow = _oldWindow.value,
                sessionId = sessionId,
                currentTarget = currentTarget,
                hasChatIdField = hasChatIdField,
                serverChatId = serverChatId,
            )
        ) return
        cancelPendingStateRequest()
        if (sessionId == null) {
            stateSnapshotOwner = StateSnapshotRules.ownerOf(
                hasChatIdField = hasChatIdField,
                serverChatId = serverChatId,
                requestedTarget = currentTarget,
            )
        }
        _stateSnapshot.value = raw
        _stateLoading.value = false
    }

    /**
     * 回复完成后安排状态快照延迟刷新：后端抽取在 Done 之后于后台执行，稍后重新拉取当前 chat 的快照。
     * 任务记录发起时的流/窗口/重连/缓存世代与 chat 目标；任一变化、进入只读窗口或页面关闭都停止，
     * 避免旧 chat 的刷新覆盖新 chat；同一参数已有在途请求时 loadStateSnapshot 会复用，不并发重复请求。
     */
    private fun scheduleStateRefreshAfterDone(streamToken: Long) {
        cancelStateRefresh()
        val windowToken = windowRequestSeq
        val reconnectToken = reconnectSeq
        val cacheVersion = root.cache.clearVersion(characterId)
        val target = _currentChatId.value
        stateRefreshJob = viewModelScope.launch {
            val startedAt = SystemClock.elapsedRealtime()
            for (delayMs in StateRefreshPolicy.refreshDelaysMs) {
                val remaining = delayMs - (SystemClock.elapsedRealtime() - startedAt)
                if (remaining > 0) delay(remaining)
                if (!stateRefreshStillValid(streamToken, windowToken, reconnectToken, cacheVersion, target)) {
                    return@launch
                }
                loadStateSnapshot()
            }
        }
    }

    private fun stateRefreshStillValid(
        streamToken: Long,
        windowToken: Long,
        reconnectToken: Long,
        cacheVersion: Long,
        target: String?,
    ): Boolean = StateRefreshPolicy.canRefresh(
        disposed = disposed,
        streamMatches = streamToken == streamSeq,
        windowMatches = windowToken == windowRequestSeq,
        reconnectMatches = reconnectToken == reconnectSeq,
        oldWindow = _oldWindow.value,
        stageEnded = _stageEnded.value,
        chatMatches = sessionId != null || _currentChatId.value == target,
        cacheMatches = sessionId != null || cacheVersion == root.cache.clearVersion(characterId),
    )

    fun loadGrowth() {
        if (disposed) return
        viewModelScope.launch {
            when (val r = root.api.growth(characterId)) {
                is ApiResult.Success -> {
                    if (disposed) return@launch
                    val g = withContext(Dispatchers.Default) { Models.growth(r.body) }
                    if (disposed) return@launch
                    _growth.value = g
                    root.growthCache[characterId] = g
                }
                is ApiResult.Failure -> Unit
            }
        }
    }

    /** 把同一条消息的多个版本折叠成“最新一版可见”，顺序按时间。 */
    fun visibleMessages(all: List<Message>): List<Message> {
        val best = LinkedHashMap<String, Message>()
        all.forEach { m ->
            val key = m.versionGroup ?: m.id
            val old = best[key]
            if (old == null || m.versionNo > old.versionNo ||
                (m.versionNo == old.versionNo && m.createdAt >= old.createdAt)) {
                best[key] = m
            }
        }
        return best.values.sortedWith(compareBy<Message> { it.createdAt }.thenBy { it.id })
    }

    /** 非流式写操作的失败统一处理：校验类只保留常驻错误条（不重复 toast），其他沿用 toast。 */
    private fun applyActionFailure(r: ApiResult.Failure) {
        if (disposed) return
        val display = ChatFailurePolicy.errorMessage(r.code, r.message)
        if (ChatFailurePolicy.isValidationFailure(r.code, r.status)) {
            _disconnected.value = false
            _error.value = display
            errorSticky = true
        } else {
            root.show(display)
        }
    }

    /** 编辑并另存为新版本（只追加，旧版本保留）。旧消息查看窗口只读，不写入。 */
    fun addVersion(message: Message, content: String, onDone: () -> Unit = {}) {
        if (disposed) return
        // 缓存被外部清空后旧消息已不属于当前会话，不能继续对旧消息发起写入。
        if (consumeExternalCacheClear()) return
        if (!ChatWindowPolicy.canWrite(_oldWindow.value, _stageEnded.value)) {
            root.show(ChatWindowPolicy.readOnlyHint(_oldWindow.value, _stageEnded.value))
            return
        }
        if (_regenerating.value) {
            root.show(ChatWindowPolicy.REGENERATING_HINT)
            return
        }
        if (_busy.value) {
            root.show(ChatWindowPolicy.GENERATING_HINT)
            return
        }
        val text = content.trim()
        if (text.isEmpty()) return
        viewModelScope.launch {
            when (val r = root.api.addMessageVersion(characterId, message.id, text)) {
                is ApiResult.Success -> { if (disposed) return@launch; onDone(); reconnect() }
                is ApiResult.Failure -> applyActionFailure(r)
            }
        }
    }

    /** 重新生成 assistant 回复，结果作为新版本追加。旧消息查看窗口只读，不写入。 */
    fun regenerate(message: Message) {
        if (disposed) return
        if (consumeExternalCacheClear()) return
        val gate = ChatFailurePolicy.regenerateGate(
            canWrite = ChatWindowPolicy.canWrite(_oldWindow.value, _stageEnded.value),
            isAssistant = message.role == "assistant",
            isBusy = _busy.value,
            isRegenerating = _regenerating.value,
        )
        when (gate) {
            RegenerateGate.READ_ONLY -> {
                root.show(ChatWindowPolicy.readOnlyHint(_oldWindow.value, _stageEnded.value))
                return
            }
            RegenerateGate.IGNORE -> return
            RegenerateGate.REGENERATING -> {
                root.show(ChatWindowPolicy.REGENERATING_HINT)
                return
            }
            RegenerateGate.BUSY -> return
            RegenerateGate.START -> Unit
        }
        // 先作废在途 locate/loadLatest：否则旧的定位成功会把窗口切成只读，本次成功后的 reconnect 会被跳过。
        cancelLocate()
        val token = ++regenerateSeq
        _regenerating.value = true
        _disconnected.value = false
        _error.value = null
        errorSticky = false
        viewModelScope.launch {
            try {
                runCatching { if (!disposed) root.show("正在重新生成……") }
                when (val r = root.api.regenerateMessage(characterId, message.id, root.generation.value)) {
                    is ApiResult.Success -> {
                        if (disposed || regenerateSeq != token) return@launch
                        val (outOfCharacter, messageText) = runCatching {
                            val obj = JSONObject(r.body)
                            val flag = obj.optBoolean("out_of_character", false)
                            val text = if (obj.has("message") && !obj.isNull("message")) obj.optString("message") else ""
                            flag to text
                        }.getOrDefault(false to "")
                        ChatFailurePolicy.regenerateSuccessToast(outOfCharacter, messageText)?.let { root.show(it) }
                        reconnect()
                    }
                    is ApiResult.Failure -> {
                        if (disposed || regenerateSeq != token) return@launch
                        applyActionFailure(r)
                    }
                }
            } finally {
                if (regenerateSeq == token) _regenerating.value = false
            }
        }
    }

    /**
     * 进入聊天首屏加载（B3）：普通聊天把本地缓存与服务端最近历史合并后一次提交，避免先展示缓存再全量替换。
     * 搜索跳转或舞台传 includeCache=false，保持只走服务端历史。
     */
    fun openChat(includeCache: Boolean = true) {
        launchReconnect(includeCache = includeCache && sessionId == null)
    }

    /** 断线重连：只拉服务端历史对齐，绝不重新 POST 同一 client_msg_id。 */
    fun reconnect() {
        launchReconnect(includeCache = false)
    }

    private fun launchReconnect(includeCache: Boolean) {
        if (disposed) return
        // 缓存被外部清空/删除后，必须先丢弃旧内存列表/旧窗口，再按新世代重新拉取；
        // 否则旧 _messages 会以“清空后版本”为基线重新 merge 并写回缓存（B1）。
        consumeExternalCacheClear()
        if (!ChatWindowPolicy.canWrite(_oldWindow.value)) {
            // around 旧消息窗口只读：不能把窗口与 active 会话最近 100 条合并，避免串会话。
            android.util.Log.i("Roleplay", "reconnect skipped: old window read-only")
            return
        }
        android.util.Log.i("Roleplay", "reconnect $characterId")
        val requestId = ++reconnectSeq
        val windowToken = windowRequestSeq
        // 记录发起时的缓存清空世代：清空后迟到的旧实例缓存写入直接丢弃，不能让缓存复活。
        val cacheVersion = root.cache.clearVersion(characterId)
        reconnectJob?.cancel()
        reconnectJob = viewModelScope.launch {
            when (val r = root.api.history(characterId, 100, sessionId)) {
                is ApiResult.Success -> {
                    // 启动后窗口请求令牌变化（locate/loadLatest/cancelLocate/send/clearChat）或已切到旧窗口只读：丢弃本次响应。
                    if (disposed || requestId != reconnectSeq || windowToken != windowRequestSeq ||
                        !ChatWindowPolicy.canWrite(_oldWindow.value)) return@launch
                    // 请求期间缓存被外部清空：这次响应可能来自清空前，丢弃并按新世代重拉，绝不采用旧历史。
                    if (consumeExternalCacheClear()) {
                        reconnect()
                        return@launch
                    }
                    // JSON 解析与合并/排序属于纯计算，放到 Default 线程，避免 100 条历史进入时卡主线程。
                    val parsed = withContext(Dispatchers.Default) { parseHistory(r.body) }
                    // 解析/合并期间窗口可能已被切换或取消：写回前再次校验令牌与旧窗口只读状态。
                    if (disposed || requestId != reconnectSeq || windowToken != windowRequestSeq ||
                        !ChatWindowPolicy.canWrite(_oldWindow.value)) return@launch
                    // 解析期间被外部清空：旧响应作废，重拉。
                    if (consumeExternalCacheClear()) {
                        reconnect()
                        return@launch
                    }
                    // 首屏加载时把本地缓存也并入同一份 merged，只在下面统一提交一次；后续重连只用内存消息。
                    val local = if (includeCache) {
                        val cached = try {
                            withContext(Dispatchers.IO) { root.cache.recent(characterId) }
                        } catch (e: CancellationException) {
                            throw e
                        } catch (e: Exception) {
                            android.util.Log.w("Roleplay", "open chat cache read failed: ${e.javaClass.simpleName}")
                            emptyList()
                        }
                        if (disposed || requestId != reconnectSeq || windowToken != windowRequestSeq ||
                            !ChatWindowPolicy.canWrite(_oldWindow.value)) return@launch
                        if (consumeExternalCacheClear()) {
                            reconnect()
                            return@launch
                        }
                        cached
                    } else {
                        // 使用本地内存消息作为 merge local 前最后核对世代；清空后本地列表为空，旧消息不会再并入。
                        _messages.value.filter { !it.id.startsWith("local_") }
                    }
                    val merged = withContext(Dispatchers.Default) { MessageCache.merge(local, parsed.remote) }
                    if (disposed || requestId != reconnectSeq || windowToken != windowRequestSeq ||
                        !ChatWindowPolicy.canWrite(_oldWindow.value)) return@launch
                    // 合并期间被外部清空 / 写回内存与缓存前最后核对世代：
                    // 清空后绝不把清空前列表写回，丢弃合并结果并按新世代重拉。
                    if (consumeExternalCacheClear()) {
                        reconnect()
                        return@launch
                    }
                    if (sessionId == null && cacheVersion != root.cache.clearVersion(characterId)) {
                        consumeExternalCacheClear()
                        reconnect()
                        return@launch
                    }
                    applyChatId(parsed.hasChatId, parsed.chatId)
                    android.util.Log.i("Roleplay", "history remote=${parsed.remote.size} local=${local.size}")
                    _messages.value = merged
                    if (!disposed && sessionId == null && cacheVersion == root.cache.clearVersion(characterId)) {
                        withContext(Dispatchers.IO) {
                            // 写缓存前再次核对关闭、清空世代与只读窗口，避免挂起期间状态变化后把旧数据写回缓存。
                            if (!disposed && sessionId == null &&
                                cacheVersion == root.cache.clearVersion(characterId) &&
                                ChatWindowPolicy.canWrite(_oldWindow.value)) {
                                root.cache.insert(characterId, merged.filter { !it.id.startsWith("local_") })
                            }
                        }
                    }
                    // 写缓存是挂起点：期间若有新窗口/重连/清空/只读，丢弃本次后续状态更新，避免覆盖新状态。
                    if (disposed || requestId != reconnectSeq || windowToken != windowRequestSeq ||
                        !ChatWindowPolicy.canWrite(_oldWindow.value)) return@launch
                    if (consumeExternalCacheClear()) {
                        reconnect()
                        return@launch
                    }
                    if (sessionId == null && cacheVersion != root.cache.clearVersion(characterId)) {
                        consumeExternalCacheClear()
                        reconnect()
                        return@launch
                    }
                    _partial.value = ""
                    _disconnected.value = false
                    if (!errorSticky) _error.value = null
                    _busy.value = false
                    _historyLoaded.value = true
                    loadGrowth()
                    loadStateSnapshot()
                }
                is ApiResult.Failure -> {
                    // 旧重连的失败（含被新 reconnect 取代的请求）不能覆盖新成功或新窗口状态。
                    if (disposed || requestId != reconnectSeq || windowToken != windowRequestSeq ||
                        !ChatWindowPolicy.canWrite(_oldWindow.value)) return@launch
                    // 外部清空发生在请求期间：旧失败不再展示，按新世代重新拉取。
                    if (consumeExternalCacheClear()) {
                        reconnect()
                        return@launch
                    }
                    if (includeCache) {
                        // 首屏合并加载失败时回退显示本地缓存，保持离线也能看到历史（旧行为）。
                        loadCache()
                        if (disposed || requestId != reconnectSeq || windowToken != windowRequestSeq ||
                            !ChatWindowPolicy.canWrite(_oldWindow.value)) return@launch
                    }
                    // 重连失败不置 historyLoaded，避免带目标的搜索跳转继续自动 locate；
                    // 置错误态与 disconnected 以便 resumeTick / 横幅重试。
                    _historyLoaded.value = false
                    _disconnected.value = true
                    errorSticky = false
                    _error.value = "重新连接失败：${userErrorText(r.code, r.message)}"
                    root.show("重新连接失败：${userErrorText(r.code, r.message)}")
                }
            }
        }
    }

    /**
     * B5：发送成功后的后台历史核对。本地消息已经立即上屏，这里延迟拉一次服务端历史，
     * 只在内容确有差异时用 MessageReconciler 发布（保留未变化对象引用）；网络慢/失败不阻塞、不打扰已成功的回合。
     */
    private fun schedulePostSendReconcile(streamToken: Long) {
        cancelPostSendReconcile()
        val windowToken = windowRequestSeq
        val reconnectToken = reconnectSeq
        val cacheVersion = root.cache.clearVersion(characterId)
        postSendReconcileJob = viewModelScope.launch {
            delay(POST_SEND_RECONCILE_DELAY_MS)
            if (!reconcileStillValid(streamToken, windowToken, reconnectToken)) return@launch
            val r = root.api.history(characterId, 100, sessionId)
            if (r !is ApiResult.Success) return@launch
            if (!reconcileStillValid(streamToken, windowToken, reconnectToken)) return@launch
            if (consumeExternalCacheClear()) return@launch
            val parsed = withContext(Dispatchers.Default) { parseHistory(r.body) }
            if (!reconcileStillValid(streamToken, windowToken, reconnectToken)) return@launch
            if (consumeExternalCacheClear()) return@launch
            if (sessionId == null && cacheVersion != root.cache.clearVersion(characterId)) return@launch
            val local = _messages.value.filter { !it.id.startsWith("local_") }
            val reconciledDiff = withContext(Dispatchers.Default) {
                MessageReconciler.mergeIfChanged(local, parsed.remote)
            }
            if (reconciledDiff == null) return@launch
            val reconciled = reconciledDiff
            if (!reconcileStillValid(streamToken, windowToken, reconnectToken)) return@launch
            if (consumeExternalCacheClear()) return@launch
            if (sessionId == null && cacheVersion != root.cache.clearVersion(characterId)) return@launch
            applyChatId(parsed.hasChatId, parsed.chatId)
            android.util.Log.i("Roleplay", "post-send reconcile updated=${reconciled.size}")
            _messages.value = reconciled
            if (sessionId == null) {
                withContext(Dispatchers.IO) {
                    if (!disposed && cacheVersion == root.cache.clearVersion(characterId) &&
                        ChatWindowPolicy.canWrite(_oldWindow.value)) {
                        root.cache.insert(characterId, reconciled.filter { !it.id.startsWith("local_") })
                    }
                }
            }
        }
    }

    /** 后台核对仍有效：期间没有新发送/重新生成/新窗口切换/重连/清空/只读化。 */
    private fun reconcileStillValid(streamToken: Long, windowToken: Long, reconnectToken: Long): Boolean =
        !disposed && streamToken == streamSeq && windowToken == windowRequestSeq &&
            reconnectToken == reconnectSeq && !_busy.value && !_regenerating.value &&
            ChatWindowPolicy.canWrite(_oldWindow.value)

    private fun cancelPostSendReconcile() {
        postSendReconcileJob?.cancel()
        postSendReconcileJob = null
    }

    /**
     * 搜索跳转定位：用 around 窗口替换当前消息列表（用于超过最近 100 条的旧消息）。
     * chatId 仅普通聊天使用，用于精确查找旧普通会话；舞台固定按 sessionId 查找。
     * 成功回调 true；找不到目标消息时提示并回调 false。
     */
    fun locate(messageId: String, chatId: String? = null, onDone: (Boolean) -> Unit = {}) {
        if (disposed) return
        if (messageId.isBlank()) { onDone(false); return }
        consumeExternalCacheClear()
        if (_busy.value || _regenerating.value) {
            // 生成回复中不能切走消息窗口，否则后台 stream 完成后会往 around 窗口里追加/重连。
            root.show(if (_regenerating.value) ChatWindowPolicy.REGENERATING_HINT else "正在生成回复，完成后再查看历史消息")
            onDone(false)
            return
        }
        val requestId = ++windowRequestSeq
        cancelStateRefresh()
        locateJob?.cancel()
        loadLatestJob?.cancel()
        // 取消可能进行中的「查看最新」后，立即复位按钮状态；旧请求的 finally 因令牌不匹配不会再改动状态。
        _latestLoading.value = false
        locateJob = viewModelScope.launch {
            try {
                val queryChatId = if (sessionId == null) chatId?.takeIf { it.isNotBlank() } else null
                when (val r = root.api.history(characterId, 100, sessionId, around = messageId, chatId = queryChatId)) {
                    is ApiResult.Success -> {
                        if (disposed || requestId != windowRequestSeq) return@launch
                        // 请求期间缓存被外部清空：旧定位目标/响应作废，不写窗口也不重试旧目标。
                        if (consumeExternalCacheClear()) {
                            onDone(false)
                            return@launch
                        }
                        val parsed = withContext(Dispatchers.Default) { parseHistory(r.body) }
                        if (disposed || requestId != windowRequestSeq) return@launch
                        if (consumeExternalCacheClear()) {
                            onDone(false)
                            return@launch
                        }
                        if (parsed.remote.none { it.id == messageId }) {
                            root.show(ChatWindowPolicy.locateFailureHint("message_not_found", ""))
                            onDone(false)
                            return@launch
                        }
                        applyChatId(parsed.hasChatId, parsed.chatId)
                        _messages.value = parsed.remote
                        _partial.value = ""
                        _disconnected.value = false
                        _error.value = null
                        errorSticky = false
                        _historyLoaded.value = true
                        // around 查看窗口（普通会话与舞台相同）一律只读，直到 loadLatest 成功。
                        _oldWindow.value = true
                        // applyChatId 已切到目标 chat：立即刷新状态快照，旧普通会话/旧消息窗口不再显示 active 状态。
                        loadStateSnapshot()
                        onDone(true)
                    }
                    is ApiResult.Failure -> {
                        if (disposed || requestId != windowRequestSeq) return@launch
                        if (consumeExternalCacheClear()) {
                            onDone(false)
                            return@launch
                        }
                        root.show(ChatWindowPolicy.locateFailureHint(r.code, r.message))
                        onDone(false)
                    }
                }
            } finally {
                if (!disposed && requestId == windowRequestSeq) _latestLoading.value = false
            }
        }
    }

    /** 从旧消息窗口回到最新：重新拉取最近 100 条并整体替换当前窗口。 */
    fun loadLatest(onDone: (Boolean) -> Unit = {}) {
        if (disposed) return
        // 外部清空后旧窗口/旧列表作废；先重置，再按新世代拉取最新历史。
        consumeExternalCacheClear()
        if (_busy.value || _regenerating.value) {
            root.show(if (_regenerating.value) ChatWindowPolicy.REGENERATING_HINT else "正在生成回复，完成后再查看最新")
            onDone(false)
            return
        }
        val requestId = ++windowRequestSeq
        cancelStateRefresh()
        locateJob?.cancel()
        loadLatestJob?.cancel()
        _latestLoading.value = true
        val cacheVersion = root.cache.clearVersion(characterId)
        loadLatestJob = viewModelScope.launch {
            try {
                when (val r = root.api.history(characterId, 100, sessionId)) {
                    is ApiResult.Success -> {
                        if (disposed || requestId != windowRequestSeq) return@launch
                        // 请求期间缓存被外部清空：丢弃旧响应并重新拉取最新历史。
                        if (consumeExternalCacheClear()) {
                            loadLatest(onDone)
                            return@launch
                        }
                        val parsed = withContext(Dispatchers.Default) { parseHistory(r.body) }
                        if (disposed || requestId != windowRequestSeq) return@launch
                        if (consumeExternalCacheClear()) {
                            loadLatest(onDone)
                            return@launch
                        }
                        if (sessionId == null && cacheVersion != root.cache.clearVersion(characterId)) {
                            consumeExternalCacheClear()
                            loadLatest(onDone)
                            return@launch
                        }
                        applyChatId(parsed.hasChatId, parsed.chatId)
                        _messages.value = parsed.remote
                        _partial.value = ""
                        _disconnected.value = false
                        _error.value = null
                        errorSticky = false
                        _historyLoaded.value = true
                        // 只有成功切回最新窗口才解除旧窗口只读；失败或取消保持只读。
                        // stageEnded 是舞台结束只读，不随「查看最新」清除。
                        _oldWindow.value = false
                        _latestLoading.value = false
                        if (!disposed && sessionId == null && cacheVersion == root.cache.clearVersion(characterId)) {
                            withContext(Dispatchers.IO) {
                                // 写缓存前再次核对关闭与清空世代，避免挂起期间被清空后旧数据复活。
                                if (!disposed && sessionId == null &&
                                    cacheVersion == root.cache.clearVersion(characterId)) {
                                    root.cache.insert(characterId, parsed.remote)
                                }
                            }
                        }
                        // 写缓存是挂起点：期间若有新窗口/清空/只读变化，丢弃本次后续动作，避免覆盖新状态。
                        if (disposed || requestId != windowRequestSeq ||
                            !ChatWindowPolicy.canWrite(_oldWindow.value)) return@launch
                        if (consumeExternalCacheClear()) {
                            loadLatest(onDone)
                            return@launch
                        }
                        if (sessionId == null && cacheVersion != root.cache.clearVersion(characterId)) {
                            consumeExternalCacheClear()
                            loadLatest(onDone)
                            return@launch
                        }
                        loadGrowth()
                        loadStateSnapshot()
                        onDone(true)
                    }
                    is ApiResult.Failure -> {
                        if (disposed || requestId != windowRequestSeq) return@launch
                        if (consumeExternalCacheClear()) {
                            loadLatest(onDone)
                            return@launch
                        }
                        _latestLoading.value = false
                        root.show("加载最新消息失败：${userErrorText(r.code, r.message)}")
                        onDone(false)
                    }
                }
            } finally {
                if (!disposed && requestId == windowRequestSeq) _latestLoading.value = false
            }
        }
    }

    fun cancelLocate() {
        if (disposed) return
        windowRequestSeq++
        cancelStateRefresh()
        cancelPostSendReconcile()
        locateJob?.cancel()
        locateJob = null
        loadLatestJob?.cancel()
        loadLatestJob = null
        _latestLoading.value = false
    }

    fun send(text: String, trainingMode: Boolean = true, mode: String = "chat",
             optionsEnabled: Boolean = false, hookMode: String = "auto",
             directives: List<String> = emptyList(), onSent: (() -> Unit)? = null) {
        if (disposed) return
        // 外部清空后旧内存/旧窗口/旧快照作废，先重置再发送到清空后的会话。
        consumeExternalCacheClear()
        if (!ChatWindowPolicy.canWrite(_oldWindow.value, _stageEnded.value)) {
            root.show(ChatWindowPolicy.readOnlyHint(_oldWindow.value, _stageEnded.value))
            return
        }
        if (_regenerating.value) {
            root.show(ChatWindowPolicy.REGENERATING_HINT)
            return
        }
        val content = text.trim()
        if (content.isEmpty() || _busy.value) return
        if (TokenStore.isInsecureRemoteHttp(root.tokenStore.baseUrl)) {
            root.show("远程服务器需要使用 HTTPS 地址，请把地址改成 https:// 开头。")
            return
        }
        clearPartialBuffer()
        _busy.value = true
        // 发送即锁定当前窗口：递增 windowRequestSeq 并取消在途 locate/loadLatest，
        // 迟到的定位/重连结果因窗口令牌变化会被丢弃（不影响本次发送流）。
        cancelLocate()
        val sendCacheVersion = root.cache.clearVersion(characterId)
        intentionallyCancelled = false
        _disconnected.value = false
        _error.value = null
        errorSticky = false
        _partial.value = ""
        val clientMsgId = UUID.randomUUID().toString()
        // 本地占位（断线也能看到用户消息）；重连时用服务端历史替换
        val placeholder = Message("local_$clientMsgId", null, characterId, "user",
            content, null, clientMsgId, nowIso())
        _messages.value = _messages.value + placeholder

        // 锁屏/网络切换后旧 keep-alive 可能已被系统静默关闭；发送前丢掉空闲连接，避免复用死链路。
        root.client.resetConnections()
        val call = root.api.sendMessageCall(characterId, content, clientMsgId, trainingMode,
            root.generation.value, mode, optionsEnabled, hookMode, sessionId, directives)
        currentCall = call
        val streamToken = ++streamSeq
        streamJob?.cancel()
        streamJob = viewModelScope.launch {
            // 流已收到 Done 或 Error（或已由兜底清理）后不再重复收尾。
            var terminal = false
            // TurnStart 带来的服务端真实 id：Done 时用于本地替换用户占位和消息排序对齐。
            var turnUserMessageId: String? = null
            var turnChatId: String? = null
            // 统一按纯策略执行终态清理：出戏只 toast、不置断开；422 保留错误条且不自动重连；其他错误走断线重连。
            fun applyFailure(plan: ChatStreamErrorPlan) {
                if (terminal || disposed || streamToken != streamSeq) return
                terminal = true
                clearPartialBuffer()
                if (plan.clearBusy) _busy.value = false
                if (plan.clearPartial) _partial.value = ""
                if (plan.clearLocalPlaceholder) {
                    _messages.value = _messages.value.filterNot { it.id == placeholder.id }
                }
                _disconnected.value = plan.markDisconnected
                errorSticky = ChatFailurePolicy.preserveErrorBarOnReconnect(plan)
                if (plan.showErrorBar) _error.value = plan.displayMessage else _error.value = null
                if (plan.showToast) root.show(plan.displayMessage)
                if (plan.refreshHistory) reconnect()
            }
            try {
                SseClient.stream(call).flowOn(Dispatchers.IO).collect { ev ->
                    // 显式关闭后不再落地任何事件。
                    if (disposed) throw CancellationException("ChatViewModel disposed")
                    // 已被新发送/手动停止/清空替代的旧流：丢弃事件，不改新流状态。
                    if (streamToken != streamSeq) throw CancellationException("stream superseded")
                    // 清空世代变新：旧流的增量/完成事件全部丢弃，重置旧状态并重新拉取清空后的历史。
                    if (consumeExternalCacheClear()) {
                        reconnect()
                        throw CancellationException("cache cleared")
                    }
                    // Done/Error 之后到达的迟到事件一律丢弃，避免终态后又被 Delta 改回流式状态。
                    if (terminal) return@collect
                    when (ev) {
                        is SseEvent.TurnStart -> {
                            if (ev.chatId.isNotBlank()) {
                                turnChatId = ev.chatId
                                applyChatId(true, ev.chatId)
                            }
                            if (ev.userMessageId.isNotBlank()) turnUserMessageId = ev.userMessageId
                        }
                        is SseEvent.Delta -> appendPartialDelta(ev.text, streamToken)
                        is SseEvent.Done -> {
                            val rawState = ev.state
                            if (rawState != null) applyServerState(rawState)
                            // 先把节流缓冲里最后一点增量补进 _partial，再取完整文本。
                            drainPartialBuffer(streamToken)
                            val textDone = _partial.value
                            val doneUser = turnUserMessageId?.takeIf { it.isNotBlank() }?.let { uid ->
                                Message(
                                    id = uid, chatId = turnChatId, characterId = characterId, role = "user",
                                    content = content, turnId = null, clientMsgId = clientMsgId,
                                    createdAt = placeholder.createdAt,
                                )
                            }
                            // 服务端 done 自带 structured（场景/心声/选项/钩子），本地消息直接带上，避免先以旧版样式闪现再等后台核对。
                            val doneStructured = ev.structuredJson?.let { raw ->
                                runCatching { Models.parseStructured(JSONObject(raw)) }.getOrNull()
                            }
                            val doneMsg = if (textDone.isNotEmpty()) {
                                Message(
                                    id = ev.messageId ?: "local_done_$clientMsgId",
                                    chatId = turnChatId, characterId = characterId, role = "assistant",
                                    content = textDone, turnId = ev.turnId.takeIf { it.isNotBlank() },
                                    clientMsgId = null, createdAt = nowIso(), structured = doneStructured,
                                )
                            } else null
                            // B5：本地立即用服务端 id、structured 与已知文本替换占位并追加回复，先让本轮完整上屏；
                            // 随后后台核对服务端历史并只在确有差异时更新（补齐 createdAt/turnId 等服务端字段）。
                            val current = _messages.value
                            val userForUi = doneUser
                            val withUser = if (userForUi != null && current.any { it.id == placeholder.id }) {
                                val replacement = userForUi
                                current.map { if (it.id == placeholder.id) replacement else it }
                            } else current
                            if (doneUser != null || doneMsg != null) {
                                _messages.value = if (doneMsg != null) withUser + doneMsg else withUser
                            }
                            val cacheBatch = listOfNotNull(doneUser, doneMsg)
                            terminal = true
                            _partial.value = ""
                            clearPartialBuffer()
                            _busy.value = false
                            _historyLoaded.value = true
                            // 这一轮已成功送达并回复：再扣导演备注轮数、标记开场一次性指令已用。
                            onSent?.invoke()
                            loadGrowth()
                            loadStateSnapshot()
                            // 服务端的状态抽取已改到后台：刚取到的是「更新中」的快照，稍后带令牌校验刷新让顶部状态栏跟上。
                            scheduleStateRefreshAfterDone(streamToken)
                            // 记忆整理在本轮结束后于后台进行；稍后查一次有没有连续失败的记录，有则提示一次。
                            viewModelScope.launch {
                                delay(EXTRACT_ALERT_CHECK_DELAY_MS)
                                if (!disposed) root.notifyExtractAlert()
                            }
                            // 先排好后台上报/核对任务，再做本地缓存 IO，避免 IO 挂起期间用户又发送导致旧流取消新核对。
                            schedulePostSendReconcile(streamToken)
                            if (cacheBatch.isNotEmpty() &&
                                !disposed && sessionId == null && sendCacheVersion == root.cache.clearVersion(characterId)) {
                                try {
                                    withContext(Dispatchers.IO) {
                                        // 写缓存前再次核对关闭与清空世代，避免挂起期间被清空后旧数据复活。
                                        if (!disposed && sessionId == null &&
                                            sendCacheVersion == root.cache.clearVersion(characterId)) {
                                            root.cache.insert(characterId, cacheBatch)
                                        }
                                    }
                                } catch (e: CancellationException) {
                                    throw e
                                } catch (e: Exception) {
                                    // 服务端已确认完成：本地缓存写入失败不当作断线，后台核对会再补齐缓存。
                                    android.util.Log.w("Roleplay", "send cache insert failed: ${e.javaClass.simpleName}")
                                }
                            }
                        }
                        is SseEvent.Error -> {
                            if (intentionallyCancelled) return@collect
                            applyFailure(ChatFailurePolicy.planStreamError(ev.code, ev.message))
                        }
                        else -> Unit
                    }
                }
                // SSE 正常结束但未收到 Done/Error：兜底释放 busy、清占位并重连对齐服务端状态。
                if (!terminal && !intentionallyCancelled && streamToken == streamSeq && !disposed) {
                    RoleplayLog.log(root.client.appContext, "CHAT", "SSE 流结束但未收到 done cid=$characterId")
                    applyFailure(ChatFailurePolicy.planStreamError("network_error", "回复中断：连接已结束"))
                }
            } catch (e: CancellationException) {
                // 用户主动停止、被新请求取消或已关闭：不是断线，不弹错误。
                // 流已被替代/清空/关闭时由发起方维护状态，旧流收尾不覆盖新流。
                if (!disposed && streamToken == streamSeq) _busy.value = false
            } catch (e: Exception) {
                if (!disposed && !intentionallyCancelled && streamToken == streamSeq && !terminal) {
                    RoleplayLog.log(
                        root.client.appContext, "CHAT",
                        "发送消息连接失败 cid=$characterId url=${call.request().url}", e,
                    )
                    applyFailure(
                        ChatFailurePolicy.planStreamError("network_error", "连接已断开：${e.javaClass.simpleName}"),
                    )
                }
            }
        }
    }

    /** 清空该角色聊天记录（可选同时清空聊天产生的记忆），角色本身不删。 */
    fun clearChat(clearMemories: Boolean, onDone: () -> Unit = {}) {
        if (disposed) return
        // 若此前缓存已被外部清空，先重置旧内存状态，避免清空成功页面上残留旧快照/目标。
        consumeExternalCacheClear()
        if (!ChatWindowPolicy.canWrite(_oldWindow.value, _stageEnded.value)) {
            root.show(ChatWindowPolicy.readOnlyHint(_oldWindow.value, _stageEnded.value))
            return
        }
        if (!ChatWindowPolicy.canClearChat(_busy.value, _regenerating.value)) {
            root.show(if (_regenerating.value) ChatWindowPolicy.REGENERATING_HINT else "正在生成回复，请先停止")
            return
        }
        // 调用清空 API 之前先同步作废本地缓存并推进世代：即使 API 成功返回后离开页面/切舞台/切 cid
        // 导致协程被取消、本地 delete 未执行，旧缓存也已持久作废，recent 返回空。
        root.cache.invalidateCharacter(characterId)
        // 本次作废由本实例发起，先同步已见世代，避免等待接口期间被本实例误判成外部清空。
        cacheGeneration.syncOwnClear()
        viewModelScope.launch {
            when (val r = root.api.clearChat(characterId, clearMemories)) {
                is ApiResult.Success -> {
                    if (disposed) return@launch
                    // 服务端已清空：作废所有在途请求（窗口/流/状态快照）并清理本实例内存状态：
                    // 消息、partial、错误、旧窗口、状态快照/owner、currentChatId（普通聊天置空）、historyLoaded。
                    resetChatStateAfterClear()
                    // 同步删除本地缓存（deleteCharacter 先持久作废并递增该角色清空世代再删除，挡住旧实例迟到的缓存写入）
                    var cacheDeleted = true
                    try {
                        root.cache.deleteCharacter(characterId)
                    } catch (e: Exception) {
                        cacheDeleted = false
                        android.util.Log.w("Roleplay", "clear message cache failed: ${e.javaClass.simpleName}")
                    }
                    // 无论缓存删除成功与否，世代都已递增；同步已见值，避免把本次清空误判为外部清空。
                    cacheGeneration.syncOwnClear()
                    loadGrowth()
                    if (cacheDeleted) {
                        root.show("聊天记录已清空")
                    } else {
                        root.show("聊天记录已清空，但手机上的临时记录还没清掉")
                    }
                    onDone()
                }
                is ApiResult.Failure -> applyActionFailure(r)
            }
        }
    }

    fun dismissError() {
        if (disposed) return
        _error.value = null
        errorSticky = false
        _disconnected.value = false
    }

    /** 客户端主动断开：只关上游，不重发。 */
    fun cancelStream() {
        if (disposed) return
        intentionallyCancelled = true
        streamSeq++
        clearPartialBuffer()
        streamJob?.cancel()
        streamJob = null
        currentCall?.cancel()
        currentCall = null
        _busy.value = false
        _disconnected.value = false
        _error.value = null
        errorSticky = false
    }

    /**
     * 显式生命周期关闭（ChatScreen 的 DisposableEffect 按 chat 调用）：
     * 作废并取消全部在途窗口/状态/流请求与 viewModelScope 子任务；关闭后旧实例不再启动请求，
     * 迟到响应与缓存写入全部丢弃。
     */
    fun dispose() {
        if (disposed) return
        disposed = true
        cancelPendingWindowRequests()
        cancelPendingStateRequest()
        intentionallyCancelled = true
        streamSeq++
        regenerateSeq++
        clearPartialBuffer()
        streamJob?.cancel()
        streamJob = null
        currentCall?.cancel()
        currentCall = null
        _busy.value = false
        _regenerating.value = false
        _stateLoading.value = false
        viewModelScope.cancel()
    }

    override fun onCleared() {
        dispose()
        super.onCleared()
    }
}

/**
 * 较早消息窗口（around 查看窗口）只读决策与定位失败文案的纯逻辑，便于单测。
 * 旧窗口包含普通会话与舞台，任何写入类操作都必须先成功「查看最新」。
 */
internal object ChatWindowPolicy {
    const val OLD_WINDOW_HINT = "较早消息窗口只读，请点上方「查看最新」继续聊天"
    const val STAGE_ENDED_HINT = "该小剧场已结束，仅可查看历史消息"

    /** 只读判定：around 旧消息窗口与已结束舞台都只读。 */
    fun isReadOnly(oldWindow: Boolean, stageEnded: Boolean = false): Boolean =
        oldWindow || stageEnded

    /** 发送、编辑另存为新版本、重新生成、引用等写入类操作是否允许。 */
    fun canWrite(oldWindow: Boolean, stageEnded: Boolean = false): Boolean =
        !oldWindow && !stageEnded

    /** 重新生成中统一拦截提示。 */
    const val REGENERATING_HINT = "正在重新生成，请稍候"
    const val GENERATING_HINT = "正在生成回复，请稍候"

    /** 发送按钮是否可用：旧窗口、已结束舞台、生成中（含重新生成）或空输入都不可发送。 */
    fun canSend(oldWindow: Boolean, busy: Boolean, hasText: Boolean, stageEnded: Boolean = false,
                isRegenerating: Boolean = false): Boolean =
        !oldWindow && !stageEnded && !busy && !isRegenerating && hasText

    /** 快速回复是否可触发：旧窗口、已结束舞台或生成中（含重新生成）都不可发送。 */
    fun canUseQuickReply(oldWindow: Boolean, busy: Boolean, stageEnded: Boolean = false,
                         isRegenerating: Boolean = false): Boolean =
        !oldWindow && !stageEnded && !busy && !isRegenerating

    /** 清空聊天记录是否可发起：生成中（含重新生成）统一拦截。 */
    fun canClearChat(busy: Boolean, isRegenerating: Boolean = false): Boolean =
        !busy && !isRegenerating

    /** 回到前台时只对真正断线自动重连；校验类常驻错误（disconnected=false）不触发重连，错误条保留。 */
    fun autoReconnectOnResume(disconnected: Boolean): Boolean = disconnected

    /** 长按菜单是否展示写入类入口（编辑并另存为新版本 / 重新生成回复 / 引用）。 */
    fun showWriteMenu(oldWindow: Boolean, stageEnded: Boolean = false): Boolean =
        !oldWindow && !stageEnded

    /** 输入框、表情入口、可选回复等输入入口是否可用。 */
    fun inputEnabled(oldWindow: Boolean, stageEnded: Boolean = false): Boolean =
        !oldWindow && !stageEnded

    /** 当前只读状态的提示文案：已结束舞台优先于旧窗口提示。 */
    fun readOnlyHint(oldWindow: Boolean, stageEnded: Boolean = false): String =
        if (stageEnded) STAGE_ENDED_HINT else OLD_WINDOW_HINT

    /** 定位失败文案：只有明确的消息/会话不存在才提示“找不到”，其它错误按加载失败提示。 */
    fun locateFailureHint(code: String, message: String): String = when (code) {
        "message_not_found" -> "找不到这条历史消息，可能已被删除，或不在当前会话中"
        "chat_not_found" -> "找不到这条消息所属的会话，无法定位"
        else -> "加载历史记录失败：${userErrorText(code, message)}"
    }
}
