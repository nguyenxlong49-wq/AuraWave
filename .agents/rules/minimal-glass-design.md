---
description: Enforces AuraWave v2.3 Minimal Form & Subtle Glassmorphism tokens, typography, blur budgets, and UI invariants across Windows and Android.
---

# Minimal Form × Subtle Glassmorphism Design Rule

1. **Token-Only Styling:** Never hardcode raw hex colors or arbitrary blur pixels inside component styles. Consume semantic tokens (`--color-minimal-*`, `--color-bg-*`, `--glass-*` in `src/styles/tokens.css`, or `MinimalGlassTokens` in `android-app/designsystem/`).
2. **Restrained Glass Budget:**
   - Limit real-time backdrop blur layers on screen simultaneously to **at most 4 elevated containers** (Floating MiniPlayer, Floating Tab Dock / PlayerBar, Omnibox / Taste Panel, Modal/Overlay) to maintain locked `60fps`/`120fps` scrolling.
   - Use subtle white alpha fills (`3.8%` to `7.5%` default, `14%` active) paired with `1px` specular borders (`8.5%` to `16%` white alpha). Avoid heavy neon drop-shadows or saturated rainbow category cards.
3. **Generous Negative Space & Calm Hierarchy:**
   - Prefer `Medium (500)` and `Regular (400)` weights in `Inter` over heavy `800/900` weights.
   - Use thin `1.5px–1.7px` stroke icons (`lucide-react` on Windows; vector drawables / Compose `ImageVector` on Android).
   - Keep `#6EE7B7` (Mint-Ice) strictly as a micro-accent (4px active nav dot, status text, vault shield, active equalizer bars) — primary buttons and active surfaces use frosted pearl glass rather than solid neon blocks.
4. **Karaoke & Search UX Contract:**
   - Never re-introduce `-0.5s / +0.5s` lyric offset controls.
   - Keep the Karaoke *"Thu nhỏ"* button frosted and subtle (`opacity: 0.34`, `backdrop-filter: blur(26px)`).
   - Keep 1-character omnibox search instant (`>= 1` character triggers local + remote suggestions filtered against AI covers and medleys).
