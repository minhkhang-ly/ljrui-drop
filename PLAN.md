# PLAN.md — LjruiDrop v1.5.0: Full-Stack Upgrade (CI/CD, Multi-Peer, PWA Web Drop, Room Passphrase + TOFU, Screenshot Hotkey + Drag-Out, Persistent Resume Checkpoint)

## 1. Mục tiêu tổng thể (v1.5.0)
Triển khai trọn bộ 6 nâng cấp lớn biến LjruiDrop thành hệ thống truyền nhận đa nền tảng LAN chuyên nghiệp:
1. **GitHub Actions CI/CD Release (`.github/workflows/ci.yml` & `release.yml`):** Tự động test, build NSIS installer + portable `.exe`, tạo `.sha256` và xuất bản GitHub Release khi đẩy tag `v*`.
2. **Gửi đồng thời tới nhiều máy (Multi-Peer Broadcast):** Chọn nhiều PC online cùng lúc trên Sidebar để gửi song song Tệp/Thư mục, Clipboard, Ghi chú nhanh và Đẩy cập nhật LAN (`push_self_update`).
3. **Web Drop QR nâng cấp thành PWA 2 chiều cho iPhone / Android (`src-tauri/src/web_drop.rs` & `WebDropModal.tsx`):**
   - Hỗ trợ cài đặt thành PWA (`manifest.webmanifest` + Service Worker + icon), giao diện mobile có thanh tiến trình gửi/nhận từng tệp (kể cả lúc tải từ PC về điện thoại), kéo-thả nhiều ảnh/video gốc không nén.
   - Trao đổi **Clipboard Text 2 chiều** giữa điện thoại và PC ngay trên trang Web Drop.
   - Tùy chọn **"Ghi nhớ trình duyệt này trong 24h"** (`localStorage` UUID + User-Agent lưu bền vững trên PC `web_drop_trusted.json`) để điện thoại cá nhân không phải duyệt lại mỗi lần quét QR.
4. **Cô lập phòng mạng bằng Room Passphrase & Ghim khóa Ed25519 (Strict TOFU):**
   - Dẫn xuất khóa PSK 256-bit riêng từ `room_passphrase` qua `BLAKE3` (`derive_room_psk`), áp dụng nóng không cần khởi động lại app.
   - Bổ sung chế độ **Strict TOFU (Chỉ tự động nhận từ Thiết bị tin cậy đã ghim khóa Ed25519)** + quản lý danh sách `trusted_peers.json` (ghim 1 chạm, ghép đôi PIN 6 số, gỡ tin cậy).
5. **Phím tắt chụp màn hình gửi thẳng (`Ctrl+Shift+S`) & Native Drag-Out từ Lịch sử:**
   - Bổ sung phím tắt toàn cục `Ctrl+Shift+S` chụp màn hình chính bằng Win32 GDI FFI, mã hóa PNG và gửi thẳng tới các máy đang chọn (kèm thông báo & lưu RAM Clipboard).
   - Tích hợp `tauri-plugin-drag` cho phép kéo trực tiếp file từ tab Lịch sử của LjruiDrop thả ra Zalo, Discord, Chrome, Photoshop hoặc Windows Explorer.
6. **Persistent Resume Checkpoint (`.ljruipart`) cho file siêu lớn (10–50 GB):**
   - Lưu checkpoint bền vững kèm mã băm BLAKE3 của từng chunk 4 MB đã ghi xuống đĩa; khi nối lại truyền sau rớt mạng/tắt máy sẽ tự động xác thực lại từng chunk trên ổ đĩa trước khi tiếp tục tải phần còn thiếu.
   - Hiển thị danh sách **Tệp tải dở (Resume Checkpoints)** trên giao diện kèm tiến độ % và nút dọn dẹp tệp tạm.

---

## 2. Chi tiết kỹ thuật & Vị trí file cần sửa

### Hạng mục 1: GitHub Actions CI/CD (`.github/workflows/`)
1. **`.github/workflows/ci.yml` (tạo mới):**
   - Trigger: `push` / `pull_request` vào `main`.
   - Runner: `windows-latest`, setup Node 20 + Rust stable + `Swatinem/rust-cache@v2` → chạy `npm ci`, `npm run build`, `cargo test --workspace`.
2. **`.github/workflows/release.yml` (tạo mới):**
   - Trigger: `push` tags `v*` và `workflow_dispatch`.
   - Permissions: `contents: write`.
   - Steps trên `windows-latest`:
     1. Checkout, setup Node 20 & Rust stable + cache.
     2. Chạy `npm ci`, `cargo test --workspace`, `npm run build`.
     3. Chạy `npx tauri build --bundles nsis`.
     4. Đóng gói thư mục `release/`:
        - Copy `target\release\ljruidrop.exe` → `release\ljruidrop.exe`
        - Tính SHA-256 ghi vào `release\ljruidrop.exe.sha256` theo đúng định dạng `<hash>  ljruidrop.exe`.
        - Copy `target\release\bundle\nsis\*-setup.exe` → `release\LjruiDrop-Setup.exe`.
     5. Dùng `softprops/action-gh-release@v2` tạo GitHub Release với `generate_release_notes: true` và upload `release/ljruidrop.exe`, `release/ljruidrop.exe.sha256`, `release/LjruiDrop-Setup.exe`.

---

### Hạng mục 2: Multi-Peer Broadcast (Gửi đồng thời tới nhiều máy)
1. **`src/App.tsx`:**
   - Đổi `selectedPeerId: string | null` (dòng 81) thành `selectedPeerIds: string[]`.
   - Cập nhật `useEffect` theo dõi `peers` (dòng 215–227): tự động lọc bỏ `device_id` không còn tồn tại; nếu danh sách chọn rỗng và có máy online thì tự chọn máy online đầu tiên; đồng bộ `selectedOnlinePeers[0]?.device_id ?? null` xuống backend qua `invoke("set_selected_peer", ...)`.
   - Thêm state `selectedTargetIds: string[]` trong `AppState` (`src-tauri/src/state.rs`) + command `set_selected_peers(peer_ids: Vec<String>)` để các phím tắt toàn cục (`Ctrl+Shift+D` và `Ctrl+Shift+S`) cũng bắn tới toàn bộ các máy đang chọn!
   - Cập nhật Sidebar danh sách thiết bị (dòng 910–986):
     - Khi có `>= 2` máy online, hiển thị nút **"Chọn tất cả"** / **"Bỏ chọn"** và badge `"Đã chọn X máy"`.
     - Mỗi thẻ thiết bị hiển thị checkbox chọn nhiều máy + click bật/tắt chọn.
   - Chuyển `triggerSendPaths`, `handleSendClipboard`, `handleResendClipboardItem`, `handleSendQuickNote`, `handlePushSelfUpdate` sang chạy song song (`Promise.allSettled`) cho mọi máy trong `selectedOnlinePeers`.
   - Cập nhật props truyền xuống `ClipboardView.tsx` và `SettingsView.tsx` (`selectedPeers: PeerInfo[]` thay vì chỉ 1 `selectedPeer`).

---

### Hạng mục 3: Web Drop QR nâng cấp thành PWA 2 chiều & Ghi nhớ 24h
1. **`src-tauri/src/web_drop.rs`:**
   - **Ghi nhớ trình duyệt 24h (`WebDropRememberedDevice`):**
     - Struct lưu trữ bền vững tại `app_data_dir/web_drop_trusted.json`:
       ```rust
       #[derive(Debug, Clone, Serialize, Deserialize)]
       pub struct WebDropRememberedDevice {
           pub browser_id: String,
           pub device_label: String,
           pub user_agent: String,
           pub approved_at: u64,
           pub expires_at: u64, // approved_at + 86400 (24h)
       }
       ```
     - Client mobile tạo `browser_id` (UUID lưu trong `localStorage.getItem("ljruidrop_browser_id")`) và gửi qua header `X-Browser-Id` (hoặc query `bid`).
     - Khi thiết bị kết nối: nếu `browser_id` nằm trong `web_drop_trusted.json` và `now_unix() < expires_at`, tự động đặt trạng thái `"approved"` ngay lập tức!
     - Thêm endpoint `POST /api/remember?token=...` (khi thiết bị đã được duyệt bấm "Ghi nhớ trình duyệt này trong 24h") để lưu vào `web_drop_trusted.json`.
     - Thêm các command Tauri trong `commands.rs`: `get_web_drop_remembered_devices` và `revoke_web_drop_remembered_device(browser_id)` để quản lý/thu hồi ngay trong `WebDropModal.tsx`.
   - **Trao đổi Clipboard Text 2 chiều:**
     - Thêm `shared_clipboard_text: Arc<RwLock<String>>` trong `WebDropHandle` (khởi tạo từ nội dung text hiện tại của Clipboard PC nếu có, và có thể cập nhật từ PC hoặc từ điện thoại).
     - `GET /api/clipboard?token=...`: trả về `{ "text": "..." }`.
     - `POST /api/clipboard?token=...`: nhận JSON `{ "text": "..." }` từ điện thoại → cập nhật `shared_clipboard_text`, ghi vào OS Clipboard PC (`write_clipboard_payload("text/plain", ...)`), ghi vào `ClipboardRingBuffer` + `TransferHistoryItem` (`"Web Drop (Clipboard)"`), và phát thông báo trên PC.
   - **PWA Support & Mobile UI nâng cao (`render_mobile_page`):**
     - Thêm route `GET /manifest.webmanifest` (trả về JSON PWA manifest `name: "LjruiDrop Web Drop"`, `display: "standalone"`, `background_color: "#060911"`, `theme_color: "#00D4FF"`, icon `/icon.png`), `GET /sw.js` (Service Worker nhẹ phục vụ PWA installability), và `GET /icon.png` (phục vụ byte từ `include_bytes!("../icons/128x128@2x.png")`).
     - Nâng cấp HTML/JS mobile trong `render_mobile_page`:
       - Vùng kéo-thả (Drag & Drop) + chọn nhiều ảnh/video gốc (`<input type="file" multiple>` không nén), hiển thị tốc độ MB/s & thanh tiến trình từng file.
       - Khi tải file từ PC về điện thoại: dùng `fetch` + `ReadableStream` để hiển thị **thanh tiến trình % và tốc độ tải về** ngay trên giao diện mobile trước khi kích hoạt lưu file.
       - Khu vực **Clipboard 2 chiều**: xem/copy text từ PC và nhập/dán text gửi thẳng lên Clipboard PC.
       - Nút gạt/checkbox **"Ghi nhớ trình duyệt này trong 24h"**.
2. **`src/components/WebDropModal.tsx` & `src/types.ts`:**
   - Thêm ô nhập/gửi nhanh text từ PC xuống trang Web Drop của điện thoại và danh sách trình duyệt đã ghi nhớ 24h (kèm nút "Thu hồi").

---

### Hạng mục 4: Room Passphrase & Strict TOFU (Ghim khóa Ed25519)
1. **`crates/core-crypto/src/lib.rs` (sau dòng 101):**
   - Thêm `pub fn derive_room_psk(passphrase: &str) -> [u8; 32]` dùng `blake3::Hasher::new_derive_key("ljruidrop-v1-room-passphrase-psk")` kết hợp `&EMBEDDED_NETWORK_PSK` và `passphrase.trim().as_bytes()` (trả về `EMBEDDED_NETWORK_PSK` nếu chuỗi rỗng).
2. **`crates/core-transfer/src/discovery.rs` & `crates/core-transfer/src/engine.rs`:**
   - Chuyển `psk` trong `EngineInner` và `spawn_discovery` sang `Arc<RwLock<[u8; 32]>>`, thêm `PeerRegistry::clear(&self)` và `TransferEngine::set_psk(&self, new_psk: [u8; 32])` để đổi phòng mạng tức thì.
   - Chuyển `auto_trust_psk_peers` sang `Arc<AtomicBool>` (`TransferEngine::set_auto_trust_psk_peers(&self, enabled: bool)`) và `PeerRegistry` đọc `auto_trust_psk_peers.load(Ordering::Relaxed)`.
   - Bổ sung phương thức trên `TransferEngine` để quản lý `TrustedPeerStore` trực tiếp từ UI:
     - `list_trusted_peers(&self) -> Vec<TrustedPeer>`
     - `trust_peer_direct(&self, peer_id: &str) -> Result<(), TransferError>` (ghim khóa Ed25519 của một peer đang thấy trên LAN)
     - `remove_trusted_peer(&self, device_id: &str)`
3. **`src-tauri/src/state.rs`, `src-tauri/src/lib.rs`, `src-tauri/src/commands.rs`, `src/types.ts`, `src/components/SettingsView.tsx`, `src/App.tsx`:**
   - Thêm `room_passphrase: String` (mặc định `""`) và `strict_tofu: bool` (mặc định `false`, khi bật thì `auto_trust_psk_peers = false`) vào `AppSettings`.
   - Khi `strict_tofu == true`, chỉ các thiết bị đã ghim trong `trusted_peers.json` mới hiển thị nhãn **Tin cậy (Ed25519)** và được tự động nhận file (`auto_accept`); thiết bị lạ phải bấm **Ghim tin cậy** hoặc ghép đôi PIN 6 số trước.
   - Trong `SettingsView.tsx`: thêm giao diện nhập **Mật khẩu phòng (Room Passphrase)**, hiển thị **PSK Network Fingerprint** động, bật/tắt **Chế độ Strict TOFU**, và danh sách **Thiết bị tin cậy đã ghim khóa Ed25519** (kèm nút Xóa khóa).
   - Trên thẻ thiết bị ở Sidebar (`App.tsx`): bổ sung nút ghim tin cậy nhanh (`ShieldCheck` / `Pin`) khi bật Strict TOFU.

---

### Hạng mục 5: Phím tắt chụp màn hình gửi thẳng (`Ctrl+Shift+S`) & Native Drag-Out
1. **`crates/platform-bridge/src/windows.rs` & `crates/platform-bridge/src/lib.rs`:**
   - Thêm phương thức `capture_primary_screen_rgba(&self) -> Result<(u32, u32, Vec<u8>), PlatformError>` vào trait `PlatformProvider`:
     - Trên Windows: dùng Win32 GDI FFI thuần (`GetSystemMetrics`, `GetDC`, `CreateCompatibleDC`, `CreateCompatibleBitmap`, `SelectObject`, `BitBlt`, `GetDIBits`, `DeleteObject`, `DeleteDC`, `ReleaseDC` từ `user32.dll` và `gdi32.dll`) để chụp toàn màn hình chính ra buffer RGBA không cần crate ngoài.
2. **`src-tauri/src/lib.rs`:**
   - Đăng ký phím tắt toàn cục thứ 3: `Shortcut::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::KeyS)`.
   - Khi nhấn `Ctrl+Shift+S`: chụp màn hình -> mã hóa PNG (`png` crate) -> cập nhật Clipboard hệ thống + `ClipboardRingBuffer` -> gửi thẳng qua `send_clipboard("image/png", png_bytes)` tới tất cả các máy đang chọn (`selected_target_ids`) -> hiện thông báo Desktop + Toast.
3. **Native Drag-Out từ tab Lịch sử (`tauri-plugin-drag`):**
   - Thêm `tauri-plugin-drag = "2"` vào `src-tauri/Cargo.toml`, `@crabnebula/tauri-plugin-drag` vào `package.json`, `.plugin(tauri_plugin_drag::init())` vào `src-tauri/src/lib.rs`, và `"drag:default"` vào `src-tauri/capabilities/default.json`.
   - Trong `src/components/HistoryView.tsx`: thêm handle kéo (`GripVertical` + `draggable` / `onMouseDown` drag threshold) trên mỗi thẻ lịch sử có `saved_paths.length > 0`, gọi `startDrag({ item: item.saved_paths, icon: ... })` để kéo thả trực tiếp file ra Zalo, Discord, trình duyệt hoặc Explorer.

---

### Hạng mục 6: Persistent Resume Checkpoint (`.ljruipart`) cho file siêu lớn
1. **`crates/core-transfer/src/engine.rs`:**
   - Nâng cấp `ResumeMeta` (dòng 236–240) thành checkpoint đầy đủ:
     ```rust
     #[derive(Debug, Clone, Serialize, Deserialize)]
     struct ResumeMeta {
         file_name: String,
         file_size: u64,
         chunk_size: u32,
         completed_chunks: Vec<u32>,
         #[serde(default)]
         chunk_blake3: HashMap<u32, String>,
         #[serde(default)]
         updated_at: u64,
     }
     ```
   - Đổi đuôi tệp checkpoint thành `.ljruipart` (ví dụ `movie.mkv.ljruipart` chứa metadata JSON + `movie.mkv.ljruidrop.part` chứa dữ liệu nhị phân, đồng thời vẫn đọc fallback `.ljruidrop.meta` cũ nếu có).
   - Khi ghi mỗi chunk xong (`receive_chunk`, dòng 2415–2430): lưu kèm mã băm `blake3` hex của chunk đó vào `chunk_blake3` và ghi atomic ra tệp `.ljruipart`.
   - Khi khởi tạo phiên nhận file trùng tên (`run_receive_files`, dòng 2016–2031): đọc `.ljruipart` và **xác thực lại dữ liệu từng chunk đã ghi trên `.part` đối chiếu với `chunk_blake3`** trong `spawn_blocking` — chỉ giữ lại những chunk khớp 100% BLAKE3, chunk nào bị cắt ngang do sập nguồn sẽ tự động tải bù!
   - Thêm struct `IncompleteTransferInfo` và 2 hàm trên `TransferEngine`:
     - `list_incomplete_transfers(&self) -> Vec<IncompleteTransferInfo>`
     - `discard_incomplete_transfer(&self, checkpoint_path: &Path) -> Result<(), TransferError>` (xóa cả `.ljruipart` và `.ljruidrop.part`).
2. **`src-tauri/src/commands.rs`, `src/types.ts`, `src/components/HistoryView.tsx`:**
   - Expose 2 commands `get_incomplete_transfers` và `discard_incomplete_transfer`.
   - Hiển thị banner/danh sách **"Tệp tải dở có thể tiếp tục (Resume Checkpoints)"** ở đầu tab Lịch sử (hiển thị tên tệp, dung lượng đã tải / tổng dung lượng, thanh tiến trình % và nút **"Xóa tệp tạm"**).

---

## 3. Phạm vi KHÔNG được đụng tới
- Không thay đổi cấu trúc gói tin mã hóa X25519/Ed25519/AES-256-GCM trong `crates/core-crypto/src/session.rs`.
- Không làm hỏng cơ chế Auto-Update 1 chạm (`apply_staged_update` ở `src-tauri/src/commands.rs`) và `OnboardingWizard.tsx` vừa hoàn thiện ở v1.4.1.
- Không commit `private-keys/`, `release/`, `target/`, `agy_*.txt`.

---

## 4. Lệnh kiểm tra, build & đẩy Git
1. Cài thêm dependency frontend & kiểm tra Cargo:
   ```powershell
   npm install @crabnebula/tauri-plugin-drag
   cargo test --workspace
   npm run build
   ```
2. Bump version lên `1.5.0` trong `Cargo.toml`, `package.json`, `src-tauri/tauri.conf.json`.
3. Build đóng gói NSIS kiểm chứng:
   ```powershell
   npx tauri build --bundles nsis
   ```
4. Commit & Push lên GitHub:
   ```powershell
   git add -A
   git commit -m "Release v1.5.0: GitHub Actions CI/CD, Multi-Peer Broadcast, 2-way PWA Web Drop, Room Passphrase + Strict TOFU, Ctrl+Shift+S Screenshot, Native Drag-Out & Verified Resume Checkpoints"
   git push origin main
   ```
