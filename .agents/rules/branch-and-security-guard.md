---
description: Enforces branch isolation per AI agent, OWASP MASVS/MASTG security gates, Rust MinGW build flags, and standalone deployment checks.
---

# Branch Isolation & OWASP MASVS Security Guard

1. **Strict Branch & Scope Boundary:**
   - Verify `git branch --show-current` matches your assigned branch (`feat/qwen37-android-apk-engine`, `feat/luna6-android-minimal-glass-ui`, or `feat/sonnet56-windows-minimal-glass`) before making edits.
   - Do not modify files owned by sibling agents (see the ownership table in `AGENTS.md`) without coordinating through an interface contract file.
2. **Windows Rust & Standalone Packaging Rules:**
   - When compiling `rust-backend` on this Windows host, always target **`x86_64-pc-windows-gnu`** with `$env:PATH = "$env:USERPROFILE\.cargo\bin;C:\msys64\ucrt64\bin;$env:PATH"` and keep `polodb_core = "=4.4.0"` pinned.
   - Any Windows UI or backend change MUST finish by running `npx tsc --noEmit`, `npx vite build`, `node scripts/build-protected-asar.mjs`, and `scripts/install-windows-app.ps1` so `C:\Users\ADMIN\AppData\Local\Programs\AuraWave\AuraWave.exe` runs directly without `cd`.
3. **Android Security & APK Rules:**
   - Encrypt all local user state with `AES-256-GCM` backed by `AndroidKeyStore` (`KeyProperties.KEY_ALGORITHM_AES`, `BLOCK_MODE_GCM`, `ENCRYPTION_PADDING_NONE`).
   - Disable WebView/app debugging and backup extraction in release builds (`android:allowBackup="false"`, `isMinifyEnabled = true`).
   - Reject AI covers (`Suno`, `Udio`, `Giọng AI`) and long medleys (`Liên Khúc`, `Nonstop`) using the same original-track scoring logic as `rust-backend/src/track_filter.rs`.
