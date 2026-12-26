---
name: android-apk-builder
description: >-
  Use this skill when architecting, coding, securing, or compiling the AuraWave
  Android application (.apk), including Media3/ExoPlayer audio streaming,
  Innertube/Rust API integration, Offline 0ms caching, Android Keystore
  AES-256-GCM vault encryption, and Gradle APK assembly.
---

# AuraWave Android APK Builder Skill

Follow this runbook when building or updating the installable Android `.apk` under `android-app/`.

## 1. Architecture & Clean Module Split

Keep `android-app/` cleanly separated so `Qwen 3.7` (Core/APK Engine) and `Luna 6` (Minimal-Glass UI) never collide:

```text
android-app/
├── settings.gradle.kts
├── build.gradle.kts
├── core/                         # Owned by Qwen 3.7 (feat/qwen37-android-apk-engine)
│   ├── audio/                    # Media3 ExoPlayer + MediaSessionService + 0ms Offline CacheDataSource
│   ├── network/                  # Innertube / AuraWave Rust LAN bridge + LRCLIB Vietnamese normalizer
│   ├── filter/                   # Original-track scorer (blocks Suno/Udio/AI covers & Liên Khúc medleys)
│   ├── recommend/                # Personalized "Hợp Gu Của Bạn" affinity & RDAMVM radio engine
│   └── vault/                    # OWASP MASVS AES-256-GCM + AndroidKeyStore encrypted document store
└── ui/                           # Owned by Luna 6 (feat/luna6-android-minimal-glass-ui)
    ├── designsystem/             # MinimalGlassTokens, FrostedGlassModifier, ThinStrokeIcons
    └── screens/                  # Home, NowPlaying, KaraokeLyrics, OmniboxSearch, VaultLibrary + LaunchIntro
```

## 2. Audio, Lyrics & Recommendation Parity

1. **Dual-Mode Audio Resolution:**
   - **Standalone Mobile Mode (On-Device):** Resolve full-track `audio/mp4` (`itag 140`) directly via Innertube (`ANDROID_VR` / `IOS` client) + `Media3` `CacheDataSource` (`SimpleCache` up to 2 GB) so the `.apk` plays full songs anywhere on 4G/5G/Wi-Fi without needing a PC!
   - **Optional AuraWave Rust LAN Sync:** Allow pairing with desktop `aurawave-server` if configured, authenticated via `X-AuraWave-Token`.
2. **Vietnamese Lyrics Accuracy (LRCLIB):**
   - Port the normalization rules from `rust-backend/src/lyrics.rs`: colloquial alias mapping (e.g. `"đi chốn với anh"` → `"Đưa Nhau Đi Trốn"`), numeric sequel token locking (*"Kẻ Say Tình"* ≠ *"Kẻ Say Tình 2"*), and duration proximity scoring (`±4s` original MV match over Chill/Remix versions).
3. **1-Click Offline Download (`0ms`):**
   - Persist downloaded `.m4a` files into app-private `filesDir/offline_audio/` and index metadata inside the `AES-256-GCM` Vault so downloaded songs play immediately offline with `0ms` network latency.

## 3. OWASP MASVS v2.1 Hardening Checklist

- `AndroidManifest.xml`: `android:allowBackup="false"`, `android:usesCleartextTraffic="false"` (via `network_security_config.xml`), exported `MediaSessionService` protected appropriately.
- `vault/`: Generate a 256-bit master key inside `AndroidKeyStore`; encrypt every JSON/BSON record (`favorites`, `recent_tracks`, `taste_profile`, `offline_index`) with unique 12-byte IV + `GCMParameterSpec(128, iv)` + `AAD = recordId`.
- `build.gradle.kts` (`release`): Enable R8 (`isMinifyEnabled = true`, `isShrinkResources = true`) with `proguard-rules.pro`.

## 4. Verification & APK Output

1. Run unit tests for track filtering, lyrics matching, and AES-256-GCM round-trip:
   `./gradlew testDebugUnitTest` (or `.\gradlew.bat testDebugUnitTest` on Windows).
2. Build installable APK:
   `.\gradlew.bat assembleRelease` (signed with a local release signing config so it installs directly on any Android 10+ phone) and copy the final artifact to `release/AuraWave-MinimalGlass-Android.apk`.
