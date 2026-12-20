# CLAUDE.md — AuraWave Windows Music Player & Figma MCP Rules

See [DESIGN_SYSTEM_RULES.md](./DESIGN_SYSTEM_RULES.md) for the complete Design System architecture, CSS Custom Property tokens (`src/styles/tokens.css`), React + CSS Modules component library (`src/components/ui/` and `src/components/player/`), `lucide-react` icon rules, and 1:1 Figma MCP synchronization rules for Figma file `bQ449Gs3dHflIZRZ9qkeQP`.

## Quick Commands (Windows PowerShell)

- `npm run dev` — Launch Full-Track Audio Server (`127.0.0.1:47831`), Vite HMR (`127.0.0.1:5173`), and Frameless Electron Windows App.
- `npm run build` — Typecheck, build production UI (`dist/`), and compile the native Rust audio backend (`electron/aurawave-server.exe`).
- `npm start` (or double-click `Start-AuraWave.bat`) — Launch standalone AuraWave Windows Desktop App.

## Key Invariants

1. **Design Tokens First:** Reference `var(--color-*)`, `var(--space-*)`, and `var(--radius-*)` from `src/styles/tokens.css`; never hardcode raw hex values inside `*.module.css`.
2. **Typography:** `Inter` (`--font-sans`) for UI text; `--font-mono` for timestamps, track durations, and keyboard shortcuts.
3. **Icons:** `lucide-react` in code; `figma.createNodeFromSvg()` with explicit SVG `width`, `height`, `viewBox`, and hex strokes in Figma (`use_figma`).
4. **Audio Engine:** Stream full-length tracks through `/api/stream/:videoId` (HTTP 206 Range + local `cache/audio/` storage) and synced `.lrc` Karaoke lyrics through `/api/lyrics` (LRCLIB).
