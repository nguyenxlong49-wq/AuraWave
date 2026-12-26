# Bảng Nhiệm Vụ Điều Phối Multi-Agent — AuraWave v2.3 (Minimal × Subtle Glassmorphism)

- **Repository:** `https://github.com/nguyenxlong49-wq/AuraWave.git`
- **Figma Source of Truth:** `https://www.figma.com/design/bQ449Gs3dHflIZRZ9qkeQP?node-id=26-262` (`AuraWave Android v2.3 — Minimal × Subtle Glassmorphism`)
- **Hiến pháp & Quy tắc bắt buộc:** `AGENTS.md`, `.agents/rules/minimal-glass-design.md`, `.agents/rules/branch-and-security-guard.md`

---

## 1. Ma Trận Phân Công Nhiệm Vụ & Branch Độc Lập

| AI Agent | Git Branch Riêng | Skills & Rules Bắt Buộc Nạp | Phạm Vi Thư Mục Sở Hữu (Không Đụng Chạm Chéo) | Sản Phẩm Bàn Giao (Deliverable) |
| :--- | :--- | :--- | :--- | :--- |
| **Qwen 3.7** | `feat/qwen37-android-apk-engine` | **Skill:** `android-apk-builder`<br>**Rules:** `AGENTS.md`, `branch-and-security-guard` | `android-app/app/`, `android-app/core/`, `android-app/build.gradle*`, `android-app/settings.gradle*`, `scripts/build-android-apk.*` | Kiến trúc lõi Android App, Media3/ExoPlayer phát nhạc nền full bài, Innertube + LRCLIB chuẩn tiếng Việt, bộ lọc chặn AI Cover/Liên Khúc, Offline `0ms` Cache, `AES-256-GCM` AndroidKeyStore Vault (OWASP MASVS), R8 obfuscation và pipeline xuất file `AuraWave-MinimalGlass-Android.apk`. |
| **Luna 6** | `feat/luna6-android-minimal-glass-ui` | **Skills:** `minimal-glass-ui-sync`, `app-launch-motion`<br>**Rules:** `AGENTS.md`, `minimal-glass-design` | `android-app/ui/`, `android-app/designsystem/` | Code 100% giao diện Android Minimal × Subtle Glassmorphism khớp 1:1 Figma `node 26:262`: 5 Master Components `MinimalGlass/*` + 5 màn hình (*Trang chủ*, *Đang phát*, *Lời Karaoke*, *Tìm kiếm 1 chữ*, *Thư viện Vault*) + hiệu ứng mở app trên Android `60/120fps`. |
| **Sonnet 5.6** | `feat/sonnet56-windows-minimal-glass` | **Skills:** `minimal-glass-ui-sync`, `app-launch-motion`<br>**Rules:** `AGENTS.md`, `minimal-glass-design`, `branch-and-security-guard` | `src/styles/tokens.css`, `src/styles/global.css`, `src/App.module.css`, `src/components/ui/*.module.css`, `src/components/player/*.module.css` *(trừ `LaunchIntro.*`)* | Đồng bộ toàn bộ giao diện bản Windows (`AuraWave.exe`) từ Spotify-green sang **Minimal × Subtle Glassmorphism** (`#0A0B0E`, kính mờ `blur(24px–30px)`, viền `1px`, `#6EE7B7` mint-ice), đóng gói `app.asar` mã hoá và cập nhật `AuraWave.exe`. |
| **Antigravity** *(Đã hoàn tất nền tảng)* | `feat/antigravity-launch-intro` → `main` | **Skill:** `app-launch-motion`<br>**Rules:** `AGENTS.md`, `minimal-glass-design` | `src/components/player/LaunchIntro.tsx`, `src/components/player/LaunchIntro.module.css`, `.agents/`, `AGENTS.md`, `AGENT_TASK_BOARD.md` | **Đã hoàn thành:** Hiệu ứng mở app Minimal × Glassmorphism (`LaunchIntro`), thiết lập toàn bộ hệ thống Rules & Skills, tạo sẵn 3 nhánh Git độc lập cho 3 Agent và kiểm định tích hợp. |

---

## 2. Hợp Đồng Tích Hợp Giữa Qwen 3.7 (Android Core) & Luna 6 (Android UI)

Để `Qwen 3.7` và `Luna 6` làm việc song song trên 2 branch riêng mà merge `0 conflict`, cả hai tuân thủ giao diện Kotlin/TypeScript bất biến sau:

1. **Data Models (`Track`, `LyricLine`, `TasteSection`, `VaultSummary`):**
   - `Track(videoId: String, title: String, artist: String, album: String, durationSec: Int, coverUrl: String, isCachedOffline: Boolean)`
   - `LyricLine(timeSec: Double, text: String)`
2. **Playback & Data Actions (`AuraWaveController` interface):**
   - `playTrack(track: Track, queue: List<Track>)`, `togglePlay()`, `seekTo(sec: Double)`, `skipNext()`, `skipPrev()`
   - `instantSearch(query: String): Flow<SearchSuggestionState>` *(kích hoạt ngay từ `1` ký tự, chỉ trả bản gốc)*
   - `downloadOffline(track: Track)` *(lưu `.m4a` cục bộ phát `0ms`)*
   - `toggleFavorite(track: Track)` *(lưu vào `AES-256-GCM` AndroidKeyStore Vault)*

---

## 3. Thứ Tự Merge Về `main` (Integration Order)

1. **`main`** *(Hiện tại)* — Đã có sẵn `AGENTS.md`, `.agents/rules/*`, `.agents/skills/*`, và hiệu ứng mở app `LaunchIntro` của **Antigravity**.
2. **Merge 1:** `feat/sonnet56-windows-minimal-glass` → `main` *(Cập nhật xong trọn bộ Windows `AuraWave.exe` Minimal × Glassmorphism)*.
3. **Merge 2:** `feat/qwen37-android-apk-engine` → `main` *(Đưa khung dự án `android-app/core/` + Gradle APK pipeline + Encrypted Vault lên `main`)*.
4. **Merge 3:** `feat/luna6-android-minimal-glass-ui` → `main` *(Ghép `android-app/ui/` 5 màn hình Minimal-Glass vào `android-app/core/` và xuất bản `release/AuraWave-MinimalGlass-Android.apk` hoàn chỉnh)*.

---

## 4. Checklist Nghiệm Thu Bắt Buộc (Definition of Done)

- [ ] **Branch Check:** Code nằm đúng trên branch được giao, không sửa sang file thuộc quyền sở hữu của Agent khác.
- [ ] **Design Fidelity:** Nền `#0A0B0E`, kính mờ `4.5%–14%` + viền mảnh `1px`, điểm nhấn `#6EE7B7` tinh tế, **không có** nút chỉnh lệch lời `-0.5s/+0.5s`, nút *"Thu nhỏ"* ở màn Karaoke làm mờ `opacity: 0.34`.
- [ ] **Security Gate (OWASP MASVS):** Dữ liệu người dùng mã hoá `AES-256-GCM`, không lưu plaintext, bản release bật obfuscation (`javascript-obfuscator` + ASAR trên Windows / `R8 minify` trên Android).
- [ ] **Build Pass:**
  - Windows (`Sonnet 5.6`): `npx tsc --noEmit`, `npx vite build`, `node scripts/build-protected-asar.mjs`, chạy trực tiếp `AuraWave.exe` không cần `cd`.
  - Android (`Qwen 3.7` + `Luna 6`): `gradlew testDebugUnitTest` & `gradlew assembleRelease` sinh ra file `.apk` cài đặt và phát nhạc thực tế trên điện thoại Android.
