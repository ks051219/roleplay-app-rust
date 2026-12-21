import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.TimeZone

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

// versionCode 从 android/version-code.txt 读取（下一次构建使用）；成功产出 APK 后由 scripts/advance_android_version.py 推进
val appVersionCode = rootProject.file("version-code.txt").readText().trim().toIntOrNull()
    ?: throw GradleException("android/version-code.txt 缺少有效的 versionCode")
if (appVersionCode < 45) {
    throw GradleException("android/version-code.txt 的 versionCode 必须 >= 45，当前为 $appVersionCode")
}
val versionSeq = appVersionCode - 45
val versionMajor = 1 + versionSeq / 100
val versionMinor = (versionSeq / 10) % 10
val versionPatch = versionSeq % 10
val buildDate = SimpleDateFormat("yyyyMMdd", Locale.US).apply {
    timeZone = TimeZone.getTimeZone("Asia/Shanghai")
}.format(Date())
val appVersionName = "$versionMajor.$versionMinor.$versionPatch-beta-$buildDate"

android {
    namespace = "com.dragon.roleplay"
    compileSdk = 35

    defaultConfig {
        applicationId = "com.dragon.roleplay.rusttest"
        minSdk = 26
        targetSdk = 35
        versionCode = appVersionCode
        versionName = appVersionName
        ndk {
            abiFilters.add("arm64-v8a")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }
    buildFeatures { compose = true }
    testOptions { unitTests.isReturnDefaultValues = true }

    buildTypes {
        release {
            // 正式版：关闭调试、保留现有安装的签名连续性（与之前安装包同一签名可直接覆盖升级）
            isMinifyEnabled = false
            isShrinkResources = false
            signingConfig = signingConfigs.getByName("debug")
        }
    }
}

// DataStore 依赖 okio 3.4.0，缓存只有 3.8.0；API 兼容，强制对齐避免联网拉包
configurations.all {
    resolutionStrategy.force("com.squareup.okio:okio:3.8.0")
}

dependencies {
    implementation("androidx.core:core-ktx:1.13.1")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.8.6")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.8.6")
    implementation("androidx.activity:activity-compose:1.9.2")
    // 修复 biometric 1.1.0 间接锁定 fragment 1.2.5 与 activity 1.9.2 的 requestCode 冲突
    implementation("androidx.fragment:fragment-ktx:1.8.3")
    implementation("androidx.work:work-runtime-ktx:2.9.1")
    implementation(platform("androidx.compose:compose-bom:2024.09.02"))
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-graphics")
    implementation("androidx.compose.ui:ui-tooling-preview")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.navigation:navigation-compose:2.8.1")
    implementation("com.squareup.okhttp3:okhttp:4.12.0")
    implementation("androidx.security:security-crypto:1.1.0-alpha06")
    implementation("androidx.biometric:biometric:1.1.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")
    debugImplementation("androidx.compose.ui:ui-tooling")
    testImplementation("junit:junit:4.13.2")
}
