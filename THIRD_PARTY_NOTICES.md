# Third-Party Notices / 第三方许可声明

**English (Chinese note below):** This file lists the main third-party components used by `roleplay-app-rust` and their licenses. It covers direct dependencies declared in `android/app/build.gradle.kts` and `server-rust/Cargo.toml`. Transitive dependencies remain governed by their respective licenses. Keep this file, `licenses/`, and upstream copyright notices with source and binary distributions.

**中文说明：** 本文件列出本项目使用的主要第三方组件及其许可证，覆盖 `android/app/build.gradle.kts` 与 `server-rust/Cargo.toml` 中声明的直接依赖；传递依赖仍遵循各自的许可证。发布源码或 APK 时，请同时保留本文件、`licenses/` 目录及上游版权声明。

Last reviewed: 2026-12-24

## Referenced projects / 参考项目

- **SillyTavern** — character card (JSON V1/V2, PNG with embedded card data) and worldbook format reference.
  - Upstream: https://github.com/SillyTavern/SillyTavern
  - License: GNU Affero General Public License v3.0 (AGPL-3.0), per the upstream repository. See the upstream `LICENSE` file for the authoritative terms.
  - Relationship: This project is an independent Rust + Android implementation. It is not affiliated with, sponsored by, or endorsed by the SillyTavern project. The SillyTavern name belongs to its authors.

## Android dependencies

| Component | Version | License | Project |
|---|---:|---|---|
| Kotlin | managed by build | Apache-2.0 | https://kotlinlang.org/ |
| AndroidX Core KTX (`androidx.core:core-ktx`) | 1.13.1 | Apache-2.0 | https://developer.android.com/jetpack/androidx |
| AndroidX Lifecycle Runtime KTX / ViewModel Compose | 2.8.6 | Apache-2.0 | https://developer.android.com/jetpack/androidx/releases/lifecycle |
| AndroidX Activity Compose | 1.9.2 | Apache-2.0 | https://developer.android.com/jetpack/androidx/releases/activity |
| AndroidX Fragment KTX | 1.8.3 | Apache-2.0 | https://developer.android.com/jetpack/androidx/releases/fragment |
| AndroidX WorkManager Runtime KTX | 2.9.1 | Apache-2.0 | https://developer.android.com/jetpack/androidx/releases/work |
| Jetpack Compose BOM (UI, Graphics, Tooling Preview, Material3) | 2024.09.02 | Apache-2.0 | https://developer.android.com/jetpack/androidx/releases/compose |
| AndroidX Navigation Compose | 2.8.1 | Apache-2.0 | https://developer.android.com/jetpack/androidx/releases/navigation |
| OkHttp | 4.12.0 | Apache-2.0 | https://square.github.io/okhttp/ |
| AndroidX Security Crypto | 1.1.0-alpha06 | Apache-2.0 | https://developer.android.com/jetpack/androidx/releases/security |
| AndroidX Biometric | 1.1.0 | Apache-2.0 | https://developer.android.com/jetpack/androidx/releases/biometric |
| kotlinx.coroutines Android | 1.9.0 | Apache-2.0 | https://github.com/Kotlin/kotlinx.coroutines |

## Rust dependencies (`server-rust`)

| Crate | Version | License | Project |
|---|---:|---|---|
| axum | 0.7.9 | MIT | https://crates.io/crates/axum |
| tokio | 1.40 | MIT | https://crates.io/crates/tokio |
| serde | 1 | MIT OR Apache-2.0 | https://crates.io/crates/serde |
| serde_json | 1 | MIT OR Apache-2.0 | https://crates.io/crates/serde_json |
| rusqlite | 0.32 | MIT | https://crates.io/crates/rusqlite |
| hmac | 0.12 | MIT OR Apache-2.0 | https://crates.io/crates/hmac |
| sha2 | 0.10 | MIT OR Apache-2.0 | https://crates.io/crates/sha2 |
| pbkdf2 | 0.12 | MIT OR Apache-2.0 | https://crates.io/crates/pbkdf2 |
| base64 | 0.22 | MIT OR Apache-2.0 | https://crates.io/crates/base64 |
| rand | 0.8 | MIT OR Apache-2.0 | https://crates.io/crates/rand |
| chrono | 0.4 | MIT OR Apache-2.0 | https://crates.io/crates/chrono |
| reqwest | 0.12 | MIT OR Apache-2.0 | https://crates.io/crates/reqwest |
| futures-util | 0.3 | MIT OR Apache-2.0 | https://crates.io/crates/futures-util |
| jni | 0.21 | MIT OR Apache-2.0 | https://crates.io/crates/jni |
| async-stream | 0.3 | MIT | https://crates.io/crates/async-stream |
| bytes | 1 | MIT | https://crates.io/crates/bytes |
| unicode-normalization | 0.1 | MIT OR Apache-2.0 | https://crates.io/crates/unicode-normalization |

## Test-only dependencies / 仅测试使用

| Component | Version | License | Project |
|---|---:|---|---|
| JUnit 4 | 4.13.2 | Eclipse Public License 1.0 (EPL-1.0) | https://github.com/junit-team/junit4 |

Test-only dependencies are not distributed in the production APK.

## License texts / 许可文本

- The standard **Apache License 2.0** text is included at [licenses/Apache-2.0.txt](licenses/Apache-2.0.txt) and is also available at https://www.apache.org/licenses/LICENSE-2.0.
- The **MIT License** text is included in [LICENSE](LICENSE). For third-party MIT-licensed components, the same standard MIT terms apply; their copyright notices remain the property of their respective authors and are retained in their upstream distributions.
- **AGPL-3.0** applies to SillyTavern upstream software only. This project's MIT license does not relicense any SillyTavern source code; if any SillyTavern code is reused, it must be used under AGPL-3.0. See the SillyTavern repository for the authoritative license text.

## Distribution note / 发布提示

Before publishing an APK or other binary distribution, generate and include a complete notice for direct and transitive dependencies (for example with `cargo-about` / a Gradle license report), and preserve all required upstream copyright and NOTICE files. This file is a summary for the repository and does not replace the full upstream license texts or legal advice.
