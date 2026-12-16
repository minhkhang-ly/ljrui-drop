# PLAN.md — LjruiDrop v1.6.0: Interactive Region Snipper, 2-Way Live Folder Sync, HTTPS + Share Target Web Drop, LAN Throughput Benchmark, Per-Peer Rules, Cross-Platform & Updated App Logo

## 1. Mục tiêu (v1.6.0)
Nâng cấp **LjruiDrop** lên phiên bản **v1.6.0** với 7 hạng mục:
1. **Chụp cắt vùng màn hình tương tác (`Ctrl+Shift+S` Interactive Region Snipper):** Thay vì chụp toàn màn hình, mở overlay đóng băng toàn màn hình cho phép kéo chuột khoanh vùng chính xác (hiển thị kích thước pixel, phím `Esc` hủy, nút chụp toàn màn hình) rồi cắt ảnh PNG và bắn thẳng sang các máy đang chọn.
2. **Đồng bộ thư mục 2 chiều thời gian thực (`Live Folder Sync / Mirror`):** Cho phép ghép cặp thư mục giữa 2 máy tin cậy qua E2EE LAN, đối chiếu hash BLAKE3, hỗ trợ danh sách loại trừ (`.git`, `node_modules`, `target`...), chống lặp vòng (echo suppression) và đồng bộ hai chiều tự động.
3. **Web Drop HTTPS cục bộ, Dán Clipboard 1 chạm & Web Share Target:** Bổ sung chế độ HTTPS tự ký theo phiên (`rcgen` + `tokio-rustls`) để mở khóa Clipboard API trên iOS/Android, nút **"Dán & Gửi ngay từ Clipboard điện thoại"**, và hỗ trợ **Web Share Target** (`POST /share-target`) nhận chia sẻ trực tiếp từ menu Share của điện thoại.
4. **Công cụ đo băng thông & chẩn đoán nghẽn mạng LAN (`LAN Throughput & Latency Benchmark`):** Gửi luồng dữ liệu RAM qua 4 kênh TCP mã hóa AES-256-GCM (không ghi đĩa) để đo độ trễ RTT (`ms`), tốc độ thực tế (`MB/s` & `Mbps`) và phát hiện nghẽn cáp/Wi-Fi.
5. **Quy tắc tự động riêng cho từng thiết bị (`Per-Peer Rules & Custom Folder`):** Cho phép đặt biệt danh, ghim ưu tiên lên đầu danh sách, cấu hình thư mục lưu tệp riêng và chế độ tự động nhận riêng cho từng thiết bị trong `trusted_peers.json`.
6. **Hoàn thiện hỗ trợ macOS & Linux (`unix.rs` + GitHub Actions Matrix):** Triển khai đầy đủ autostart, đo tốc độ LAN và chụp màn hình trên macOS/Linux, đồng thời mở rộng `.github/workflows/ci.yml` và `release.yml` để build song song bộ cài Windows (`.exe`), macOS (`.dmg`) và Linux (`.AppImage`/`.deb`).
7. **Cập nhật Logo & Bộ Icon ứng dụng mới (`picture/logo-ljruidrop.png`):** Tái tạo toàn bộ icon Tauri (`.ico`, `.icns`, `.png`, tray icon và icon PWA mobile) và tối ưu lại `public/logo-ljruidrop.png` từ tệp logo mới cập nhật.

---

## 2. Chi tiết kỹ thuật & Danh sách file cần sửa

### Hạng mục 1: Chụp cắt vùng màn hình tương tác (`Ctrl+Shift+S` Region Snipper)
1. **`src-tauri/src/state.rs`:**
   - Thêm struct `PendingSnipImage`:
     ```rust
     #[derive(Debug, Clone, Serialize)]
     pub struct PendingSnipImage {
         pub width: u32,
         pub height: u32,
         pub png_base64: String,
     }
     ```
   - Thêm field `pub pending_snip: Mutex<Option<PendingSnipImage>>` vào `AppState` (lưu ảnh chụp gốc và buffer RGBA thô `Mutex<Option<(u32, u32, Vec<u8>)>>` để cắt nhanh không cần giải mã lại).
2. **`src-tauri/src/lib.rs` (dòng 261–324 & dòng 836–841):**
   - Tách hàm `pub fn open_region_snipper(app: &AppHandle)`:
     - Chụp màn hình chính qua `state.platform.capture_primary_screen_rgba()`, lưu `(w, h, rgba)` vào state và mã hóa PNG base64 vào `pending_snip`.
     - Tạo hoặc hiện cửa sổ Tauri label `"snipper"` (`WebviewWindowBuilder::new(app, "snipper", WebviewUrl::App("index.html?mode=snipper".into()))`) với `fullscreen(true)`, `decorations(false)`, `always_on_top(true)`, `skip_taskbar(true)`.
   - Cập nhật handler phím tắt `Ctrl+Shift+S` (dòng 261) gọi `open_region_snipper(app)`.
   - **Quan trọng (dòng 836–841):** Trong `.on_window_event`, chỉ gọi `api.prevent_close()` và `window.hide()` khi `window.label() == "main"`, để cửa sổ `"snipper"` có thể đóng bình thường!
3. **`src-tauri/src/commands.rs`:**
   - Thêm 3 commands:
     - `start_region_snip(app: AppHandle)`: kích hoạt `open_region_snipper(&app)` từ nút bấm trên giao diện chính.
     - `get_pending_snip(state: State<'_, AppState>) -> Option<PendingSnipImage>`: trả về ảnh đóng băng cho cửa sổ `"snipper"`.
     - `submit_region_snip(x: u32, y: u32, width: u32, height: u32, app: AppHandle, state: State<'_, AppState>)`: cắt vùng `(x, y, width, height)` từ buffer RGBA gốc, mã hóa PNG bằng crate `png`, đóng cửa sổ `"snipper"`, ghi vào OS Clipboard + `ClipboardRingBuffer` và gọi `broadcast_clipboard_hotkey` gửi tới tất cả máy đang chọn.
     - `cancel_region_snip(app: AppHandle, state: State<'_, AppState>)`: xóa buffer tạm và đóng cửa sổ `"snipper"`.
4. **`src/components/RegionSnipper.tsx` (tạo mới) & `src/main.tsx` / `src/App.tsx`:**
   - Trong `src/main.tsx`: nếu `new URLSearchParams(window.location.search).get("mode") === "snipper"`, render `<RegionSnipper />` thay vì `<App />`.
   - `RegionSnipper.tsx`: hiển thị ảnh chụp toàn màn hình, thanh công cụ nổi phía trên (nút **Chụp toàn màn hình**, hướng dẫn kéo chuột, nút **Hủy (Esc)**), khung chọn viền cyan `#00D4FF` kèm nhãn kích thước `W × H px` và tự động gửi ngay khi nhả chuột.
   - Trong `src/App.tsx`: thêm nút **"Chụp vùng màn hình"** cạnh nút gửi Clipboard.

---

### Hạng mục 2: Đồng bộ thư mục 2 chiều thời gian thực (`Live Folder Sync / Mirror`)
1. **`crates/core-transfer/src/protocol.rs` (dòng 80–96):**
   - Bổ sung vào `WireMessage::TransferOffer`:
     ```rust
     #[serde(default)]
     pub sync_pair_id: Option<String>,
     ```
2. **`crates/core-transfer/src/engine.rs`:**
   - Thêm `pub async fn send_sync_file(&self, peer_id: &str, sync_pair_id: &str, root_dir: &Path, full_path: &Path) -> Result<String, TransferError>`: tính đường dẫn tương đối `rel_path` so với `root_dir`, gửi file kèm `sync_pair_id: Some(sync_pair_id.to_string())`.
   - Trong `handle_transfer_offer` (dòng 2190–2215) & `finalize_receive_session` (dòng 2526–2538):
     - Nếu `sync_pair_id` có giá trị, phát sự kiện `TransferEvent::SyncFileReceived { pair_id, peer_id, rel_path, temp_part_path }` hoặc lưu vào thư mục đồng bộ tương ứng qua callback/resolver `SyncTargetResolver` đăng ký trên `TransferEngine` (tự động ghi đè file đích qua `.ljruidrop.part` -> `fs::rename` và thông báo cho `SyncEchoGuard` bỏ qua sự kiện thay đổi file vừa nhận).
3. **`src-tauri/src/state.rs`, `src-tauri/src/sync_worker.rs` (tạo mới), `src-tauri/src/commands.rs`, `src/types.ts`, `src/components/SettingsView.tsx`:**
   - Thêm struct `SyncPairConfig` (`id`, `local_dir`, `peer_id`, `peer_name`, `enabled`, `ignore_patterns`) và `#[serde(default)] pub sync_pairs: Vec<SyncPairConfig>` vào `AppSettings`.
   - Tạo `src-tauri/src/sync_worker.rs`:
     - Duy trì `SyncStateTracker` (lưu `HashMap<(String, String), (u64, u64, [u8; 32])>` ánh xạ `(pair_id, rel_path) -> (size, mtime_secs, blake3_hash)` và `echo_suppress: HashMap<(String, String), [u8; 32]>`).
     - Chạy nền mỗi 3 giây: quét thư mục của các `sync_pairs` đang bật (bỏ qua `ignore_patterns` như `.git`, `node_modules`, `target`, `*.ljruidrop.part`, `*.ljruipart`), phát hiện file mới hoặc thay đổi nội dung (khác BLAKE3 so với lần quét trước và không nằm trong `echo_suppress`) → đẩy sang `peer_id` khi peer đang online & `is_trusted`.
   - Thêm commands `trigger_folder_sync_now(pair_id: Option<String>)` và UI quản lý **Đồng bộ thư mục 2 chiều (Live Folder Sync)** trong `SettingsView.tsx`.

---

### Hạng mục 3: Web Drop HTTPS cục bộ, Dán Clipboard 1 chạm & Web Share Target
1. **`src-tauri/Cargo.toml`:**
   - Thêm `rcgen = "0.13"`, `rustls = { version = "0.23", default-features = false, features = ["ring", "std", "tls12"] }`, `tokio-rustls = "0.26"`.
2. **`src-tauri/src/web_drop.rs`:**
   - Thêm tham số `use_https: bool` cho `start_web_drop_server`:
     - Khi `use_https == true`: dùng `rcgen::generate_simple_self_signed(vec![lan_ip.clone(), "localhost".to_string()])` tạo chứng chỉ TLS tự ký trong RAM, bọc `TcpStream` bằng `tokio_rustls::TlsAcceptor`, sinh URL `https://{lan_ip}:{port}/?token={token}` và phục vụ thêm route `GET /ca.crt` (tải chứng chỉ PEM).
   - **Web Share Target & Multipart Upload:**
     - Cập nhật `GET /manifest.webmanifest` bổ sung `"share_target"` (`action: "/share-target"`, `method: "POST"`, `enctype: "multipart/form-data"`).
     - Thêm handler `POST /share-target`: phân tích `multipart/form-data` để lưu các tệp chia sẻ từ menu Share của iOS/Android vào `download_dir` và đẩy `text`/`url` chia sẻ vào Clipboard PC, sau đó trả về trang xác nhận/chuyển hướng về `/?token=...`.
   - **Dán Clipboard 1 chạm trên Mobile (`render_mobile_page`):**
     - Bổ sung nút **"📋 Dán & Gửi ngay từ Clipboard"** dùng `navigator.clipboard.readText()` (tự động gửi `POST /api/clipboard` ngay sau khi đọc, có fallback thông báo hướng dẫn dán thủ công nếu trình duyệt chặn).
3. **`src-tauri/src/commands.rs`, `src/types.ts`, `src/components/WebDropModal.tsx`:**
   - Cập nhật `start_web_drop(shared_paths: Vec<String>, use_https: Option<bool>)` và thêm nút chuyển đổi **HTTP / HTTPS (Mở khóa Clipboard & Share PWA)** kèm nút tải chứng chỉ trong `WebDropModal.tsx`.

---

### Hạng mục 4: Công cụ đo băng thông & chẩn đoán nghẽn mạng LAN (`LAN Benchmark`)
1. **`crates/core-transfer/src/protocol.rs` (dòng 135–145):**
   - Thêm các control message tương thích ngược:
     ```rust
     BenchmarkPing { nonce: u64 },
     BenchmarkPong { nonce: u64 },
     BenchmarkSink { total_bytes: u64 },
     BenchmarkAck { received_bytes: u64, elapsed_ms: u64 },
     ```
2. **`crates/core-transfer/src/engine.rs`:**
   - Thêm struct `LanBenchmarkReport`:
     ```rust
     #[derive(Debug, Clone, Serialize, Deserialize)]
     pub struct LanBenchmarkReport {
         pub peer_id: String,
         pub peer_name: String,
         pub latency_ms: f64,
         pub jitter_ms: f64,
         pub throughput_mb_s: f64,
         pub throughput_mbps: f64,
         pub bytes_sent: u64,
         pub duration_ms: u64,
         pub streams_used: u8,
         pub diagnosis: String,
     }
     ```
   - Xử lý `BenchmarkPing` và `BenchmarkSink` trong `handle_incoming_connection` (đọc luồng dữ liệu mã hóa và hủy bỏ ngay trên RAM, không ghi đĩa).
   - Triển khai `pub async fn run_lan_benchmark(&self, peer_id: &str, size_mb: u64, streams: u8) -> Result<LanBenchmarkReport, TransferError>`:
     - Đo 5 vòng `BenchmarkPing`/`BenchmarkPong` để tính `latency_ms` trung bình và `jitter_ms`.
     - Mở song song `streams` (mặc định 4) kết nối mã hóa X25519/AES-256-GCM truyền `size_mb` MB (mặc định 128 MB) từ buffer RAM tái sử dụng để đo chính xác thông lượng E2EE thực tế trên mạng LAN/Wi-Fi.
3. **`src-tauri/src/commands.rs`, `src/types.ts`, `src/components/SettingsView.tsx`:**
   - Expose command `run_lan_benchmark(peer_id: String, size_mb: Option<u64>)` và hiển thị thẻ **Chẩn đoán & Đo tốc độ mạng LAN** trong `SettingsView.tsx`.

---

### Hạng mục 5: Quy tắc tự động riêng cho từng thiết bị (`Per-Peer Rules & Custom Folder`)
1. **`crates/core-transfer/src/pairing.rs` (dòng 11–104):**
   - Mở rộng `TrustedPeer`:
     ```rust
     #[derive(Debug, Clone, Serialize, Deserialize)]
     pub struct TrustedPeer {
         pub device_id: String,
         pub device_name: String,
         pub identity_pubkey_hex: String,
         pub paired_at: u64,
         #[serde(default)]
         pub alias: Option<String>,
         #[serde(default)]
         pub custom_download_dir: Option<String>,
         #[serde(default)]
         pub auto_accept_override: Option<bool>,
         #[serde(default)]
         pub pinned: bool,
     }
     ```
   - Thêm `TrustedPeerStore::get_peer(&self, device_id: &str) -> Option<TrustedPeer>` và `TrustedPeerStore::update_peer_rules(...)`.
2. **`crates/core-transfer/src/discovery.rs` & `crates/core-transfer/src/engine.rs`:**
   - Trong `PeerInfo` (`discovery.rs` dòng 22–31): thêm `#[serde(default)] pub alias: Option<String>` và `#[serde(default)] pub pinned: bool`; ưu tiên sắp xếp thiết bị `pinned` lên đầu danh sách.
   - Trong `TransferEngine::handle_transfer_offer` (`engine.rs` dòng 2148–2200):
     - Nếu `trusted_peer` có `auto_accept_override == Some(val)` thì dùng `val` thay cho `auto_accept` toàn cục.
     - Nếu `trusted_peer` có `custom_download_dir` hợp lệ thì lưu file nhận từ máy đó vào thư mục riêng thay vì `download_dir` mặc định.
   - Thêm `TransferEngine::update_trusted_peer_rules(...)` + command Tauri `update_trusted_peer_rules`.
3. **`src/types.ts`, `src/App.tsx`, `src/components/SettingsView.tsx`:**
   - Hiển thị `peer.alias || peer.device_name` và biểu tượng ghim trên Sidebar (`App.tsx`).
   - Trong danh sách **Thiết bị tin cậy** của `SettingsView.tsx`: bổ sung nút mở rộng cấu hình từng máy (Biệt danh, Thư mục lưu riêng + nút chọn thư mục, Chế độ nhận file: `Theo cài đặt chung` / `Luôn tự động nhận` / `Luôn hỏi xác nhận`, và Ghim lên đầu).

---

### Hạng mục 6: Hoàn thiện hỗ trợ đa nền tảng macOS & Linux (`unix.rs` + CI/CD Matrix)
1. **`crates/platform-bridge/Cargo.toml` & `crates/platform-bridge/src/unix.rs`:**
   - Thêm dependency `png = "0.17"` cho `#[cfg(unix)]` trong `crates/platform-bridge/Cargo.toml`.
   - Hoàn thiện `UnixPlatform` (`crates/platform-bridge/src/unix.rs`):
     - `set_auto_start` / `is_auto_start_enabled`: hỗ trợ macOS `~/Library/LaunchAgents/vn.id.ljrui.ljruidrop.plist` và Linux `~/.config/autostart/ljruidrop.desktop`.
     - `get_lan_link_info`: đọc thông số card mạng thực tế từ `/sys/class/net/*/speed` + `/sys/class/net/*/wireless` trên Linux, và `networksetup`/`ifconfig` trên macOS.
     - `capture_primary_screen_rgba`: gọi `screencapture -x -t png` trên macOS hoặc `grim` / `gnome-screenshot` / `import` trên Linux rồi giải mã PNG sang `(u32, u32, Vec<u8>)`.
2. **`.github/workflows/ci.yml` & `.github/workflows/release.yml`:**
   - Mở rộng CI & Release sang ma trận 3 hệ điều hành (`windows-latest`, `macos-latest`, `ubuntu-latest` với các gói `libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf`) để tự động xuất bản bộ cài cho Windows, macOS và Linux khi đẩy tag `v*`.

---

### Hạng mục 7: Cập nhật Logo & Bộ Icon ứng dụng mới (`picture/logo-ljruidrop.png`)
1. **Tái tạo toàn bộ icon Tauri (`src-tauri/icons/*`):**
   - Chạy lệnh `npx tauri icon picture/logo-ljruidrop.png` để cập nhật đồng bộ `icon.ico` (file `.exe` & bộ cài NSIS), `icon.icns` (macOS), `icon.png` / `32x32.png` / `128x128.png` / `128x128@2x.png` (System Tray & icon nhúng trong `src-tauri/src/web_drop.rs` dòng 82 cho PWA di động).
2. **Cập nhật logo giao diện (`public/logo-ljruidrop.png`):**
   - Resize `picture/logo-ljruidrop.png` (`4.20 MB`) về `512x512` PNG (bằng PowerShell `System.Drawing` hoặc fallback copy trực tiếp) ghi đè sang `public/logo-ljruidrop.png` để cập nhật hình hiển thị ở thanh tiêu đề `App.tsx`, `SettingsView.tsx`, `OnboardingWizard.tsx` và `README.md`.

---

## 3. Phạm vi KHÔNG được đụng tới
- Không thay đổi cấu trúc bắt tay mã hóa X25519/Ed25519/AES-256-GCM trong `crates/core-crypto/src/session.rs` hay cách dẫn xuất khóa `derive_room_psk`.
- Không làm hỏng cơ chế Auto-Update 1 chạm (`apply_staged_update`) và `OnboardingWizard.tsx`.
- Không commit `private-keys/`, `release/`, `target/`, `agy_*.txt`.

---

## 4. Lệnh kiểm tra, build & đẩy Git
1. Sinh lại bộ icon & cập nhật logo giao diện:
   ```powershell
   npx tauri icon picture/logo-ljruidrop.png
   ```
   (Kèm resize `picture/logo-ljruidrop.png` về `512x512` PNG ghi ra `public/logo-ljruidrop.png`).
2. Bump version lên `1.6.0` trong `Cargo.toml`, `package.json`, `src-tauri/tauri.conf.json`.
3. Chạy unit tests & frontend build kiểm tra:
   ```powershell
   cargo test --workspace
   npm run build
   ```
4. Build đóng gói NSIS kiểm chứng trên Windows:
   ```powershell
   npx tauri build --bundles nsis
   ```
5. Commit & Push lên GitHub:
   ```powershell
   git add -A
   git commit -m "Release v1.6.0: Interactive Region Snipper, 2-way Live Folder Sync, HTTPS + Share Target Web Drop, LAN Throughput Benchmark, Per-Peer Rules, macOS/Linux support & updated logo"
   git push origin main
   ```
