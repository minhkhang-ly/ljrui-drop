# PLAN.md — LjruiDrop v1.8.0: Smart Rules, Sync Modes & LAN Diagnostics + Smart Clipboard Actions, Block-Level Delta Sync, Priority Queue & History Quick Actions

## 1. Mục tiêu (v1.8.0)
Nâng cấp **LjruiDrop** từ `1.7.0` lên **`1.8.0`** bằng cách giữ nguyên toàn bộ **5 hướng nâng cấp nền tảng** (bộ lọc quy tắc thông minh cho Hot Drop & truyền tệp, chế độ đồng bộ 1 chiều/2 chiều + tạm dừng theo ngưỡng mạng/ổ đĩa, Web Drop mobile xem trước & nhắc hết hạn, chẩn đoán LAN/xuất báo cáo ẩn danh, hồ sơ cấu hình nhanh & kiểm tra bản mới định kỳ) và bổ sung **4 tính năng điểm nhấn tạo trải nghiệm vượt trội** cho người dùng hằng ngày:
1. **Smart Clipboard Actions & ngữ cảnh tự nhận diện:** Khi nhận văn bản/link/code/OTP từ peer hoặc mobile, hiển thị thao tác ngữ cảnh 1 chạm (mở link trực tiếp, sao chép mã OTP/lệnh, đóng gói đoạn code thành tệp để gửi ngược).
2. **Delta / Block-Level Sync cho tệp dung lượng lớn:** Khi đồng bộ thư mục với tệp lớn (`>= 32 MB`) đã tồn tại ở cả hai phía, chỉ truyền các khối (block `4 MB`) có mã băm `BLAKE3` thay đổi và ghép trực tiếp vào tệp đích qua kênh E2EE, giúp tiết kiệm thời gian và băng thông LAN.
3. **Hàng đợi thông minh có ưu tiên & tự thích nghi ngắt quãng (`Priority Queue & Resilient Retry`):** Ưu tiên gửi tệp nhỏ/tài liệu trước để người nhận mở xem sớm, tự xếp hàng tệp dung lượng lớn sau, và giữ luồng ổn định khi peer đổi IP/nháy kết nối ngắn trong LAN.
4. **Thao tác nhanh & xem trước ngay trong Lịch sử (`History Quick Actions`):** Xem trước ảnh/ghi chú trực tiếp trên dòng lịch sử, hỗ trợ **Gửi lại sang máy khác**, **Copy đường dẫn**, **Mở thư mục chứa tệp** và **Kéo file ra ngoài** (`tauri-plugin-drag`).

---

## 2. Chi tiết kỹ thuật & Danh sách file cần sửa

### Phần A — 5 hướng nâng cấp nền tảng

#### A1. Bộ lọc quy tắc thông minh cho Hot Drop & Truyền tệp (`Smart Rules`)
- **`src-tauri/src/state.rs` & `src/types.ts`:**
  - Định nghĩa `SmartRuleConfig`: `id`, `name`, `enabled`, `extension_filter` (ví dụ `.mp4,.mkv` hoặc `*.tmp`), `min_size_mb`, `max_size_mb`, `action` (`"skip"` | `"route_dir"` | `"auto_copy_text"`), `target_dir`.
  - Thêm `#[serde(default)] pub smart_rules: Vec<SmartRuleConfig>` vào `AppSettings`.
- **`src-tauri/src/commands.rs`, `src-tauri/src/lib.rs` & `src/components/SettingsView.tsx`:**
  - Áp dụng bộ lọc quy tắc trước khi đẩy tệp từ `HotDropTracker` hoặc khi lưu tệp nhận về; giao diện cấu hình quy tắc thông minh trong `SettingsView.tsx`.

#### A2. Đồng bộ thư mục 1 chiều (`Push`/`Pull` Mirror) & 2 chiều + Tạm dừng theo ngưỡng ổ đĩa/mạng
- **`src-tauri/src/state.rs`, `src-tauri/src/sync_worker.rs` & `src/components/SettingsView.tsx`:**
  - Mở rộng `SyncPairConfig` với `#[serde(default = "default_sync_mode")] pub sync_mode: String` (`"bidirectional"` | `"push_only"` | `"pull_only"`) và `#[serde(default = "default_min_free_gb")] pub min_free_disk_gb: u64` (mặc định `2`).
  - Trong `SyncRuntime::run_scan`: nếu `sync_mode == "pull_only"` thì chỉ nhận không đẩy; nếu `sync_mode == "push_only"` thì không ghi đè/xóa từ chiều ngược lại; kiểm tra dung lượng đĩa trống thư mục đích trước khi ghi/đồng bộ lớn.

#### A3. Web Drop Mobile nâng cao: Xem trước ảnh, trạng thái hàng đợi & nhắc phiên sắp hết hạn
- **`src-tauri/src/web_drop.rs`:**
  - Trong `render_mobile_page`: hiển thị thumbnail xem trước cho tệp ảnh chia sẻ từ PC (`image/png`, `image/jpeg`, `image/webp`, `image/gif`), hiển thị bộ đếm ngược thời gian còn lại của phiên QR (cảnh báo vàng khi còn `< 60s` kèm nút nhắc tạo QR mới trên PC) và hiển thị rõ số luồng đang tải lên/tải xuống.

#### A4. Chẩn đoán LAN trực quan & Xuất báo cáo chẩn đoán ẩn danh (`Diagnostic Bundle`)
- **`src-tauri/src/commands.rs` & `src/components/SettingsView.tsx`:**
  - Bổ sung lệnh `export_diagnostic_bundle` xuất tệp JSON/text chẩn đoán (phiên bản, cấu hình mạng/cổng, thống kê Khiên bảo mật, thông tin link LAN, nhật ký sync gần nhất — **không** ghi Room Passphrase gốc, khóa riêng, nội dung Clipboard hay đường dẫn file nhạy cảm).

#### A5. Hồ sơ cấu hình nhanh (`Profiles`) & Kiểm tra cập nhật định kỳ nhẹ nhàng
- **`src-tauri/src/state.rs`, `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs` & `src/components/SettingsView.tsx`:**
  - Thêm `ConfigProfile` (`id`, `name`, `room_passphrase`, `download_dir`, `hot_drop_dir`, `strict_tofu`, `focus_mode`) và lệnh `apply_config_profile` để chuyển cấu hình làm việc 1 chạm.
  - Thêm kiểm tra cập nhật nền định kỳ mỗi 6 giờ (chỉ cập nhật state/badge không bật modal làm phiền).

---

### Phần B — 4 tính năng điểm nhấn tăng trải nghiệm thích thú

#### B1. Smart Clipboard Actions (Nhận diện Link / Mã OTP / Code & Gửi ngược 1 chạm)
- **`src/types.ts`, `src/components/PeerChatDrawer.tsx` & `src/App.tsx`:**
  - Phân tích ngữ cảnh văn bản nhận được từ Clipboard/Chat/QuickText:
    - **URL (`https?://...`):** Hiện nút **Mở trình duyệt** 1 chạm.
    - **Mã OTP / Token / Lệnh ngắn (`4–10` ký tự số/chữ hoa hoặc dòng lệnh đơn):** Hiện nút **Copy & dùng ngay** nổi bật.
    - **Đoạn code / văn bản dài:** Hiện nút **Copy** và **Gửi lại thành file `.txt`/`.code`** sang thiết bị đang chọn.

#### B2. Delta / Block-Level Sync cho tệp dung lượng lớn
- **`crates/core-transfer/src/protocol.rs` & `crates/core-transfer/src/engine.rs`:**
  - Thêm thông điệp điều khiển `DeltaManifestRequest` và `DeltaManifestResponse` (danh sách `block_index` + `blake3_hex` của từng khối `4 MB` trên tệp đích hiện có).
  - Với tệp sync có kích thước `>= 32 MB` và đã tồn tại ở phía nhận: bên gửi đối chiếu bảng `BLAKE3` từng khối `4 MB` và chỉ truyền qua luồng E2EE những khối có hash khác hoặc nằm ngoài độ dài tệp cũ; bên nhận lắp ghép trực tiếp vào tệp tạm rồi đổi tên nguyên tử, ghi nhận `delta` tiết kiệm băng thông trong `SyncActivityLog`.

#### B3. Hàng đợi thông minh có ưu tiên & chịu ngắt quãng tạm thời
- **`crates/core-transfer/src/engine.rs` & `src/App.tsx`:**
  - Sắp xếp thứ tự truyền lô thư mục/nhiều file theo nguyên tắc **ưu tiên file nhỏ (`< 8 MB`) trước**, file lớn xếp sau để người nhận có tài liệu/ảnh xem ngay mà không bị kẹt sau file vài GB.
  - Khi gửi lô nhiều file qua một peer gặp lỗi kết nối tức thời, thử kết nối lại ngắn gọn có backoff trước khi đánh dấu thất bại.

#### B4. Xem trước & Thao tác nhanh ngay trên từng dòng Lịch sử
- **`src/components/HistoryView.tsx` & `src/App.tsx`:**
  - Trên mỗi mục lịch sử:
    - Hiển thị bản xem trước gọn nếu là ảnh cục bộ tồn tại trên đĩa hoặc nội dung ghi chú/clipboard.
    - Thêm nút **Gửi lại** (bắn lại tệp/ghi chú sang các máy đang chọn), **Copy đường dẫn**, **Mở thư mục** và hỗ trợ kéo tệp ra ngoài (`startDrag`).

---

## 3. Phạm vi KHÔNG được đụng tới
- Không sửa giao thức bắt tay mã hóa cốt lõi trong `crates/core-crypto/src/session.rs` hay `derive_room_psk`.
- Không thay đổi logo/icon ứng dụng trong `src-tauri/icons/*` và `public/logo-ljruidrop.png`.
- Không commit `private-keys/`, `release/`, `target/`, `agy_*.txt`.

---

## 4. Lệnh kiểm tra, build & đẩy Git
1. Bump phiên bản lên **`1.8.0`** trong `Cargo.toml`, `package.json`, `src-tauri/tauri.conf.json`.
2. Chạy kiểm tra toàn workspace & build frontend:
   ```powershell
   cargo test --workspace
   npm run build
   ```
3. Build đóng gói NSIS trên Windows:
   ```powershell
   npx tauri build --bundles nsis
   ```
4. Cập nhật `release\`, commit & đẩy lên `origin/main` (và tạo tag `v1.8.0` khi xác nhận xong).
