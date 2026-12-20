# AuraWave Design System & Figma MCP Integration Rules

> **Target Figma File:** `https://www.figma.com/design/bQ449Gs3dHflIZRZ9qkeQP` (`AuraWave — Windows Music Player UI & Design System`)  
> **Aesthetic Direction:** Dark Modern & Windows 11 Mica / Acrylic Glassmorphism (Obsidian surfaces + Emerald Neon `#10B981` + Electric Violet `#8B5CF6` ambient glow).

This document provides comprehensive rules for AI agents and developers translating designs between Figma (via the Figma Model Context Protocol) and the **AuraWave** Windows Desktop Music Player codebase.

---

## 1. Token Definitions

### Where Tokens Are Defined
All design tokens live in **`src/styles/tokens.css`** as native CSS Custom Properties on `:root` (default **Dark Mode**) with a `[data-theme='light']` override block.

### Token Format & Two-Tier Architecture
Tokens follow a strict **2-tier hierarchy** that mirrors Figma's local Variable Collections 1:1:

1. **Tier 1 — Primitives (`--primitive-*` ↔ Figma Collection `Primitives`)**
   Raw hex color values. Never reference `--primitive-*` directly inside feature or UI components.
2. **Tier 2 — Semantic Tokens (`--color-*`, `--space-*`, `--radius-*` ↔ Figma Collections `Color` & `Spacing`)**
   Purpose-driven aliases referencing primitives, plus glassmorphic alpha layers, typography scales, and layout metrics.

```css
/* src/styles/tokens.css */
:root {
  /* Tier 1: Primitives */
  --primitive-obsidian-950: #07090E;
  --primitive-obsidian-900: #0D111A;
  --primitive-obsidian-850: #131926;
  --primitive-obsidian-800: #1A2234;
  --primitive-obsidian-700: #243049;
  --primitive-emerald-500: #10B981;
  --primitive-emerald-400: #34D399;
  --primitive-violet-500: #8B5CF6;

  /* Tier 2: Semantic Colors (Dark Mode Default) */
  --color-bg-app: var(--primitive-obsidian-950);
  --color-bg-sidebar: var(--primitive-obsidian-900);
  --color-bg-canvas: var(--primitive-obsidian-850);
  --color-bg-surface: var(--primitive-obsidian-800);
  --color-bg-surface-hover: var(--primitive-obsidian-700);
  --color-bg-glass: rgba(19, 25, 38, 0.74);
  --color-bg-glass-player: rgba(13, 17, 26, 0.86);

  --color-text-primary: var(--primitive-slate-50);      /* #F8FAFC */
  --color-text-secondary: var(--primitive-slate-400);   /* #94A3B8 */
  --color-text-muted: var(--primitive-slate-500);       /* #64748B */
  --color-text-on-accent: var(--primitive-emerald-950); /* #052E16 */

  --color-accent-primary: var(--primitive-emerald-500); /* #10B981 */
  --color-accent-hover: var(--primitive-emerald-400);   /* #34D399 */

  /* Spacing & Corner Radii */
  --space-xs: 4px;   --space-sm: 8px;   --space-md: 12px;
  --space-lg: 16px;  --space-xl: 24px;  --space-2xl: 32px;
  --radius-sm: 6px;  --radius-md: 10px; --radius-lg: 14px;
  --radius-xl: 20px; --radius-full: 9999px;
}
```

### Figma ↔ CSS Token Mapping Rules
- **Naming translation:** Figma slash-separated variable names map directly to hyphenated CSS variables:
  - `color/bg/app` ↔ `var(--color-bg-app)`
  - `color/bg/surface` ↔ `var(--color-bg-surface)`
  - `color/accent/primary` ↔ `var(--color-accent-primary)`
  - `spacing/md` ↔ `var(--space-md)`
  - `radius/lg` ↔ `var(--radius-lg)`
- **Figma WEB Code Syntax:** Every Figma variable must set `setVariableCodeSyntax('WEB', 'var(--...)')` so Figma Dev Mode and `get_design_context` output exact CSS variable references instead of raw hex codes.
- **No external token build step:** Native CSS Custom Properties are consumed directly by Vite and Chromium/Electron without Style Dictionary compilation overhead.

---

## 2. Component Library

### Where Components Are Defined
Components are split into two layers under `src/components/`:

1. **Atomic Design System Primitives (`src/components/ui/`)**
   - `src/components/ui/Button.tsx` (+ `Button.module.css`) — Pill buttons & icon buttons (`variant`: `'primary' | 'secondary' | 'ghost' | 'activeAccent'`; `size`: `'sm' | 'md' | 'lg' | 'iconSm' | 'iconMd' | 'iconLg'`).
   - `src/components/ui/Badge.tsx` (+ `Badge.module.css`) — Status & audio quality pills (`variant`: `'emerald' | 'violet' | 'neutral'`).
   - `src/components/ui/NavItem.tsx` (+ `NavItem.module.css`) — Sidebar navigation item with active left neon bar indicator and optional counter pill.
   - `src/components/ui/SearchInput.tsx` (+ `SearchInput.module.css`) — Pill search bar with `Ctrl+K` global shortcut, loading spinner, and clear button.

2. **Domain Music Player Composites (`src/components/player/`)**
   - `src/components/player/TitleBar.tsx` — Frameless Windows 11 custom titlebar (`-webkit-app-region: drag`) with engine status badge and native Minimize/Maximize/Close IPC controls.
   - `src/components/player/Sidebar.tsx` (+ `Sidebar.module.css`) — Left navigation rail, library counters, quick radio vibe triggers, and Smart Local Cache card.
   - `src/components/player/TrackCard.tsx` (+ `TrackCard.module.css`) — 1:1 album card with duration pill overlay and floating emerald Play FAB.
   - `src/components/player/TrackRow.tsx` (+ `TrackRow.module.css`) — 6-column playlist/search row with animated 3-bar equalizer (`aw-eq`), artwork thumbnail, metadata, cache badge, heart button, and monospace duration.
   - `src/components/player/LyricsPanel.tsx` (+ `LyricsPanel.module.css`) — Glassmorphic right drawer switching between real-time synced Karaoke lyrics (LRCLIB) and Play Queue.
   - `src/components/player/PlayerBar.tsx` (+ `PlayerBar.module.css`) — Floating/docked bottom glass player bar (`88px` height, `20px` radius) with transport controls, full-track range scrubber, `OPUS 160k • FULL` badge, lyrics toggle, and volume slider.

### Component Architecture Pattern
Every component uses **typed React functional components** (`React.FC<Props>`) paired with a co-located **CSS Module**:

```tsx
// src/components/ui/Button.tsx
import React from 'react';
import styles from './Button.module.css';

export interface ButtonProps extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: 'primary' | 'secondary' | 'ghost' | 'activeAccent';
  size?: 'sm' | 'md' | 'lg' | 'iconSm' | 'iconMd' | 'iconLg';
  children: React.ReactNode;
}

export const Button: React.FC<ButtonProps> = ({
  variant = 'primary',
  size = 'md',
  className = '',
  children,
  ...rest
}) => (
  <button
    className={`${styles.btn} ${styles[variant]} ${styles[size]} ${className}`.trim()}
    {...rest}
  >
    {children}
  </button>
);
```

---

## 3. Frameworks & Libraries

| Layer | Technology | Version & Role |
|---|---|---|
| Desktop Runtime | **Electron** | `^34.2.0` — Frameless Windows 11 desktop shell (`electron/main.cjs`, `electron/preload.cjs`) |
| UI Framework | **React + TypeScript** | `react ^19.0.0`, `typescript ^5.7.3` |
| Styling | **CSS Modules + CSS Variables** | Scoped `*.module.css` + `src/styles/tokens.css` & `src/styles/global.css` |
| Icons | **Lucide React** | `lucide-react ^0.475.0` (24px grid, 2px rounded stroke) |
| Frontend Bundler | **Vite** | `vite ^6.1.0` with `@vitejs/plugin-react` (`base: './'` for Electron `file://` loads) |
| Embedded Audio Engine | **Express + youtubei.js + yt-dlp** | `server/index.ts` bundled via `esbuild` to `electron/audio-server.cjs` on `127.0.0.1:47831` |

---

## 4. Asset Management

- **Album Artwork:** High-resolution square (`512x512`) thumbnails fetched dynamically from YouTube Music (`w512-h512`) with `loading="lazy"` and `object-fit: cover` inside `aspect-ratio: 1 / 1` containers (`--color-bg-sidebar` fallback background prevents layout shift).
- **Audio Stream & Local Offline Cache:** Full-length audio streams (`audio/mp4` or `audio/webm`) are proxied with HTTP `206 Partial Content` Range support via `/api/stream/:videoId` and cached automatically to `cache/audio/<videoId>.m4a` with metadata indexed in `cache/index.json` (excluded from UI bundle).
- **Electron Asset Paths:** Vite is configured with `base: './'` in `vite.config.ts` so all compiled CSS/JS assets resolve cleanly under both `http://127.0.0.1:5173` (dev) and `file://.../dist/index.html` (packaged Windows app).

---

## 5. Icon System

- **Library:** `lucide-react` (`import { Play, Pause, Heart, Mic2, Search } from 'lucide-react'`).
- **Sizing Convention:**
  - `11px–13px`: Inline badge icons (`<Sparkles size={11} />`, `<Mic2 size={13} />`)
  - `15px–17px`: Transport secondary icons, window controls, table hover actions
  - `18px–20px`: Primary sidebar navigation icons and main Play/Pause CTA
- **Active Fill Rule:** Transport `Play`, `Pause`, `SkipBack`, `SkipForward`, and liked `Heart` icons set `fill="currentColor"` when active; utility icons remain stroke-only (`2px` stroke width).
- **Figma MCP Rule:** When pushing icons to Figma with `use_figma`, **never** draw icons out of rotated rectangles/lines. Always import exact Lucide `<svg width="24" height="24" viewBox="0 0 24 24" ...>` vectors via `figma.createNodeFromSvg(svgString)` with explicit hex colors instead of `currentColor`.

---

## 6. Styling Approach

- **Methodology:** **CSS Modules** (`ComponentName.module.css`) for component encapsulation + **Global Design Tokens** (`src/styles/tokens.css`) + **App Shell Layout Utilities** (`src/styles/global.css`).
- **Typography:**
  - Primary UI Font: `Inter` (`400 Regular`, `500 Medium`, `600 Semi Bold`, `700 Bold`), falling back to Windows 11 `'Segoe UI Variable'`.
  - Numeric/Timestamps/Shortcuts: Monospace (`--font-mono`: `'JetBrains Mono', 'Cascadia Code', Consolas, monospace`) used strictly on track durations, timeline counters, and `Ctrl+K` keycaps to prevent horizontal jitter during playback.
- **Glassmorphism & Elevation Rules:**
  - Glass surfaces (`LyricsPanel`, `PlayerBar`, sticky `topBar`) combine translucent fills (`--color-bg-glass` / `--color-bg-glass-player`), `backdrop-filter: var(--blur-glass)` (`blur(22px) saturate(160%)`), and a `1px solid var(--color-border-subtle)` hairline border.
  - Primary interactive CTAs (`Button.primary`, `PlayerBar.playMainBtn`, `TrackCard.playFab`) use `--color-accent-primary` (`#10B981`) paired with `--color-text-on-accent` (`#052E16`) for WCAG AA contrast and `--shadow-glow-emerald`.
- **Responsive Desktop Grid (`src/styles/global.css`):**
  - Default 3-pane desktop layout (`> 1120px`): `grid-template-columns: 248px 1fr 332px` (`Sidebar` | `MainCanvas` | `LyricsPanel`), plus fixed `40px` `TitleBar` top and `88px` `PlayerBar` bottom.
  - Compact window (`<= 1120px` or when Lyrics drawer is toggled off): collapses cleanly to 2-pane `248px 1fr`.

---

## 7. Project Structure

```text
aurawave-music/
├── CLAUDE.md                        # AI & Figma MCP Design System Rules entry point
├── DESIGN_SYSTEM_RULES.md           # Full Design System specification & Figma mapping
├── Start-AuraWave.bat               # One-click Windows launcher
├── index.html                       # Root HTML (loads Inter font & data-theme="dark")
├── package.json                     # Scripts & dependencies
├── tsconfig.json                    # TypeScript bundler configuration
├── vite.config.ts                   # Vite config + /api proxy to 127.0.0.1:47831
├── electron/
│   ├── main.cjs                     # Frameless Windows 11 BrowserWindow + embedded server boot
│   ├── preload.cjs                  # ContextBridge IPC for window controls
│   └── audio-server.cjs             # Bundled CJS audio server (generated by npm run build)
├── server/
│   ├── index.ts                     # Full-Track Audio Engine (YouTube Music + yt-dlp + LRCLIB)
│   └── bin/                         # Auto-managed yt-dlp.exe binary
└── src/
    ├── main.tsx                     # React 19 entry point
    ├── App.tsx                      # Main 3-pane desktop layout & HTML5 <audio> controller
    ├── App.module.css               # Canvas, Hero banner, Card grid & Track table layout
    ├── vite-env.d.ts                # Vite & CSS Modules TypeScript declarations
    ├── styles/
    │   ├── tokens.css               # Primitives & Semantic Design Tokens (Dark/Light)
    │   └── global.css               # Reset, Windows 11 scrollbars, Mica backdrop, EQ animation
    ├── types/
    │   └── music.ts                 # Track, LyricLine, LyricsResponse & IPC types
    └── components/
        ├── ui/                      # Reusable atomic Design System primitives
        │   ├── Badge.tsx / Badge.module.css
        │   ├── Button.tsx / Button.module.css
        │   ├── NavItem.tsx / NavItem.module.css
        │   └── SearchInput.tsx / SearchInput.module.css
        └── player/                  # Music Player domain composites
            ├── LyricsPanel.tsx / LyricsPanel.module.css
            ├── PlayerBar.tsx / PlayerBar.module.css
            ├── Sidebar.tsx / Sidebar.module.css
            ├── TitleBar.tsx
            ├── TrackCard.tsx / TrackCard.module.css
            └── TrackRow.tsx / TrackRow.module.css
```

### Rules When Implementing Figma Designs into This Codebase
1. **Always consume tokens from `src/styles/tokens.css`** — never hardcode hex colors or raw pixel radii when a `--color-*`, `--space-*`, or `--radius-*` token exists.
2. **Reuse `src/components/ui/` primitives** (`Button`, `Badge`, `NavItem`, `SearchInput`) before creating new interactive elements.
3. **Keep Electron frameless drag regions intact** — any interactive element placed inside `.aw-titlebar` must carry `.aw-titlebar__no-drag` (`-webkit-app-region: no-drag`).
4. **Preserve full-track playback & MediaSession hooks** — never replace `/api/stream/:videoId` with 30-second preview URLs.
