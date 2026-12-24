package com.dragon.roleplay

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.PowerManager
import android.provider.Settings
import com.dragon.roleplay.core.RoleplayLog

/** 后台运行设置：仿一木记账的“稳定运行设置”，引导系统白名单，不启动前台服务。 */
object BackgroundRunSettings {
    fun isIgnoringBatteryOptimizations(context: Context): Boolean = runCatching {
        val pm = context.getSystemService(Context.POWER_SERVICE) as PowerManager
        pm.isIgnoringBatteryOptimizations(context.packageName)
    }.getOrDefault(false)

    fun requestIgnoreBatteryOptimization(context: Context): String {
        val pkg = Uri.parse("package:${context.packageName}")
        val direct = Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, pkg)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        return runCatching {
            context.startActivity(direct)
            "已打开后台保持运行确认框，请选择允许"
        }.recoverCatching {
            context.startActivity(
                Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            )
            "已打开后台运行列表，请把「面具 · 对话」设为不受限制"
        }.getOrElse { t ->
            RoleplayLog.log(context, "KEEPALIVE", "打开后台保持运行设置失败", t)
            "打不开系统设置，请再试一次"
        }
    }

    fun openAppDetails(context: Context): String = runCatching {
        context.startActivity(
            Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                Uri.parse("package:${context.packageName}"))
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        )
        "已打开系统设置，可在这里允许自启动、后台活动和耗电管理"
    }.getOrElse { t ->
        RoleplayLog.log(context, "KEEPALIVE", "打不开系统设置，请再试一次", t)
        "打不开系统设置，请再试一次"
    }
}
