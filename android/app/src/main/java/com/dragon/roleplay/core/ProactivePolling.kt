package com.dragon.roleplay.core

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import com.dragon.roleplay.MainActivity
import com.dragon.roleplay.R
import com.dragon.roleplay.data.Api
import com.dragon.roleplay.data.Models
import java.util.concurrent.TimeUnit

object ProactivePolling {
    const val CHANNEL_ID = "proactive_messages"
    const val WORK_NAME = "proactive_poll_15m"

    fun ensureChannel(ctx: Context) {
        if (Build.VERSION.SDK_INT >= 26) {
            val nm = ctx.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
            nm.createNotificationChannel(
                NotificationChannel(CHANNEL_ID, "角色主动消息", NotificationManager.IMPORTANCE_DEFAULT).apply {
                    description = "角色主动发来的消息与未读提醒"
                }
            )
        }
    }

    fun schedule(ctx: Context) {
        val request = PeriodicWorkRequestBuilder<ProactiveWorker>(15, TimeUnit.MINUTES).build()
        WorkManager.getInstance(ctx).enqueueUniquePeriodicWork(
            WORK_NAME, ExistingPeriodicWorkPolicy.KEEP, request
        )
    }

    fun notifyUnread(ctx: Context, characterId: String, name: String, count: Int) {
        ensureChannel(ctx)
        if (Build.VERSION.SDK_INT >= 33 &&
            ContextCompat.checkSelfPermission(ctx, android.Manifest.permission.POST_NOTIFICATIONS) !=
            android.content.pm.PackageManager.PERMISSION_GRANTED) return
        val intent = Intent(ctx, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            putExtra("open_chat", characterId)
        }
        val pending = PendingIntent.getActivity(
            ctx, characterId.hashCode(), intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
        val notification = NotificationCompat.Builder(ctx, CHANNEL_ID)
            .setSmallIcon(R.drawable.logo_mask_dialogue)
            .setContentTitle(name)
            .setContentText(if (count > 1) "有 $count 条新消息" else "给你发来一条新消息")
            .setAutoCancel(true)
            .setContentIntent(pending)
            .build()
        val nm = ctx.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        nm.notify(characterId.hashCode(), notification)
    }
}

class ProactiveWorker(private val ctx: Context, params: WorkerParameters) : CoroutineWorker(ctx, params) {
    override suspend fun doWork(): Result {
        val store = TokenStore(applicationContext)
        if (store.token.isNullOrBlank()) return Result.success()
        // 内嵌（本机回环）模式下服务端随界面进程存活：本进程没有已启动的内嵌服务，
        // 或启动窗口内保存的仍是旧端口时，直接成功返回，避免请求旧地址并反复重试。
        val saved = store.savedBaseUrl
        // 未保存地址时 ApiClient 也会回落到默认回环地址，同样要核对当前缓存端口。
        val targetBase = saved ?: TokenStore.DEFAULT_BASE_URL
        if (TokenStore.isLoopbackBaseUrl(targetBase)) {
            val current = LocalServer.currentBaseUrl()
            if (!LocalServer.isRunningInProcess() || current == null ||
                TokenStore.normalizeBaseUrl(targetBase) != TokenStore.normalizeBaseUrl(current)) {
                return Result.success()
            }
        }
        val api = Api(ApiClient(store))
        val result = api.characters()
        if (result !is ApiResult.Success) return Result.retry()
        val prefs = applicationContext.getSharedPreferences("proactive_notified", Context.MODE_PRIVATE)
        Models.characters(result.body).forEach { c ->
            val lastId = prefs.getString(c.id, null)
            val latest = c.lastProactiveId
            if (c.unread > 0 && latest != null && latest != lastId) {
                ProactivePolling.notifyUnread(applicationContext, c.id, c.name, c.unread)
            }
            prefs.edit().putString(c.id, latest).apply()
        }
        return Result.success()
    }
}
