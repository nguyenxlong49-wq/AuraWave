# AuraWave Design System & Figma MCP Integration Rules

> **Version:** v3.0 — Liquid Glass Minimal (unified cross-platform)
> **Target Figma File:** `https://www.figma.com/design/bQ449Gs3dHflIZRZ9qkeQP` (`AuraWave — Windows Music Player UI & Design System`)
> **Aesthetic Direction:** Liquid Glass Minimal (Apple Music / visionOS inspired) — matte obsidian surfaces, whisper frosted glass with luminous specular rims, soft mint-ice accent `#6EE7B7` used sparingly. No neon clutter, no harsh pure-black.
> **Platforms:** Windows Desktop (Electron + React + CSS Modules) and Android (Jetpack Compose, `MinimalGlass` design system).

**Source of truth:** the code — `src/styles/tokens.css` (Windows) and `android-app/designsystem/.../MinimalGlass.kt` (Android). This document mirrors them; if they disagree, fix this document (and the Figma variables) to match the code.

> ⚠️ **Known drift (pending sync):** `AGENTS.md` §2, `.agents/rules/minimal-glass-design.md`, and `CLAUDE.md` still describe the older v2.3 contract (`#0A0B0E` canvas, whisper `0.045`, border `0.085`). Those files are Antigravity-owned per `AGENTS.md`; update them in a coordinated pass. Until then, treat the canonical palette below as authoritative.

---

## 1. Canonical Brand Palette (shared by both platforms)

| Role | Value | Windows CSS token | Android Kotlin token | Figma variable |
|---|---|---|---|---|
| App background (deep obsidian) | `#090A0D` | `--color-bg-app` / `--color-minimal-bg-deep` | `MinimalGlassTokens.BgDeep` | `color/bg/app` |
| Canvas / panel | `#0D0F14` | `--color-bg-canvas` | — (uses BgDeep) | `color/bg/canvas` |
| Elevated solid surface | `#171A22` | `--color-bg-elevated` | — | `color/bg/elevated` |
| Pearl (primary text / light surface) | `#F5F7FA` | `--color-text-primary` / `--surface-pearl` | `MinimalGlassTokens.Pearl` | `color/text/primary` |
| Secondary text | `#9AA1AD` | `--color-text-secondary` | `Slate` (white 69% — platform-tuned) | `color/text/secondary` |
| Muted text | `#626976` | `--color-text-muted` | `Muted` (white 42% — platform-tuned) | `color/text/muted` |
| **Primary accent (mint-ice)** | `#6EE7B7` | `--color-accent-primary` | `MinimalGlassTokens.Mint` | `color/accent/primary` |
| Accent hover | `#93F0CA` | `--color-accent-hover` | — | `color/accent/hover` |
| Accent press | `#4DB68D` | `--color-accent-press` | — | `color/accent/press` |
| Accent subtle fill | `rgba(110,231,183,0.1)` | `--color-accent-subtle` | — | `color/accent/subtle` |
| **Like / heart (semantic coral)** | `#FF375F` | `--color-like` | `MinimalGlassTokens.Coral` | `color/like` |
| Danger | `#F3727F` | `--color-danger` | — | `color/danger` |
| Warning | `#FFA42B` | `--color-warning` | — | `color/warning` |
| Text on accent | `#090A0D` | `--color-text-on-accent` | `BgDeep` | `color/text/on-accent` |

**Accent role contract:**
- **Mint `#6EE7B7` is the single primary accent on BOTH platforms** — active indicators, "Hợp gu" / smart tags, "Offline · 0ms", "AES-256 Vault" badges, play CTAs, progress fill.
- **Coral `#FF375F` is semantic only** — liked/heart state and destructive-warm actions.
- `--color-accent-violet` (`#8B5CF6`) is a legacy v2.x ambient leftover. **Deprecated for new UI**; do not introduce new usages.
- **Migration pending (Android):** `AuraWaveScreen.kt` still uses `T.Coral` as a brand accent in several places (logo wordmark, active tab tint, active track title, progress scrubber gradient, EQ bars, update CTA). These should migrate to `T.Mint` in the next UI pass, keeping `T.Coral` only for heart/like and destructive hints. `AuraWaveTheme` already declares `primary = Mint`, `secondary = Coral`.

## 2. Glass System (platform-tuned, intentionally different)

The *look* is unified; the *rendering technique* differs per platform for performance:

| Glass level | Windows (real `backdrop-filter` blur → lower fills) | Android (gradient sheen + rim, **no per-item blur** → higher fills) |
|---|---|---|
| Whisper | `--color-glass-whisper: rgba(255,255,255,0.04)` | `Whisper: white 6%` |
| Elevated | `--color-glass-elevated: rgba(255,255,255,0.075)` | `Elevated: white 12%` |
| Active | `--color-glass-active: rgba(255,255,255,0.13)` | `Active: white 20%` |
| Hairline border | `--border-glass: 1px solid rgba(255,255,255,0.08)` | `Border: white 13%` |
| Specular rim highlight | `--color-glass-specular: rgba(255,255,255,0.28)` | `Specular: white 28%` |
| Floating dock fill | `--color-bg-dock: rgba(16,18,28,0.68)` | `Dock: #10121C @ 68%` |
| Blur | `--blur-whisper: blur(24px) saturate(140%)`, `--blur-dock: blur(30px) saturate(150%)` | none inside lists (120Hz scroll guard) |

**Rules:**
- Windows glass surfaces combine translucent fill + `backdrop-filter` + `--border-glass` hairline.
- Android `GlassSurface` fakes frost with a diagonal white sheen gradient (`0.14 → 0.05 → 0.085`, active `0.24 → 0.10 → 0.16`) plus a luminous rim gradient border (`0.28 → 0.08 → 0.18`, active top `0.42`). `LiquidDockSurface` uses the Dock fill + vertical sheen + rim. **Never add per-item `RenderEffect` blur inside `LazyColumn`.**
- The specular/rim highlight is the signature of the Liquid Glass direction — new elevated surfaces should carry it on both platforms.

## 3. Token Architecture

### Windows — `src/styles/tokens.css`
- Native CSS Custom Properties on `:root`. **Dark mode only** (`index.html` ships `data-theme="dark"`; there is currently **no** `[data-theme='light']` block — do not reference one).
- Two tiers: raw values grouped by purpose (surfaces / glass / text / accent / borders), then spacing, radii, typography, effects, layout metrics. Components must consume tokens, never raw hex (exception in §8).
- Key layout metrics: `--titlebar-height: 62px`, `--library-width: 292px`, `--right-panel-width: 336px`, `--playerbar-height: 78px`.
- Dynamic artwork color: `--dyn-rgb` (updated at runtime by `useDominantColor`).

### Android — `MinimalGlass.kt` (`dev.aurawave.designsystem`)
- `MinimalGlassTokens` object holds the canonical palette (§1) + platform-tuned glass alphas (§2).
- `AuraWaveTheme` wraps Material3 `darkColorScheme` (`primary = Mint`, `secondary = Coral`, `background/surface = BgDeep`, `onBackground/onSurface = Pearl`).
- Keep `MinimalGlassTokens` ↔ `tokens.css` values in sync per the mapping table in §1.

### Figma ↔ code mapping
- Figma slash names ↔ CSS hyphen names: `color/bg/app` ↔ `var(--color-bg-app)`, `spacing/md` ↔ `var(--space-md)`, `radius/lg` ↔ `var(--radius-lg)`.
- Every Figma variable sets `setVariableCodeSyntax('WEB', 'var(--...)')` so Dev Mode emits exact CSS references.
- For Android frames, annotate the Kotlin equivalent (`MinimalGlassTokens.*`) in the variable description.
- No token build step: CSS variables are consumed directly by Vite/Chromium; Kotlin constants are compiled directly.

## 4. Component Library

### Windows — `src/components/`
**Atomic primitives (`ui/`):**
- `Button.tsx` — pill/icon buttons (`variant: 'primary' | 'secondary' | 'ghost' | 'activeAccent'`, `size: 'sm' | 'md' | 'lg' | 'iconSm' | 'iconMd' | 'iconLg'`).
- `Badge.tsx` — status/audio-quality pills (`variant: 'emerald' | 'violet' | 'neutral'`).
- `NavItem.tsx` — sidebar item with active indicator + counter pill.
- `SearchInput.tsx` — pill search with `Ctrl+K`, spinner, clear button.
- `CoverTile.tsx` — gradient collection artwork tile.

**Domain composites (`player/`):**
- `TitleBar.tsx` — frameless custom titlebar (`-webkit-app-region: drag`), engine status badge, native window controls via IPC.
- `Sidebar.tsx` — navigation rail, library counters, cache card.
- `TrackCard.tsx` — 1:1 album card, duration pill, floating Play FAB.
- `TrackRow.tsx` — playlist/search row with 3-bar equalizer (`aw-eq`), cache badge, heart, monospace duration.
- `LyricsPanel.tsx` — right glass drawer: synced karaoke lyrics (LRCLIB) ↔ Play Queue.
- `ImmersiveLyrics.tsx` — full-screen karaoke mode.
- `LaunchIntro.tsx` — app launch choreography (Antigravity-owned).
- `PlayerBar.tsx` — bottom glass player bar (`--playerbar-height: 78px`): transport, full-track scrubber, quality badge, lyrics toggle, volume.

Pattern: typed `React.FC<Props>` + co-located CSS Module. Reuse `ui/` primitives before creating new interactive elements.

### Android — `android-app/`
- `designsystem/MinimalGlass.kt`: `AuraWaveTheme`, `MinimalGlassTokens`, `Modifier.liquidClickable` (GPU spring press), `GlassSurface`, `LiquidDockSurface`, `LiveEqualizerBars`.
- `ui/AuraWaveScreen.kt`: all screens (Home/chart, search, library, player, settings) composed from the design system.
- `app/`: `MainActivity`, `DeviceController`, `PlaybackService` (Media3 `MediaSessionService`), `AppUpdater` (GitHub Releases OTA).

## 5. Frameworks & Runtime

| Layer | Technology | Role |
|---|---|---|
| Desktop shell | Electron `^34.2.0` | Frameless Win11 window (`electron/main.cjs`), hardened session, single embedded backend |
| UI | React `^19` + TypeScript `^5.7` | 3-pane desktop layout, HTML5 `<audio>` controller |
| Styling | CSS Modules + `tokens.css` / `global.css` | Scoped styles + global tokens/utilities |
| Icons | `lucide-react ^0.475` | 24px grid, 2px rounded stroke |
| Bundler | Vite `^6` (`base: './'`) | Dev server + `file://`-safe packaged assets |
| **Audio engine** | **Rust (axum) on `127.0.0.1:47831`** | Innertube resolve + yt-dlp cache + LRCLIB lyrics + encrypted vault; constant-time `X-AuraWave-Token` (`?awt=` for `<audio>`/`<img>`) |
| Android | Kotlin + Jetpack Compose + Material3 + Media3 | On-device Innertube client, ExoPlayer background playback, AndroidKeyStore vault |

> The old Express + `youtubei.js` Node engine (`server/index.ts`, `electron/audio-server.cjs`) is **gone** — replaced by `rust-backend/`. Ignore any legacy references.

## 6. Layout & Responsive Behavior (Windows)

- 3-pane grid: `var(--library-width) minmax(0,1fr) var(--right-panel-width)` (292px | canvas | 336px), `8px` gaps/padding, fixed `62px` titlebar top and `78px` player bar bottom.
- Right panel toggled off → 2-pane.
- `@media (max-width: 1180px)` → sidebar collapses to an `84px` icon rail.
- Electron frameless: anything interactive inside `.aw-titlebar` must carry `-webkit-app-region: no-drag`.

## 7. Typography, Icons & Motion

**Typography**
- UI: `Inter` (400/500/600/700, loaded in `index.html` from Google Fonts) → `'Segoe UI Variable'` fallback.
- Numeric/timestamps/keycaps: `--font-mono` (`'Cascadia Code', 'JetBrains Mono', Consolas`) — prevents jitter during playback.
- Scale: `--text-xs: 11px` … `--text-hero: 76px`. The display sizes (`--text-xl/2xl/hero`) are reserved for hero/immersive moments.

**Icons**
- Lucide only. Sizes: 11–13px inline badges, 15–17px transport/window controls, 18–20px nav + primary CTA.
- Active transport/heart icons use `fill="currentColor"`; utility icons stay stroke-only.
- Figma MCP: import exact Lucide SVG via `figma.createNodeFromSvg(svgString)` with explicit hex — never redraw icons from shapes, never `currentColor`.

**Motion**
- Windows: `--ease-out: cubic-bezier(0.22, 1, 0.36, 1)`; view enter `aw-fade-up 0.35s`; skeleton shimmer `1.4s`; EQ bounce `0.9s`. Honor `prefers-reduced-motion`.
- Android: `liquidClickable` spring press (scale `0.965`, damping `0.65`, stiffness `520`) via `graphicsLayer` only; honor `ValueAnimator.areAnimatorsEnabled()`.
- Keep animations GPU-friendly (transform/opacity), no layout-pass animation in lists.

## 8. Color Usage Rules

1. **Theme colors must come from tokens** — never hardcode hex when a `--color-*` / `--space-*` / `--radius-*` token exists (applies to CSS Modules, inline styles, and Compose).
2. **Content identity colors are data, not theme:** the per-collection gradients in `App.tsx` (`COLLECTIONS`, `BROWSE_CATEGORIES`) are playlist identity artwork colors (Spotify-style). They live once in those constants and are consumed via `hexToRgbTuple`. Do not scatter new raw hex elsewhere; do not convert content identities into theme tokens.
3. Glass surfaces follow §2; primary CTAs use `--color-accent-primary` + `--color-text-on-accent` (WCAG AA).
4. Liked/heart state uses `--color-like` / `T.Coral` on both platforms.

## 9. Product UI Invariants (from AGENTS.md — do not regress)

- **No manual lyric offset buttons** (`-0.5s / 0.0s / +0.5s` stay permanently removed).
- Karaoke **"Thu nhỏ"** button stays frosted/faded (`opacity: 0.34`, `blur(26–28px)`, brightens on hover/press).
- **1-character instant search** with original-only filtering (no AI covers / long medleys).
- Full-track playback only — never 30-second preview URLs; preserve offline `0ms` cache and "Đài Phát Hợp Gu" auto-radio.

## 10. Next-Phase Backlog (Liquid Glass Minimal roadmap — NOT yet implemented)

1. **Android accent migration:** move brand-accent usages of `T.Coral` → `T.Mint` (see §1); keep Coral for heart/destructive.
2. **Real audio visualizer** replacing the decorative 3-bar EQ (Web Audio `AnalyserNode` on Windows; Android `Visualizer`/audio processor).
3. **True Windows 11 Mica/Acrylic** via Electron `backgroundMaterial` behind the CSS glass.
4. **Specular rim pass on Windows** using the new `--color-glass-specular` / `--color-bg-dock` tokens (PlayerBar, LyricsPanel, LaunchIntro dock).
5. Display typography + motion system (spring tokens, view transitions), subtle grain overlay — only after the foundation above lands.
6. Sync `AGENTS.md` §2 / `.agents/rules/minimal-glass-design.md` / `CLAUDE.md` to this v3.0 contract (Antigravity-owned).

## 11. Project Structure (actual)

```text
AuraWave/
├── CLAUDE.md / AGENTS.md / AGENT_TASK_BOARD.md   # Multi-agent rules (see drift note above)
├── DESIGN_SYSTEM_RULES.md                       # This document
├── .agents/                                     # Workspace rules & skills (Antigravity-owned)
├── index.html                                   # CSP, Inter font, data-theme="dark"
├── package.json / vite.config.ts / tsconfig.json
├── electron/                                    # main.cjs, preload.cjs, icon.ico, bundled binaries
├── rust-backend/                                # Rust axum audio engine + encrypted vault (port 47831)
├── scripts/                                     # build-protected-asar, install-windows-app, build-android-apk
├── src/
│   ├── main.tsx / App.tsx / App.module.css
│   ├── styles/                                  # tokens.css (v3.0) + global.css
│   ├── types/music.ts
│   ├── lib/api.ts                               # API client, session token, stream/prewarm helpers
│   ├── hooks/useDominantColor.ts
│   └── components/
│       ├── ui/                                  # Button, Badge, NavItem, SearchInput, CoverTile
│       └── player/                              # TitleBar, Sidebar, TrackCard, TrackRow,
│                                                # LyricsPanel, ImmersiveLyrics, LaunchIntro, PlayerBar
└── android-app/
    ├── app/                                     # MainActivity, DeviceController, PlaybackService, AppUpdater
    ├── core/                                    # Innertube client, lyrics, vault, classifiers (+ unit tests)
    ├── designsystem/                            # MinimalGlass.kt (canonical Android tokens)
    └── ui/                                      # AuraWaveScreen.kt (Compose screens)
```
