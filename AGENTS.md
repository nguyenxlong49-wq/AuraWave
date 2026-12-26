# AGENTS.md — AuraWave Multi-Agent Engineering Constitution

This repository powers **AuraWave** (Windows Desktop `AuraWave.exe` + Android `.apk` + Pure-Rust Audio & Encrypted Vault Backend). Every AI agent (`Qwen 3.7`, `Luna 6`, `Sonnet 5.6`, and `Antigravity`) operating in this repository MUST follow these rules without exception.

---

## 1. Branch Isolation & Directory Ownership (1 Agent = 1 Branch)

Each agent works exclusively on its assigned Git branch forked from `main` and touches ONLY its owned paths to guarantee zero merge conflicts:

| AI Agent | Assigned Git Branch | Owned Directories & Files | Primary Mission |
| :--- | :--- | :--- | :--- |
| **Qwen 3.7** | `feat/qwen37-android-apk-engine` | `android-app/app/`, `android-app/core/`, `android-app/build.gradle*`, `android-app/settings.gradle*`, `scripts/build-android-apk.*` | Build Android `.apk` core architecture, Media3/ExoPlayer background playback, Rust/Innertube stream + LRCLIB client, Offline `0ms` cache, Android Keystore `AES-256-GCM` Vault, R8 obfuscation. |
| **Luna 6** | `feat/luna6-android-minimal-glass-ui` | `android-app/ui/`, `android-app/designsystem/` | Implement all 5 Android Minimal × Subtle Glassmorphism screens & 5 `MinimalGlass/*` components matching Figma `bQ449Gs3dHflIZRZ9qkeQP?node-id=26-262` 1:1 + mobile launch intro transition. |
| **Sonnet 5.6** | `feat/sonnet56-windows-minimal-glass` | `src/styles/tokens.css`, `src/styles/global.css`, `src/App.module.css`, `src/components/ui/*.module.css`, `src/components/player/*.module.css` (except `LaunchIntro.*`) | Restyle the Windows Desktop app (`AuraWave.exe`) to the Minimal × Subtle Glassmorphism design system, rebuild obfuscated `app.asar`, and verify standalone `AuraWave.exe`. |
| **Antigravity** | `feat/antigravity-launch-intro` → `main` | `src/components/player/LaunchIntro.tsx`, `src/components/player/LaunchIntro.module.css`, `.agents/`, `AGENTS.md`, `AGENT_TASK_BOARD.md` | Author the Minimal × Subtle Glassmorphism App Launch Intro animation, establish workspace Rules & Skills, coordinate branches, and integrate deliverables. |

### Git Discipline
1. Always `git checkout <your-assigned-branch>` and verify with `git branch --show-current` before editing any file.
2. Never force-push (`git push --force`) or commit directly to `main`.
3. Never commit secrets, keystores (`*.jks`, `*.keystore`), `.env`, `node_modules/`, `rust-backend/target/`, or `android-app/**/build/`.

---

## 2. Minimal × Subtle Glassmorphism Design System Contract

Source of truth: Figma `https://www.figma.com/design/bQ449Gs3dHflIZRZ9qkeQP?node-id=26-262` (`AuraWave Android v2.3 — Minimal × Subtle Glassmorphism`).

- **Matte Obsidian Canvas:** `#0A0B0E` (`--color-minimal-bg-deep`), never pure harsh `#000000` with neon clutter.
- **Whisper Frosted Glass Surfaces:**
  - `Glass/Whisper`: `rgba(255, 255, 255, 0.045)` fill + `1px solid rgba(255, 255, 255, 0.085)` border + `24px` background blur.
  - `Glass/Elevated`: `rgba(255, 255, 255, 0.075)` fill + `1px solid rgba(255, 255, 255, 0.16)` border + `28px` background blur.
  - `Glass/FloatingDock`: `rgba(16, 18, 23, 0.64)` fill + `1px solid rgba(255, 255, 255, 0.11)` border + `30px` background blur + soft shadow `0 12px 32px rgba(0,0,0,0.36)`.
- **Typography & Micro-Accents:**
  - UI Font: `Inter` (`Regular 400`, `Medium 500`, `Semi Bold 600`); timestamps/durations use `--font-mono`.
  - Primary Text: `#F5F7FA` (Pearl White) · Secondary: `#9AA1AD` (Calm Slate) · Muted: `#626976`.
  - Micro-Accent: `#6EE7B7` (Soft Mint-Ice) used sparingly for active indicator dots, *"Hợp gu"* tags, *"Offline · 0ms"*, and *"AES-256 Vault"* badges.
- **Mandatory UI Invariants:**
  - **NO manual lyric sync offset buttons** (`-0.5s / 0.0s / +0.5s` must remain permanently removed).
  - **Frosted Minimize Pill:** Karaoke *"Thu nhỏ"* button must stay frosted and faded (`opacity: 0.34`, `blur(26px–28px)`, brightening smoothly on hover/press).
  - **1-Character Instant Search:** Typing a single character (e.g. `"đ"`) must show instant track + keyword suggestions filtered to **original songs only** (excluding AI covers and long medleys).

---

## 3. OWASP MASVS v2.1 / MASTG & Audio Engine Invariants

1. **MASVS-STORAGE & CRYPTO:** All user data (`favorites`, `recent_tracks`, `recent_searches`, `taste_profile`) must be encrypted at rest with `AES-256-GCM` (unique 96-bit CSPRNG nonce + AAD) sealed by Windows `DPAPI` (Desktop) or `AndroidKeyStore` Hardware-Backed Master Key (Android). Never store plaintext user history in `localStorage` or unencrypted `SharedPreferences`.
2. **MASVS-AUTH & NETWORK:** Loopback/API calls require constant-time `X-AuraWave-Token` authentication (`?awt=` for `<audio>` / `MediaItem` streams), strict SSRF host allowlisting for thumbnails, and `cleartextTrafficPermitted="false"` for all external origins on Android (`127.0.0.1` loopback exempted only when running an embedded local engine).
3. **MASVS-RESILIENCE:** Production builds must obfuscate code (`scripts/build-protected-asar.mjs` + SHA-256 `rust-integrity.json` on Windows; R8 `isMinifyEnabled = true` & `isShrinkResources = true` on Android release `.apk`).
4. **Zero-Freeze Full-Track Audio:** Never use 30-second preview APIs; preserve full-track Range/chunked playback, `0ms` local offline cache playback, and personalized *"Đài Phát Hợp Gu"* auto-radio continuation.

---

## 4. Required Skills to Load Before Coding

Check `.agents/skills/` and load the matching skill before writing code:
- Building Android `.apk` engine, playback service, or Keystore Vault → `.agents/skills/android-apk-builder/SKILL.md`
- Implementing Minimal × Glassmorphism screens on Android or Windows → `.agents/skills/minimal-glass-ui-sync/SKILL.md`
- Implementing or integrating the App Launch Intro animation → `.agents/skills/app-launch-motion/SKILL.md`
