package com.dragon.roleplay.ui

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.dragon.roleplay.core.AdultModePolicy
import com.dragon.roleplay.core.AdultSettingsStore
import com.dragon.roleplay.core.ApiClient
import com.dragon.roleplay.core.ApiResult
import com.dragon.roleplay.core.DirectorNoteStore
import com.dragon.roleplay.core.GenerationStore
import com.dragon.roleplay.core.KeepAliveStore
import com.dragon.roleplay.core.ChatModeStore
import com.dragon.roleplay.core.LockStore
import com.dragon.roleplay.core.QuickReplyStore
import com.dragon.roleplay.core.RegexStore
import com.dragon.roleplay.core.TokenStore
import com.dragon.roleplay.core.UiScaleStore
import com.dragon.roleplay.data.Api
import com.dragon.roleplay.data.Character
import com.dragon.roleplay.data.GenerationSettings
import com.dragon.roleplay.data.GrowthState
import com.dragon.roleplay.data.MessageCache
import com.dragon.roleplay.data.Models
import com.dragon.roleplay.data.QuickReply
import com.dragon.roleplay.data.RegexResultCache
import com.dragon.roleplay.data.RegexRule
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** 根层状态：登录 token、当前角色。切换角色时只换 id，所有数据按 id 分区。 */
class AppViewModel(
    val tokenStore: TokenStore,
    val client: ApiClient,
    val api: Api,
    val cache: MessageCache,
    val generationStore: GenerationStore,
    val quickReplyStore: QuickReplyStore,
    val directorNoteStore: DirectorNoteStore,
    val lockStore: LockStore,
    val regexStore: RegexStore,
    val keepAliveStore: KeepAliveStore,
    val uiScaleStore: UiScaleStore,
    val chatModeStore: ChatModeStore,
    val adultSettingsStore: AdultSettingsStore,
) : ViewModel() {
    private val _token = MutableStateFlow(tokenStore.token)
    val token: StateFlow<String?> = _token

    /** 每次回到前台递增；聊天页据此在断线状态下自动拉一次历史。 */
    private val _resumeTick = MutableStateFlow(0)
    val resumeTick: StateFlow<Int> = _resumeTick

    /** 回前台先丢弃可能已被系统断开的空闲连接，再通知当前页面刷新。 */
    fun onAppResumed() {
        client.resetConnections()
        _resumeTick.value += 1
    }

    /** 指纹锁：只在冷启动（进程新起且已有登录 token）时锁一次；解锁状态保存在本进程内存。 */
    private val _fingerprintEnabled = MutableStateFlow(lockStore.fingerprintEnabled)
    val fingerprintEnabled: StateFlow<Boolean> = _fingerprintEnabled
    private val _unlocked = MutableStateFlow(
        !(lockStore.fingerprintEnabled && !tokenStore.token.isNullOrBlank())
    )
    val unlocked: StateFlow<Boolean> = _unlocked

    fun unlock() { _unlocked.value = true }

    fun setFingerprintEnabled(enabled: Boolean) {
        lockStore.fingerprintEnabled = enabled
        _fingerprintEnabled.value = enabled
        if (!enabled) _unlocked.value = true
    }

    private val _generation = MutableStateFlow(generationStore.load())
    val generation: StateFlow<GenerationSettings> = _generation

    fun setGeneration(settings: GenerationSettings) {
        _generation.value = settings
        generationStore.save(settings)
    }

    /** 快捷回复：按角色缓存；管理页改动后写回内存缓存，聊天页立即刷新。 */
    /** 深度内容模式下第二轴（关系之外的那一轴）可选称呼：默契 / 驯服 / 臣服。 */
    var adultTrainingLabel by mutableStateOf("默契")
        private set

    suspend fun refreshStageLabel() {
        when (val r = api.settings()) {
            is com.dragon.roleplay.core.ApiResult.Success -> {
                adultTrainingLabel = com.dragon.roleplay.data.Models.appSettings(r.body).adultTrainingLabel
            }
            else -> Unit
        }
    }

    /** 最近一次已提示过的记忆整理失败记录（失败次数 + 作业编号），同一条记录不重复提示。 */
    private var shownExtractAlertKey: String? = null

    /**
     * 读取记忆整理的失败记录并提示一次。
     * 记录由服务端在整理连续失败后写入、下一次整理成功后清除；读取失败时静默，下次再查。
     */
    suspend fun notifyExtractAlert() {
        val r = api.settings()
        if (r !is ApiResult.Success) return
        val alert = com.dragon.roleplay.data.Models.appSettings(r.body).memoryExtractAlert ?: return
        val key = com.dragon.roleplay.ui.ExtractAlertPolicy.dedupKey(alert)
        if (key == shownExtractAlertKey) return
        shownExtractAlertKey = key
        com.dragon.roleplay.ui.ExtractAlertPolicy.message(alert)?.let { show(it) }
    }

    /** 深度内容设置区本机解锁状态（仅界面隐藏与防误触，不是密码保护）；默认锁定，重启保持。 */
    private val _adultUnlocked = MutableStateFlow(adultSettingsStore.unlocked)
    val adultUnlocked: StateFlow<Boolean> = _adultUnlocked

    fun setAdultUnlocked(unlocked: Boolean) {
        adultSettingsStore.unlocked = unlocked
        _adultUnlocked.value = unlocked
    }

    private var enforcingAdultLock = false

    /**
     * 幂等收敛：本机未解锁而服务器全局深度内容开关仍开着时，关闭全局开关。
     * 只在未解锁时执行；解锁状态不会自动打开全局开关；不修改逐角色开关与任何数据。
     * 请求失败只提示错误，保留下次重试机会，不把状态当成已关闭。
     */
    suspend fun enforceAdultLockIfNeeded() {
        if (_adultUnlocked.value || enforcingAdultLock) return
        enforcingAdultLock = true
        try {
            when (val s = api.settings()) {
                is ApiResult.Success -> {
                    val serverGlobal = Models.appSettings(s.body).nsfwGlobalEnabled
                    if (AdultModePolicy.shouldDisableGlobal(_adultUnlocked.value, serverGlobal)) {
                        when (val p = api.patchSettings(nsfwGlobalEnabled = false)) {
                            is ApiResult.Success -> Unit
                            is ApiResult.Failure -> show("关闭全局深度内容开关失败：${p.code}: ${p.message}")
                        }
                    }
                }
                is ApiResult.Failure -> Unit
            }
        } finally {
            enforcingAdultLock = false
        }
    }

    val quickReplies = mutableStateMapOf<String, List<QuickReply>>()

    suspend fun ensureQuickReplies(cid: String) {
        if (quickReplies.containsKey(cid)) return
        // 读盘与 JSON 解析放 IO；写 Compose State 显式切回主线程。
        val loaded = withContext(Dispatchers.IO) { quickReplyStore.load(cid) }
        withContext(Dispatchers.Main) {
            if (!quickReplies.containsKey(cid)) quickReplies[cid] = loaded
        }
    }

    fun saveQuickReplies(cid: String, list: List<QuickReply>) {
        quickReplyStore.save(cid, list)
        quickReplies[cid] = list
    }

    /** 显示层正则规则（全局、本机）；只影响聊天气泡渲染。 */
    private val _regexRules = MutableStateFlow<List<RegexRule>>(emptyList())
    val regexRules: StateFlow<List<RegexRule>> = _regexRules
    private var regexRulesOwner: String? = null
    private var regexRulesLoadSeq = 0L

    fun setRegexRules(rules: List<RegexRule>) {
        regexRulesLoadSeq++
        _regexRules.value = rules
        val cid = _characterId.value
        if (cid != null) {
            regexRulesOwner = cid
            regexStore.save(cid, rules)
        }
        RegexResultCache.clear()
    }

    fun chatMode(cid: String): String = chatModeStore.mode(cid)
    fun setChatMode(cid: String, mode: String) = chatModeStore.setMode(cid, mode)

    /** 界面缩放：文字、按钮、图标、间距一起等比缩放。 */
    private val _uiScale = MutableStateFlow(uiScaleStore.scale)
    val uiScale: StateFlow<Float> = _uiScale

    fun setUiScale(value: Float) {
        val clamped = value.coerceIn(UiScaleStore.MIN_SCALE, UiScaleStore.MAX_SCALE)
        _uiScale.value = clamped
        uiScaleStore.scale = clamped
    }

    private val _characterId = MutableStateFlow<String?>(null)
    val characterId: StateFlow<String?> = _characterId

    private val _toast = MutableStateFlow<String?>(null)
    val toast: StateFlow<String?> = _toast

    /** 通知点开时由 MainActivity 写入，AppNav 消费后直达对应聊天。 */
    val pendingOpenChat = MutableStateFlow<String?>(null)
    fun openChatFromNotification(characterId: String) { pendingOpenChat.value = characterId }
    fun consumePendingOpenChat() { pendingOpenChat.value = null }

    /** 跨页面共享缓存：角色列表与成长阶段（切页时先用缓存渲染，再后台刷新）。 */
    val characters = mutableStateListOf<Character>()
    val growthCache = mutableStateMapOf<String, GrowthState>()
    private val _charactersVersion = MutableStateFlow(0)
    val charactersVersion: StateFlow<Int> = _charactersVersion

    fun invalidateCharacters() { _charactersVersion.value = _charactersVersion.value + 1 }

    fun characterName(cid: String): String =
        characters.firstOrNull { it.id == cid }?.name ?: "她"

    fun onLogin(token: String, baseUrl: String) {
        tokenStore.save(token, baseUrl)
        _token.value = token
        // 内嵌服务每次启动端口都会变：冷启动时列表可能已按旧地址加载失败，登录成功写入新地址后必须重新加载。
        invalidateCharacters()
    }

    fun onUnauthorized() {
        tokenStore.clearToken()
        _token.value = null
        _characterId.value = null
        show("登录已过期，请重新登录")
    }

    fun logout() {
        tokenStore.clearToken()
        _token.value = null
        _characterId.value = null
    }

    fun selectCharacter(id: String) {
        _characterId.value = id
        // 规则属于其它角色时先清空，避免新角色首帧短暂套用上一个角色的正则。
        if (regexRulesOwner != id) {
            _regexRules.value = emptyList()
            regexRulesOwner = id
        }
        val loadSeq = ++regexRulesLoadSeq
        // 先同步切换角色 id；正则规则从磁盘读取与 JSON 解析移到 IO，完成后再回主线程落地。
        viewModelScope.launch {
            val rules = withContext(Dispatchers.IO) { regexStore.load(id) }
            if (loadSeq != regexRulesLoadSeq || _characterId.value != id) return@launch
            _regexRules.value = rules
            regexRulesOwner = id
        }
    }

    fun clearCharacter() {
        _characterId.value = null
    }

    fun show(text: String) { _toast.value = text }
    fun clearToast() { _toast.value = null }
}
