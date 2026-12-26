# CLAUDE.md — AuraWave Multi-Agent Rules, Skills & Design System Entry Point

1. **Multi-Agent Constitution & Branch Ownership:** Read **[AGENTS.md](./AGENTS.md)** and **[AGENT_TASK_BOARD.md](./AGENT_TASK_BOARD.md)** FIRST before running any command or editing any file. Every agent (`Qwen 3.7`, `Luna 6`, `Sonnet 5.6`, `Antigravity`) must stay on its dedicated branch and owned directories.
2. **Workspace Rules (`.agents/rules/`):**
   - [`.agents/rules/minimal-glass-design.md`](./.agents/rules/minimal-glass-design.md) — Minimal Form × Subtle Glassmorphism v2.3 tokens (`#0A0B0E`, `blur(24px–30px)`, `1px` specular borders, `#6EE7B7` mint-ice micro-accent).
   - [`.agents/rules/branch-and-security-guard.md`](./.agents/rules/branch-and-security-guard.md) — Git branch isolation, OWASP MASVS v2.1 / MASTG encryption & obfuscation gates, and standalone `AuraWave.exe` / `.apk` build requirements.
3. **Workspace Skills (`.agents/skills/`):**
   - [`.agents/skills/android-apk-builder/SKILL.md`](./.agents/skills/android-apk-builder/SKILL.md) — Android `.apk` engine, Media3 audio, Innertube/LRCLIB, Offline `0ms` cache, and AndroidKeyStore `AES-256-GCM` Vault.
   - [`.agents/skills/minimal-glass-ui-sync/SKILL.md`](./.agents/skills/minimal-glass-ui-sync/SKILL.md) — Figma `bQ449Gs3dHflIZRZ9qkeQP?node-id=26-262` (`MinimalGlass/*`) 1:1 translation for Android (`Luna 6`) & Windows (`Sonnet 5.6`).
   - [`.agents/skills/app-launch-motion/SKILL.md`](./.agents/skills/app-launch-motion/SKILL.md) — Minimal × Whisper Glass App Launch Intro choreography (`src/components/player/LaunchIntro.tsx`).
4. **Legacy & Desktop Reference:** See [DESIGN_SYSTEM_RULES.md](./DESIGN_SYSTEM_RULES.md) for Electron frameless window drag regions (`-webkit-app-region`) and React + CSS Modules conventions.
