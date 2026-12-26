---
name: minimal-glass-ui-sync
description: >-
  Use this skill when translating the AuraWave v2.3 Minimal Form and Subtle
  Glassmorphism Figma design (file bQ449Gs3dHflIZRZ9qkeQP, Section 26:262) into
  Android UI screens (Luna 6) or synchronizing the Windows Desktop app UI
  (Sonnet 5.6).
---

# Minimal × Subtle Glassmorphism UI Synchronization Skill

Use this runbook to keep Android (`android-app/ui/`) and Windows Desktop (`src/`) visually unified around **AuraWave v2.3 Minimal × Whisper Glass** (`https://www.figma.com/design/bQ449Gs3dHflIZRZ9qkeQP?node-id=26-262`).

## 1. Exact Token Mapping (Figma `26:262` → Code)

| Figma Token / Style | Value | CSS Custom Property (`src/styles/tokens.css`) | Android Compose Token (`MinimalGlassTokens.kt`) |
| :--- | :--- | :--- | :--- |
| `color/minimal/bg-deep` | `#0A0B0E` | `--color-bg-app`, `--color-minimal-bg-deep` | `BgDeep = Color(0xFF0A0B0E)` |
| `color/minimal/glass-whisper` | `rgba(255,255,255,0.045)` | `--color-glass-whisper` | `GlassWhisper = Color(0x0BFFFFFF)` |
| `color/minimal/glass-elevated` | `rgba(255,255,255,0.075)` | `--color-glass-elevated` | `GlassElevated = Color(0x13FFFFFF)` |
| `color/minimal/glass-active` | `rgba(255,255,255,0.14)` | `--color-glass-active` | `GlassActive = Color(0x24FFFFFF)` |
| `color/minimal/glass-dock` | `rgba(16,18,23,0.64)` | `--color-bg-glass-player` | `GlassDock = Color(0xA3101217)` |
| `color/minimal/border-whisper` | `rgba(255,255,255,0.085)` | `--color-border-subtle` | `BorderWhisper = Color(0x16FFFFFF)` |
| `color/minimal/border-specular` | `rgba(255,255,255,0.16)` | `--color-border-strong` | `BorderSpecular = Color(0x29FFFFFF)` |
| `color/minimal/text-pearl` | `#F5F7FA` | `--color-text-primary` | `TextPearl = Color(0xFFF5F7FA)` |
| `color/minimal/text-slate` | `#9AA1AD` | `--color-text-secondary` | `TextSlate = Color(0xFF9AA1AD)` |
| `color/minimal/text-muted` | `#626976` | `--color-text-muted` | `TextMuted = Color(0xFF626976)` |
| `color/minimal/accent-mint` | `#6EE7B7` | `--color-accent-primary` | `AccentMint = Color(0xFF6EE7B7)` |
| `Glass/Whisper` | `blur(24px)` | `--blur-whisper: blur(24px) saturate(135%)` | `RenderEffect` / `Haze` `24.dp` blur |
| `Glass/FloatingDock` | `blur(30px)` + shadow | `--blur-dock: blur(30px) saturate(145%)` | `30.dp` blur + `12.dp` elevation shadow |

## 2. Five Reusable `MinimalGlass/*` Components

1. **`MinimalGlass/TrackRow` (`24:158`)**: Borderless airy row (`56px` height), `44×44` rounded `10px` artwork with `1px` inner border, `14px Medium` pearl title, `12px Regular` slate subtitle, and circular frosted `GlassOfflineBtn` (`0.045` alpha, `1px` whisper border).
2. **`MinimalGlass/TasteCard` (`24:166`)**: `16px` radius frosted card (`Glass/Whisper`), muted editorial artwork, `13px Medium` title, `11px` artist, `10px Medium` `#6EE7B7` reason (`· Hợp gu ...`).
3. **`MinimalGlass/GlassChip` (`24:176`)**: Pill (`999px` radius), `state=default` (`GlassWhisper` + slate text) vs `state=active` (`GlassActive` + specular border + pearl `Medium` text).
4. **`MinimalGlass/FloatingMiniPlayer` (`24:177`)**: Floating dark-glass capsule (`18px` radius, `GlassDock`), `38px` artwork, frosted circular play/pause button, and `2px` bottom hairline progress bar.
5. **`MinimalGlass/FloatingTabDock` (`24:189`)** / **Windows Floating `PlayerBar` & Glass `Sidebar`**: Pill/floating glass bar with thin `1.6px` stroke icons and `4px` `#6EE7B7` active indicator dot.

## 3. Windows Desktop Synchronization Steps (`Sonnet 5.6`)

1. Update `src/styles/tokens.css` and `src/styles/global.css` to the Minimal × Whisper Glass palette (`#0A0B0E` base, translucent glass panels, thin hairline sliders, frosted pearl play FAB with subtle specular rim instead of harsh Spotify `#1ed760` blocks).
2. Restyle `App.module.css`, `Sidebar.module.css`, `TitleBar.module.css`, `PlayerBar.module.css`, `TrackCard.module.css`, `TrackRow.module.css`, `LyricsPanel.module.css`, and `ImmersiveLyrics.module.css` (preserving `LaunchIntro.*` intact).
3. Replace loud rainbow `BROWSE_CATEGORIES` card backgrounds with monochrome frosted glass mood cards with subtle ambient hover tint.
4. Validate & deploy:
   - `npx tsc --noEmit`
   - `npx vite build`
   - `node scripts/build-protected-asar.mjs`
   - `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/install-windows-app.ps1`
