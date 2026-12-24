package com.dragon.roleplay.ui

import com.dragon.roleplay.core.userErrorText

import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.unit.sp
import androidx.navigation.NavHostController
import com.dragon.roleplay.core.ApiResult
import com.dragon.roleplay.core.TheaterSessionPolicy
import com.dragon.roleplay.data.DirectorNote
import com.dragon.roleplay.data.Message
import com.dragon.roleplay.data.Models
import com.dragon.roleplay.data.Opening
import com.dragon.roleplay.data.QuickReply
import com.dragon.roleplay.data.UserPersona
import com.dragon.roleplay.data.applyRegexRules
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.util.UUID

// B4：消息行分段正则只编译一次，所有消息行共享；不再每次重组/每条消息重新编译。
private val PARAGRAPH_SPLIT_REGEX = Regex("\\n\\s*\\n+")
private val LINE_SPLIT_REGEX = Regex("\\n+")

private fun JSONObject.textField(key: String): String {
    val v = opt(key)
    return if (v == null || v == JSONObject.NULL) "" else v.toString().trim()
}

private fun parseStateValue(v: Any?): ChatStateValue = when (v) {
    null, JSONObject.NULL -> ChatStateValue.Empty
    is String -> if (v.isBlank()) ChatStateValue.Empty else ChatStateValue.Text(v)
    is JSONArray -> ChatStateValue.ListValue(
        (0 until v.length()).mapNotNull { i ->
            val e = v.opt(i)
            if (e == null || e == JSONObject.NULL) null else e.toString()
        }
    )
    else -> ChatStateValue.Text(v.toString())
}

/** 把状态快照 JSON 解析为纯 Kotlin 列表；没有 items 或解析失败返回空列表。 */
private fun parseStateItems(raw: String): List<ChatStateItem> {
    if (raw.isBlank()) return emptyList()
    return runCatching {
        val arr = JSONObject(raw).optJSONArray("items")
        if (arr == null) {
            emptyList()
        } else {
            val out = ArrayList<ChatStateItem>(arr.length())
            for (i in 0 until arr.length()) {
                val it = arr.optJSONObject(i) ?: continue
                out.add(
                    ChatStateItem(
                        name = it.textField("name"),
                        label = it.textField("label"),
                        value = parseStateValue(it.opt("value")),
                    )
                )
            }
            out
        }
    }.getOrDefault(emptyList())
}

/** 完整状态快照弹窗文本：输出所有 items（空值标「（空）」），解析失败或没有 items 显示「暂无状态变量」。 */
private fun formatStateJson(raw: String): String =
    ChatStateDisplay.fullText(parseStateItems(raw))

/** 后台折叠/排序后的可见消息快照；记录对应的 chat 与 messages，避免旧结果误用于新的列表。 */
private data class VisibleSnapshot(
    val chat: ChatViewModel,
    val messages: List<Message>,
    val visible: List<Message>,
)

@OptIn(ExperimentalMaterial3Api::class, ExperimentalFoundationApi::class)
@Composable
fun ChatScreen(
    vm: AppViewModel, nav: NavHostController, cid: String,
    initialSessionId: String? = null, targetMessageId: String? = null,
    initialChatId: String? = null,
) {
    val startSessionId = initialSessionId?.takeIf { it.isNotBlank() }
    var theaterSessionId by remember(cid, startSessionId) { mutableStateOf<String?>(startSessionId) }
    var stateText by remember { mutableStateOf<String?>(null) }
    val chat = remember(cid, theaterSessionId) { ChatViewModel(vm, cid, theaterSessionId) }
    val liveState by chat.stateSnapshot.collectAsState()
    val stateLoading by chat.stateLoading.collectAsState()
    // 完整快照弹窗已打开时跟随当前快照刷新；快照被清空/目标切换等待新快照期间显示「暂无状态变量」，不残留旧 chat 文本。
    LaunchedEffect(chat, liveState) {
        if (stateText != null) stateText = liveState?.let(::formatStateJson) ?: ChatStateDisplay.EMPTY_DIALOG
    }
    val resumeTick by vm.resumeTick.collectAsState()
    val messages by chat.messages.collectAsState()
    // B1：只在「是否正在流式输出」变化时让聊天页重组；流式正文由 StreamingPartialRow 局部订阅，
    // 避免每个 delta 都重算整页和重启滚动动画。
    val streaming by produceState(chat.partial.value.isNotEmpty(), chat) {
        chat.partial.collect { value = it.isNotEmpty() }
    }
    val disconnected by chat.disconnected.collectAsState()
    val error by chat.error.collectAsState()
    val busy by chat.busy.collectAsState()
    val regenerating by chat.regenerating.collectAsState()
    val historyLoaded by chat.historyLoaded.collectAsState()
    val currentChatId by chat.currentChatId.collectAsState()
    // around 旧消息查看窗口（普通会话与舞台）统一只读，直到「查看最新」成功。
    val oldWindow by chat.oldWindow.collectAsState()
    // 已结束舞台也只读；加载状态由 ViewModel 维护，避免请求被取消后按钮永久转圈。
    val stageEnded by chat.stageEnded.collectAsState()
    val latestLoading by chat.latestLoading.collectAsState()
    val readOnly = oldWindow || stageEnded
    val growth by chat.growth.collectAsState()
    val nsfwActive = growth?.nsfwActive == true
    // 深度内容只在小剧场：普通聊天即使角色深度内容开关开启也不显示任何双爱心角标、亲密入口、控件或背景。
    val adultTheaterActive = theaterSessionId != null && nsfwActive
    var input by remember(cid) { mutableStateOf("") }
    var mode by remember(cid, startSessionId) { mutableStateOf(if (startSessionId != null) "story" else "chat") } // 普通聊天固定 chat；舞台内为 story
    var intimate by remember(cid, startSessionId) { mutableStateOf(false) }
    var afterglow by remember(cid) { mutableStateOf(false) }
    var hideIntimate by remember(cid) { mutableStateOf(false) }
    var optionsOn by remember(cid) { mutableStateOf(false) }
    var stageLoading by remember(cid) { mutableStateOf(false) }
    var openingOptions by remember(cid) { mutableStateOf<List<Opening>?>(null) }
    var hookMode by remember(cid) { mutableStateOf("auto") }
    var autoHandledMsg by remember(cid) { mutableStateOf<String?>(null) }
    var activeTheater by remember(cid) { mutableStateOf<com.dragon.roleplay.data.TheaterSession?>(null) }
    var showExitTheaterDialog by remember(cid) { mutableStateOf(false) }
    var trainOn by remember(cid) { mutableStateOf(true) }
    val trainingActive = trainOn
    val charName = remember(cid) { vm.characterName(cid) }
    var menuFor by remember { mutableStateOf<Message?>(null) }
    var editFor by remember { mutableStateOf<Message?>(null) }
    var versionTarget by remember { mutableStateOf<Message?>(null) }
    var versionItems by remember { mutableStateOf<List<Message>>(emptyList()) }
    val listState = rememberLazyListState()
    val scope = rememberCoroutineScope()
    val atBottom by remember {
        derivedStateOf {
            ChatListLayout.isAtBottom(
                totalItemsCount = listState.layoutInfo.totalItemsCount,
                firstVisibleItemIndex = listState.firstVisibleItemIndex,
                firstVisibleScrollOffset = listState.firstVisibleItemScrollOffset,
            )
        }
    }
    // F1：不在组合体直接读取 layoutInfo；derivedStateOf 只在视口高度真正变化时驱动重组/滚动 effect，
    // 滚动与测量过程中的布局信息更新不会让整个 ChatScreen 每帧重组。键盘/窗口高度变化仍会触发滚到底部。
    val viewportHeight by remember {
        derivedStateOf { listState.layoutInfo.viewportSize.height }
    }
    val clipboard = LocalClipboardManager.current
    val ctx = LocalContext.current
    // 消息版本折叠/排序移到后台，避免进入聊天首帧占用主线程。同一 chat 计算完成前沿用上一份结果，
    // 切换 chat 立即清空；visibleSynced 表示结果已对应当前 messages（搜索定位需等结果就绪）。
    val visibleSnapshot by produceState<VisibleSnapshot?>(null, chat, messages) {
        // 先固定本次计算的 messages 快照：withContext 挂起期间若页面已收到新的 messages，
        // 返回后仍只把结果绑定到 source，避免把旧列表的结果误标成当前 messages。
        val source = messages
        val computed = withContext(Dispatchers.Default) { chat.visibleMessages(source) }
        value = VisibleSnapshot(chat, source, computed)
    }
    val visibleOwner = visibleSnapshot?.takeIf { it.chat === chat }
    val visible: List<Message> = if (messages.isEmpty()) emptyList() else (visibleOwner?.visible ?: emptyList())
    val visibleSynced = visibleOwner != null &&
        (visibleOwner.messages === messages || visibleOwner.messages == messages)
    // 普通聊天与小剧场共用：每条有效消息显示本地时间；跨天/超过 10 分钟/首条有效消息再插入居中分隔。
    val messageTimeLabels = remember(visible, resumeTick) { ChatMessageTime.labels(visible) }
    val messageTimeDividers = remember(visible, resumeTick) { ChatMessageTime.dividers(visible) }
    val quickReplies = vm.quickReplies[cid] ?: emptyList()
    // 导演备注按舞台 chatId 分开存本机；普通聊天为空且不加载。
    val directorNotes = remember(cid, theaterSessionId) { mutableStateListOf<DirectorNote>() }
    var showDirectorNotes by remember(cid) { mutableStateOf(false) }
    var noteContent by remember(cid) { mutableStateOf("") }
    var noteMode by remember(cid) { mutableStateOf("once") } // once / rounds / persist
    var noteRounds by remember(cid) { mutableStateOf("3") }
    val regexRules by vm.regexRules.collectAsState()
    val lastAssistant = visible.lastOrNull { it.role == "assistant" }
    val latestStructured = lastAssistant?.structured
    val latestScene = latestStructured?.scene.orEmpty()
    // 场景标题/选项只在输入或规则变化时重算（避免每次重组都跑正则）；空白串直接跳过正则。
    val latestSceneRendered = remember(latestScene, regexRules) {
        if (latestScene.isBlank()) latestScene else applyRegexRules(latestScene, "assistant", regexRules)
    }
    val latestOptions = if (theaterSessionId != null && optionsOn && mode == "story" && !afterglow && !busy &&
        !readOnly && visible.lastOrNull()?.role == "assistant") {
        val optionsRaw = latestStructured?.options.orEmpty()
        remember(optionsRaw, regexRules) {
            optionsRaw.map { if (it.isBlank()) it else applyRegexRules(it, "assistant", regexRules) }
        }
    } else emptyList()
    // LazyColumn 头部条件：滚动定位与列表本身共用同一组布尔值，避免头部计数偏移。
    val showHidePlaceholder = adultTheaterActive && intimate && hideIntimate
    val showAfterglowCard = adultTheaterActive && afterglow
    val showStorySceneHeader = mode == "story" && latestSceneRendered.isNotBlank() &&
        !intimate && !TheaterSessionPolicy.shouldAutoIntimate(theaterSessionId, growth != null, nsfwActive)
    val showChatSceneHeader = mode == "chat" && latestSceneRendered.isNotBlank()
    val showStageLoading = stageLoading
    var userPersona by remember(cid) { mutableStateOf<UserPersona?>(null) }
    var personaPicker by remember { mutableStateOf(false) }
    var clearOpen by remember { mutableStateOf(false) }
    var clearMemories by remember { mutableStateOf(false) }
    var inputExpand by remember(cid) { mutableStateOf(false) }
    var emojiOpen by remember(cid) { mutableStateOf(false) }
    var confirmStop by remember { mutableStateOf(false) }
    val initialTarget = remember(cid, targetMessageId) { targetMessageId?.takeIf { it.isNotBlank() } }
    val initialTargetChat = remember(cid, targetMessageId, initialChatId) { initialChatId?.takeIf { it.isNotBlank() } }
    var autoFollow by remember(cid, targetMessageId) { mutableStateOf(initialTarget == null) }
    var pendingTarget by remember(cid, targetMessageId) { mutableStateOf(initialTarget) }
    // 仅用于普通聊天的精确查找：目标消息所属的 chat（舞台由 ChatViewModel 固定走 sessionId）。
    var pendingTargetChat by remember(cid, targetMessageId, initialChatId) { mutableStateOf(initialTargetChat) }
    var locateRequested by remember(cid, targetMessageId) { mutableStateOf(false) }
    var highlightKey by remember(cid) { mutableStateOf<String?>(null) }
    var programmaticScroll by remember { mutableStateOf(false) }
    // 「查看最新」成功后递增，驱动自动跟随 effect 在可见条数不变时也滚到末尾。
    var scrollTick by remember(cid) { mutableStateOf(0) }
    var inputFocused by remember { mutableStateOf(false) }
    var personaOptions by remember { mutableStateOf<List<UserPersona>>(emptyList()) }
    var searchOpen by remember(cid) { mutableStateOf(false) }
    var searchQuery by remember(cid) { mutableStateOf("") }
    var searchResults by remember(cid) { mutableStateOf<List<Message>>(emptyList()) }

    fun enterTheater(sid: String) {
        theaterSessionId = sid
        mode = "story"
        intimate = TheaterSessionPolicy.shouldAutoIntimate(sid, growth != null, nsfwActive)
        afterglow = false; hideIntimate = false; optionsOn = true
        vm.setChatMode(cid, "story")
        vm.show("已进入小剧场")
    }

    suspend fun createTheaterNow(openingId: String?, openingContent: String? = null) {
        when (val r = vm.api.createTheaterSession(cid, "默契", openingId, openingContent)) {
            is ApiResult.Success -> {
                val obj = runCatching { JSONObject(r.body) }.getOrNull()
                val sid = obj?.optString("id").orEmpty()
                if (sid.isBlank()) {
                    vm.show("进入小剧场失败：没有拿到这次的内容，请再试一次")
                    return
                }
                val adjusted = obj?.optBoolean("style_adjusted", false) == true
                val adjustedMsg = obj?.optString("style_adjusted_message").orEmpty().trim()
                enterTheater(sid)
                if (adjusted || adjustedMsg.isNotEmpty()) {
                    vm.show(adjustedMsg.ifBlank { "小剧场风格已按当前设置调整。" })
                }
            }
            is ApiResult.Failure -> vm.show("进入小剧场失败：${userErrorText(r.code, r.message)}")
        }
    }

    fun refreshPersona() {
        scope.launch {
            when (val r = vm.api.characterPersona(cid)) {
                is ApiResult.Success -> {
                    val body = r.body
                    userPersona = withContext(Dispatchers.Default) { Models.userPersona(body) }
                }
                is ApiResult.Failure -> Unit
            }
        }
    }

    fun openPersonaPicker() {
        personaPicker = true
        scope.launch {
            when (val r = vm.api.userPersonas()) {
                is ApiResult.Success -> {
                    val body = r.body
                    personaOptions = withContext(Dispatchers.Default) { Models.userPersonas(body) }
                }
                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
            }
            refreshPersona()
        }
    }

    LaunchedEffect(chat, targetMessageId) {
        // 进入新目标/新聊天时先清除旧的只读窗口标记；若随后定位到 around 窗口会再置为只读。
        chat.resetOldWindow()
        // B3：默认进入时把本地缓存与服务端最近历史合并成一次提交，不再先展示缓存、再全量替换；
        // 搜索跳转（targetMessageId 非空）不读本地缓存，避免旧缓存干扰定位。
        chat.openChat(includeCache = targetMessageId.isNullOrBlank())
        chat.loadGrowth()
    }
    LaunchedEffect(cid) {
        vm.selectCharacter(cid)
        vm.ensureQuickReplies(cid)
        refreshPersona()
        scope.launch {
            if (vm.api.markProactiveRead(cid) is ApiResult.Success) vm.invalidateCharacters()
        }
    }
    LaunchedEffect(cid, theaterSessionId) {
        directorNotes.clear()
        val sid = theaterSessionId
        if (sid != null) {
            // SharedPreferences + JSON 读取放 IO；effect 取消后不会把旧舞台备注写进新列表。
            val loaded = withContext(Dispatchers.IO) { vm.directorNoteStore.load(sid) }
            directorNotes.addAll(loaded)
        }
    }
    LaunchedEffect(chat, resumeTick) {
        if (resumeTick > 0 && ChatWindowPolicy.autoReconnectOnResume(chat.disconnected.value)) {
            chat.reconnect()
        }
    }
    LaunchedEffect(atBottom, pendingTarget) { if (atBottom && pendingTarget == null) autoFollow = true }
    LaunchedEffect(listState) {
        snapshotFlow { listState.isScrollInProgress to atBottom }.collect { (scrolling, bottom) ->
            if (scrolling && !programmaticScroll && !bottom) autoFollow = false
            if (!scrolling && bottom && pendingTarget == null) autoFollow = true
        }
    }
    LaunchedEffect(readOnly) {
        if (readOnly) {
            // 进入只读查看（旧窗口或已结束舞台）：收起仍在编辑的输入相关弹层，避免残留界面写入。
            emojiOpen = false
            inputExpand = false
            editFor = null
            showDirectorNotes = false
            openingOptions = null
            personaPicker = false
        }
    }
    LaunchedEffect(visible, streaming, inputFocused, viewportHeight, autoFollow, scrollTick) {
        if (autoFollow && (visible.isNotEmpty() || streaming)) {
            // B1：reverseLayout 下底部就是 index 0；仅在消息列表/流式开始变化时滚动，不再随每个 delta 重启动画。
            programmaticScroll = true
            try {
                listState.animateScrollToItem(ChatListLayout.BOTTOM_INDEX)
            } finally {
                programmaticScroll = false
                val nearBottom = ChatListLayout.isAtBottom(
                    totalItemsCount = listState.layoutInfo.totalItemsCount,
                    firstVisibleItemIndex = listState.firstVisibleItemIndex,
                    firstVisibleScrollOffset = listState.firstVisibleItemScrollOffset,
                )
                if (listState.isScrollInProgress && !nearBottom) autoFollow = false
            }
        }
    }
    // 搜索跳转定位：先在当前窗口找；找不到再请求后端 around 旧消息窗口。
    fun findShownTarget(target: String): Message? {
        val raw = messages.firstOrNull { it.id == target } ?: return null
        // 与 visibleMessages 的分组键保持一致：versionGroup ?: id。
        // 旧版本（含 version_group 为空的原始版本）定位到当前显示的最新版本气泡。
        val groupKey = raw.versionGroup ?: raw.id
        return visible.firstOrNull { m -> (m.versionGroup ?: m.id) == groupKey }
    }
    LaunchedEffect(
        chat, historyLoaded, visible, visibleSynced, messages, pendingTarget, targetMessageId,
        hideIntimate, streaming,
    ) {
        val target = pendingTarget ?: return@LaunchedEffect
        if (!historyLoaded) return@LaunchedEffect
        // 后台折叠结果尚未对应当前 messages 时不判定“找不到目标”，避免误发 around 定位请求。
        if (!visibleSynced) return@LaunchedEffect
        if (intimate && hideIntimate) { hideIntimate = false; return@LaunchedEffect }
        val shown = findShownTarget(target)
        if (shown == null) {
            if (!locateRequested) {
                locateRequested = true
                chat.locate(target, pendingTargetChat) { ok ->
                    pendingTargetChat = null
                    if (ok) {
                        // ViewModel 已在 locate 成功时置 oldWindow=true（只读）。
                        vm.show("已定位到较早的消息，可点「查看最新」回到最近聊天")
                    } else {
                        pendingTarget = null
                    }
                }
            }
            return@LaunchedEffect
        }
        autoFollow = false
        val chronologicalIndex = visible.indexOfFirst { it.id == shown.id }
        if (chronologicalIndex >= 0) {
            // reverseLayout：底部是 index 0，流式槽占 0，最新消息在前，越旧索引越大。
            val index = ChatListLayout.messageIndex(visible.size, chronologicalIndex, streaming)
            programmaticScroll = true
            var located = false
            try {
                listState.animateScrollToItem(index)
                located = true
            } catch (e: CancellationException) {
                // 重组/新目标导致 effect 取消不是定位失败：保留 pendingTarget，让新 effect 重试定位。
                throw e
            } catch (e: Exception) {
                if (pendingTarget == target) pendingTarget = null
            } finally {
                programmaticScroll = false
            }
            if (located) {
                highlightKey = shown.id
                pendingTarget = null
                pendingTargetChat = null
            }
        }
    }
    LaunchedEffect(highlightKey) {
        val key = highlightKey ?: return@LaunchedEffect
        delay(1800)
        if (highlightKey == key) highlightKey = null
    }
    LaunchedEffect(cid, theaterSessionId) {
        val targetMode = if (theaterSessionId != null) "story" else "chat"
        if (mode != targetMode) mode = targetMode
    }
    LaunchedEffect(mode) { vm.setChatMode(cid, mode) }
    // B：进入小剧场且成人可用时直接进入亲密；成长状态尚未加载（growth==null）的短暂 false 不重置 intimate，
    // 避免恢复中的小剧场被竞态打回非亲密。只有明确离开小剧场或成人状态确定关闭时才重置。
    LaunchedEffect(theaterSessionId, growth, adultTheaterActive) {
        when {
            theaterSessionId == null -> {
                intimate = false; afterglow = false; hideIntimate = false
                optionsOn = false; hookMode = "auto"
            }
            growth == null -> Unit
            TheaterSessionPolicy.shouldAutoIntimate(theaterSessionId, true, nsfwActive) -> {
                if (!afterglow) intimate = true
            }
            TheaterSessionPolicy.shouldResetIntimate(theaterSessionId != null, true, nsfwActive) -> {
                intimate = false; afterglow = false; hideIntimate = false
                optionsOn = false; hookMode = "auto"
            }
        }
    }
    LaunchedEffect(theaterSessionId) {
        if (theaterSessionId != null) optionsOn = true
    }
    LaunchedEffect(cid, theaterSessionId) {
        if (theaterSessionId != null) {
            activeTheater = null
            return@LaunchedEffect
        }
        when (val r = vm.api.theaterSessions(cid)) {
            is ApiResult.Success -> activeTheater = TheaterSessionPolicy.activeSession(Models.theaterSessions(r.body))
            is ApiResult.Failure -> activeTheater = null
        }
    }
    LaunchedEffect(lastAssistant?.id, mode, adultTheaterActive) {
        if (!adultTheaterActive || mode != "story" || theaterSessionId == null) return@LaunchedEffect
        val last = lastAssistant ?: return@LaunchedEffect
        val st = last.structured
        if (st?.afterglow == true && intimate && last.id != autoHandledMsg) {
            autoHandledMsg = last.id
            intimate = false; afterglow = true; hideIntimate = false
        }
        if (st?.intimate == true && !intimate && !afterglow && last.id != autoHandledMsg) {
            autoHandledMsg = last.id
            intimate = true; afterglow = false; optionsOn = false; hookMode = "off"
        }
    }
    // 生命周期按 chat 实例绑定：cid/舞台 session 变化或离开页面时显式关闭旧 ViewModel，
    // 取消其 viewModelScope 与全部在途请求，避免已离开的实例继续写缓存/状态。
    DisposableEffect(chat) { onDispose { chat.dispose() } }
    // 顶部状态栏只展示两项，取值只来自当前聊天的状态快照（不读旧 character_states / 消息状态兜底）。
    val stateItems = remember(liveState) { parseStateItems(liveState.orEmpty()) }
    val currentStatusLine = "她现在的状态 · " + ChatStateDisplay.currentStatusText(stateItems, stateLoading)
    val moodLine = "心情 · " + ChatStateDisplay.moodText(stateItems, stateLoading)
    val inputHint = when {
        stageEnded -> ChatWindowPolicy.STAGE_ENDED_HINT
        oldWindow -> ChatWindowPolicy.OLD_WINDOW_HINT
        intimate -> if (adultTheaterActive) "写一句台词或动作…" else "写对话或旁白…"
        mode == "story" -> "写对话或旁白…"
        else -> "发消息…"
    }
    fun sendChatMessage(text: String) {
        if (readOnly) {
            // 旧消息查看窗口或已结束舞台只读：任何路径（发送、快捷回复、可选回复、编辑框）都不能写入会话。
            vm.show(ChatWindowPolicy.readOnlyHint(oldWindow, stageEnded))
            return
        }
        if (chat.regenerating.value) {
            vm.show(ChatWindowPolicy.REGENERATING_HINT)
            return
        }
        if (chat.busy.value) {
            vm.show(ChatWindowPolicy.GENERATING_HINT)
            return
        }
        // 深度内容只允许在小剧场：普通聊天固定 chat/story；小剧场成人可用时直接发送 intimate（余韵用 afterglow）。
        val effectiveMode = TheaterSessionPolicy.effectiveSendMode(
            theaterSessionId = theaterSessionId,
            nsfwActive = nsfwActive,
            afterglow = afterglow,
            mode = mode,
        )
        val storyControlsAllowed = adultTheaterActive
        val useOptions = theaterSessionId != null && mode == "story" && !afterglow && optionsOn
        val useHook = if (storyControlsAllowed && mode == "story" && !afterglow) hookMode else "off"
        autoFollow = true
        pendingTarget = null
        pendingTargetChat = null
        locateRequested = false
        chat.cancelLocate()
        val trainingNow = ctx.getSharedPreferences("chat_prefs", android.content.Context.MODE_PRIVATE)
            .getBoolean("train_$cid", trainOn)
        val sid = theaterSessionId
        val openingTurn: Boolean
        val built: BuiltDirectives
        if (sid != null) {
            openingTurn = !vm.directorNoteStore.wasOpeningUsed(sid)
            built = buildStageDirectives(directorNotes.toList(), quickReplies, openingAvailable = openingTurn)
        } else {
            openingTurn = false
            built = BuiltDirectives(emptyList(), emptySet())
        }
        chat.send(text, trainingNow, effectiveMode, useOptions, useHook, built.items) {
            // 只有这轮成功回复、且仍处在同一场舞台时才扣轮数和记「开场一次」已用；失败/取消不扣。
            if (sid != null && theaterSessionId == sid) {
                if (built.usedNoteIds.isNotEmpty()) {
                    val updated = directorNotes.mapNotNull { n ->
                        if (n.id in built.usedNoteIds && !n.persistent) {
                            val left = n.remaining - 1
                            if (left > 0) n.copy(remaining = left) else null
                        } else n
                    }
                    directorNotes.clear()
                    directorNotes.addAll(updated)
                    vm.directorNoteStore.save(sid, updated)
                }
                if (openingTurn) vm.directorNoteStore.markOpeningUsed(sid)
            }
        }
    }

    fun endStage() {
        if (readOnly) {
            // 旧消息查看窗口或已结束舞台只读：不结束舞台、不改变会话状态。
            vm.show(ChatWindowPolicy.readOnlyHint(oldWindow, stageEnded))
            return
        }
        val sid = theaterSessionId
        if (sid == null) {
            intimate = false; afterglow = false; hideIntimate = false; optionsOn = false
            return
        }
        scope.launch {
            when (val r = vm.api.endTheaterSession(sid)) {
                is ApiResult.Success -> {
                    vm.directorNoteStore.clear(sid)
                    directorNotes.clear()
                    theaterSessionId = null
                    mode = "chat"; intimate = false; afterglow = false; hideIntimate = false; optionsOn = false
                    vm.setChatMode(cid, "chat")
                    if (startSessionId != null) {
                        nav.navigate(Routes.chat(cid)) {
                            popUpTo(Routes.STAGE_CHAT) { inclusive = true }
                            launchSingleTop = true
                        }
                    }
                    vm.show("已结束小剧场，回到普通聊天")
                }
                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
            }
        }
    }

    // 退出小剧场动作（顶栏‹、系统返回、余韵卡“回到普通聊天”）统一先弹二选一；
    // “暂时离开”不调用结束接口、不写结束回顾、不清导演备注，只退出界面；只读/已结束小剧场直接返回。
    fun requestExitTheater() {
        if (theaterSessionId == null) { nav.popBackStack(); return }
        if (TheaterSessionPolicy.shouldShowExitDialog(true, readOnly)) {
            showExitTheaterDialog = true
        } else {
            nav.popBackStack()
        }
    }

    fun leaveTheaterTemporarily() {
        val sid = theaterSessionId ?: return
        when (TheaterSessionPolicy.temporaryLeaveAction(startSessionId)) {
            TheaterSessionPolicy.TemporaryLeaveAction.NAVIGATE_NORMAL_CHAT -> {
                // 独立舞台路由进入：回普通聊天并清掉舞台路由；不调用结束接口。
                nav.navigate(Routes.chat(cid)) {
                    popUpTo(Routes.STAGE_CHAT) { inclusive = true }
                    launchSingleTop = true
                }
            }
            TheaterSessionPolicy.TemporaryLeaveAction.RESET_LOCAL_SESSION -> {
                // 同一 ChatScreen 内进入：仅切回普通 chat 模式；原小剧场 active 会话/消息/导演备注保留。
                if (sid.isNotBlank()) {
                    mode = "chat"; intimate = false; afterglow = false; hideIntimate = false; optionsOn = false
                    theaterSessionId = null
                    vm.setChatMode(cid, "chat")
                    vm.show("已暂时离开小剧场，可在普通聊天页继续小剧场")
                }
            }
        }
    }

    BackHandler(enabled = theaterSessionId != null && !readOnly && !showExitTheaterDialog) {
        showExitTheaterDialog = true
    }

    Column(Modifier.fillMaxSize().background(if (intimate && adultTheaterActive) Color(0xFFFFF7F0) else Wx.Bg)) {
        // 顶栏：底层左右操作行 + 普通聊天独立居中标题层（舞台标题紧跟返回键）。
        BoxWithConstraints(
            Modifier.fillMaxWidth().background(Wx.Bg).padding(horizontal = 6.dp, vertical = 6.dp),
        ) {
            // 普通聊天与右侧操作组等宽的安全边距：左/右各让出同样的宽度，保证标题真正居中且不压住按钮。
            // 右侧普通模式可能包含 遮挡(36) + 退出亲密(52) + 更多(40)；非亲密仅更多(40)。
            val normalSideInset =
                (if (intimate && adultTheaterActive) 36.dp else 0.dp) + (if (intimate) 52.dp else 0.dp) + 40.dp
            val normalTitleMaxWidth = (maxWidth - normalSideInset * 2)
                .coerceAtLeast(if (adultTheaterActive) 24.dp else 0.dp)
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                TextButton(onClick = { requestExitTheater() }, contentPadding = PaddingValues(0.dp), modifier = Modifier.width(40.dp)) {
                    Text("‹", fontSize = 20.sp, color = Wx.Text)
                }
                if (theaterSessionId != null) {
                    // 舞台聊天：角色名紧跟返回键，名字后跟双爱心角标（18×18dp 占位）；生成中在名字下方左对齐。
                    Column(Modifier.weight(1f).padding(start = 2.dp, end = 4.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text(
                                charName, fontWeight = FontWeight.SemiBold, fontSize = 15.sp, lineHeight = 18.sp,
                                color = Wx.Text, maxLines = 1, overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f, fill = false),
                            )
                            if (adultTheaterActive) {
                                Spacer(Modifier.width(5.dp))
                                DoubleHeartBadge()
                            }
                        }
                        if (busy) {
                            Text(
                                "生成中…", fontSize = 11.sp, lineHeight = 14.sp, color = Wx.Sub,
                                maxLines = 1, modifier = Modifier.padding(top = 1.dp),
                            )
                        }
                    }
                } else {
                    Spacer(Modifier.weight(1f))
                }
                if (theaterSessionId != null) {
                    Text("剧情", fontSize = 11.sp, color = Wx.Green, modifier = Modifier.padding(horizontal = 6.dp))
                }
                if ((adultTheaterActive && intimate) || theaterSessionId != null) {
                    val normalBar = theaterSessionId == null
                    if (intimate && adultTheaterActive) {
                        TextButton(
                            onClick = { hideIntimate = !hideIntimate },
                            contentPadding = if (normalBar) PaddingValues(0.dp) else PaddingValues(4.dp),
                            modifier = if (normalBar) Modifier.width(36.dp) else Modifier,
                        ) {
                            Text(if (hideIntimate) "恢复" else "遮挡", fontSize = 11.sp, color = Wx.Sub)
                        }
                    }
                    TextButton(
                        enabled = !readOnly,
                        onClick = {
                            if (theaterSessionId != null) endStage()
                            else { intimate = false; afterglow = true; hideIntimate = false }
                        },
                        contentPadding = if (normalBar) PaddingValues(0.dp) else PaddingValues(4.dp),
                        modifier = if (normalBar) Modifier.width(52.dp) else Modifier,
                    ) {
                        Text(if (theaterSessionId != null) "结束小剧场" else "离开小剧场", fontSize = 11.sp, color = Wx.Text)
                    }
                }
            Box {
                var moreOpen by remember { mutableStateOf(false) }
                TextButton(onClick = { moreOpen = true }, contentPadding = PaddingValues(0.dp), modifier = Modifier.width(40.dp)) {
                    Text("···", fontSize = 20.sp, color = Wx.Text)
                }
                DropdownMenu(expanded = moreOpen, onDismissRequest = { moreOpen = false }) {
                    DropdownMenuItem(text = { Text("成长") }, onClick = {
                        moreOpen = false; nav.navigate(Routes.growth(cid))
                    })
                    DropdownMenuItem(text = { Text(TheaterSessionPolicy.moreMenuLabel(theaterSessionId != null)) }, enabled = theaterSessionId != null || !readOnly, onClick = {
                        moreOpen = false
                        if (theaterSessionId != null) {
                            // 小剧场内“聊天”与返回键一致：先弹退出选择弹窗（结束/暂时离开/取消）。
                            requestExitTheater()
                        } else if (!stageLoading) {
                            stageLoading = true
                            vm.show("正在查看小剧场…")
                            scope.launch {
                                try {
                                    // 1) 有进行中的舞台就直接恢复
                                    when (val list = vm.api.theaterSessions(cid)) {
                                        is ApiResult.Success -> {
                                            val active = Models.theaterSessions(list.body).firstOrNull { it.status == "active" }
                                            if (active != null) { enterTheater(active.id); return@launch }
                                        }
                                        is ApiResult.Failure -> { vm.show("${userErrorText(list.code, list.message)}"); return@launch }
                                    }
                                    // 2) 没有进行中的舞台：读取开场白库（即使 0 条也弹出选择器：可自己写或让 AI 现编）
                                    when (val r = vm.api.openings(cid)) {
                                        is ApiResult.Success -> {
                                            openingOptions = Models.openings(r.body)
                                            return@launch
                                        }
                                        is ApiResult.Failure -> { vm.show("${userErrorText(r.code, r.message)}"); return@launch }
                                    }
                                } finally {
                                    stageLoading = false
                                }
                            }
                        }
                    })
                    if (theaterSessionId != null) {
                        DropdownMenuItem(text = { Text("本场提示") }, enabled = !readOnly, onClick = {
                            moreOpen = false; showDirectorNotes = true
                        })
                    }
                    if (theaterSessionId == null) {
                        DropdownMenuItem(text = { Text("搜索") }, onClick = {
                            moreOpen = false; searchOpen = true; searchQuery = ""; searchResults = emptyList()
                        })
                    }
                    if (theaterSessionId != null) {
                        DropdownMenuItem(text = { Text("她的状态") }, onClick = {
                            moreOpen = false; nav.navigate(Routes.stateVars(cid))
                        })
                    }
                    DropdownMenuItem(text = { Text("当前状态") }, onClick = {
                        moreOpen = false
                        val raw = liveState
                        stateText = raw?.let(::formatStateJson) ?: ChatStateDisplay.EMPTY_DIALOG
                        // 快照尚未加载时先触发刷新，弹窗随 liveState 变化自动更新。
                        if (raw == null) chat.loadStateSnapshot()
                    })
                }
            }
            } // 关闭底层左右操作 Row
            // 普通聊天独立居中标题层：左右让出安全边距后整体居中；名字超长截断，双爱心角标固定保留。
            if (theaterSessionId == null) {
                Box(
                    Modifier.align(Alignment.Center).widthIn(max = normalTitleMaxWidth),
                    contentAlignment = Alignment.Center,
                ) {
                    Column(horizontalAlignment = Alignment.CenterHorizontally) {
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.Center) {
                            val nameMaxWidth = (normalTitleMaxWidth - if (adultTheaterActive) 23.dp else 0.dp).coerceAtLeast(0.dp)
                            Text(
                                charName, fontWeight = FontWeight.SemiBold, fontSize = 15.sp, lineHeight = 18.sp,
                                color = Wx.Text, maxLines = 1, overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.widthIn(max = nameMaxWidth),
                            )
                            if (adultTheaterActive) {
                                Spacer(Modifier.width(5.dp))
                                DoubleHeartBadge()
                            }
                        }
                        if (busy) {
                            Text(
                                "生成中…", fontSize = 11.sp, lineHeight = 14.sp, color = Wx.Sub,
                                maxLines = 1, modifier = Modifier.padding(top = 1.dp),
                            )
                        }
                    }
                }
            }
        } // 关闭 BoxWithConstraints 顶栏
        // 独立单行状态栏：仅显示「当前状态」「心情」两项（均来自当前聊天的状态快照）
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 12.dp).padding(bottom = 6.dp)
                .clip(RoundedCornerShape(10.dp)).background(Wx.Card)
                .border(1.dp, Wx.Line, RoundedCornerShape(10.dp))
                .padding(horizontal = 8.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.width(3.dp).height(16.dp).clip(RoundedCornerShape(2.dp)).background(Wx.Green))
            Spacer(Modifier.width(7.dp))
            Text(
                currentStatusLine, fontSize = 10.5.sp, lineHeight = 14.sp, color = Wx.Sub,
                maxLines = 1, overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(0.62f),
            )
            Spacer(Modifier.width(5.dp))
            Text("｜", fontSize = 10.5.sp, color = Wx.Sub.copy(alpha = 0.55f))
            Spacer(Modifier.width(5.dp))
            Text(
                moodLine, fontSize = 10.5.sp, lineHeight = 14.sp, color = Wx.Sub,
                maxLines = 1, overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(0.38f),
            )
        }
        if (theaterSessionId == null && activeTheater != null) {
            val ongoingId = activeTheater?.id
            Row(
                Modifier.fillMaxWidth().padding(horizontal = 12.dp).padding(bottom = 6.dp)
                    .clip(RoundedCornerShape(10.dp)).background(Wx.GreenSoft)
                    .clickable { if (ongoingId != null) nav.navigate(Routes.stageChat(cid, ongoingId)) { launchSingleTop = true } }
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("继续小剧场", fontSize = 12.sp, color = Wx.GreenDark, fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.weight(1f))
                Text("还有一场没结束的小剧场，点这里继续 ›", fontSize = 11.sp, color = Wx.Green)
            }
        }
        if (disconnected || error != null) {
            Row(
                Modifier.fillMaxWidth().background(Wx.GreenSoft).padding(horizontal = 12.dp, vertical = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    error ?: "连接已断（不会自动重发）",
                    color = Wx.Danger, fontSize = 12.sp, modifier = Modifier.weight(1f),
                )
                if (disconnected) TextButton(onClick = { chat.reconnect() }) { Text("重新连接", color = Wx.Green) }
                TextButton(onClick = { chat.dismissError() }) { Text("关闭", color = Wx.Sub) }
            }
        }
        LazyColumn(
            state = listState,
            reverseLayout = true,
            modifier = Modifier.weight(1f).fillMaxWidth().background(if (intimate && adultTheaterActive) Color(0xFFFFF7F0) else Wx.Bg),
            contentPadding = PaddingValues(vertical = 8.dp),
        ) {
            if (showHidePlaceholder) {
                item(key = "slot_hide_placeholder") {
                    Box(
                        Modifier.fillParentMaxSize().clickable { hideIntimate = false }
                            .background(Color(0xFFFFF3E8)),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text("已遮挡 · 点一下恢复", fontSize = 14.sp, color = Color(0xFF9A6A55))
                    }
                }
            } else {
                // B1：reverseLayout 下 index 0 在底部。整份列表按原显示顺序反转（视觉顺序不变），
                // 流式回复槽固定在 index 0，最新消息紧挨其上；稳定的 key 保证滚动位置不因新增条目跳动。
                if (streaming) {
                    item(key = "slot_streaming_partial") {
                        StreamingPartialRow(chat, mode, cid, charName, intimate && adultTheaterActive)
                    }
                }
                items(
                    items = visible.asReversed(),
                    key = { it.id },
                    contentType = { m ->
                        when {
                            mode != "chat" -> if (m.role == "user") "story_user" else "story_assistant"
                            m.role == "user" -> "chat_user"
                            m.structured != null -> "chat_assistant_structured"
                            else -> "chat_assistant_legacy"
                        }
                    },
                ) { m ->
                    val isMe = m.role == "user"
                    val render: (String) -> String = { applyRegexRules(it, m.role, regexRules) }
                    val highlighted = highlightKey == m.id
                    val highlightColor by animateColorAsState(
                        targetValue = if (highlighted) Color(0xFFFFF1C9) else Color.Transparent,
                        animationSpec = tween(durationMillis = if (highlighted) 200 else 700),
                        label = "chatMessageHighlight",
                    )
                    // reverseLayout 下每个消息项内部仍是正常从上到下：分隔在消息上方，整项随消息 key 稳定移动。
                    Column(Modifier.fillMaxWidth()) {
                        messageTimeDividers[m.id]?.let { label -> ChatTimeDivider(label) }
                        Box(
                            Modifier.fillMaxWidth().background(highlightColor)
                                .border(1.5.dp, highlightColor, RoundedCornerShape(8.dp)),
                        ) {
                            if (mode == "chat") {
                                if (isMe) {
                                    ChatUserBubble(m.content, render) { menuFor = m }
                                } else if (m.structured != null) {
                                    StructuredChatAssistant(m, charName, render, cid) { menuFor = m }
                                } else {
                                    LegacyAssistantRow(m, charName, render, cid) { menuFor = m }
                                }
                            } else {
                                NarrativeMessageRow(
                                    m, isMe, render, intimate && adultTheaterActive,
                                    showHook = mode == "story" && !afterglow && hookMode != "off",
                                ) { menuFor = m }
                            }
                        }
                        messageTimeLabels[m.id]?.let { label ->
                            Text(
                                label, fontSize = 10.sp, lineHeight = 13.sp, color = Wx.Sub,
                                textAlign = if (isMe) TextAlign.End else TextAlign.Start,
                                modifier = Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 2.dp),
                            )
                        }
                    }
                }
                // 顶部卡片位于倒排列表末尾；从 index 大→小显示，因此这里按旧版自上而下的逆序书写。
                if (showStageLoading) {
                    item(key = "hdr_stage_loading") {
                        Text("正在生成小剧场开场白…", fontSize = 13.sp, color = Wx.Sub,
                            modifier = Modifier.fillMaxWidth().padding(24.dp),
                            textAlign = androidx.compose.ui.text.style.TextAlign.Center)
                    }
                }
                if (showChatSceneHeader) {
                    item(key = "hdr_chat_scene_header") {
                        Text(latestSceneRendered, fontSize = 11.sp, color = Wx.Sub,
                            modifier = Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 2.dp))
                    }
                }
                if (showStorySceneHeader) {
                    item(key = "hdr_story_scene_header") {
                        Surface(
                            shape = RoundedCornerShape(10.dp), color = Color(0xFFFBF7EF),
                            modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp),
                        ) {
                            Text(latestSceneRendered, fontSize = 12.sp, color = Color(0xFF7A6A58),
                                modifier = Modifier.padding(11.dp))
                        }
                    }
                }
                if (showAfterglowCard) {
                    item(key = "hdr_afterglow_card") {
                        Column(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp)
                            .background(Color(0xFFFFEFE2), RoundedCornerShape(10.dp)).padding(10.dp)) {
                            Text("还没回到普通聊天", fontSize = 12.sp, color = Color(0xFF9A5F48))
                            Text("可以继续聊刚才发生的事，或随时回到普通聊天。", fontSize = 11.sp, color = Wx.Sub,
                                modifier = Modifier.padding(top = 2.dp))
                            TextButton(enabled = !readOnly, onClick = {
                                if (theaterSessionId != null) requestExitTheater()
                                else { afterglow = false; intimate = false; mode = "chat"; vm.setChatMode(cid, "chat") }
                            }, contentPadding = PaddingValues(0.dp)) {
                                Text("回到普通聊天", fontSize = 12.sp, color = Color(0xFFB4573E))
                            }
                        }
                    }
                }
            }
        }
        if (readOnly) {
            Row(
                Modifier.fillMaxWidth().background(Wx.GreenSoft).padding(horizontal = 12.dp, vertical = 2.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    if (stageEnded) ChatWindowPolicy.STAGE_ENDED_HINT else ChatWindowPolicy.OLD_WINDOW_HINT,
                    fontSize = 11.sp, color = Wx.Sub, modifier = Modifier.weight(1f),
                )
                if (oldWindow) {
                    // 已结束舞台也可先回到最新窗口（仍保持只读）；旧窗口标记由 ViewModel.loadLatest 成功时解除。
                    TextButton(enabled = !latestLoading, onClick = {
                        chat.loadLatest { ok ->
                            if (ok) {
                                highlightKey = null
                                pendingTarget = null
                                pendingTargetChat = null
                                locateRequested = false
                                autoFollow = true
                                scrollTick++
                            }
                        }
                    }) { Text(if (latestLoading) "加载中…" else "查看最新", fontSize = 11.sp, color = Wx.Green) }
                }
            }
        }
        if (!atBottom && pendingTarget == null) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp), horizontalArrangement = Arrangement.End) {
                TextButton(onClick = {
                    autoFollow = true
                    scope.launch {
                        if (listState.layoutInfo.totalItemsCount > 0) {
                            programmaticScroll = true
                            try { listState.animateScrollToItem(ChatListLayout.BOTTOM_INDEX) }
                            finally { programmaticScroll = false }
                        }
                    }
                }) { Text("回到底部 ↓", fontSize = 11.sp, color = Wx.Green) }
            }
        }
        // 底部输入区
        Column(Modifier.fillMaxWidth().background(if (intimate && adultTheaterActive) Color(0xFFFFF7F0) else Color(0xFFF7F7F7))) {
            if (mode == "story" && !afterglow) {
                Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 2.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.End) {
                    if (theaterSessionId != null) {
                        Surface(shape = RoundedCornerShape(12.dp), color = if (optionsOn) Wx.GreenSoft else Wx.ChipBg,
                            modifier = Modifier.clickable { optionsOn = !optionsOn }) {
                            Text("可选回复 · ${if (optionsOn) "开" else "关"}", fontSize = 11.sp, color = Wx.Text,
                                modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp))
                        }
                        Spacer(Modifier.width(6.dp))
                    }
                    Surface(shape = RoundedCornerShape(12.dp), color = Wx.ChipBg,
                        modifier = Modifier.clickable {
                            hookMode = when (hookMode) { "off" -> "auto"; "auto" -> "every"; else -> "off" }
                        }) {
                        Text("剧情悬念 · ${when (hookMode) { "off" -> "关"; "every" -> "每轮"; else -> "自动" }}",
                            fontSize = 11.sp, color = Wx.Text,
                            modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp))
                    }
                }
            }
            if (latestOptions.isNotEmpty()) {
                Column(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 3.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text("可选回复", fontSize = 10.sp, color = Wx.Sub)
                    latestOptions.forEachIndexed { index, option ->
                        Surface(shape = RoundedCornerShape(10.dp), color = Color.White,
                            modifier = Modifier.fillMaxWidth().clickable(
                                enabled = ChatWindowPolicy.inputEnabled(readOnly),
                            ) { if (ChatWindowPolicy.inputEnabled(readOnly)) input = option }) {
                            Row(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 7.dp), verticalAlignment = Alignment.Top) {
                                Text("${index + 1}.", fontSize = 12.sp, color = Wx.GreenDark,
                                    modifier = Modifier.width(24.dp))
                                Text(option, fontSize = 12.sp, color = Wx.GreenDark, lineHeight = 17.sp,
                                    modifier = Modifier.weight(1f))
                            }
                        }
                    }
                }
            }
            if (quickReplies.isNotEmpty()) {
                Row(
                    Modifier.fillMaxWidth().horizontalScroll(rememberScrollState())
                        .padding(horizontal = 10.dp, vertical = 2.dp),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    quickReplies.forEach { qr ->
                        val quickReplyEnabled = ChatWindowPolicy.canUseQuickReply(
                            readOnly, busy, isRegenerating = regenerating,
                        )
                        Surface(
                            shape = RoundedCornerShape(12.dp),
                            color = Wx.ChipBg,
                            modifier = Modifier.combinedClickable(
                                enabled = quickReplyEnabled,
                                onClick = {
                                    if (quickReplyEnabled) sendChatMessage(qr.content)
                                },
                                onLongClick = {
                                    if (quickReplyEnabled) input = qr.content
                                },
                            ),
                        ) {
                            Text(
                                qr.title.ifBlank { qr.content.take(14) },
                                fontSize = 11.sp,
                                color = if (quickReplyEnabled) Wx.Text else Wx.Sub.copy(alpha = 0.6f),
                                maxLines = 1,
                                modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
                            )
                        }
                    }
                }
            }
            if (!readOnly && (input.length > 40 || input.lines().size > 3)) {
                Row(Modifier.fillMaxWidth().padding(end = 12.dp), horizontalArrangement = Arrangement.End) {
                    Text(
                        "展开编辑", fontSize = 11.sp, color = Wx.Green,
                        modifier = Modifier.clickable { inputExpand = true }.padding(horizontal = 4.dp, vertical = 2.dp),
                    )
                }
            }
            if (busy) {
                Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 2.dp),
                    horizontalArrangement = Arrangement.End,
                    verticalAlignment = Alignment.CenterVertically) {
                    Text("停止生成", fontSize = 10.5.sp, color = Wx.Danger,
                        modifier = Modifier.clickable { confirmStop = true }.padding(4.dp))
                }
            }
            if (emojiOpen && !readOnly) {
                EmojiPickerPanel(
                    onPick = { if (ChatWindowPolicy.inputEnabled(readOnly)) input += it },
                    onClose = { emojiOpen = false },
                )
            }
            Row(
                Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(
                    Modifier.size(32.dp).clip(CircleShape).background(Wx.Green)
                        .clickable(enabled = ChatWindowPolicy.inputEnabled(readOnly)) { openPersonaPicker() },
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        userPersona?.name?.firstOrNull()?.toString() ?: "我",
                        color = Color.White, fontSize = 13.sp,
                    )
                }
                Spacer(Modifier.width(4.dp))
                OutlinedTextField(
                    value = input,
                    onValueChange = { if (ChatWindowPolicy.inputEnabled(readOnly)) input = it },
                    enabled = ChatWindowPolicy.inputEnabled(readOnly),
                    placeholder = { Text(inputHint, fontSize = 14.sp, color = Wx.Sub) },
                    modifier = Modifier.weight(1f).onFocusChanged { inputFocused = it.isFocused },
                    shape = RoundedCornerShape(7.dp),
                    colors = OutlinedTextFieldDefaults.colors(
                        unfocusedContainerColor = Color.White, focusedContainerColor = Color.White,
                        unfocusedBorderColor = Color.Transparent, focusedBorderColor = Wx.Green,
                    ),
                    minLines = 1,
                    maxLines = 8,
                )
                Spacer(Modifier.width(4.dp))
                Box(
                    Modifier.size(32.dp).clip(RoundedCornerShape(8.dp))
                        .clickable(enabled = ChatWindowPolicy.inputEnabled(readOnly)) { emojiOpen = !emojiOpen },
                    contentAlignment = Alignment.Center,
                ) { Text("😊", fontSize = 19.sp) }
                Spacer(Modifier.width(4.dp))
                Button(
                    onClick = {
                        if (!ChatWindowPolicy.canWrite(readOnly)) {
                            vm.show(ChatWindowPolicy.readOnlyHint(oldWindow, stageEnded))
                        } else {
                            val text = input
                            input = ""
                            sendChatMessage(text)
                        }
                    },
                    enabled = ChatWindowPolicy.canSend(readOnly, busy, input.isNotBlank(), isRegenerating = regenerating),
                    colors = ButtonDefaults.buttonColors(containerColor = Wx.Green),
                    contentPadding = PaddingValues(horizontal = 12.dp),
                    shape = RoundedCornerShape(6.dp),
                ) { Text("发送", fontSize = 13.sp) }
            }
        }
        if (confirmStop) {
            WxAlertDialog(
                onDismissRequest = { confirmStop = false },
                title = { Text("停止生成？") },
                text = { Text("这次回复没写完，不会完整保存，需要重新发送。") },
                confirmButton = {
                    TextButton(onClick = { confirmStop = false; chat.cancelStream() }) {
                        Text("停止", color = Wx.Danger)
                    }
                },
                dismissButton = {
                    TextButton(onClick = { confirmStop = false }) { Text("继续生成", color = Wx.Green) }
                },
            )
        }
    }

    if (inputExpand && !readOnly) {
        var draft by remember { mutableStateOf(input) }
        Dialog(
            onDismissRequest = { inputExpand = false },
            properties = DialogProperties(usePlatformDefaultWidth = false),
        ) {
            Surface(Modifier.fillMaxSize(), color = Wx.Bg) {
                Column(Modifier.fillMaxSize().padding(12.dp)) {
                    Row(
                        Modifier.fillMaxWidth().padding(bottom = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text("编辑消息", fontSize = 16.sp, fontWeight = FontWeight.SemiBold,
                            color = Wx.Text, modifier = Modifier.weight(1f))
                        TextButton(onClick = { inputExpand = false }) { Text("取消", color = Wx.Sub) }
                        TextButton(onClick = {
                            input = draft
                            inputExpand = false
                        }) { Text("完成", color = Wx.Green) }
                    }
                    OutlinedTextField(
                        value = draft,
                        onValueChange = { draft = it },
                        placeholder = { Text(inputHint, fontSize = 14.sp, color = Wx.Sub) },
                        textStyle = LocalTextStyle.current.copy(fontSize = 15.sp, lineHeight = 22.sp),
                        modifier = Modifier.weight(1f).fillMaxWidth(),
                        shape = RoundedCornerShape(8.dp),
                        colors = OutlinedTextFieldDefaults.colors(
                            unfocusedContainerColor = Color.White, focusedContainerColor = Color.White,
                            unfocusedBorderColor = Color.Transparent, focusedBorderColor = Wx.Green,
                        ),
                    )
                    Row(Modifier.fillMaxWidth().padding(top = 8.dp), horizontalArrangement = Arrangement.End) {
                        Button(
                            onClick = {
                                val text = draft.trim()
                                if (!ChatWindowPolicy.canWrite(readOnly)) {
                                    inputExpand = false
                                    vm.show(ChatWindowPolicy.readOnlyHint(oldWindow, stageEnded))
                                } else if (regenerating) {
                                    vm.show(ChatWindowPolicy.REGENERATING_HINT)
                                } else if (busy) {
                                    vm.show(ChatWindowPolicy.GENERATING_HINT)
                                } else if (text.isNotEmpty()) {
                                    input = ""
                                    inputExpand = false
                                    sendChatMessage(text)
                                }
                            },
                            enabled = ChatWindowPolicy.canSend(
                                readOnly, busy, draft.isNotBlank(), isRegenerating = regenerating,
                            ),
                            colors = ButtonDefaults.buttonColors(containerColor = Wx.Green),
                            shape = RoundedCornerShape(6.dp),
                        ) { Text("发送", fontSize = 14.sp) }
                    }
                }
            }
        }
    }

    if (personaPicker) {
        ModalBottomSheet(onDismissRequest = { personaPicker = false }, containerColor = Color(0xFFF7F7F7)) {
            Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp).padding(bottom = 24.dp)) {
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Text("切换我的身份", fontSize = 14.sp, fontWeight = FontWeight.SemiBold,
                        color = Wx.Text, modifier = Modifier.weight(1f))
                    TextButton(onClick = {
                        personaPicker = false
                        nav.navigate(Routes.USER_PERSONAS)
                    }) { Text("管理", color = Wx.Green, fontSize = 12.sp) }
                }
                Surface(
                    shape = RoundedCornerShape(8.dp), color = Color.White,
                    modifier = Modifier.fillMaxWidth().padding(vertical = 3.dp).clickable {
                        scope.launch {
                            when (val r = vm.api.setCharacterPersona(cid, null)) {
                                is ApiResult.Success -> { userPersona = null; personaPicker = false }
                                is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                            }
                        }
                    },
                ) {
                    Text("不指定身份", fontSize = 13.sp, color = Wx.Sub,
                        modifier = Modifier.padding(12.dp))
                }
                if (personaOptions.isEmpty()) {
                    Text("还没有我的身份，点右上角「管理」新建", fontSize = 12.sp, color = Wx.Sub,
                        modifier = Modifier.padding(top = 12.dp))
                } else {
                    LazyColumn(Modifier.fillMaxWidth().heightIn(max = 360.dp)) {
                        items(personaOptions, key = { it.id }) { p ->
                            val selected = userPersona?.id == p.id
                            Surface(
                                shape = RoundedCornerShape(8.dp),
                                color = if (selected) Wx.GreenSoft else Color.White,
                                modifier = Modifier.fillMaxWidth().padding(vertical = 3.dp).clickable {
                                    scope.launch {
                                        when (val r = vm.api.setCharacterPersona(cid, p.id)) {
                                            is ApiResult.Success -> {
                                                userPersona = p; personaPicker = false
                                            }
                                            is ApiResult.Failure -> vm.show("${userErrorText(r.code, r.message)}")
                                        }
                                    }
                                },
                            ) {
                                Column(Modifier.padding(12.dp)) {
                                    Text(p.name, fontSize = 13.5.sp, color = Wx.Text)
                                    if (p.description.isNotBlank()) {
                                        Text(p.description, fontSize = 11.sp, color = Wx.Sub,
                                            maxLines = 2, modifier = Modifier.padding(top = 2.dp))
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    openingOptions?.let { list ->
        OpeningPickerDialog(
            characterName = charName,
            openings = list,
            onDismiss = { openingOptions = null },
            onPick = { picked ->
                openingOptions = null
                if (!stageLoading) {
                    stageLoading = true
                    vm.show(if (picked == null) "正在生成小剧场开场白…" else "正在进入小剧场…")
                    scope.launch {
                        try { createTheaterNow(picked?.id) } finally { stageLoading = false }
                    }
                }
            },
            onCustom = { text ->
                openingOptions = null
                if (!stageLoading) {
                    stageLoading = true
                    vm.show("正在进入小剧场…")
                    scope.launch {
                        try { createTheaterNow(null, text) } finally { stageLoading = false }
                    }
                }
            },
        )
    }

    if (clearOpen) {
        WxAlertDialog(
            onDismissRequest = { clearOpen = false },
            containerColor = Color.White,
            title = { Text("清空聊天记录") },
            text = {
                Column {
                    Text("会删除和这个角色的全部聊天、回复修改记录、对话回合，以及还没做完的后台整理；角色、性格、背景设定和成长记录会保留。清空后不能恢复。",
                        fontSize = 12.sp, color = Wx.Sub, lineHeight = 18.sp)
                    Spacer(Modifier.height(8.dp))
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        modifier = Modifier.fillMaxWidth().clickable { clearMemories = !clearMemories },
                    ) {
                        Checkbox(checked = clearMemories, onCheckedChange = { clearMemories = it })
                        Text("同时删掉聊天中整理出的记忆（默认不勾；性格、背景设定和成长记录仍保留）",
                            fontSize = 12.sp, color = Wx.Text)
                    }
                }
            },
            confirmButton = {
                TextButton(enabled = ChatWindowPolicy.canClearChat(busy, regenerating), onClick = {
                    if (regenerating) {
                        vm.show(ChatWindowPolicy.REGENERATING_HINT)
                    } else if (busy) {
                        vm.show(ChatWindowPolicy.GENERATING_HINT)
                    } else {
                        clearOpen = false
                        chat.clearChat(clearMemories)
                    }
                }) { Text("清空", color = Wx.Danger) }
            },
            dismissButton = {
                TextButton(onClick = { clearOpen = false }) { Text("取消", color = Wx.Sub) }
            },
        )
    }

    // 长按菜单
    val m = menuFor
    if (m != null) {
        ModalBottomSheet(onDismissRequest = { menuFor = null }, containerColor = Color(0xFFF7F7F7)) {
            Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp).padding(bottom = 24.dp)) {
                Text("“${m.content.take(40)}”", color = Wx.Sub, fontSize = 12.sp)
                Text(if (m.role == "user") "我 · 第 ${m.versionNo} 版" else "她 · 第 ${m.versionNo} 版", color = Wx.Sub, fontSize = 10.sp,
                    modifier = Modifier.padding(bottom = 8.dp))
                MenuRow("复制") {
                    clipboard.setText(AnnotatedString(m.content)); menuFor = null
                }
                if (ChatWindowPolicy.showWriteMenu(readOnly)) {
                    MenuRow("修改并另存为第 ${m.versionNo + 1} 版", enabled = !busy && !regenerating) { menuFor = null; editFor = m }
                    if (m.role == "assistant") {
                        MenuRow(
                            text = if (regenerating) "重新生成中…" else "重新生成回复",
                            enabled = ChatFailurePolicy.canStartRegenerate(busy, regenerating),
                        ) { menuFor = null; chat.regenerate(m) }
                    }
                }
                MenuRow("查看所有版本") {
                    menuFor = null
                    scope.launch {
                        when (val r = vm.api.messageVersions(cid, m.id)) {
                            is ApiResult.Success -> {
                                versionItems = Models.messages(r.body)
                                versionTarget = m
                            }
                            is ApiResult.Failure -> Toast.makeText(ctx, "${userErrorText(r.code, r.message)}", Toast.LENGTH_SHORT).show()
                        }
                    }
                }
                if (ChatWindowPolicy.showWriteMenu(readOnly)) {
                    MenuRow("引用") { menuFor = null; input = "「${m.content.take(40)}」" }
                }
                MenuRow("收藏到回忆册") {
                    menuFor = null
                    scope.launch {
                        val title = m.content.trim().take(16).ifBlank { "回忆" }
                        when (val r = vm.api.createAlbum(cid, title, m.content, m.id)) {
                            is ApiResult.Success -> Toast.makeText(ctx, "已收藏到回忆册", Toast.LENGTH_SHORT).show()
                            is ApiResult.Failure -> Toast.makeText(ctx, "${userErrorText(r.code, r.message)}", Toast.LENGTH_SHORT).show()
                        }
                    }
                }
                Text("旧版回复不会被删除；默认显示最新版，气泡角上的 v3 表示第 3 版。",
                    color = Wx.Sub, fontSize = 10.sp, modifier = Modifier.padding(top = 6.dp))
            }
        }
    }

    if (searchOpen) {
        WxAlertDialog(onDismissRequest = { searchOpen = false }, containerColor = Color.White,
            title = { Text("在聊天记录里搜索") },
            text = {
                Column {
                    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        WxTextField(value = searchQuery, onValueChange = { searchQuery = it.take(100) },
                            label = { Text("输入关键词", fontSize = 12.sp) }, singleLine = true,
                            modifier = Modifier.weight(1f))
                        OutlinedButton(enabled = searchQuery.isNotBlank(), shape = RoundedCornerShape(50),
                            contentPadding = PaddingValues(horizontal = 12.dp), onClick = {
                                scope.launch {
                                    when (val r = vm.api.searchMessages(cid, searchQuery.trim())) {
                                        is ApiResult.Success -> searchResults = Models.messages(r.body)
                                        is ApiResult.Failure -> Toast.makeText(ctx, "${userErrorText(r.code, r.message)}", Toast.LENGTH_SHORT).show()
                                    }
                                }
                            }) { Text("搜索", color = Wx.Green) }
                    }
                    if (searchResults.isNotEmpty()) {
                        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                            searchResults.forEach { hit ->
                                Text("${if (hit.role == "user") "你" else charName} · ${hit.createdAt.take(10)}\n${hit.content.take(120)}",
                                    fontSize = 12.sp, color = Wx.Text, lineHeight = 17.sp,
                                    modifier = Modifier.fillMaxWidth().clickable {
                                        when (val target = messageOpenTarget(
                                            characterId = cid, messageId = hit.id, chatId = hit.chatId,
                                            chatKind = hit.chatKind, currentChatId = currentChatId,
                                        )) {
                                            is MessageOpenTarget.LocateCurrent -> {
                                                searchOpen = false
                                                autoFollow = false
                                                locateRequested = false
                                                highlightKey = null
                                                pendingTargetChat = currentChatId
                                                pendingTarget = hit.id
                                            }
                                            is MessageOpenTarget.Open -> {
                                                searchOpen = false
                                                nav.navigate(target.route)
                                            }
                                            null -> Toast.makeText(ctx, "这条搜索结果不完整，可能已被删除", Toast.LENGTH_SHORT).show()
                                        }
                                    }.padding(vertical = 4.dp))
                            }
                        }
                    } else if (searchQuery.isNotBlank()) {
                        Text("没有找到相关消息，或你还没有输入关键词。", fontSize = 11.sp, color = Wx.Sub,
                            modifier = Modifier.padding(top = 6.dp))
                    }
                }
            },
            confirmButton = { TextButton(onClick = { searchOpen = false }) { Text("关闭", color = Wx.Green) } })
    }

    if (showDirectorNotes) {
        val sid = theaterSessionId
        WxAlertDialog(
            onDismissRequest = { showDirectorNotes = false },
            containerColor = Color.White,
            title = { Text("本场提示") },
            text = {
                Column {
                    Text("只在这一次小剧场里有效，会悄悄告诉 AI，不显示为聊天消息，也不进聊天记录；每条最多 1000 字，每轮最多带 3 条。",
                        fontSize = 11.sp, color = Wx.Sub, lineHeight = 16.sp)
                    Spacer(Modifier.height(6.dp))
                    if (directorNotes.isEmpty()) {
                        Text("现在还没有本场提示。", fontSize = 12.sp, color = Wx.Sub,
                            modifier = Modifier.padding(vertical = 6.dp))
                    } else {
                        directorNotes.toList().forEachIndexed { index, n ->
                            Row(
                                Modifier.fillMaxWidth().padding(vertical = 3.dp),
                                verticalAlignment = Alignment.Top,
                            ) {
                                Column(Modifier.weight(1f)) {
                                    Text(n.content, fontSize = 12.5.sp, color = Wx.Text, lineHeight = 18.sp,
                                        maxLines = 4, overflow = TextOverflow.Ellipsis)
                                    Text(if (n.persistent) "一直用到结束" else "还有 ${n.remaining} 轮",
                                        fontSize = 10.5.sp, color = Wx.Green, modifier = Modifier.padding(top = 2.dp))
                                }
                                TextButton(onClick = {
                                    if (sid != null && index in directorNotes.indices) {
                                        directorNotes.removeAt(index)
                                        vm.directorNoteStore.save(sid, directorNotes.toList())
                                    }
                                }) { Text("删除", fontSize = 11.sp, color = Wx.Danger) }
                            }
                        }
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                            TextButton(onClick = {
                                if (sid != null) {
                                    directorNotes.clear()
                                    vm.directorNoteStore.save(sid, emptyList())
                                }
                            }) { Text("清空全部", fontSize = 11.sp, color = Wx.Danger) }
                        }
                    }
                    Spacer(Modifier.height(6.dp))
                    WxTextField(
                        value = noteContent, onValueChange = { noteContent = it.take(1000) },
                        label = { Text("提示内容", fontSize = 12.sp) },
                        minLines = 2, maxLines = 4, modifier = Modifier.fillMaxWidth(),
                    )
                    Spacer(Modifier.height(4.dp))
                    Text("什么时候有效", fontSize = 11.sp, color = Wx.Sub)
                    listOf("once" to "只这一轮", "rounds" to "接下来 N 轮", "persist" to "一直用到结束").forEach { (value, label) ->
                        Row(
                            Modifier.fillMaxWidth().clickable { noteMode = value }.padding(vertical = 1.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            RadioButton(selected = noteMode == value, onClick = { noteMode = value })
                            Text(label, fontSize = 12.5.sp, color = Wx.Text)
                            if (value == "rounds" && noteMode == "rounds") {
                                Spacer(Modifier.width(8.dp))
                                WxTextField(
                                    value = noteRounds,
                                    onValueChange = { noteRounds = it.filter { c -> c.isDigit() }.take(2) },
                                    singleLine = true,
                                    label = { Text("N（1–30）", fontSize = 10.sp) },
                                    modifier = Modifier.width(96.dp),
                                )
                            }
                        }
                    }
                }
            },
            confirmButton = {
                TextButton(
                    enabled = sid != null && noteContent.isNotBlank(),
                    onClick = {
                        val content = noteContent.trim().take(1000)
                        if (sid != null && content.isNotEmpty()) {
                            val rounds = noteRounds.toIntOrNull()?.coerceIn(1, 30) ?: 1
                            val id = UUID.randomUUID().toString()
                            val note = when (noteMode) {
                                "rounds" -> DirectorNote(id, content, rounds, persistent = false)
                                "persist" -> DirectorNote(id, content, 0, persistent = true)
                                else -> DirectorNote(id, content, 1, persistent = false)
                            }
                            directorNotes.add(note)
                            vm.directorNoteStore.save(sid, directorNotes.toList())
                            noteContent = ""
                            noteMode = "once"
                            noteRounds = "3"
                        }
                    },
                ) { Text("添加提示", color = Wx.Green) }
            },
            dismissButton = { TextButton(onClick = { showDirectorNotes = false }) { Text("关闭", color = Wx.Sub) } },
        )
    }

    // 编辑为新版本
    val editing = editFor
    if (editing != null && !readOnly) {
        var editText by remember(editing.id) { mutableStateOf(editing.content) }
        WxAlertDialog(
            onDismissRequest = { editFor = null },
            title = { Text("修改并另存为第 ${editing.versionNo + 1} 版") },
            text = {
                Column {
                    Text("原来的回复会保留，新内容会存成第 ${editing.versionNo + 1} 版", fontSize = 11.sp, color = Wx.Sub)
                    Spacer(Modifier.height(6.dp))
                    WxTextField(value = editText, onValueChange = { editText = it }, minLines = 3)
                }
            },
            confirmButton = {
                TextButton(enabled = editText.isNotBlank() && !busy && !regenerating, onClick = {
                    if (!ChatWindowPolicy.canWrite(readOnly)) {
                        editFor = null
                        vm.show(ChatWindowPolicy.readOnlyHint(oldWindow, stageEnded))
                    } else if (regenerating) {
                        vm.show(ChatWindowPolicy.REGENERATING_HINT)
                    } else if (busy) {
                        vm.show(ChatWindowPolicy.GENERATING_HINT)
                    } else {
                        val target = editing; editFor = null
                        chat.addVersion(target, editText)
                    }
                }) { Text("保存为新一版", color = Wx.Green) }
            },
            dismissButton = { TextButton(onClick = { editFor = null }) { Text("取消", color = Wx.Sub) } },
        )
    }

    // 版本历史
    val vt = versionTarget
    if (vt != null) {
        ModalBottomSheet(onDismissRequest = { versionTarget = null }, containerColor = Color(0xFFF7F7F7)) {
            Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp).padding(bottom = 24.dp)) {
                Text("回复的修改记录", fontWeight = FontWeight.SemiBold, fontSize = 15.sp, color = Wx.Text,
                    modifier = Modifier.fillMaxWidth(), textAlign = TextAlign.Center)
                Text("同一条回复改过几次，都按先后保留", fontSize = 11.sp, color = Wx.Sub,
                    modifier = Modifier.fillMaxWidth(), textAlign = TextAlign.Center)
                Spacer(Modifier.height(8.dp))
                val latest = versionItems.maxOfOrNull { it.versionNo } ?: 0
                versionItems.sortedByDescending { it.versionNo }.forEach { v ->
                    Card(colors = CardDefaults.cardColors(containerColor = Color.White),
                        modifier = Modifier.fillMaxWidth().padding(vertical = 3.dp)) {
                        Column(Modifier.padding(10.dp)) {
                            Text(
                                "v${v.versionNo}" + if (v.versionNo == latest) " · 最新" else "",
                                fontWeight = FontWeight.SemiBold, fontSize = 12.sp, color = Wx.Text,
                            )
                            Text(applyRegexRules(v.content, v.role, regexRules), fontSize = 12.5.sp, color = Wx.Text,
                                modifier = Modifier.padding(top = 3.dp))
                        }
                    }
                }
                Spacer(Modifier.height(8.dp))
                TextButton(onClick = { versionTarget = null }, modifier = Modifier.fillMaxWidth()) {
                    Text("关闭", color = Wx.Green)
                }
            }
        }
    }
    if (showExitTheaterDialog) {
        AlertDialog(
            onDismissRequest = { showExitTheaterDialog = false },
            title = { Text("离开小剧场？") },
            text = { Text("暂时离开会保留这次小剧场的进度、消息和本场提示，可以从普通聊天页的“继续小剧场”回来；结束小剧场会保存一条简短回顾，然后结束这次小剧场。") },
            confirmButton = {
                Row(horizontalArrangement = Arrangement.End) {
                    TextButton(onClick = { showExitTheaterDialog = false }) { Text("取消", color = Wx.Sub) }
                    TextButton(onClick = { showExitTheaterDialog = false; leaveTheaterTemporarily() }) { Text("暂时离开", color = Wx.Green) }
                    TextButton(onClick = { showExitTheaterDialog = false; endStage() }) { Text("结束小剧场", color = Wx.Danger) }
                }
            },
        )
    }
    if (stateText != null) {
        WxAlertDialog(
            onDismissRequest = { stateText = null },
            containerColor = Color.White,
            title = { Text("当前状态") },
            text = { Text(stateText ?: "", fontSize = 13.sp, color = Wx.Text, lineHeight = 20.sp) },
            confirmButton = { TextButton(onClick = { stateText = null }) { Text("关闭", color = Wx.Green) } },
        )
    }
}

private const val MAX_DIRECTIVES_COUNT = 3
private const val MAX_DIRECTIVE_CHARS = 1000
private const val MAX_DIRECTIVES_TOTAL_CHARS = 2000

private data class BuiltDirectives(
    val items: List<String>,
    val usedNoteIds: Set<String>,
)

/** 组装本轮幕后指令：导演备注优先，其次自动快捷回复；上限 3 条 / 每条 1000 字 / 总长 2000 字，超出截断或丢弃。 */
private fun buildStageDirectives(
    notes: List<DirectorNote>,
    replies: List<QuickReply>,
    openingAvailable: Boolean,
): BuiltDirectives {
    val out = mutableListOf<String>()
    val usedNoteIds = mutableSetOf<String>()
    var total = 0
    fun add(raw: String): Boolean {
        if (out.size >= MAX_DIRECTIVES_COUNT) return false
        var text = raw.trim()
        if (text.isEmpty()) return false
        if (text.length > MAX_DIRECTIVE_CHARS) text = text.take(MAX_DIRECTIVE_CHARS).trimEnd()
        val remain = MAX_DIRECTIVES_TOTAL_CHARS - total
        if (remain <= 0) return false
        if (text.length > remain) text = text.take(remain).trimEnd()
        if (text.isEmpty()) return false
        out.add(text)
        total += text.length
        return true
    }
    notes.forEach { n -> if (add(n.content)) usedNoteIds.add(n.id) }
    replies.forEach { q ->
        val trigger = QuickReply.normalizeAutoTrigger(q.autoTrigger)
        val include = trigger == QuickReply.AUTO_EVERY_TURN ||
            (trigger == QuickReply.AUTO_OPENING && openingAvailable)
        if (include) add(q.content)
    }
    return BuiltDirectives(out, usedNoteIds)
}

@Composable
private fun MenuRow(text: String, enabled: Boolean = true, onClick: () -> Unit) {
    Surface(
        shape = RoundedCornerShape(8.dp), color = Color.White,
        modifier = Modifier.fillMaxWidth().padding(vertical = 3.dp),
    ) {
        TextButton(enabled = enabled, onClick = onClick, modifier = Modifier.fillMaxWidth()) {
            Text(text, color = if (enabled) Wx.Text else Wx.Sub, fontSize = 14.sp, modifier = Modifier.fillMaxWidth())
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
private fun stripMetaTail(text: String): String {
    val idx = text.indexOf("<<<META")
    return if (idx >= 0) text.substring(0, idx).trimEnd() else text
}

/**
 * B1/F2：流式回复气泡单独订阅 partial，只有这一段随增量重组，聊天页其它区域不跟着刷新。
 * 流式期间只用轻量纯文本渲染：不跑用户正则、不做 Markdown/HTML 富文本解析，只处理新增文本；
 * Done 后由本地追加的正式消息走完整 RichText + 用户正则，最终显示与原先一致。
 */
@Composable
private fun StreamingPartialRow(
    chat: ChatViewModel,
    mode: String,
    cid: String,
    charName: String,
    intimate: Boolean,
) {
    val partial by chat.partial.collectAsState()
    if (partial.isEmpty()) return
    val plain = stripMetaTail(partial)
    Row(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 6.dp)) {
        if (mode == "chat") {
            CharacterAvatar(
                id = cid, name = charName, size = 36.dp, cornerRadius = 6.dp,
                fontSize = 13.sp,
            )
            Spacer(Modifier.width(8.dp))
            Text(
                text = plain,
                color = if (intimate) Color(0xFF6B4A3A) else Wx.Text, fontSize = 14.5.sp,
                modifier = Modifier.widthIn(max = 270.dp)
                    .clip(RoundedCornerShape(7.dp)).background(Wx.Card)
                    .padding(horizontal = 11.dp, vertical = 8.dp),
            )
        } else {
            Text(
                text = plain,
                color = if (intimate) Color(0xFF6B4A3A) else Wx.Text, fontSize = 14.5.sp,
                lineHeight = 23.sp, modifier = Modifier.fillMaxWidth().padding(horizontal = 4.dp),
            )
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun ChatUserBubble(text: String, render: (String) -> String, onLongClick: () -> Unit) {
    Row(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 6.dp),
        horizontalArrangement = Arrangement.End) {
        RichText(
            render(stripMetaTail(text)), color = Wx.Text, fontSize = 14.5.sp, lineHeight = 21.sp,
            modifier = Modifier.widthIn(max = 270.dp).clip(RoundedCornerShape(7.dp))
                .background(Wx.BubbleOwn).combinedClickable(onClick = {}, onLongClick = onLongClick)
                .padding(horizontal = 11.dp, vertical = 8.dp),
        )
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun StructuredChatAssistant(m: Message, charName: String, render: (String) -> String,
                                    cid: String, onLongClick: () -> Unit) {
    val st = m.structured
    Row(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 6.dp), verticalAlignment = Alignment.Top) {
        AvatarBox(cid, charName)
        Spacer(Modifier.width(8.dp))
        Column(Modifier.widthIn(max = 290.dp)) {
            if (st != null && st.actions.isNotEmpty()) {
                Text(render(st.actions.joinToString("  ")), color = Wx.Sub, fontSize = 11.5.sp,
                    modifier = Modifier.padding(bottom = 4.dp))
            }
            val rawBubbles = when {
                st != null && st.messages.isNotEmpty() -> st.messages
                else -> stripMetaTail(m.content).split("\n").map { it.trim() }.filter { it.isNotEmpty() }
            }
            val bubbles = rawBubbles.flatMap { bubble ->
                bubble.split(PARAGRAPH_SPLIT_REGEX).map { it.trim() }.filter { it.isNotEmpty() }
            }
            bubbles.forEach { bubble ->
                RichText(
                    render(bubble), color = Wx.Text, fontSize = 14.5.sp, lineHeight = 21.sp,
                    modifier = Modifier.padding(bottom = 3.dp).clip(RoundedCornerShape(7.dp))
                        .background(Wx.Card).combinedClickable(onClick = {}, onLongClick = onLongClick)
                        .padding(horizontal = 11.dp, vertical = 8.dp),
                )
            }
            if (st != null && st.thought.isNotBlank()) {
                ThoughtCard(render(st.thought), defaultOpen = false, warm = false)
            }
            if (m.versionNo > 1 || m.versionGroup != null) {
                Text("v${m.versionNo}", fontSize = 9.sp, color = Wx.Sub, modifier = Modifier.padding(top = 2.dp))
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun LegacyAssistantRow(m: Message, charName: String, render: (String) -> String,
                               cid: String, onLongClick: () -> Unit) {
    Row(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 6.dp), verticalAlignment = Alignment.Top) {
        AvatarBox(cid, charName)
        Spacer(Modifier.width(8.dp))
        Column {
            val legacyBubbles = stripMetaTail(m.content).split(PARAGRAPH_SPLIT_REGEX).map { it.trim() }.filter { it.isNotEmpty() }.ifEmpty { listOf("") }
            legacyBubbles.forEach { bubble ->
                RichText(
                    render(bubble), color = Wx.Text, fontSize = 14.5.sp, lineHeight = 21.sp,
                    modifier = Modifier.padding(bottom = 3.dp).widthIn(max = 270.dp).clip(RoundedCornerShape(7.dp))
                        .background(Wx.Card).combinedClickable(onClick = {}, onLongClick = onLongClick)
                        .padding(horizontal = 11.dp, vertical = 8.dp),
                )
            }
            if (m.versionNo > 1 || m.versionGroup != null) {
                Text("v${m.versionNo}", fontSize = 9.sp, color = Wx.Sub, modifier = Modifier.padding(top = 2.dp))
            }
        }
    }
}

@Composable
private fun ChatTimeDivider(label: String) {
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 6.dp),
        horizontalArrangement = Arrangement.Center,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(label, fontSize = 11.sp, lineHeight = 14.sp, color = Wx.Sub)
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun NarrativeMessageRow(m: Message, isMe: Boolean, render: (String) -> String,
                                intimate: Boolean, showHook: Boolean,
                                onLongClick: () -> Unit) {
    Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 7.dp),
        horizontalArrangement = if (isMe) Arrangement.End else Arrangement.Start) {
        Column(
            horizontalAlignment = if (isMe) Alignment.End else Alignment.Start,
            modifier = Modifier.widthIn(max = 340.dp).combinedClickable(onClick = {}, onLongClick = onLongClick),
        ) {
            if (isMe) {
                RichText(render(stripMetaTail(m.content)), color = Wx.Text, fontSize = 15.sp, lineHeight = 23.sp)
            } else {
                val st = m.structured
                val renderedBody = render(stripMetaTail(m.content))
                val paragraphs = renderedBody.split(LINE_SPLIT_REGEX)
                    .map { it.trim() }.filter { it.isNotEmpty() }
                val dialogueColor = if (intimate) Color(0xFFB0563C) else Wx.GreenDark
                val narrationColor = if (intimate) Color(0xFF6B4A3A) else Color(0xFF6F6F6F)
                paragraphs.forEachIndexed { index, paragraph ->
                    RichText(
                        paragraph, color = Wx.Text,
                        fontSize = 15.5.sp, lineHeight = 25.sp,
                        dialogueColor = dialogueColor, narrationColor = narrationColor,
                    )
                    if (index < paragraphs.lastIndex) Spacer(Modifier.height(6.dp))
                }
                if (showHook && st != null && st.hook.isNotBlank()) {
                    Spacer(Modifier.height(5.dp))
                    Text(render(st.hook), color = Wx.Sub, fontSize = 13.5.sp, lineHeight = 21.sp)
                }
                if (st != null && st.thought.isNotBlank()) {
                    ThoughtCard(render(st.thought), defaultOpen = true, warm = intimate)
                }
            }
        }
    }
}

@Composable
private fun ThoughtCard(text: String, defaultOpen: Boolean, warm: Boolean) {
    var open by remember(text, defaultOpen) { mutableStateOf(defaultOpen) }
    Surface(
        shape = RoundedCornerShape(10.dp),
        color = if (warm) Color(0xFFFFEFE2) else Color(0xFFF3F6FB),
        modifier = Modifier.fillMaxWidth().padding(top = 5.dp).clickable { open = !open },
    ) {
        Column(Modifier.padding(horizontal = 10.dp, vertical = 7.dp)) {
            Text(if (open) "她没说出口的话 ⌃" else "她没说出口的话 ⌄", fontSize = 11.sp, color = Wx.Sub)
            if (open) Text(text, fontSize = 12.5.sp, lineHeight = 19.sp,
                color = if (warm) Color(0xFF8F5A48) else Wx.Text, modifier = Modifier.padding(top = 3.dp))
        }
    }
}

@Composable
private fun AvatarBox(cid: String, charName: String) {
    CharacterAvatar(id = cid, name = charName, size = 36.dp, cornerRadius = 6.dp, fontSize = 13.sp)
}
