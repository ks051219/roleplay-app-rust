import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

// 深度测试独立测试包：只读取分支专用 android/deep-test-version.properties，不读取/不修改主线 version-code.txt 与推进脚本。
// 递增方式：手动编辑 android/deep-test-version.properties 的 versionCode（建议每次 +1，预留段 910001 起）和 versionName（如 deep-test-1.0.1-YYYYMMDD）。
val deepTestVersionProps = Properties().apply {
    val f = rootProject.file("deep-test-version.properties")
    if (!f.exists()) throw GradleException("android/deep-test-version.properties 不存在")
    f.inputStream().use { load(it) }
}
val appVersionCode = deepTestVersionProps.getProperty("versionCode")?.trim()?.toIntOrNull()
    ?: throw GradleException("android/deep-test-version.properties 缺少有效的 versionCode")
val appVersionName = deepTestVersionProps.getProperty("versionName")?.trim()?.takeIf { it.isNotEmpty() }
    ?: throw GradleException("android/deep-test-version.properties 缺少有效的 versionName")

android {
    namespace = "com.dragon.roleplay"
    compileSdk = 35

    defaultConfig {
        // 独立测试包：与主线 com.dragon.roleplay.rusttest 及舞台测试包区分，可共存安装
        applicationId = "com.dragon.roleplay.deeptest"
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
