package com.dragon.roleplay

import android.content.Intent
import android.graphics.Color as AndroidColor
import android.os.Bundle
import androidx.activity.compose.setContent
import androidx.fragment.app.FragmentActivity
import com.dragon.roleplay.ui.ThemeManager
import com.dragon.roleplay.ui.applySystemBarAppearance
import com.dragon.roleplay.core.AdultSettingsStore
import com.dragon.roleplay.core.ApiClient
import com.dragon.roleplay.core.GenerationStore
import com.dragon.roleplay.core.KeepAliveStore
import com.dragon.roleplay.core.ChatModeStore
import com.dragon.roleplay.core.LockStore
import com.dragon.roleplay.core.ProactivePolling
import com.dragon.roleplay.core.QuickReplyStore
import com.dragon.roleplay.core.RegexStore
import com.dragon.roleplay.core.RoleplayLog
import com.dragon.roleplay.core.TokenStore
import com.dragon.roleplay.core.UiScaleStore
import com.dragon.roleplay.data.Api
import com.dragon.roleplay.data.MessageCache
import com.dragon.roleplay.ui.AppNav
import com.dragon.roleplay.ui.AppViewModel

class MainActivity : FragmentActivity() {
    private lateinit var vm: AppViewModel
    private var failedDialogShowing = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // 状态栏与 App 顶栏同色，图标颜色按背景亮度自动切换
        applySystemBarAppearance(window, ThemeManager.bg)
        installCrashLogger()
        RoleplayLog.log(applicationContext, "APP", "应用启动")
        val store = TokenStore(applicationContext)
        val client = ApiClient(store)
        vm = AppViewModel(store, client, Api(client), MessageCache(applicationContext),
            GenerationStore(applicationContext), QuickReplyStore(applicationContext),
            com.dragon.roleplay.core.DirectorNoteStore(applicationContext),
            LockStore(applicationContext), RegexStore(applicationContext),
            KeepAliveStore(applicationContext), UiScaleStore(applicationContext),
            ChatModeStore(applicationContext), AdultSettingsStore(applicationContext))
        client.onUnauthorized = { vm.onUnauthorized() }
        ProactivePolling.ensureChannel(applicationContext)
        if (!store.token.isNullOrBlank()) ProactivePolling.schedule(applicationContext)
        val savedBaseUrl = store.savedBaseUrl
        val savedToken = store.token
        // 只有从未保存过服务器地址（全新安装）或保存的是本机/内嵌地址（如 127.0.0.1）时才自动启动内嵌服务。
        // 已保存外部服务器地址时保留其配置与 token，不做覆盖或切换。
        if (savedBaseUrl == null || TokenStore.isLoopbackBaseUrl(savedBaseUrl)) {
            startEmbeddedServer(savedToken)
        } else {
            // 外部服务器直接走原有流程，不进入本机服务启动等待页。
            vm.setLocalServerStarting(false)
        }
        consumeOpenIntent(intent)
        setContent { AppNav(vm) }
    }

    /** 启动内嵌服务并完成自动登录；失败时清理启动缓存，并在界面提示，可重试。 */
    private fun startEmbeddedServer(expectedToken: String?) {
        // 在启动线程前进入等待态，避免 AppNav/列表页用旧端口抢跑请求；重试也会重新置 true。
        vm.setLocalServerStarting(true)
        Thread {
            var failed = true
            var info: com.dragon.roleplay.core.LocalServer.Info? = null
            try {
                val started = com.dragon.roleplay.core.LocalServer.ensureStarted(applicationContext)
                info = started
                if (started != null && com.dragon.roleplay.core.LocalServer.waitHealthy(started.baseUrl)) {
                    val token = com.dragon.roleplay.core.LocalServer.login(started.baseUrl, started.password)
                    if (!token.isNullOrBlank()) {
                        failed = false
                        runOnUiThread {
                            // Activity 已销毁/正在结束（旋转、多窗口或系统重建）时跳过旧实例回调；
                            // 新实例会用自己的后台线程完成登录并更新 store。
                            if (isDestroyed || isFinishing) return@runOnUiThread
                            try {
                                // 等待内嵌启动期间用户可能已手动登录外部服务器或登出：地址不再是本机/token 已变化则放弃本次自动登录。
                                val tokenStore = TokenStore(applicationContext)
                                val currentBase = tokenStore.savedBaseUrl
                                val currentToken = tokenStore.token
                                val stillLocal = currentBase == null || TokenStore.isLoopbackBaseUrl(currentBase)
                                val sameToken = currentToken == expectedToken
                                if (stillLocal && sameToken) {
                                    // 先更新 token/baseUrl，再关闭等待态，避免闪一下登录页或旧端口请求。
                                    vm.onLogin(token, started.baseUrl)
                                    ProactivePolling.ensureChannel(applicationContext)
                                    ProactivePolling.schedule(applicationContext)
                                }
                            } finally {
                                vm.setLocalServerStarting(false)
                            }
                        }
                    }
                }
            } catch (e: Throwable) {
                RoleplayLog.log(applicationContext, "LOCAL", "内嵌服务启动失败", e)
            }
            if (failed) {
                // 仅清本次尝试写入的缓存，避免旧 Activity 的失败回调清掉新 Activity 已建立的缓存。
                runCatching { com.dragon.roleplay.core.LocalServer.resetIfCurrent(info) }
                showEmbeddedStartFailed()
            }
        }.start()
    }

    private fun showEmbeddedStartFailed() {
        runOnUiThread {
            if (isDestroyed || isFinishing) return@runOnUiThread
            // 失败弹窗显示期间保持 localServerStarting=true，防止 AppNav 挂载数据页用旧 token 请求旧端口。
            if (failedDialogShowing) return@runOnUiThread
            failedDialogShowing = true
            android.app.AlertDialog.Builder(this)
                .setTitle("应用没有启动成功")
                .setMessage("应用还没准备好，暂时不能聊天。请点「重试」；如果还是不行，完全关闭应用后再打开。")
                .setCancelable(false)
                .setPositiveButton("重试") { _, _ ->
                    failedDialogShowing = false
                    val tokenStore = TokenStore(applicationContext)
                    val base = tokenStore.savedBaseUrl
                    // 仅当前地址仍是本机（或从未保存地址）时重试内嵌服务；已切到外部服务器则不干预。
                    if (base == null || TokenStore.isLoopbackBaseUrl(base)) {
                        startEmbeddedServer(tokenStore.token)
                    } else {
                        vm.setLocalServerStarting(false)
                    }
                }
                .setNegativeButton("取消") { _, _ ->
                    leaveFailedLocalStartup()
                }
                .setOnDismissListener { failedDialogShowing = false }
                .show()
        }
    }

    /** 取消失败启动：先清本机陈旧登录态，再关闭等待页，让 AppNav 挂载登录页。 */
    private fun leaveFailedLocalStartup() {
        failedDialogShowing = false
        TokenStore(applicationContext).clearToken()
        vm.logout()
        vm.setLocalServerStarting(false)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        consumeOpenIntent(intent)
    }

    override fun onResume() {
        super.onResume()
        if (::vm.isInitialized) vm.onAppResumed()
    }

    private fun consumeOpenIntent(intent: Intent?) {
        val cid = intent?.getStringExtra("open_chat")?.takeIf { it.isNotBlank() } ?: return
        vm.openChatFromNotification(cid)
    }

    private fun installCrashLogger() {
        val previous = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { thread, error ->
            RoleplayLog.log(applicationContext, "CRASH", "未捕获异常 thread=${thread.name}", error)
            previous?.uncaughtException(thread, error)
        }
    }
}
