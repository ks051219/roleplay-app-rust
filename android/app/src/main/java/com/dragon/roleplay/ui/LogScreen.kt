package com.dragon.roleplay.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.navigation.NavHostController
import com.dragon.roleplay.core.RoleplayLog
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

private data class LogEntry(
    val time: String,
    val tag: String,
    val message: String,
    val level: Char,
)

private val LOG_ENTRY_REGEX = Regex("""^(\d{2}-\d{2} \d{2}:\d{2}:\d{2}) \[([^\]]+)] (.*)$""")
private val HTTP_ERROR_CODE_REGEX = Regex("""(^|\s)(4\d{2}|5\d{2})(\s|$)""")

/** 将 RoleplayLog 的原始行（MM-dd HH:mm:ss [TAG] 正文 + 可能的堆栈续行）解析为界面条目。 */
private fun parseLogEntries(lines: List<String>): List<LogEntry> {
    val entries = ArrayList<LogEntry>()
    var time: String? = null
    var tag = ""
    val body = StringBuilder()
    var hasDetail = false

    fun flush() {
        val t = time ?: return
        val message = body.toString()
        entries.add(LogEntry(t, tag, message, inferLogLevel(tag, message, hasDetail)))
        time = null
        tag = ""
        body.setLength(0)
        hasDetail = false
    }

    for (line in lines) {
        val m = LOG_ENTRY_REGEX.matchEntire(line)
        if (m != null) {
            flush()
            time = m.groupValues[1].substringAfter(' ')
            tag = m.groupValues[2]
            body.setLength(0)
            body.append(m.groupValues[3])
            hasDetail = false
        } else if (time != null) {
            // 旧日志格式里错误堆栈会跟在同一条记录后；归到上一条正文里显示。
            if (body.isNotEmpty()) body.append('\n')
            body.append(line)
            if (line.isNotBlank()) hasDetail = true
        } else if (line.isNotBlank()) {
            entries.add(LogEntry("", "", line, inferLogLevel("", line, false)))
        }
    }
    flush()
    return entries
}

/** RoleplayLog 当前不落盘级别字段，按标签/错误堆栈/正文关键词推断徽标级别（I/W/E）。 */
private fun inferLogLevel(tag: String, message: String, hasDetail: Boolean): Char {
    val lower = message.lowercase(Locale.getDefault())
    if (tag == "CRASH" || hasDetail || lower.contains("error") || lower.contains("exception") ||
        message.contains("失败") || message.contains("异常") || message.contains("错误") ||
        lower.contains("invalid") || HTTP_ERROR_CODE_REGEX.containsMatchIn(message)
    ) return 'E'
    if (lower.contains("warn") || lower.contains("attempt") || message.contains("未命中") ||
        message.contains("跳过") || message.contains("未收到") || message.contains("重连") ||
        message.contains("重试") || message.contains("忽略")
    ) return 'W'
    return 'I'
}

@Composable
fun LogScreen(vm: AppViewModel, nav: NavHostController) {
    val ctx = LocalContext.current
    val clipboard = LocalClipboardManager.current
    var lines by remember { mutableStateOf<List<String>>(emptyList()) }
    var refreshKey by remember { mutableStateOf(0) }

    LaunchedEffect(refreshKey) {
        lines = RoleplayLog.recent(ctx, 200)
    }
    val entries = remember(lines) { parseLogEntries(lines) }
    val today = remember { SimpleDateFormat("yyyy-MM-dd", Locale.getDefault()).format(Date()) }

    PageScaffold("诊断日志（给技术人员看）", vm, nav) { padding ->
        Column(padding.fillMaxSize().padding(horizontal = 12.dp).padding(top = 8.dp, bottom = 10.dp)) {
            // 顶部白色圆角说明卡：绿色 i 图标 + 原说明文字
            Row(
                Modifier.fillMaxWidth().background(Wx.Card, RoundedCornerShape(14.dp)).padding(12.dp),
                verticalAlignment = Alignment.Top,
            ) {
                Box(
                    Modifier.padding(top = 1.dp).size(22.dp)
                        .background(Wx.GreenSoft, RoundedCornerShape(50)),
                    contentAlignment = Alignment.Center,
                ) {
                    Text("i", fontSize = 13.sp, fontWeight = FontWeight.Bold, color = Wx.Green)
                }
                Spacer(Modifier.width(10.dp))
                Text(
                    "日志按天保存在应用里，旧日志不会自动清掉；点「导出到下载」会保存到 下载/DSH-Go/。只记录运行信息，不记录聊天内容和密码、密钥。",
                    fontSize = 10.5.sp, color = Wx.Sub, lineHeight = 15.sp,
                    modifier = Modifier.weight(1f),
                )
            }
            Spacer(Modifier.height(10.dp))

            // 操作卡：第一行 刷新/测试写入/复制，第二行 导出到下载/清空今日
            Column(
                Modifier.fillMaxWidth().background(Wx.Card, RoundedCornerShape(14.dp)).padding(10.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button(
                        onClick = { refreshKey++ },
                        modifier = Modifier.weight(1f).height(40.dp),
                        shape = RoundedCornerShape(10.dp),
                        contentPadding = PaddingValues(horizontal = 6.dp, vertical = 0.dp),
                        colors = ButtonDefaults.buttonColors(containerColor = Wx.Green, contentColor = Color.White),
                    ) { Text("刷新", fontSize = 13.sp) }
                    OutlinedButton(
                        onClick = {
                            RoleplayLog.log(ctx, "LOG", "手动测试日志：日志功能正常")
                            refreshKey++
                        },
                        modifier = Modifier.weight(1f).height(40.dp),
                        shape = RoundedCornerShape(10.dp),
                        contentPadding = PaddingValues(horizontal = 6.dp, vertical = 0.dp),
                        border = BorderStroke(1.dp, Wx.Line),
                        colors = ButtonDefaults.outlinedButtonColors(contentColor = Wx.Green),
                    ) { Text("写入一条测试日志", fontSize = 13.sp) }
                    OutlinedButton(
                        onClick = {
                            clipboard.setText(AnnotatedString(lines.joinToString("\n")))
                            vm.show("日志已复制")
                        },
                        modifier = Modifier.weight(1f).height(40.dp),
                        shape = RoundedCornerShape(10.dp),
                        contentPadding = PaddingValues(horizontal = 6.dp, vertical = 0.dp),
                        border = BorderStroke(1.dp, Wx.Line),
                        colors = ButtonDefaults.outlinedButtonColors(contentColor = Wx.Green),
                    ) { Text("复制", fontSize = 13.sp) }
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button(
                        onClick = {
                            val name = RoleplayLog.exportToDownload(ctx)
                            vm.show(if (name == null) "导出失败" else "已导出到 下载/DSH-Go/$name")
                            refreshKey++
                        },
                        modifier = Modifier.weight(1f).height(40.dp),
                        shape = RoundedCornerShape(10.dp),
                        contentPadding = PaddingValues(horizontal = 6.dp, vertical = 0.dp),
                        colors = ButtonDefaults.buttonColors(containerColor = Wx.GreenSoft, contentColor = Wx.Green),
                    ) { Text("导出到下载", fontSize = 13.sp) }
                    OutlinedButton(
                        onClick = {
                            RoleplayLog.clear(ctx)
                            refreshKey++
                        },
                        modifier = Modifier.weight(1f).height(40.dp),
                        shape = RoundedCornerShape(10.dp),
                        contentPadding = PaddingValues(horizontal = 6.dp, vertical = 0.dp),
                        border = BorderStroke(1.dp, Wx.Danger.copy(alpha = 0.35f)),
                        colors = ButtonDefaults.outlinedButtonColors(contentColor = Wx.Danger),
                    ) { Text("清空今天的日志", fontSize = 13.sp) }
                }
            }
            Spacer(Modifier.height(10.dp))

            // 日志卡：头部 + 日期条数 + 条目列表（警告浅琥珀底、错误浅红底）
            Column(
                Modifier.fillMaxWidth().weight(1f).background(Wx.Card, RoundedCornerShape(14.dp)),
            ) {
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("今日日志", fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = Wx.Text,
                        modifier = Modifier.weight(1f))
                    Text("$today · ${entries.size} 条", fontSize = 11.sp, color = Wx.Sub)
                }
                HorizontalDivider(color = Color(0xFFF0F0F0))
                if (entries.isEmpty()) {
                    Box(Modifier.fillMaxWidth().weight(1f), contentAlignment = Alignment.Center) {
                        Text("暂无日志", fontSize = 13.sp, color = Wx.Sub)
                    }
                } else {
                    LazyColumn(
                        Modifier.fillMaxWidth().weight(1f),
                        contentPadding = PaddingValues(horizontal = 8.dp, vertical = 4.dp),
                    ) {
                        itemsIndexed(entries) { _, entry -> LogEntryRow(entry) }
                    }
                }
            }
        }
    }
}

@Composable
private fun LogEntryRow(entry: LogEntry) {
    val badgeColor = when (entry.level) {
        'E' -> Wx.Danger
        'W' -> Color(0xFFE6A23C)
        else -> Wx.Green
    }
    val rowBg = when (entry.level) {
        'E' -> Color(0xFFFFEFEF)
        'W' -> Color(0xFFFFF7E6)
        else -> Color.Transparent
    }
    Row(
        Modifier.fillMaxWidth().padding(vertical = 1.dp)
            .background(rowBg, RoundedCornerShape(6.dp))
            .padding(horizontal = 4.dp, vertical = 4.dp),
        verticalAlignment = Alignment.Top,
    ) {
        Text(
            entry.time.ifBlank { "--:--:--" },
            fontSize = 10.sp, lineHeight = 15.sp, color = Wx.Sub, fontFamily = FontFamily.Monospace,
            maxLines = 1, modifier = Modifier.width(52.dp),
        )
        Spacer(Modifier.width(6.dp))
        Box(
            Modifier.padding(top = 1.dp).size(18.dp)
                .background(badgeColor.copy(alpha = 0.13f), RoundedCornerShape(4.dp)),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                entry.level.toString(),
                fontSize = 9.5.sp, lineHeight = 12.sp, color = badgeColor,
                fontFamily = FontFamily.Monospace, fontWeight = FontWeight.Bold,
            )
        }
        Spacer(Modifier.width(6.dp))
        Text(
            entry.tag.ifBlank { "LOG" },
            fontSize = 10.sp, lineHeight = 15.sp, color = Wx.Text, fontFamily = FontFamily.Monospace,
            maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.width(56.dp),
        )
        Spacer(Modifier.width(4.dp))
        Text(
            entry.message.ifBlank { " " },
            fontSize = 10.sp, lineHeight = 15.sp, color = Wx.Text, fontFamily = FontFamily.Monospace,
            modifier = Modifier.weight(1f),
        )
    }
}
