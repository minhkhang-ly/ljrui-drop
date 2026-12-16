# PLAN.md — LjruiDrop v1.7.0: Delete & Conflict-Safe Live Folder Sync, Ctrl+K Command Palette & Drag-to-Peer, Per-Peer E2EE Chat & Selective File Accept, Adaptive Streams & Quiet Mode, Cross-Platform GitHub Auto-Update & Modular UI

## 1. Mục tiêu (v1.7.0)
Nâng cấp **LjruiDrop** lên phiên bản **v1.7.0** với 6 cải tiến chiều sâu cho trải nghiệm làm việc hằng ngày và đa nền tảng:
1. **Live Folder Sync hoàn chỉnh (Đồng bộ xóa, chống xung đột `.conflict` & Nhật ký Sync trực tiếp):** Hỗ trợ tùy chọn đồng bộ thao tác xóa file giữa hai máy, tự động sao lưu bản sao `.conflict-<tên-máy>-<timestamp>` thay vì ghi đè mù nếu 2 máy cùng sửa khi ngoại tuyến, và hiển thị nhật ký hoạt động sync thời gian thực trong Cài đặt.
2. **Command Palette (`Ctrl+K`) & Kéo-thả trực tiếp lên thẻ thiết bị Sidebar:** Tìm kiếm và kích hoạt nhanh mọi thao tác bằng bàn phím (`Ctrl+K`), đồng thời hỗ trợ kéo thả file/thư mục trực tiếp lên từng thẻ máy ở Sidebar để bắn ngay cho máy đó.
3. **Luồng Chat E2EE theo từng thiết bị & Chọn lọc file trước khi nhận (`Selective File Accept`):** Nâng cấp Ghi chú nhanh thành hộp thoại hội thoại E2EE lưu trên RAM theo từng máy (hỗ trợ khối code, link, sao chép 1 chạm), đồng thời cho phép người nhận mở rộng danh sách file trong gói gửi đến và bỏ tick các file không muốn tải.
4. **Adaptive Multi-Stream & Chế độ Tập trung (`Quiet / Focus Mode`):** Tự động điều chỉnh số luồng TCP song song (`2` đến `8` luồng) dựa trên tốc độ liên kết mạng LAN (`LanLinkInfo`), kết hợp chế độ Tập trung tắt tạm popup/âm thanh khi thuyết trình nhưng vẫn âm thầm nhận file từ máy đã ghim (`pinned`).
5. **Auto-Update 1 chạm đa nền tảng (Windows / macOS / Linux):** Sinh `.sha256` cho toàn bộ artifact trên `.github/workflows/release.yml` và mở rộng `src-tauri/src/github_update.rs` + `commands.rs` để hỗ trợ kiểm tra, tải, xác thực SHA-256 và mở bộ cài trên cả Windows, macOS (`.dmg`) và Linux (`.AppImage`/`.deb`).
6. **Tái cấu trúc giao diện `App.tsx` gọn gàng & Bổ sung Integration Tests:** Tách `CommandPalette.tsx` và `PeerChatDrawer.tsx` khỏi `App.tsx`, bổ sung bộ test tự động cho sync conflict/delete, selective file offer và multi-platform update asset selection.

---

## 2. Chi tiết kỹ thuật & Danh sách file cần sửa

### Hạng mục 1: Live Folder Sync — Đồng bộ xóa, chống xung đột `.conflict` & Nhật ký trực tiếp
1. **`crates/core-transfer/src/protocol.rs` (dòng 80–98):**
   - Bổ sung vào `WireMessage::TransferOffer`:
     ```rust
     #[serde(default)]
     pub sync_base_hash: Option<String>,
     ```
   - Thêm control message mới cho đồng bộ thao tác xóa file:
     ```rust
     SyncDelete {
         pair_id: String,
         sender_device_id: String,
         relative_path: String,
     },
     ```
2. **`crates/core-transfer/src/engine.rs`:**
   - Mở rộng trait `SyncTargetHandler`:
     - `resolve_dest_path(&self, pair_id: &str, peer_id: &str, rel_path: &str, base_hash_hex: Option<&str>) -> Option<PathBuf>`: nếu file đích hiện tại trên đĩa có BLAKE3 khác `base_hash_hex` (tức cả 2 bên cùng sửa từ cùng một bản gốc) và khác hash sắp nhận, trả về đường dẫn backup `.conflict-<peer_name>-<unix_ts>` hoặc lưu bản hiện tại sang `.conflict` trước khi ghi đè.
     - `on_sync_delete_received(&self, pair_id: &str, peer_id: &str, rel_path: &str)`.
   - Thêm `pub async fn send_sync_delete(&self, peer_id: &str, pair_id: &str, rel_path: &str) -> Result<(), TransferError>` và cập nhật `send_sync_file` nhận thêm `base_hash_hex: Option<String>`.
   - Xử lý `WireMessage::SyncDelete` trong `handle_incoming_connection`.
3. **`src-tauri/src/state.rs`, `src-tauri/src/sync_worker.rs`, `src-tauri/src/commands.rs`, `src/types.ts`, `src/components/SettingsView.tsx`:**
   - Thêm `#[serde(default)] pub sync_deletes: bool` vào `SyncPairConfig`.
   - Trong `sync_worker.rs`:
     - Theo dõi các file đã biến mất giữa 2 lần quét (`deleted_paths`); nếu `pair.sync_deletes == true`, gửi `send_sync_delete` sang `peer_id` và ghi nhận vào `echo_suppress_deletes`.
     - Duy trì ring buffer 30 dòng `SyncActivityLog` (`timestamp`, `pair_id`, `action`: `"sent" | "received" | "deleted" | "conflict"`, `rel_path`, `detail`) và expose command `get_sync_activity_logs`.
   - Cập nhật `SettingsView.tsx`: thêm checkbox **"Đồng bộ cả thao tác xóa tệp"** và bảng **Nhật ký đồng bộ trực tiếp** ngay dưới danh sách cặp thư mục.

---

### Hạng mục 2: Command Palette (`Ctrl+K`) & Kéo-thả trực tiếp lên thẻ thiết bị Sidebar
1. **`src/components/CommandPalette.tsx` (tạo mới):**
   - Giao diện hộp tìm kiếm nổi (`Ctrl+K` hoặc nút kính lúp trên thanh tiêu đề), hỗ trợ phím mũi tên `↑/↓`, `Enter` và `Esc`.
   - Danh sách lệnh động:
     - Chuyển nhanh sang từng thiết bị trực tuyến (kèm trạng thái Online/Pinned).
     - Gửi tệp / Gửi thư mục / Gửi Clipboard ngay (`Ctrl+Shift+D`).
     - Chụp cắt vùng màn hình (`Ctrl+Shift+S`).
     - Mở Web Drop QR (HTTP / HTTPS).
     - Ép đồng bộ toàn bộ thư mục ngay (`trigger_folder_sync_now`).
     - Chạy đo băng thông LAN (`run_lan_benchmark`) hoặc bật/tắt Chế độ Tập trung (`Quiet Mode`).
2. **`src/App.tsx`:**
   - Đăng ký phím tắt `Ctrl+K` / `Cmd+K` mở `CommandPalette`.
   - Trên mỗi thẻ thiết bị ở Sidebar: hỗ trợ HTML5 drag-and-drop (`onDragOver`, `onDrop`) và Tauri drag-drop theo tọa độ vùng thẻ để thả file trực tiếp lên đúng máy đó và gửi ngay lập tức.

---

### Hạng mục 3: Luồng Chat E2EE theo từng thiết bị & Chọn lọc file trước khi nhận
1. **`src/components/PeerChatDrawer.tsx` (tạo mới) & `src/App.tsx`:**
   - Lưu lịch sử tin nhắn `QuickText` trong phiên RAM theo `peer_id` (`Record<string, ChatMessage[]>` gồm cả chiều gửi đi và chiều nhận về).
   - Cho phép mở khung **Trao đổi nhanh E2EE** với thiết bị đang chọn: hiển thị bong bóng hội thoại, tự động nhận diện URL (nút mở nhanh) và khối code (nút sao chép 1 chạm), không bị mất tin cũ khi có tin mới đến.
2. **`crates/core-transfer/src/protocol.rs`, `crates/core-transfer/src/engine.rs`, `src-tauri/src/commands.rs`, `src/components/Modals.tsx`:**
   - Trong `WireMessage::TransferAccept` (dòng 96–100):
     ```rust
     #[serde(default)]
     pub skipped_file_indices: Vec<u32>,
     ```
   - Trong `TransferEngine::respond_to_offer` & `handle_transfer_offer`: cho phép người nhận truyền danh sách `skipped_files: Vec<u32>` để bỏ qua các tệp không muốn tải (cả phía nhận và phía gửi tự động bỏ qua các `file_index` này mà không báo lỗi).
   - Trong `IncomingOfferModal` (`src/components/Modals.tsx`): thêm checkbox chọn/bỏ chọn từng tệp (và nút Chọn tất cả / Bỏ chọn tất cả), hiển thị tổng dung lượng thực tế sẽ tải.

---

### Hạng mục 4: Adaptive Multi-Stream & Chế độ Tập trung (`Quiet / Focus Mode`)
1. **`crates/core-transfer/src/protocol.rs` & `crates/core-transfer/src/engine.rs`:**
   - Nâng trần `MAX_PARALLEL_STREAMS` lên `8` (mặc định `4`), thêm `AtomicU8` `preferred_parallel_streams` trên `TransferEngine` (tự động điều chỉnh: `2` luồng nếu Wi-Fi < 150 Mbps, `4` luồng cho mạng thường, `6`–`8` luồng khi LAN >= 1000 Mbps hoặc đạt > 80 MB/s khi benchmark).
2. **`src-tauri/src/state.rs`, `src-tauri/src/lib.rs`, `src/App.tsx`, `src/components/SettingsView.tsx`:**
   - Thêm `#[serde(default)] pub focus_mode: bool` vào `AppSettings`.
   - Khi `focus_mode == true`: tắt âm thanh thông báo (`sound_notifications`) và không bật popup nổi `IncomingOfferModal` (trừ khi thiết bị gửi đã được ghim `pinned` và bật tự động nhận). Thêm nút bật/tắt nhanh **Chế độ Tập trung** trên thanh tiêu đề `App.tsx` và trong `SettingsView.tsx`.

---

### Hạng mục 5: Auto-Update 1 chạm đa nền tảng (Windows / macOS / Linux)
1. **`.github/workflows/release.yml` (dòng 76–93):**
   - Bổ sung tạo tệp checksum `.sha256` cho cả `LjruiDrop-macOS.dmg.sha256`, `LjruiDrop-Linux.AppImage.sha256` và `LjruiDrop-Linux.deb.sha256`.
2. **`src-tauri/src/github_update.rs` & `src-tauri/src/commands.rs`:**
   - Mở rộng `select_update_asset_for_current_os(assets)` chọn đúng tệp theo `#[cfg(target_os = "...")]`:
     - Windows: `ljruidrop.exe`
     - macOS: `LjruiDrop-macOS.dmg` (kèm khớp `LjruiDrop-macOS.dmg.sha256`)
     - Linux: `LjruiDrop-Linux.AppImage` (kèm khớp `LjruiDrop-Linux.AppImage.sha256`)
   - Cho phép tải và xác thực SHA-256 trên cả 3 hệ điều hành; trên macOS/Linux khi bấm `apply_staged_update`, tự mở `.dmg` (qua `open`) hoặc cấp quyền thực thi `+x` cho `.AppImage` và mở thư mục chứa bản cập nhật.

---

### Hạng mục 6: Tách gọn `App.tsx` & Kiểm thử tự động
- Tách `CommandPalette.tsx` và `PeerChatDrawer.tsx` để giữ `App.tsx` sạch sẽ, dễ bảo trì.
- Bổ sung unit tests cho: đồng bộ xóa & phát hiện xung đột `.conflict`, lọc `skipped_file_indices`, chọn asset cập nhật theo OS và phân giải checksum `.sha256`.

---

## 3. Phạm vi KHÔNG được đụng tới
- Không thay đổi bắt tay mật mã X25519/Ed25519/AES-256-GCM trong `crates/core-crypto/src/session.rs` hay `derive_room_psk`.
- Không làm hỏng logo & bộ icon vừa cập nhật trong `src-tauri/icons/*` và `public/logo-ljruidrop.png`.
- Không commit `private-keys/`, `release/`, `target/`, `agy_*.txt`.

---

## 4. Lệnh kiểm tra, build & đẩy Git
1. Bump version lên `1.7.0` trong `Cargo.toml`, `package.json`, `src-tauri/tauri.conf.json`.
2. Chạy unit tests & frontend build kiểm tra:
   ```powershell
   cargo test --workspace
   npm run build
   ```
3. Build đóng gói NSIS kiểm chứng trên Windows:
   ```powershell
   npx tauri build --bundles nsis
   ```
4. Commit & Push lên GitHub:
   ```powershell
   git add -A
   git commit -m "Release v1.7.0: Conflict-Safe & Delete Live Sync, Ctrl+K Command Palette, Per-Peer E2EE Chat & Selective File Accept, Adaptive Streams, Focus Mode & Cross-Platform Auto-Update"
   git push origin main
   ```
