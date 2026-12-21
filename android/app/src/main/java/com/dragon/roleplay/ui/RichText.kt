package com.dragon.roleplay.ui

import android.graphics.BitmapFactory
import android.util.LruCache
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Request
import java.util.concurrent.TimeUnit

/**
 * 消息富文本渲染：支持常用 Markdown（**粗体**、*斜体*、~~删除线~~、`行内代码`、# 标题、- 列表、> 引用、``` 代码块）、
 * 有限 HTML（<font color>、<span style="color:...">、<b>、<i>、<u>、<br>）与行内图片 ![说明](http(s)://...)。
 * 不认识的标记原样显示；所有文本仍是纯文本，不会执行脚本。
 */
data class RichBlock(val text: AnnotatedString? = null, val imageUrl: String = "", val imageAlt: String = "")

private val IMAGE_LINE = Regex("^!\\[(.*?)]\\((https?://[^)\\s]+)\\)$")
private val HEADING_LINE = Regex("^#{1,4}\\s+(.*)$")
private val BULLET_LINE = Regex("^[-*+]\\s+(.*)$")
private val HR_LINE = Regex("^-{3,}$")
private val TAG_OPEN = Regex("^<([a-zA-Z][a-zA-Z0-9]*)([^>]*)>")
private val TAG_CLOSE = Regex("^</([a-zA-Z][a-zA-Z0-9]*)>")
private val COLOR_ATTR = Regex("color\\s*=\\s*[\"']?(#[0-9a-fA-F]{3,8}|[a-zA-Z]+)[\"']?", RegexOption.IGNORE_CASE)

private val NAMED_COLORS = mapOf(
    "red" to Color(0xFFD32F2F), "blue" to Color(0xFF1E88E5), "green" to Color(0xFF2E7D32),
    "orange" to Color(0xFFEF6C00), "purple" to Color(0xFF7B1FA2), "pink" to Color(0xFFD81B60),
    "brown" to Color(0xFF6D4C41), "yellow" to Color(0xFFF9A825), "gray" to Color(0xFF757575),
    "grey" to Color(0xFF757575), "black" to Color(0xFF000000), "white" to Color(0xFFFFFFFF),
)

private fun parseColor(raw: String?): Color? {
    if (raw.isNullOrBlank()) return null
    val v = raw.trim()
    if (v.startsWith("#")) {
        val hex = v.substring(1)
        return runCatching {
            when (hex.length) {
                3 -> {
                    val r = hex[0].digitToInt(16) * 17
                    val g = hex[1].digitToInt(16) * 17
                    val b = hex[2].digitToInt(16) * 17
                    Color(0xFF000000.toInt() or (r shl 16) or (g shl 8) or b)
                }
                6 -> Color(("FF$hex").toLong(16))
                // HTML 写法 #RRGGBBAA → Compose 需要 AARRGGBB
                8 -> Color((hex.substring(6, 8) + hex.substring(0, 6)).toLong(16))
                else -> null
            }
        }.getOrNull()
    }
    return NAMED_COLORS[v.lowercase()]
}

private fun deco(strike: Boolean, underline: Boolean): TextDecoration? = when {
    strike && underline -> TextDecoration.combine(listOf(TextDecoration.LineThrough, TextDecoration.Underline))
    strike -> TextDecoration.LineThrough
    underline -> TextDecoration.Underline
    else -> null
}

/**
 * 把整段文本解析成文本块 + 图片块。
 * baseColor 为默认颜色；dialogueColor / narrationColor 非空时按「」、“”、『』内外区分台词与旁白颜色。
 */
fun parseRichBlocks(
    text: String,
    baseColor: Color,
    fontSize: TextUnit,
    dialogueColor: Color? = null,
    narrationColor: Color? = null,
): List<RichBlock> {
    val out = ArrayList<RichBlock>()
    var sb = AnnotatedString.Builder()
    var hasText = false
    var inQuote = false
    var inFence = false
    val headingSize = (fontSize.value * 1.15f).sp
    // B2：连续同样式的字符合并成一个 Span 再写入 AnnotatedString，避免逐字 withStyle 产生 O(n) 个 span。
    var run = StringBuilder()
    var runStyle: SpanStyle? = null

    fun flushRun() {
        val style = runStyle
        if (style != null && run.isNotEmpty()) {
            sb.withStyle(style) { append(run.toString()) }
            hasText = true
        }
        run.setLength(0)
        runStyle = null
    }

    fun flush() {
        flushRun()
        if (hasText) {
            out.add(RichBlock(text = sb.toAnnotatedString()))
            sb = AnnotatedString.Builder()
            hasText = false
        }
    }

    fun appendRaw(str: String) {
        // 换行保持原行为：不套任何字符样式，直接接在当前文本块后。
        flushRun()
        sb.append(str)
        hasText = true
    }

    fun colorFor(explicit: Color?): Color {
        if (explicit != null) return explicit
        if (dialogueColor != null) return if (inQuote) dialogueColor else (narrationColor ?: baseColor)
        return baseColor
    }

    fun emit(str: String, style: SpanStyle) {
        if (str.isEmpty()) return
        if (run.isEmpty()) {
            runStyle = style
        } else if (runStyle != style) {
            flushRun()
            runStyle = style
        }
        run.append(str)
    }

    fun emit(ch: Char, style: SpanStyle) {
        if (run.isEmpty()) {
            runStyle = style
        } else if (runStyle != style) {
            flushRun()
            runStyle = style
        }
        run.append(ch)
    }

    // 开引号本身按台词色显示，闭引号也按台词色显示，之后恢复旁白色（与旧版 narrativeAnnotated 一致）。
    fun emitChar(ch: Char, style: SpanStyle) {
        if (ch == '「' || ch == '“' || ch == '『') inQuote = true
        emit(ch, style)
        if (ch == '」' || ch == '”' || ch == '』') inQuote = false
    }

    val lines = text.split("\n")
    for ((lineIdx, rawLine) in lines.withIndex()) {
        val trimmed = rawLine.trim()
        // 整行图片
        val img = if (inFence) null else IMAGE_LINE.matchEntire(trimmed)
        if (img != null) {
            flush()
            out.add(RichBlock(imageUrl = img.groupValues[2], imageAlt = img.groupValues[1]))
            continue
        }
        // 代码块围栏
        if (trimmed.startsWith("```")) {
            inFence = !inFence
            continue
        }
        if (inFence) {
            emit(rawLine, SpanStyle(color = colorFor(null), fontFamily = FontFamily.Monospace))
            if (lineIdx < lines.lastIndex) appendRaw("\n")
            continue
        }

        var line = rawLine
        var heading = false
        var quotePrefix = false
        var bullet = false
        val h = HEADING_LINE.matchEntire(trimmed)
        if (h != null) {
            line = h.groupValues[1]
            heading = true
        } else if (trimmed.startsWith("> ")) {
            line = rawLine.substringAfter("> ")
            quotePrefix = true
        } else if (BULLET_LINE.matches(trimmed)) {
            line = BULLET_LINE.matchEntire(trimmed)!!.groupValues[1]
            bullet = true
        } else if (HR_LINE.matches(trimmed)) {
            emit("———————", SpanStyle(color = colorFor(null)))
            if (lineIdx < lines.lastIndex) appendRaw("\n")
            continue
        }

        var bold = heading
        var italic = false
        var strike = false
        var underline = false
        var inlineCode = false
        var explicit: Color? = null
        val colorStack = ArrayDeque<Color?>()

        if (quotePrefix) emit("▍ ", SpanStyle(color = narrationColor ?: baseColor))
        if (bullet) emit("• ", SpanStyle(color = colorFor(explicit)))

        fun baseStyle(): SpanStyle = SpanStyle(
            color = colorFor(explicit),
            fontWeight = if (bold) FontWeight.Bold else null,
            fontStyle = if (italic) FontStyle.Italic else null,
            textDecoration = deco(strike, underline),
            fontFamily = if (inlineCode) FontFamily.Monospace else null,
            fontSize = if (heading) headingSize else TextUnit.Unspecified,
        )

        var i = 0
        while (i < line.length) {
            // 反斜杠转义
            if (line[i] == '\\' && i + 1 < line.length) {
                val ch = line[i + 1]
                emitChar(ch, baseStyle())
                i += 2
                continue
            }
            // Markdown 标记：用带起始下标的 startsWith，避免每个字符 substring(i) 复制余下全文（O(n²)）。
            if (line.startsWith("**", i)) { bold = !bold; i += 2; continue }
            if (line.startsWith("~~", i)) { strike = !strike; i += 2; continue }
            if (line.startsWith("`", i)) { inlineCode = !inlineCode; i += 1; continue }
            if (line.startsWith("*", i)) { italic = !italic; i += 1; continue }

            // HTML 标签（只在 '<' 处截取余下文本，标签通常很少）
            if (line[i] == '<') {
                val rest = line.substring(i)
                val close = TAG_CLOSE.find(rest)
                if (close != null) {
                    when (close.groupValues[1].lowercase()) {
                        "font", "span" -> if (colorStack.isNotEmpty()) explicit = colorStack.removeLast()
                        "b", "strong" -> bold = heading
                        "i", "em" -> italic = false
                        "u" -> underline = false
                    }
                    i += close.value.length
                    continue
                }
                val open = TAG_OPEN.find(rest)
                if (open != null) {
                    val name = open.groupValues[1].lowercase()
                    val attrs = open.groupValues[2]
                    when (name) {
                        "br" -> appendRaw("\n")
                        "font", "span" -> {
                            val c = parseColor(COLOR_ATTR.find(attrs)?.groupValues?.get(1))
                            if (c != null) { colorStack.addLast(explicit); explicit = c }
                        }
                        "b", "strong" -> bold = true
                        "i", "em" -> italic = true
                        "u" -> underline = true
                        else -> {
                            // 不认识的标签按原文显示
                            emit(open.value, baseStyle())
                        }
                    }
                    i += open.value.length
                    continue
                }
            }

            // 普通字符
            val ch = line[i]
            emitChar(ch, baseStyle())
            i += 1
        }
        if (lineIdx < lines.lastIndex) appendRaw("\n")
    }
    flush()
    return out
}

private const val RICH_CACHE_CAPACITY = 64
private const val RICH_CACHE_MAX_TEXT_CHARS = 32_768

private data class RichCacheKey(
    val text: String,
    val baseColor: Color,
    val fontSize: TextUnit,
    val dialogueColor: Color?,
    val narrationColor: Color?,
)

private val richBlockCache = BoundedLruCache<RichCacheKey, List<RichBlock>>(RICH_CACHE_CAPACITY)

/** 按「文本 + 全套样式参数」缓存解析结果；超长文本不写缓存，直接解析。 */
private fun cachedRichBlocks(
    text: String,
    baseColor: Color,
    fontSize: TextUnit,
    dialogueColor: Color?,
    narrationColor: Color?,
): List<RichBlock> {
    if (text.length > RICH_CACHE_MAX_TEXT_CHARS) {
        return parseRichBlocks(text, baseColor, fontSize, dialogueColor, narrationColor)
    }
    val key = RichCacheKey(text, baseColor, fontSize, dialogueColor, narrationColor)
    return richBlockCache.getOrPut(key) {
        parseRichBlocks(text, baseColor, fontSize, dialogueColor, narrationColor)
    }
}

@Composable
fun RichText(
    text: String,
    modifier: Modifier = Modifier,
    color: Color = Color.Unspecified,
    fontSize: TextUnit = 14.5.sp,
    lineHeight: TextUnit = TextUnit.Unspecified,
    dialogueColor: Color? = null,
    narrationColor: Color? = null,
) {
    val blocks = remember(text, color, fontSize, dialogueColor, narrationColor) {
        cachedRichBlocks(text, color, fontSize, dialogueColor, narrationColor)
    }
    Column(modifier = modifier) {
        blocks.forEach { block ->
            if (block.imageUrl.isNotEmpty()) {
                RemoteImage(block.imageUrl, block.imageAlt)
            } else if (block.text != null) {
                Text(text = block.text, fontSize = fontSize, lineHeight = lineHeight)
            }
        }
    }
}

private val imageClient: OkHttpClient by lazy {
    OkHttpClient.Builder().connectTimeout(10, TimeUnit.SECONDS).readTimeout(20, TimeUnit.SECONDS).build()
}
private val imageCache = LruCache<String, ImageBitmap>(16)

@Composable
private fun RemoteImage(url: String, alt: String) {
    var bmp by remember(url) { mutableStateOf(imageCache.get(url)) }
    var loading by remember(url) { mutableStateOf(bmp == null) }
    var failed by remember(url) { mutableStateOf(false) }
    LaunchedEffect(url) {
        if (bmp != null) { loading = false; return@LaunchedEffect }
        failed = false
        loading = true
        val loaded = withContext(Dispatchers.IO) {
            runCatching {
                val req = Request.Builder().url(url).header("User-Agent", "mask-roleplay").build()
                imageClient.newCall(req).execute().use { resp ->
                    if (!resp.isSuccessful) return@use null
                    val body = resp.body ?: return@use null
                    if (body.contentLength() > 8L * 1024 * 1024) return@use null
                    val bytes = body.bytes()
                    if (bytes.size > 8 * 1024 * 1024) return@use null
                    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
                    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
                    var sample = 1
                    while (bounds.outWidth > 0 && bounds.outHeight > 0 &&
                        (bounds.outWidth / sample > 1080 || bounds.outHeight / sample > 1600)) { sample *= 2 }
                    val opts = BitmapFactory.Options().apply { inSampleSize = sample }
                    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, opts)?.asImageBitmap()
                }
            }.getOrNull()
        }
        if (loaded != null) { imageCache.put(url, loaded); bmp = loaded; loading = false }
        else { failed = true; loading = false }
    }
    when {
        bmp != null -> Image(
            bitmap = bmp!!, contentDescription = alt,
            modifier = Modifier.fillMaxWidth().heightIn(max = 260.dp).padding(vertical = 3.dp),
            contentScale = ContentScale.Fit,
        )
        loading -> Text("图片加载中…", color = Wx.Sub, fontSize = 12.sp)
        else -> Text("[图片加载失败：${alt.ifBlank { url.take(40) }}]", color = Wx.Sub, fontSize = 12.sp)
    }
}
