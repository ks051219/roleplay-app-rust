# Mask · Dialogue (roleplay-app-rust)

English | [简体中文](README.md)

A single-APK Android AI roleplay chat app with a **built-in local server**, designed for **single-user use on one phone**. Install the APK, add a model API key, import a character card, and start chatting.

## Compared with SillyTavern

| Aspect | Mask · Dialogue (this project) | SillyTavern |
|---|---|---|
| Runtime | Standalone Android APK with a built-in Rust local service and database; no PC, server, or browser required; serves one phone and one user | Runs on a PC or server (Node.js service + browser UI); phones can access it through a browser |
| Model access | OpenAI-compatible APIs; multiple model profiles; separate chat and background-extraction channels; up to 3 backup providers with automatic failover | Supports many model backends and local models; rich community presets and high extensibility |
| Character cards | Imports SillyTavern character cards in JSON (V1/V2) and PNG (embedded card data), creating characters and greetings | Native support for SillyTavern cards; broader support for versions and formats |
| Worldbooks | Imports worldbook JSON; common fields such as keywords, constant, probability, depth insertion, group weight, and disabled are supported; a few fields and recursive behavior are not | Native worldbook support and the most complete integration with the community ecosystem |
| Built-in features | Memory curation, forget/restore, reminders, persona archive, growth tracks, state, stage/theater, group chat, and life line are built in and ready to use | Many features are assembled from presets, extensions, worldbooks, and plugins |
| Extensibility | Cannot install community extensions or scripts; built-in features only, updated with this app | Large ecosystem of community extensions, plugins, and presets |
| Content management | Adult content has global and per-character toggles; when off, only non-adult content is written | Managed by presets, worldbooks, and extensions; no comparable built-in two-level toggle |
| Data storage | Local SQLite database and private app directory on the phone; export a backup before switching phones or uninstalling | Data is stored in files on the deployment machine and accessed through the browser |
| Setup and audience | Install the APK, add a model, import a card—three steps to start; for individual users who want easy chat on a phone | Requires deployment and maintenance; for users who enjoy tinkering with extensions and presets |

In short: **SillyTavern has a richer extension ecosystem and more ways to play; Mask stands out for being ready to use on a phone, with companion features such as memory, growth, and stage built in.**

> Not every SillyTavern card/worldbook convention is supported: for example, recursive worldbooks, per-card regex/quick replies, and HTML scripts do not take effect. See [角色卡开发手册.md](角色卡开发手册.md) (Chinese) before importing.

## Core features

Everything below is built into the app; no extra plugins are needed.

- **Character chat**
  Have ongoing chats with one character: streaming replies, regeneration, editing, and message search; messages show timestamps, with date/time separators when they cross days or are separated by long gaps; the current status is shown at the top and refreshed automatically. Characters speak and act according to their settings.
- **SillyTavern character cards and worldbooks**
  Import `.png` or `.json` SillyTavern character cards to create characters; use the card's embedded worldbook or select an external worldbook; worldbook entries support common fields such as keywords, constant, probability, depth insertion, and groups.
- **Memory and reminders**
  Memories and the persona archive are organized automatically in the background after chatting; you can "make her forget" a memory, "restore" a forgotten memory, or "remind her of something", and the reminder is carried into every following chat turn.
- **Growth and status**
  Growth tracks such as relationship stage, interaction mode, heart gate, and approach progress advance with the chat; the current status is shown at the top, and state variables can be viewed and edited separately.
- **Stage, group chat, and life line**
  Open a standalone "stage" session (with an opening, choices, and a recap); multi-character group chat is supported; the life line includes schedules, diaries, anniversaries, and recaps, plus proactive messages and automatic diary entries.
- **Model and content management**
  Chat uses the main channel while background organization uses the extractor channel; up to 3 backup providers can be configured with automatic failover; adult content has global and per-character toggles, and when they are off only non-adult content is written.

## Quick start

For first-time use, follow these three steps:

1. **Install the APK**: install [release/roleplay-single-v1.1.4-beta-20261224.apk](release/roleplay-single-v1.1.4-beta-20261224.apk).
   The current public release is **1.1.4-beta-20261224** (versionCode `59`, package `com.dragon.roleplay.rusttest`, app name "面具 · 对话", `arm64-v8a` only).
2. **Configure the model endpoint and API key**: open "Settings → AI Service Settings" → create a model (endpoint, model name, API key) → "Set as main"; for automatic memory organization, also configure the "Extractor channel (extractor)". The API must be OpenAI-compatible.
   Characters will not reply without an API key; the extractor channel may be left empty and configured later.
3. **Import a character card and start chatting**: on the Chat page, tap "＋" at the top right → "Import SillyTavern character card" → choose a `.png` or `.json` file (optionally choose a worldbook JSON) → tap the character to chat.
   The card's identity, greetings, and sample dialogues are imported; unsupported fields are skipped.

See [开发手册.md](开发手册.md) (Chinese) for building from source and development notes.

## Current status and limitations

- **Current public release**: `1.1.4-beta-20261224`, versionCode `59`, package `com.dragon.roleplay.rusttest`, `arm64-v8a` only. APK: `release/roleplay-single-v1.1.4-beta-20261224.apk` (27,773,874 bytes; md5 `ce6eb39968a83ae604b3e93c20a02824`). The project is still actively developed and tested; some features still need real-device and real-model verification.
- **Under active development**: a small self-use project; Android (`arm64-v8a`) only, with no iOS, desktop, or multi-user support.
- **Bring your own model service**: you need your own OpenAI-compatible model endpoint and API key; without them, chat and automatic memory organization will not work.
- **Secrets and databases are not committed**: model API keys live only on the phone or in local runtime configuration and are not written to the repository; chat databases and keys are never committed to Git.
- **Remember to back up your data**: chats and character data live on the phone; use "Settings → Data & Tools" to export a backup before switching phones or uninstalling.

## Known issues

- **Some SillyTavern formats are not supported**: recursive worldbooks, per-card regex/quick replies, HTML scripts, and similar features do not take effect. See [角色卡开发手册.md](角色卡开发手册.md) (Chinese) before importing.
- **Content boundaries and some behaviors are still being verified**: adult-content toggles, growth, and stage behavior depend on the model and offline rules; actual results must be confirmed with real-device and real-model tests.
- **No multi-device sync**: data stays on this device; export a backup before switching phones or uninstalling.

## Documentation

For more details, see these documents:

- [用户手册.md](用户手册.md) (Chinese): how to use the app (getting started, worldbooks, settings, FAQ).
- [角色卡开发手册.md](角色卡开发手册.md) (Chinese): how to write SillyTavern character cards and worldbooks, and which fields are supported on import.
- [开发手册.md](开发手册.md) (Chinese): source build, running, parameters, and troubleshooting.
- [ARCHITECTURE.md](ARCHITECTURE.md) (Chinese): architecture and mechanisms.
- [API.md](API.md) (Chinese): HTTP API reference.
- [server-rust/README.md](server-rust/README.md) (Chinese): Rust server documentation.

Documentation is updated with features; if it differs from what you see in the app, follow the in-app interface and the latest release notes.

## License and references

- This project's own code is released under the [MIT License](LICENSE).
- Third-party components and dependency licenses: see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
- This project is compatible with [SillyTavern](https://github.com/SillyTavern/SillyTavern) character card/worldbook formats and uses its public formats and behavior as an important reference. The SillyTavern name and license belong to its authors; the upstream project is released under AGPL-3.0 (see the official repository LICENSE). This project is an independent Rust + Android implementation, is not affiliated with the SillyTavern project, and is not endorsed by it.
