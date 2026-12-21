# AuraWave v2.2 — Windows Desktop Music Player (Rust + Encrypted MongoDB + OWASP MASVS)

Ứng dụng nghe nhạc cá nhân trên Windows kết hợp phong cách **Spotify Desktop × Apple Music**, phát trọn bài không giới hạn 30 giây, lời bài hát Karaoke đồng bộ thời gian thực, gợi ý bài hát hợp gu bằng **Rust**, cơ sở dữ liệu **MongoDB mã hóa `AES-256-GCM` + `Windows DPAPI`** và gia cố bảo mật theo chuẩn **OWASP MASVS v2.1 & MASTG**.

## Tính năng nổi bật

- **Native Rust Audio Engine (`Axum` + `Tokio`):**
  - Cơ chế **Hybrid Stream** khởi phát nhạc tức thì (~180–400ms) kết hợp tải trọn bài tốc độ cao và tự động lưu cache nghe **Offline 0ms**.
  - Hỗ trợ tua (`HTTP 206 Partial Content`) mượt trên toàn bài, không bị đứt quãng.
- **Cơ sở dữ liệu MongoDB mã hóa dữ liệu người dùng (`EncryptedMongoVault`):**
  - Tích hợp sẵn **Embedded MongoDB (`PoloDB` BSON Engine)** hoạt động độc lập không cần cài đặt ngoài, đồng thời hỗ trợ đồng bộ trực tiếp tới **MongoDB Server / Atlas** qua biến môi trường `AURAWAVE_MONGODB_URI`.
  - Mọi bản ghi người dùng (`favorites`, `recent_tracks`, `recent_searches`, `taste_profile`, `cache_index`) đều được mã hóa xác thực **`AES-256-GCM`** (nonce CSPRNG 96-bit riêng mỗi lần ghi + AAD chống tráo bản ghi), khóa chủ 256-bit được niêm phong phần cứng bằng **Windows `DPAPI` (`CryptProtectData`)** và tự xóa khỏi RAM bằng `Zeroize`.
- **Chuẩn bảo mật OWASP MASVS v2.1 & MASTG + Bảo vệ mã nguồn:**
  - **MASVS-STORAGE & CRYPTO:** Tự động chuyển đổi và ghi đè số `0` xóa bỏ hoàn toàn file JSON rõ và `localStorage` cũ.
  - **MASVS-AUTH & NETWORK:** Xác thực phiên 256-bit ngẫu nhiên mỗi lần mở app (`X-AuraWave-Token`, so sánh hằng thời gian `ConstantTimeEq`), khóa chặt CORS nội bộ chống tấn công DNS Rebinding / CSRF / SSRF.
  - **MASVS-PLATFORM:** Chạy Electron với `sandbox: true`, `contextIsolation: true`, khóa quyền phần cứng (mic/camera/vị trí), chặn điều hướng ngoài và áp dụng `Content-Security-Policy` nghiêm ngặt không dùng `unsafe-eval`.
  - **MASVS-RESILIENCE & CODE PROTECTION:** Mã hóa chuỗi & làm rối luồng điều khiển JavaScript (`javascript-obfuscator`), đóng gói phong ấn `resources/app.asar`, kiểm tra chữ ký `SHA-256` của binary Rust trước khi khởi chạy, biên dịch Rust với `strip = "symbols"`, `panic = "abort"` và phát hiện trình gỡ lỗi (`IsDebuggerPresent`).

## Cách sử dụng

### Cách 1: Bản Portable giải nén chạy ngay (Dành cho bạn bè)
1. Tải file `AuraWave-Portable-Win64.zip` (tại mục Releases hoặc thư mục `release/`).
2. Giải nén ra bất kỳ đâu trên Windows và mở **`AuraWave.exe`**.

### Cách 2: Tự build & cài đặt từ mã nguồn
Yêu cầu: **Node.js 20+** và **Rust (`cargo` + `x86_64-pc-windows-gnu` hoặc MSVC)**.

```powershell
npm install
npm run install:app
```
