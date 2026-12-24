package com.dragon.roleplay.data

/** 显示层正则：只在聊天渲染前套用，不改原文/数据库。scope: assistant = 仅 AI 回复；all = 全部消息。 */
data class RegexRule(
    val id: String,
    val name: String,
    val pattern: String,
    val replacement: String,
    val scope: String = "assistant",
    val enabled: Boolean = true,
)

/**
 * 支持两种写法：
 * - 普通正则：`(?s)正文.*`
 * - 带开关的写法：`/正文.+/ims`（支持 i 忽略大小写、m 多行、s 点匹配换行；g/u 兼容忽略，替换总是全局）
 */
fun compileRegexRule(pattern: String): Regex {
    var source = pattern.trim()
    var options = emptySet<RegexOption>()
    if (source.startsWith("/")) {
        val last = source.lastIndexOf('/')
        if (last > 0) {
            val flags = source.substring(last + 1)
            if (flags.all { it in "gimsu" }) {
                source = source.substring(1, last)
                options = buildSet {
                    if ('i' in flags) add(RegexOption.IGNORE_CASE)
                    if ('m' in flags) add(RegexOption.MULTILINE)
                    if ('s' in flags) add(RegexOption.DOT_MATCHES_ALL)
                }
            } else if (flags.isNotEmpty() && flags.all { it.isLetter() }) {
                throw IllegalArgumentException("不支持的标志：$flags（可用 g i m s u）")
            }
        }
    }
    return Regex(source, options)
}

/**
 * 编译结果缓存：聊天里同一批规则会对每条消息反复套用，避免每个消息行重复解析/编译 pattern。
 * - 容量有界（按最近最少使用淘汰），按 pattern 原始字符串作 key；
 * - 所有缓存读写都在同一把锁内，Regex 底层为线程安全的 java.util.regex.Pattern，可跨线程复用；
 * - 编译失败（非法 pattern）直接抛出、不写入缓存，调用方沿用原有 try/catch 返回原文。
 */
internal object RegexRuleCache {
    const val CAPACITY = 64

    private val lock = Any()
    private val entries = object : LinkedHashMap<String, Regex>(16, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, Regex>?): Boolean =
            size > CAPACITY
    }

    fun compile(pattern: String): Regex {
        synchronized(lock) { entries[pattern]?.let { return it } }
        val compiled = compileRegexRule(pattern)
        synchronized(lock) {
            val existing = entries[pattern]
            if (existing != null) return existing
            entries[pattern] = compiled
            return compiled
        }
    }

    fun size(): Int = synchronized(lock) { entries.size }

    fun clear() {
        synchronized(lock) { entries.clear() }
        RegexResultCache.clear()
    }
}

/**
 * 规则内容指纹（含顺序），只包含影响匹配结果的字段。
 * 规则增删改、启停或顺序变化都会得到不同指纹，旧结果缓存自然失效。
 */
private fun regexRulesFingerprint(rules: List<RegexRule>): String = buildString {
    for (r in rules) {
        append(r.enabled).append('\u0001')
        append(r.scope.length).append(':').append(r.scope).append('\u0001')
        append(r.pattern.length).append(':').append(r.pattern).append('\u0001')
        append(r.replacement.length).append(':').append(r.replacement).append('\u0002')
    }
}

/**
 * 显示结果缓存：同一段文本、同一角色、同一组规则只执行一次替换，供聊天重组时直接复用。
 * - 容量有界（LRU 淘汰），key 含规则指纹，规则变化后不会命中旧结果；
 * - 超长文本不写入缓存（仍然正常计算并返回结果），避免长回复占满内存；
 * - 读写都在同一把锁内，实际正则计算在锁外执行；不改变任何匹配/替换语义。
 */
internal object RegexResultCache {
    const val CAPACITY = 128
    const val MAX_TEXT_LENGTH = 32_768

    data class Key(val text: String, val role: String, val rulesFingerprint: String)

    private val lock = Any()
    private val entries = object : LinkedHashMap<Key, String>(16, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<Key, String>?): Boolean =
            size > CAPACITY
    }

    fun getOrPut(key: Key, compute: () -> String): String {
        synchronized(lock) { entries[key]?.let { return it } }
        val computed = compute()
        synchronized(lock) {
            val existing = entries[key]
            if (existing != null) return existing
            entries[key] = computed
            return computed
        }
    }

    fun size(): Int = synchronized(lock) { entries.size }

    fun clear() {
        synchronized(lock) { entries.clear() }
    }
}

/** 本机正则规则加载状态：只有 LOADED 才允许把内存列表写回存储，避免加载完成前用空列表覆盖旧规则。 */
enum class RegexRulesLoadState { IDLE, LOADING, LOADED, FAILED }

/** 只有加载成功后才可编辑/保存规则；未加载、加载中、加载失败一律禁止。 */
fun canEditRegexRules(state: RegexRulesLoadState): Boolean = state == RegexRulesLoadState.LOADED

/** 未加载完成时的保存拦截提示；已加载返回 null。 */
fun regexRulesSaveBlockedMessage(state: RegexRulesLoadState): String? = when (state) {
    RegexRulesLoadState.LOADED -> null
    RegexRulesLoadState.LOADING -> "规则还在加载，请稍后再试"
    RegexRulesLoadState.FAILED -> "规则加载失败，请先重试加载"
    RegexRulesLoadState.IDLE -> "规则尚未加载，请稍后再试"
}

/**
 * 合并显示层规则：全局规则固定在前、当前角色规则在后，两个列表本身不被修改。
 * 角色规则只会与本角色的规则列表合并，不读取其它角色的规则。
 */
fun mergeRegexRules(globalRules: List<RegexRule>, characterRules: List<RegexRule>): List<RegexRule> =
    when {
        globalRules.isEmpty() -> characterRules.toList()
        characterRules.isEmpty() -> globalRules.toList()
        else -> globalRules + characterRules
    }

/** 按顺序套用启用的规则；非法正则在保存时已拦截，这里再兜底一次。 */
fun applyRegexRules(text: String, role: String, rules: List<RegexRule>): String {
    if (rules.isEmpty()) return text
    if (text.length > RegexResultCache.MAX_TEXT_LENGTH) return applyRegexRulesUncached(text, role, rules)
    val key = RegexResultCache.Key(text, role, regexRulesFingerprint(rules))
    return RegexResultCache.getOrPut(key) { applyRegexRulesUncached(text, role, rules) }
}

private fun applyRegexRulesUncached(text: String, role: String, rules: List<RegexRule>): String {
    var out = text
    for (rule in rules) {
        if (!rule.enabled || rule.pattern.isBlank()) continue
        if (rule.scope == "assistant" && role != "assistant") continue
        out = try {
            RegexRuleCache.compile(rule.pattern).replace(out, rule.replacement)
        } catch (e: Exception) {
            out
        }
    }
    return out
}
