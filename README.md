# AuraWave — Windows Desktop Music Player (Rust Backend)

Ứng dụng nghe nhạc cá nhân trên Windows kết hợp phong cách **Spotify Desktop × Apple Music**, phát trọn bài không giới hạn 30 giây, lời bài hát Karaoke đồng bộ thời gian thực và gợi ý bài hát hợp gu bằng **Rust**.

## Tính năng nổi bật

- **Native Rust Audio Engine (`Axum` + `Tokio`):**
  - Cơ chế **Hybrid Stream** khởi phát nhạc tức thì (~180–400ms) kết hợp tải trọn bài tốc độ cao và tự động lưu cache nghe **Offline 0ms**.
  - Không bị ngắt giữa chừng, hỗ trợ tua (`HTTP 206 Partial Content`) mượt trên toàn bài.
- **Tìm kiếm tức thì từ ký tự đầu tiên (`1-Char Omnibox`):**
  - Gõ 1 chữ là gợi ý từ khóa và bài hát trực tiếp ngay trên thanh tìm kiếm (`Ctrl+K`).
- **Karaoke Lyrics thông minh (Apple Music Style):**
  - Tự động chuẩn hóa tên bài hát tiếng Việt, khớp đúng phiên bản theo thời lượng gốc, chống lấy nhầm bài phần 2 hoặc bản Remix/Chill lệch nhịp, kèm nút tinh chỉnh nhanh `-0.5s / +0.5s`.
- **Đề xuất bài hát Hợp Gu Người Dùng:**
  - Tự học từ các bài hát bạn nghe, yêu thích và tìm kiếm để tạo **Đài Phát Hợp Gu** riêng biệt trên từng máy.
- **Quyền riêng tư tuyệt đối (Zero Data Leak):**
  - Không sử dụng tài khoản, cookie hay API key cá nhân.
  - Mọi dữ liệu lịch sử nghe, bài hát đã thích, hồ sơ gu nhạc (`taste_profile.json`) và nhạc tải offline đều lưu cục bộ riêng trên máy người dùng tại `%APPDATA%\AuraWave`.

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

Lệnh trên sẽ tự động biên dịch giao diện React/Vite, biên dịch backend Rust (`aurawave-server.exe`), đóng gói ứng dụng độc lập vào `%LOCALAPPDATA%\Programs\AuraWave\AuraWave.exe` và tạo biểu tượng trên **Desktop** & **Start Menu**.
