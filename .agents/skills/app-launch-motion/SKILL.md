---
name: app-launch-motion
description: >-
  Use this skill when creating, tuning, or integrating the AuraWave Minimal and
  Subtle Glassmorphism App Launch Intro animation across Windows Desktop
  (LaunchIntro.tsx) and Android (Compose LaunchIntroOverlay).
---

# AuraWave App Launch Motion Skill (Minimal × Whisper Glass)

Defines the startup choreography when the user opens **AuraWave** on Windows (`AuraWave.exe`) or Android (`.apk`).

## 1. Motion Principles

1. **Zero Artificial Boot Delay:** Never stall data fetching or audio initialization for an animation. The encrypted Vault (`fetchVaultState`) and Home shelves load concurrently behind the frosted glass veil.
2. **GPU-Composited Only (`60fps` / `120fps`):** Animate `opacity`, `transform` (`scale`, `translate3d`), and smooth veil exit transitions with `cubic-bezier(0.22, 1, 0.36, 1)`.
3. **Instant Click-Through & Accessibility:**
   - Respect `prefers-reduced-motion: reduce` (shorten to a `240ms` calm opacity dissolve with zero scaling/ripples).
   - Set `pointer-events: none` immediately when entering the exit phase (`~1.1s`), allow clicking anywhere to skip early, and completely unmount from the DOM once `onTransitionEnd` / exit timer completes.

## 2. Three-Beat Visual Choreography (`~1.55s` total)

- **Beat 1 — Obsidian Glass Awakening (`0ms – 320ms`):**
  Matte `#0A0B0E` backdrop + `backdrop-filter: blur(32px)` frosted veil + soft ambient mint-ice (`rgba(110, 231, 183, 0.09)`) radial breath behind a `76×76` circular frosted glass emblem (`1px` specular border + 2 delicate expanding glass ripple rings).
- **Beat 2 — Harmonic Acoustic Pulse & Wordmark (`180ms – 1080ms`):**
  5 thin (`2px`) pearl & mint-ice harmonic bars inside the glass emblem oscillate gently while `AURAWAVE` (`Inter Medium`, `0.28em` letter-spacing, `#F5F7FA`) and a whisper-glass capsule (`AES-256 Vault · Rust Audio Engine`) glide up `8px`.
- **Beat 3 — Frosted Iris Dissolve (`1080ms – 1600ms`):**
  Triggered as soon as initial boot settles (min `1100ms`, max `1750ms` cap). The veil scales to `1.035` and fades to `opacity: 0`, revealing the live app workspace cleanly with `data-aw-launched="true"` on `document.documentElement`.
