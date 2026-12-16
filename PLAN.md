# PLAN.md — LjruiDrop (Tauri v2 + Cargo Workspace)

## 1. Mục tiêu & Bối cảnh dự án
Xây dựng **LjruiDrop**, ứng dụng truyền dữ liệu LAN nội bộ tốc độ cao, bảo mật đầu cuối (E2EE) và khóa bản quyền theo phần cứng (HWID) dành riêng cho 2 máy Windows (PC & Laptop), đồng thời thiết kế kiến trúc **Cargo Workspace** tách bạch để sau này mở rộng sang Linux, Android và iOS mà không phải viết lại lõi.

- **Thư mục dự án:** `D:\devprivateljrui\ljruidrop`
- **Môi trường đã xác nhận trên máy:** `rustc 1.99.1`, `cargo 1.99.1`, `node v26.13.1`, `npm` (không có `pnpm`/`yarn` — dùng `npm` và `@tauri-apps/cli` v2 trong `devDependencies`).
- **Logo có sẵn:** `D:\devprivateljrui\ljruidrop\picture\logo-ljruidrop.png`
  - **LƯU Ý QUAN TRỌNG (Edge case đã phát hiện):** File `picture\logo-ljruidrop.png` thực tế có header định dạng **`image/jpeg`** (866.7 KB) dù đuôi là `.png`. Trước khi chạy `npx tauri icon` hoặc dùng làm tray icon, **bắt buộc convert sang PNG RGBA chuẩn (1024x1024)** (bằng Python Pillow / PowerShell System.Drawing / Node sharp) và lưu thành `assets/icon-source.png` để tránh lỗi PNG decoder khi đóng gói Tauri.
- **Phong cách UI (khớp logo):** Dark Slate/Obsidian (`#090D16` nền chính, `#111827` thẻ/panel), điểm nhấn Electric Cyan (`#00D4FF`) và Deep Blue (`#2563EB`), hiệu ứng glassmorphism nhẹ, bo góc hiện đại, bố cục responsive (Desktop 2 cột, thu gọn 1 cột cho Mobile sau này).

---

## 2. Kiến trúc Cargo Workspace

```text
D:\devprivateljrui\ljruidrop\
├── Cargo.toml                    # Cargo Workspace root (resolver = "2")
├── package.json                  # React 19 + Vite + TypeScript + Tailwind CSS + @tauri-apps/cli v2
├── tsconfig.json
├── vite.config.ts
├── .gitignore                    # Bắt buộc ignore private-keys/, target/, node_modules/, dist/
├── assets/
│   └── icon-source.png           # Bản PNG RGBA chuẩn convert từ picture/logo-ljruidrop.png
├── crates/
│   ├── core-crypto/              # Thuần Rust (đa nền tảng): Ed25519 license, X25519 + AES-256-GCM, BLAKE3, HMAC
│   ├── platform-bridge/          # Lớp trừu tượng OS: HWID, SecureStorage, DownloadDir (Windows trước, Unix stub)
│   ├── core-transfer/            # Thuần Rust (đa nền tảng): Stealth UDP Discovery, Pairing TOFU, Parallel TCP Chunking
│   └── keygen-cli/               # CLI riêng của chủ app để sinh khóa Ed25519 và cấp file license.lic theo HWID
├── src-tauri/                    # Tauri v2 host: commands, events, system tray, single-instance, CLI --send
└── src/                          # React + TypeScript + Tailwind UI
```

---

## 3. Chi tiết kỹ thuật từng thành phần

### 3.1. `crates/core-crypto`
1. **Hardware-Bound Offline License (`license.rs`):**
   - Struct `LicensePayload`:
     - `license_id: String`
     - `owner: String`
     - `allowed_hwids: Vec<String>`
     - `issued_at: u64` (Unix timestamp)
     - `expires_at: Option<u64>`
   - Struct `SignedLicense`: `{ payload: LicensePayload, signature_hex: String }`.
   - Ký bằng **Ed25519** (`ed25519-dalek`) trên canonical JSON bytes của `payload`.
   - Nhúng `EMBEDDED_PUBLIC_KEY: [u8; 32]` trong `crates/core-crypto/src/lib.rs`.
   - Hàm `verify_license(license_json: &str, current_hwid: &str) -> Result<LicensePayload, LicenseError>`: kiểm tra chữ ký Ed25519, kiểm tra hạn sử dụng (nếu có), kiểm tra `allowed_hwids.contains(current_hwid)`.
2. **Mã hóa phiên truyền dữ liệu (`session.rs`):**
   - Bắt tay xác thực 2 chiều dùng **X25519** (Ephemeral Diffie-Hellman) + ký xác thực danh tính thiết bị bằng **Ed25519** (chống MITM).
   - Dẫn xuất khóa phiên bằng **BLAKE3 KDF** (`blake3::derive_key`).
   - Mã hóa từng khung dữ liệu / chunk bằng **AES-256-GCM** (`aes-gcm`, tận dụng AES-NI phần cứng trên CPU x64) với nonce tăng dần theo counter (không tái sử dụng nonce).
3. **Stealth Discovery Auth (`stealth.rs`):**
   - Ký gói tin UDP discovery bằng **HMAC-SHA256** (hoặc BLAKE3 keyed hash) với `cluster_secret` mặc định/cấu hình. Gói tin sai chữ ký hoặc lệch timestamp > 30 giây bị **silent drop** hoàn toàn.

### 3.2. `crates/platform-bridge`
- Trait `PlatformProvider`:
  - `get_hwid() -> Result<String>`
  - `get_device_name() -> String`
  - `get_default_download_dir() -> PathBuf`
  - `get_app_data_dir() -> PathBuf`
- **Triển khai Windows (`windows.rs`, `#[cfg(target_os = "windows")]`):**
  - Đọc `HKLM\SOFTWARE\Microsoft\Cryptography\MachineGuid` qua crate `winreg`, kết hợp thông tin hệ thống ổn định, băm bằng **BLAKE3** và format thành mã gọn dạng `LD-XXXX-XXXX-XXXX-XXXX`.
  - Hỗ trợ helper đăng ký/gỡ Windows Explorer Context Menu (`HKCU\Software\Classes\*\shell\LjruiDropSend` và `HKCU\Software\Classes\Directory\shell\LjruiDropSend` — không cần quyền Admin UAC vì ghi ở `HKCU`) gọi `"<exe_path>" --send "%1"`.
  - Hỗ trợ bật/tắt tự khởi động cùng Windows qua `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
- **Triển khai Stub (`unix.rs`, `#[cfg(not(target_os = "windows"))]`)**:
  - Đọc `/etc/machine-id` (fallback hostname) để sẵn sàng biên dịch cho Linux/macOS/Android/iOS sau này.

### 3.3. `crates/core-transfer`
1. **Stealth LAN Discovery (`discovery.rs`):**
   - UDP socket cổng `47821` (SO_REUSEADDR + Broadcast).
   - Mỗi 2 giây phát gói beacon đã ký chứa: `device_id` (Ed25519 pubkey fingerprint), `device_name`, `tcp_port` (`47822`), `timestamp`.
   - Quản lý danh sách `PeerInfo` (IP, port, tên máy, `is_trusted`, `last_seen`). Tự đánh dấu offline nếu quá 8 giây không nhận beacon.
2. **Ghép đôi 1 lần (TOFU Pairing — `pairing.rs`):**
   - Máy gửi bấm "Ghép đôi" $\rightarrow$ máy nhận hiển thị mã PIN 6 số.
   - Xác nhận đúng PIN $\rightarrow$ hai máy lưu Ed25519 Public Key của nhau vào `trusted_peers.json`.
   - Sau khi ghép đôi, hỗ trợ chế độ **Auto-Accept** (mặc định bật cho peer đã tin cậy).
3. **Parallel Chunked Transfer Engine (`engine.rs`):**
   - TCP Listener cổng `47822` (bật `set_nodelay(true)`).
   - Giao thức nhị phân gọn (length-prefixed frames):
     - `TransferOffer` (danh sách file với `relative_path`, `size`, `chunk_size = 4 MB`, `is_clipboard`, `clipboard_mime`).
     - `TransferAccept` (kèm danh sách `completed_chunks` nếu đang resume).
     - `ChunkData` (`file_index`, `chunk_index`, `blake3_hash`, `encrypted_payload` — tùy chọn nén `lz4_flex` cho dữ liệu dễ nén).
     - `ChunkAck` / `TransferComplete`.
   - **Đa luồng song song:** Với file > 16 MB, mở tối đa 4 worker/stream song song đẩy chunk để bão hòa đường truyền LAN 1Gbps–2.5Gbps.
   - **Pre-allocation:** Trước khi ghi, gọi `file.set_len(file_size)` trên file tạm `.ljruidrop.part`, sau khi kiểm đủ hash BLAKE3 toàn bộ chunk mới đổi tên sang file đích (xử lý trùng tên bằng hậu tố `(1)`, `(2)`).
   - **Resume:** Lưu file trạng thái `.ljruidrop.meta` (bitmap các chunk đã ghi xong + hash) để nếu rớt mạng có thể truyền tiếp.
   - **Bảo mật đường dẫn:** Sanitize tuyệt đối `relative_path` (chặn `..`, ổ đĩa tuyệt đối `C:\`, ký tự cấm Windows) để chống Path Traversal.
   - **Sự kiện real-time:** Callback/Channel bắn `TransferProgressEvent` (tốc độ MB/s trượt theo cửa sổ 500ms, `%`, `eta_secs`, trạng thái) lên Tauri frontend.

### 3.4. `crates/keygen-cli`
- Binary CLI nhỏ gọn cho riêng chủ sở hữu:
  - `cargo run -p keygen-cli -- init-keys --out-dir private-keys`: sinh `master.key` (private) và `public.key`, đồng thời in đoạn Rust array `EMBEDDED_PUBLIC_KEY` để cập nhật vào `crates/core-crypto/src/lib.rs`.
  - `cargo run -p keygen-cli -- issue --key private-keys/master.key --owner "Ly Minh Khang" --hwids "LD-...,LD-..." --out license.lic`: xuất file bản quyền đã ký số.
  - `cargo run -p keygen-cli -- verify --license license.lic --hwid "LD-..."`: kiểm tra hợp lệ.
- Trong bước dựng khung, chạy sẵn `init-keys`, cập nhật `EMBEDDED_PUBLIC_KEY`, và sinh sẵn 1 file `private-keys/dev-license.lic` khớp HWID của máy hiện tại để test mượt ngay (nhưng tuyệt đối gitignore `private-keys/`).

### 3.5. `src-tauri` (Tauri v2 Host)
- Cấu hình `tauri.conf.json`:
  - `productName`: `LjruiDrop`
  - `identifier`: `vn.id.ljrui.ljruidrop`
  - Cửa sổ mặc định: `1040x700`, `minWidth: 820`, `minHeight: 580`, theme dark.
- **System Tray:** Dùng tính năng `tray-icon` của Tauri v2. Khi bấm nút `X` đóng cửa sổ $\rightarrow$ `prevent_close()` và ẩn xuống System Tray. Menu tray: *Mở LjruiDrop*, *Bật/Tắt Auto-Accept*, *Thoát hoàn toàn*.
- **Native Drag & Drop:** Dùng sự kiện drag-drop của Tauri v2 để nhận `Vec<PathBuf>` trực tiếp từ Windows Explorer, **tuyệt đối không đọc nội dung file qua JS FileReader** (tránh tràn RAM với file nhiều GB).
- **Clipboard nhanh:** Dùng `arboard` trong Rust để đọc/ghi Text và Ảnh (RGBA) từ Windows Clipboard và gửi thẳng qua `core-transfer`.
- **Tauri Commands (`commands.rs`):**
  - `get_license_status` / `import_license(path)` / `get_hwid`
  - `get_peers` / `request_pairing(peer_id)` / `confirm_pairing(peer_id, pin)`
  - `send_paths(peer_id, paths: Vec<String>)`
  - `send_clipboard(peer_id)`
  - `cancel_transfer(transfer_id)`
  - `get_settings` / `update_settings` (download_dir, auto_accept, auto_start, context_menu_enabled)
  - `open_download_folder` / `get_transfer_history`

### 3.6. `src/` (React + TypeScript + Tailwind CSS)
- **Màn hình License Gate:** Tự động hiện nếu chưa có `license.lic` hợp lệ cho HWID hiện tại. Hiển thị mã HWID (nút Copy 1 chạm) + khu vực kéo-thả/chọn file `license.lic`.
- **Giao diện chính (Dashboard Dark Glassmorphism):**
  - **Cột trái (Sidebar / Devices):** Logo LjruiDrop (`logo-ljruidrop.png`), trạng thái bảo mật (`AES-256-GCM • Licensed`), danh sách máy trong LAN (hiển thị tên máy, IP, chấm xanh Online, badge *Đã tin cậy* / nút *Ghép đôi*).
  - **Cột phải (Workspace):**
    - Khu vực **Kéo-thả File / Thư mục** lớn với viền glow cyan khi kéo file vào + nút chọn File / chọn Thư mục + nút **Gửi Clipboard ngay** (hỗ trợ cả Text & Ảnh chụp màn hình).
    - **Danh sách truyền đang chạy:** Tên file, dung lượng, thanh tiến độ mượt, tốc độ thực tế (`MB/s`), thời gian còn lại (`ETA`), nút Hủy.
    - **Modal Pairing (PIN 6 số)** & **Modal Nhận file** (khi tắt Auto-Accept).
  - **Tab Lịch sử:** Danh sách file đã gửi/nhận kèm tốc độ trung bình, trạng thái BLAKE3 Verified, nút mở thư mục chứa file.
  - **Tab Cài đặt:** Chọn thư mục nhận mặc định, bật/tắt Auto-Accept, bật/tắt chạy cùng Windows, bật/tắt Menu chuột phải Windows Explorer (*"Gửi qua LjruiDrop"*), xem HWID & thông tin bản quyền.

---

## 4. Edge Cases cần xử lý kỹ
1. **Logo sai định dạng nội dung:** `picture/logo-ljruidrop.png` là JPEG; phải convert sang true RGBA PNG (`assets/icon-source.png`) trước khi sinh icon cho Tauri/Tray.
2. **File siêu lớn (5 GB – 50 GB+):** Không bao giờ load file vào RAM; đọc từng chunk 4 MB qua `spawn_blocking`, mã hóa và stream thẳng ra socket TCP.
3. **Nhiều file nhỏ trong thư mục:** Duyệt đệ quy thư mục (bỏ qua symlink vòng lặp), gom gửi tuần tự/pipeline trên kết nối đã bắt tay sẵn để không tốn thời gian bắt tay TLS/X25519 lặp lại.
4. **Windows Firewall:** Cung cấp sẵn script `scripts/setup-firewall.ps1` mở inbound UDP `47821` & TCP `47822` cho profile `Private` (mạng LAN nhà).
5. **Path Traversal:** Kiểm tra và loại bỏ mọi segment `..`, root prefix hoặc ký tự không hợp lệ trong đường dẫn file nhận.
6. **Không để lộ Private Key:** `private-keys/` phải nằm trong `.gitignore`, không đóng gói vào bundle Tauri.

---

## 5. Lệnh kiểm chứng bắt buộc sau khi triển khai
1. Convert logo & sinh icon: kiểm tra `src-tauri/icons/icon.ico` và `src-tauri/icons/32x32.png` tồn tại, đúng định dạng PNG/ICO.
2. Kiểm tra Rust Workspace & Unit Tests:
   ```powershell
   cargo test --workspace
   ```
   Bắt buộc có unit tests xanh cho:
   - Ký & xác thực `license.lic` (đúng HWID pass, sai HWID fail, sửa payload fail).
   - Ký & lọc gói tin Stealth Discovery HMAC (đúng secret pass, sai secret bị drop).
   - Mã hóa/giải mã AES-256-GCM + băm BLAKE3 chunk roundtrip.
   - Truyền file loopback thực tế giữa 2 instance `core-transfer` trên `127.0.0.1` và xác minh nội dung khớp 100%.
   - Chống Path Traversal.
3. Kiểm tra Frontend TypeScript + Vite build:
   ```powershell
   npm run build
   ```
4. Kiểm tra biên dịch Tauri v2 backend:
   ```powershell
   cargo check --workspace
   ```
   (Nếu đủ thời gian, chạy thêm `npx tauri build --debug` để xác nhận ra được file thực thi Windows).


---

## 6. Bổ sung Giai đoạn 2: Tự động hóa Setup (`LjruiDrop-Manager.bat`) & Nhúng Firewall vào NSIS Installer

### 6.1. Tạo file quản lý 1-chạm `LjruiDrop-Manager.bat` (thư mục gốc dự án)
Tạo `D:\devprivateljrui\ljruidrop\LjruiDrop-Manager.bat` (`@echo off`, `chcp 65001 >nul`, `cd /d "%~dp0"`) với menu tương tác gọn, dễ dùng cho người dùng bấm đúp trực tiếp từ Windows Explorer:
1. **`[1] Chay thu app (Dev Mode)`**: chạy `npx tauri dev`.
2. **`[2] Mo cong Firewall LAN (Tu xin quyen Admin)`**: gọi PowerShell `Start-Process powershell -Verb RunAs -Wait -ArgumentList '-ExecutionPolicy Bypass -File "%~dp0scripts\setup-firewall.ps1"'` để tự bật UAC và mở UDP `47821` + TCP `47822` (profile `Private`).
3. **`[3] Tao file ban quyen (license.lic)`**:
   - Tự lấy HWID máy hiện tại bằng `target\debug\keygen-cli.exe hwid` (nếu chưa có binary thì chạy `cargo run -q -p keygen-cli -- hwid`).
   - Hiển thị rõ HWID máy hiện tại, hỏi người dùng dán thêm HWID máy PC (hoặc để trống nếu chỉ cấp cho máy hiện tại).
   - Tự động gọi `keygen-cli issue --key private-keys\master.key --owner "Ly Minh Khang" --hwids "<combined_hwids>" --out private-keys\ljruidrop.lic`, sau đó gọi `keygen-cli verify` để kiểm chứng và mở Windows Explorer trỏ sẵn tới `private-keys\ljruidrop.lic` (`explorer /select,...`).
4. **`[4] Build bo cai dat Windows (.exe / .msi)`**: chạy `npx tauri build`; nếu thành công thì tự mở thư mục `target\release\bundle` bằng Explorer.
5. **`[5] Chay kiem tra (cargo test & npm run build)`**: chạy `cargo test --workspace` và `npm run build`.
6. **`[0] Thoat`**.

*Lưu ý edge cases cho `.bat`:*
- Dùng `setlocal EnableDelayedExpansion` cẩn thận, kiểm tra `errorlevel` sau mỗi bước và `pause` để cửa sổ CMD không tự đóng mất thông báo lỗi.
- Dùng tiếng Việt không dấu hoặc UTF-8 sạch tương thích tốt với Windows CMD/Terminal.

### 6.2. Nhúng tự động mở Windows Firewall vào bộ cài NSIS (Tauri v2)
- Tạo file `src-tauri/nsis/hooks.nsh`:
  - `!macro NSIS_HOOK_POSTINSTALL`: dùng `nsExec::ExecToLog` chạy `netsh advfirewall firewall` xóa rule cũ (nếu có) và thêm 2 rule Inbound Allow cho `profile=private`:
    - `LjruiDrop-Discovery-UDP-47821` (`protocol=UDP localport=47821`)
    - `LjruiDrop-Transfer-TCP-47822` (`protocol=TCP localport=47822`)
  - `!macro NSIS_HOOK_POSTUNINSTALL`: dùng `nsExec::ExecToLog` xóa sạch 2 rule trên khi gỡ cài đặt app.
- Cập nhật `src-tauri/tauri.conf.json` trong mục `bundle`:
  - Thêm `"windows": { "nsis": { "installerHooks": "./nsis/hooks.nsh", "installMode": "perMachine" } }` để bộ cài `.exe` tự xin quyền UAC 1 lần khi cài sang máy PC và tự mở Firewall luôn, không cần chạy thêm script ngoài.

### 6.3. Kiểm chứng cho Giai đoạn 2
- Kiểm tra `src-tauri/tauri.conf.json` hợp lệ với schema Tauri v2 bằng `cargo check -p ljruidrop`.
- Kiểm tra `LjruiDrop-Manager.bat` không lỗi cú pháp batch và kiểm tra lệnh đọc HWID hoạt động đúng.
- Không sửa các file logic core đã pass test trước đó.


---

## 7. Nâng cấp Giai đoạn 3: Bản Portable 1 File Duy Nhất `ljruidrop.exe` (Zero-Setup + Auto-Connect PSK E2EE)

### 7.1. Mục tiêu thay đổi
Chuyển LjruiDrop sang trải nghiệm **mở 1 file `ljruidrop.exe` duy nhất là chạy và tự kết nối ngay** giữa 2 máy chung Wi-Fi/LAN, loại bỏ hoàn toàn bước cài đặt installer, nạp `license.lic` và nhập PIN 6 số, nhưng **tăng cường bảo mật ở tầng mật mã** bằng khóa mạng riêng 256-bit nhúng cứng lúc biên dịch (Pre-Shared Build Key).

### 7.2. Thay đổi chi tiết theo file

1. **`crates/core-crypto` (`src/stealth.rs`, `src/session.rs`, `src/lib.rs`)**:
   - Sinh 1 khóa ngẫu nhiên mạnh 32-byte (256-bit) lưu dự phòng tại `private-keys/network.key` (gitignored) và nhúng thành hằng số `EMBEDDED_NETWORK_PSK: [u8; 32]` (cùng chuỗi hex tương ứng làm `DEFAULT_CLUSTER_SECRET`) trong `crates/core-crypto`.
   - **Ràng buộc PSK vào TCP Handshake (`session.rs`):**
     - Bổ sung trường `psk_mac_hex: String` vào `HandshakeMessage` (tính bằng `HMAC-SHA256(psk, transcript)`).
     - Cập nhật `initiate_handshake`, `respond_handshake`, `PendingInitiatorHandshake::finish` (hoặc thêm hàm nhận `psk: &[u8; 32]` và hàm mặc định dùng `EMBEDDED_NETWORK_PSK`) để:
       1. Xác thực `psk_mac_hex` ngay khi nhận handshake — nếu máy lạ chung LAN kết nối vào cổng TCP `47822` mà không có đúng `EMBEDDED_NETWORK_PSK`, từ chối ngay lập tức (`SessionError::InvalidPskAuth`).
       2. Trộn `psk` vào đầu vào `derive_session_keys` (BLAKE3 KDF) cùng với X25519 shared secret và nonces để tạo khóa phiên AES-256-GCM.
     - Bổ sung unit test chứng minh: đúng PSK bắt tay & giải mã thành công; sai PSK thất bại ngay ở bước handshake.

2. **`crates/core-transfer` (`src/discovery.rs`, `src/engine.rs`, `src/protocol.rs`)**:
   - Truyền `psk: [u8; 32]` trong `EngineConfig` (mặc định `&EMBEDDED_NETWORK_PSK`) vào cả UDP Stealth Discovery (ký/verify beacon bằng HMAC-SHA256) và TCP `EncryptedStream` handshake.
   - Bật chế độ **`auto_trust_psk_peers: true`** mặc định trong `EngineConfig`:
     - Trong `PeerRegistry::upsert` và `refresh_trust_and_liveness`: khi `auto_trust_psk_peers == true`, mọi peer gửi beacon hợp lệ với đúng `EMBEDDED_NETWORK_PSK` tự động được đánh dấu `is_trusted = true`.
     - Trong `engine.rs` khi nhận `TransferOffer`: vì kết nối TCP đã vượt qua xác thực PSK + X25519 + Ed25519, nếu `auto_trust_psk_peers` và `auto_accept` đang bật thì **tự động chấp nhận nhận file và clipboard ngay lập tức** không cần ghép đôi PIN thủ công.
   - Giữ nguyên toàn bộ engine truyền song song 4 luồng TCP (chunk 4 MB, LZ4, BLAKE3, pre-allocate, resume, sanitize path).

3. **`src-tauri` (`src/state.rs`, `src/commands.rs`, `src/lib.rs`)**:
   - Bỏ chặn `if !state.check_license().is_licensed` trong `commands::send_paths` và `commands::send_clipboard`.
   - `AppState::check_license()` luôn trả về `is_licensed: true` (chế độ Portable Private Build, kèm `network_fingerprint` rút gọn 12 ký tự từ BLAKE3 của `EMBEDDED_NETWORK_PSK` để hiển thị kiểm chứng ở UI, tuyệt đối không lộ khóa gốc).
   - Đảm bảo `settings.auto_accept` mặc định là `true`.

4. **Frontend React (`src/App.tsx`, `src/components/SettingsView.tsx`)**:
   - `src/App.tsx`:
     - Bỏ hoàn toàn màn hình chặn `LicenseGate` khi khởi động $\rightarrow$ mở app là vào thẳng màn hình truyền file.
     - Tự động chọn ngay thiết bị Online đầu tiên tìm thấy trong mạng LAN để người dùng chỉ cần kéo-thả file là gửi luôn.
     - Hiển thị badge **Tự kết nối • E2EE (PSK + AES-256-GCM)** thay cho nút bắt buộc "Ghép đôi" trên các peer đã tự xác thực.
   - `src/components/SettingsView.tsx`:
     - Thay mục nạp `license.lic` / HWID bằng thẻ thông tin **Mạng riêng Portable (Zero-Setup)** hiển thị trạng thái mã hóa AES-256-GCM, PSK Fingerprint rút gọn và giữ lại các nút cài đặt hữu ích (Thư mục lưu file, Tự nhận file Auto-Accept, Tự chạy cùng Windows, Menu chuột phải Explorer).

5. **Đóng gói 1 file Portable duy nhất & cập nhật `LjruiDrop-Manager.bat`**:
   - Build bản Release nhúng sẵn toàn bộ frontend vào 1 file thực thi duy nhất bằng lệnh:
     ```powershell
     npx tauri build --no-bundle
     ```
     *(Quan trọng: dùng `npx tauri build --no-bundle` để kích hoạt feature `custom-protocol` của Tauri v2, nhúng `dist/` vào trong `target\release\ljruidrop.exe` thay vì gọi `localhost:1420`)*.
   - Copy `target\release\ljruidrop.exe` ra `D:\devprivateljrui\ljruidrop\release\ljruidrop.exe` để người dùng dễ lấy và copy sang máy PC.
   - Cập nhật `LjruiDrop-Manager.bat` cho gọn nhẹ phù hợp luồng Portable mới (chạy nhanh `release\ljruidrop.exe`, rebuild bản Portable 1 file, chạy dev mode, chạy test).

### 7.3. Lệnh kiểm chứng bắt buộc
1. `cargo test --workspace` (pass toàn bộ test cũ + test mới về PSK handshake & auto-trust).
2. `npm run build` (0 lỗi TypeScript).
3. `npx tauri build --no-bundle` tạo thành công `target\release\ljruidrop.exe` và copy ra `D:\devprivateljrui\ljruidrop\release\ljruidrop.exe`.
4. Kiểm tra `D:\devprivateljrui\ljruidrop\release\ljruidrop.exe` tồn tại, kích thước hợp lý (khoảng vài MB – dưới 25 MB).


---

## 8. Nâng cấp Giai đoạn 4: Chạy mượt cả Public/Private, Multi-NIC Broadcast, Nhập IP nhanh & Dọn nhẹ ổ đĩa

### 8.1. Tự động mở Windows Firewall cho cả Public & Private (1 lần bấm Yes duy nhất)
- **File:** `crates/platform-bridge/src/windows.rs`, `crates/platform-bridge/src/lib.rs`, `crates/platform-bridge/src/unix.rs`, `src-tauri/src/lib.rs`, `src-tauri/src/commands.rs`.
- Thêm vào trait `PlatformProvider`:
  - `check_firewall_ready(&self) -> bool`
  - `ensure_firewall_rules(&self) -> Result<bool, PlatformError>`
- **Triển khai Windows (`windows.rs`):**
  - `check_firewall_ready()`: chạy `netsh advfirewall firewall show rule name="LjruiDrop-Discovery-UDP-47821"` và `LjruiDrop-Transfer-TCP-47822` (dùng `CommandExt::creation_flags(0x08000000)` để ẩn hoàn toàn cửa sổ console). Kiểm tra cả 2 rule tồn tại và có bật cho `Public` (hoặc `Any` / `Domain,Private,Public`).
  - `ensure_firewall_rules()`: nếu `check_firewall_ready()` đã `true` $\rightarrow$ trả `Ok(true)` ngay lập tức, không làm phiền người dùng. Nếu chưa $\rightarrow$ gọi PowerShell (`CREATE_NO_WINDOW`) chạy `Start-Process netsh` hoặc 1 lệnh `cmd /c` duy nhất với `-Verb RunAs -WindowStyle Hidden -Wait` để xóa rule cũ và tạo mới 2 rule Inbound Allow với **`profile=any`**:
    - `LjruiDrop-Discovery-UDP-47821` (`protocol=UDP localport=47821 profile=any`)
    - `LjruiDrop-Transfer-TCP-47822` (`protocol=TCP localport=47822 profile=any`)
  - Khi khởi động app (`src-tauri/src/lib.rs`), gọi `ensure_firewall_rules()` trên một background thread sau khi mở cửa sổ (không chặn UI). Nếu user bấm Cancel UAC, app vẫn chạy bình thường và cung cấp command `ensure_firewall` để bấm lại từ UI.

### 8.2. Quét toàn bộ card mạng LAN thật (Multi-NIC Subnet Broadcast + Multicast + Unicast nhớ IP)
- **File:** `crates/core-transfer/Cargo.toml`, `crates/core-transfer/src/discovery.rs`, `crates/core-transfer/src/engine.rs`.
- Thêm dependency `if-addrs = "0.13"` vào `crates/core-transfer/Cargo.toml`.
- Viết helper `list_local_ipv4_interfaces() -> Vec<(Ipv4Addr, Ipv4Addr)>` (trả về cặp `(ip, broadcast_ip)` của tất cả interface IPv4 đang up, bỏ qua loopback `127.0.0.0/8` và link-local `169.254.0.0/16`).
- Viết helper `list_local_lan_ips() -> Vec<String>` để UI hiển thị IP LAN của máy hiện tại.
- Nâng cấp `spawn_discovery`:
  - Socket UDP receiver join thêm nhóm Multicast `239.255.47.82` trên từng interface IPv4 (best-effort, bỏ qua lỗi nếu interface không hỗ trợ).
  - Mỗi chu kỳ 2 giây (và ngay khi gọi `trigger_rescan()` qua `tokio::sync::Notify`): gửi gói beacon đã ký `EMBEDDED_NETWORK_PSK` tới:
    1. Địa chỉ **subnet broadcast** của từng card mạng IPv4 thật (ví dụ `192.168.1.255:47821`, `192.168.0.255:47821`...),
    2. `255.255.255.255:47821`,
    3. Multicast `239.255.47.82:47821`,
    4. Unicast tới tất cả IP đã lưu trong `recent_peers.json` (giúp tự nối lại tức thì ở lần mở sau kể cả khi router chặn hoàn toàn Broadcast/Multicast).
  - Khi nhận được beacon hợp lệ từ 1 peer mới, tự động lưu IP đó vào `recent_peers.json` (tối đa 16 IP gần nhất).

### 8.3. Kết nối trực tiếp bằng IP (Fallback) + Nâng cấp tiện lợi trên UI
- **Backend (`crates/core-transfer/src/engine.rs`, `src-tauri/src/commands.rs`):**
  - Thêm `TransferEngine::connect_direct_ip(&self, ip_input: &str) -> Result<PeerInfo, TransferError>`:
    - Parse `ip` hoặc `ip:port` (mặc định port `47822`).
    - Mở kết nối TCP trực tiếp + bắt tay PSK (`EncryptedStream::connect_and_handshake`) để xác thực đúng máy chạy LjruiDrop cùng `EMBEDDED_NETWORK_PSK` (hoặc gửi probe message nhỏ / UDP unicast beacon + chờ phản hồi). Thêm message nhẹ `WireMessage::Ping { device_id, device_name, tcp_port }` và `WireMessage::Pong { device_id, device_name, tcp_port }` trong `protocol.rs` & `engine.rs` để `connect_direct_ip` xác thực PSK + lấy đúng tên máy và `device_id` thật ngay lập tức (< 50ms) mà không cần đợi UDP!
    - Lưu IP vào `recent_peers.json`, đăng ký ngay vào `PeerRegistry` với `is_trusted = true, online = true` và phát sự kiện `PeersUpdated`.
  - Thêm Tauri commands:
    - `get_local_ips() -> Vec<String>`
    - `connect_direct_ip(ip: String) -> Result<PeerInfo, String>`
    - `rescan_peers() -> Result<(), String>`
    - `get_firewall_status() -> bool`
    - `ensure_firewall() -> Result<bool, String>`
- **Frontend (`src/App.tsx`, `src/components/SettingsView.tsx`):**
  - **Sidebar trái:**
    - Ngay dưới tên máy hiện tại, hiển thị **IP LAN của máy này** (ví dụ `192.168.1.12`) kèm nút Copy 1 chạm để nhìn là biết ngay không cần mở `ipconfig`.
    - Trên tiêu đề danh sách thiết bị, thêm nút **Quét lại** (icon `RefreshCw`) gọi `rescan_peers`.
    - Ngay dưới danh sách thiết bị, thêm ô **Kết nối nhanh bằng IP** gọn gàng (`placeholder="Nhập IP máy kia, vd 192.168.1.15"`) + nút kết nối (hỗ trợ nhấn Enter).
  - **Tab Cài đặt (`SettingsView.tsx`):**
    - Hiển thị trạng thái **Windows Firewall (Public & Private)** (Xanh = Đã mở, Vàng = Chưa mở kèm nút 1 bấm *"Mở Firewall ngay"*).

### 8.4. Dọn sạch file rác làm nhẹ máy (thực hiện sau khi build & verify xong)
1. Xóa các file/thư mục cũ không còn dùng:
   - `D:\devprivateljrui\ljruidrop\.agy_prompt.txt`
   - `D:\devprivateljrui\ljruidrop\private-keys\dev-license.lic` (TUYỆT ĐỐI giữ nguyên `private-keys\network.key`, `master.key`, `public.key`)
   - `D:\devprivateljrui\ljruidrop\src-tauri\nsis` (thư mục hook NSIS cũ)
   - `D:\devprivateljrui\ljruidrop\scripts` (không còn cần script Firewall riêng)
   - Dọn bỏ khối `"nsis"` thừa trong `src-tauri\tauri.conf.json`.
   - Cập nhật lại `LjruiDrop-Manager.bat` bỏ mục gọi `scripts\setup-firewall.ps1` (vì app tự mở Firewall rồi).
2. **Kiểm chứng trước khi dọn `target\`:**
   - Chạy `cargo test --workspace` (bao gồm unit test mới cho `Ping/Pong` direct IP connect & `list_local_ipv4_interfaces`).
   - Chạy `npm run build`.
   - Chạy `npx tauri build --no-bundle` và copy `target\release\ljruidrop.exe` đè lên `D:\devprivateljrui\ljruidrop\release\ljruidrop.exe`.
   - Xác nhận `release\ljruidrop.exe` tồn tại và hợp lệ.
3. **Giải phóng ~11 GB ổ đĩa:**
   - Sau khi đã copy thành công `release\ljruidrop.exe`, chạy **`cargo clean`** để xóa toàn bộ thư mục `target\` (~11.2 GB).
   - Báo cáo lại dung lượng thư mục dự án trước và sau khi dọn.


---

## 9. Sửa lỗi Giai đoạn 5: Chống Router Multicast NAT ghi đè IP (`192.168.1.1`) & Nới dung sai đồng hồ

### 9.1. Nguyên nhân gốc đã xác minh trên LAN thật
- Khi 2 máy (`192.168.1.34` và `192.168.1.205`) chạy cùng mạng, Router chuyển tiếp gói Multicast (`239.255.47.82`) nhưng NAT địa chỉ nguồn về IP Router (`192.168.1.1`).
- `discovery.rs` hiện gọi `reg.upsert(beacon, addr.ip(), now)` và `recent.record(addr.ip())` theo IP nguồn của gói UDP $\rightarrow$ IP thật `192.168.1.205` bị ghi đè thành `192.168.1.1`, làm lỗi kết nối TCP (`os error 10061`).
- Ngoài ra `MAX_CLOCK_SKEW_SECS = 30` quá gắt với đồng hồ Windows thực tế (lệch nhẹ 1–2 phút đã làm rớt discovery).

### 9.2. Thay đổi chi tiết theo file
1. **`crates/core-crypto/src/stealth.rs`**:
   - Nới `MAX_CLOCK_SKEW_SECS` từ `30` lên `300` (5 phút).
   - Thêm trường `#[serde(default)] pub advertised_ips: Vec<String>` vào `DiscoveryBeacon` (nằm trong payload đã ký HMAC-SHA256 bằng `EMBEDDED_NETWORK_PSK`, không thể bị giả mạo).
   - Cập nhật unit tests trong `stealth.rs` cho `MAX_CLOCK_SKEW_SECS = 300` và `advertised_ips`.
2. **`crates/core-transfer/src/discovery.rs`**:
   - Trong Task 1 (`spawn_discovery`), điền `advertised_ips: list_local_lan_ips()` vào `DiscoveryBeacon`.
   - Viết hàm `pub fn resolve_peer_ip(packet_src: IpAddr, advertised_ips: &[String], local_ifaces: &[(Ipv4Addr, Ipv4Addr)]) -> IpAddr`:
     - Lọc danh sách IPv4 hợp lệ (không loopback/link-local/unspecified/multicast) từ `advertised_ips`.
     - Nếu `packet_src` nằm trong danh sách hợp lệ đó $\rightarrow$ trả về `packet_src` (gói đi trực tiếp từ máy kia).
     - Nếu `packet_src` KHÔNG nằm trong danh sách (tức bị Router NAT thành `192.168.1.1`) $\rightarrow$ ưu tiên IP trong `advertised_ips` cùng subnet với 1 card mạng local trong `local_ifaces` (so sánh `(ip & mask) == (local_ip & mask)` hoặc cùng broadcast/24); nếu không khớp subnet nào thì lấy IP hợp lệ đầu tiên trong `advertised_ips`.
     - Chỉ fallback về `packet_src` khi `advertised_ips` rỗng.
   - Trong Task 2 (`spawn_discovery`), tính `let resolved_ip = resolve_peer_ip(addr.ip(), &beacon.advertised_ips, &list_local_ipv4_interfaces());` rồi dùng `resolved_ip` cho cả `reg.upsert(beacon, resolved_ip, now)` và `recent.record(resolved_ip)`.
   - Bổ sung unit tests cho `resolve_peer_ip` (case Router NAT `192.168.1.1` vs `advertised_ips = ["192.168.1.205"]`, case multi-NIC chọn đúng subnet local, case `advertised_ips` rỗng fallback `packet_src`).
3. **Dọn file `recent_peers.json` cũ trên máy hiện tại (nếu chứa `192.168.1.1`)** và rebuild bản Portable:
   - Nếu `ljruidrop.exe` đang chạy ở tray, dừng process `ljruidrop` trước khi ghi đè `release\ljruidrop.exe`.
   - Chạy `cargo test --workspace` (đảm bảo tất cả tests pass).
   - Chạy `npx tauri build --no-bundle` và copy `target\release\ljruidrop.exe` đè lên `D:\devprivateljrui\ljruidrop\release\ljruidrop.exe` (xác thực SHA-256).
   - Chạy `cargo clean` ngay sau khi copy xong để giữ thư mục dự án nhẹ (~172 MB).


---

## 10. Đợt 1 (v1.1): Trải nghiệm "vô hình" hằng ngày (Live Clipboard Sync, Global Hotkey, Native Toast, Quick Note/Link)

### 10.1. Đồng bộ Clipboard tự động 2 chiều (Live Clipboard Sync)
- **Settings (`src-tauri/src/state.rs`, `src/types.ts`):**
  - Thêm `#[serde(default)] pub live_clipboard_sync: bool` (mặc định `false` để tránh gửi nhầm lúc mới mở, bật 1 chạm trong Cài đặt hoặc System Tray).
  - Thêm `#[serde(default = "default_true")] pub sound_notifications: bool` và `#[serde(default = "default_true")] pub desktop_notifications: bool`.
- **Backend Watcher (`src-tauri/src/lib.rs`, `src-tauri/src/state.rs`):**
  - Lưu `last_clipboard_hash: Arc<Mutex<Option<[u8; 32]>>>` trong `AppState`.
  - Khi nhận clipboard từ peer (`TransferEvent::ClipboardReceived`), trước khi gọi `write_clipboard_payload`, ghi BLAKE3 hash của `(mime, data)` vào `last_clipboard_hash` để **chống echo-loop** tuyệt đối.
  - Chạy background task kiểm tra clipboard mỗi `600ms` khi `live_clipboard_sync == true`:
    - Đọc payload qua `read_clipboard_payload()` (giới hạn kích thước tự đồng bộ tối đa `8 MB` để không gây lag).
    - Tính BLAKE3 hash; nếu khác `last_clipboard_hash` $\rightarrow$ cập nhật hash và tự gửi tới tất cả peer đang `online && is_trusted` (ưu tiên peer đang chọn hoặc toàn bộ peer online).
  - Thêm mục bật/tắt nhanh **"Đồng bộ Clipboard 2 chiều"** ngay trong menu System Tray.

### 10.2. Phím tắt toàn cục (Global Hotkey)
- Thêm `tauri-plugin-global-shortcut = "2"` vào `src-tauri/Cargo.toml` và đăng ký trong `src-tauri/src/lib.rs` (xử lý hoàn toàn ở Rust, best-effort không làm crash app nếu phím bị app khác chiếm):
  - `Ctrl + Shift + D`: Bắn nhanh Clipboard hiện tại tới peer đang chọn (hoặc peer Online đầu tiên) kèm thông báo kết quả.
  - `Ctrl + Shift + L`: Hiện / ẩn nhanh cửa sổ chính LjruiDrop.
- Hiển thị bảng gợi ý phím tắt trong `SettingsView.tsx`.

### 10.3. Thông báo Windows Native Toast & Âm thanh nhẹ
- Thêm `tauri-plugin-notification = "2"` (cùng quyền `"notification:default"` trong `src-tauri/capabilities/default.json`) hoặc gửi Native Windows Toast từ Rust khi app đang ẩn dưới Tray và vừa nhận xong file / Quick Note / Clipboard (tuân theo `settings.desktop_notifications`).
- Thêm âm thanh thông báo nhẹ (Web Audio API synth nhẹ trong React không cần file mp3, tuân theo `settings.sound_notifications`).

### 10.4. Gửi nhanh Ghi chú / Link (Quick Note / Link)
- **Protocol (`crates/core-transfer/src/protocol.rs`, `crates/core-transfer/src/engine.rs`):**
  - Thêm `WireMessage::QuickText { transfer_id: String, sender_device_id: String, sender_name: String, text: String, timestamp: u64 }` và `WireMessage::QuickTextAck { transfer_id: String }`.
  - Thêm `TransferEvent::QuickTextReceived { transfer_id, peer_id, peer_name, text, timestamp }` và hàm `TransferEngine::send_quick_text(&self, peer_id: &str, text: String)`.
  - Ghi nhận vào `TransferHistoryItem` (`is_clipboard: true` hoặc thêm trường `quick_text: Option<String>`).
- **Tauri & UI (`src-tauri/src/commands.rs`, `src/App.tsx`):**
  - Thêm command `send_quick_text(peer_id: String, text: String)` và `open_external_url(url: String)` (chỉ cho phép `http://` và `https://`).
  - Thêm khung **Gửi nhanh Ghi chú / Link** gọn gàng trong tab Truyền dữ liệu + hộp hiển thị ghi chú vừa nhận có nút **Copy 1 chạm** và **Mở Link** (nếu nội dung chứa URL `http(s)://`).

---

## 11. Đợt 2 (v1.2): Thao tác file lớn & giao diện chuyên nghiệp (Floating Drop Bubble, Pause/Resume, Bandwidth Cap, History Pro)

### 11.1. Mini Floating Drop Bubble (Bong bóng thả file nổi)
- **Tauri Window (`src-tauri/src/lib.rs`, `src-tauri/src/commands.rs`, `src-tauri/capabilities/default.json`):**
  - Cập nhật `capabilities/default.json` cho phép `"windows": ["main", "dropzone"]`.
  - Thêm setting `#[serde(default)] pub floating_bubble_enabled: bool` và command `toggle_floating_bubble(enabled: bool)`.
  - Tạo cửa sổ phụ `"dropzone"` với `WebviewUrl::App("index.html?mode=dropzone".into())`, `decorations(false)`, `transparent(true)`, `always_on_top(true)`, `skip_taskbar(true)`, `resizable(false)`, kích thước `148x148`, `drag_drop_enabled(true)`.
  - Thêm tùy chọn bật/tắt **Bong bóng thả file nổi** trong System Tray và `SettingsView.tsx`.
- **Frontend (`src/components/DropBubble.tsx`, `src/main.tsx`):**
  - Khi URL có `?mode=dropzone`, render component `DropBubble`: hình tròn/viên thuốc kính mờ (glassmorphism), hiển thị tên máy đích online hiện tại, hỗ trợ kéo cửa sổ bằng `data-tauri-drag-region`, lắng nghe native drag-drop Tauri v2 để thả file/folder vào là gọi `send_paths` ngay lập tức, bấm đúp để mở cửa sổ chính.

### 11.2. Tạm dừng / Tiếp tục (Pause / Resume), Giới hạn băng thông & Tự dọn rác `.part`
- **Engine (`crates/core-transfer/src/engine.rs`):**
  - Thêm `TransferStatus::Paused` vào enum `TransferStatus` (cập nhật cả `src/types.ts`).
  - Trong `ActiveTransferControl`, bổ sung `paused: Arc<AtomicBool>` và `pause_notify: Arc<Notify>`.
  - Thêm `TransferEngine::pause_transfer(&self, transfer_id: &str)` và `TransferEngine::resume_transfer(&self, transfer_id: &str)` + expose Tauri commands `pause_transfer`, `resume_transfer`.
  - Thêm `max_bandwidth_mbps: Arc<AtomicU64>` (0 = Không giới hạn) trong `TransferEngine` & `AppSettings`: khi `> 0`, tính toán độ trễ token-bucket theo kích thước chunk đang gửi để ghìm tốc độ đúng mức người dùng chọn (`Unlimited`, `10`, `25`, `50`, `100` MB/s).
  - Thêm `cleanup_stale_part_files(download_dir: &Path, max_age_days: u64)` chạy tự động lúc khởi động engine để xóa các file `.ljruidrop.part` và `.ljruidrop.meta` cũ hơn 7 ngày.
  - Thêm `#[serde(default)] pub organize_by_date: bool` trong `AppSettings` + `TransferEngine`: khi bật, tự lưu file nhận vào thư mục con `YYYY-MM-DD` trong `download_dir`.

### 11.3. Nâng cấp tab Lịch sử (`HistoryView.tsx`, `commands.rs`)
- Thêm command `open_file(path: String)` (mở trực tiếp file bằng ứng dụng mặc định Windows, chạy ẩn console).
- Thêm command `get_image_thumbnail(path: String) -> Result<Option<String>, String>`: kiểm tra đuôi ảnh (`png`, `jpg`, `jpeg`, `webp`, `gif`) và dung lượng `<= 5 MB`, trả về chuỗi `data:image/...;base64,...` (dùng crate `base64 = "0.22"`).
- Trong `HistoryView.tsx`:
  - Hiện ảnh thumbnail sắc nét cho các mục là ảnh.
  - Bấm trực tiếp vào tên file để mở file, giữ nút **Mở thư mục** bên cạnh, thêm thanh tìm kiếm nhanh lịch sử và nút **Xóa lịch sử**.

---

## 12. Đợt 3 (v1.3): Đa thiết bị & Tự động hóa (Web Drop qua mã QR & LAN Self-Update)

### 12.1. Web Drop qua mã QR (Gửi/Nhận file với Điện thoại / Tablet không cần cài app)
- **Firewall (`crates/platform-bridge/src/windows.rs`):**
  - Mở thêm rule `LjruiDrop-WebDrop-TCP-47823` (`protocol=TCP localport=47823 profile=any`) trong `ensure_firewall_rules()` và kiểm tra trong `check_firewall_ready()`.
- **Web Drop Server (`src-tauri/src/web_drop.rs`, `src-tauri/Cargo.toml`):**
  - Thêm `qrcode = "0.14"` và `base64 = "0.22"` vào `src-tauri/Cargo.toml`.
  - Viết server HTTP/1.1 thuần `tokio::net::TcpListener` gọn nhẹ (cổng `47823`, tự fallback cổng trống nếu bận) — chỉ chạy khi người dùng bật **Chia sẻ qua QR** và tắt ngay khi đóng popup:
    - Sinh `session_token` ngẫu nhiên 128-bit (hex), mọi endpoint đều yêu cầu khớp `?token=<session_token>`.
    - `GET /?token=...`: Trả về trang web Dark-mode tối ưu cho điện thoại/tablet (không cần thư viện ngoài) gồm 2 khu vực:
      1. **Gửi file lên PC:** Chọn nhiều ảnh/video/file từ điện thoại, gửi thẳng bằng `POST /upload?token=...&name=<encoded_name>` (streaming trực tiếp xuống ổ đĩa `download_dir` theo từng buffer 64 KB, chịu được video hàng GB không tốn RAM, hiển thị thanh tiến trình % ngay trên điện thoại và ghi vào Lịch sử trên PC).
      2. **Tải file từ PC về điện thoại:** Danh sách file người dùng đã chọn chia sẻ trên PC (`GET /api/files?token=...`, `GET /download/<idx>?token=...`).
  - Sinh ảnh QR dạng SVG bằng crate `qrcode` cho URL `http://<lan_ip>:<port>/?token=<token>`.
  - Expose commands: `start_web_drop(shared_paths: Vec<String>) -> Result<WebDropSessionInfo, String>`, `stop_web_drop()`, `add_web_drop_files(paths: Vec<String>) -> Result<Vec<WebDropFile>, String>`.
- **Frontend (`src/components/WebDropModal.tsx`, `src/App.tsx`):**
  - Thêm nút **Chia sẻ QR (Điện thoại)** trên thanh công cụ chính.
  - Modal hiển thị mã QR sắc nét, đường dẫn LAN (có nút Copy), danh sách file đang mở cho điện thoại tải về (kèm nút **+ Thêm file chia sẻ**), và thông báo trực tiếp mỗi khi điện thoại gửi file lên.

### 12.2. Tự động cập nhật ngang hàng (LAN Self-Update)
- **Protocol & Engine (`crates/core-transfer/src/protocol.rs`, `crates/core-transfer/src/engine.rs`):**
  - Thêm trường `#[serde(default)] pub is_app_update: bool` và `#[serde(default)] pub update_version: Option<String>` và `#[serde(default)] pub update_sha256: Option<String>` vào `WireMessage::TransferOffer` (tái sử dụng 100% luồng truyền song song mã hóa AES-256-GCM + BLAKE3 hiện có!).
  - Khi nhận `TransferOffer` có `is_app_update == true`:
    - Bắt buộc xác thực kết nối đã qua PSK + E2EE.
    - Lưu tạm thành `ljruidrop.update.exe` trong thư mục chứa `current_exe()` (hoặc `app_data_dir` nếu không có quyền ghi).
    - Kiểm tra SHA-256 khớp tuyệt đối với `update_sha256`.
    - Phát sự kiện `TransferEvent::AppUpdateReady { peer_name, version, staged_path, sha256 }` lên UI.
- **Tauri Commands (`src-tauri/src/commands.rs`, `src-tauri/src/lib.rs`):**
  - `push_self_update(peer_id: String)`: đọc `std::env::current_exe()`, tính SHA-256, gửi sang `peer_id` với cờ `is_app_update = true` và `version = env!("CARGO_PKG_VERSION")`.
  - `apply_staged_update(staged_path: String)`: trên Windows tạo script cập nhật tạm (`cmd /C ping 127.0.0.1 -n 2 >nul & move /Y "<staged>" "<current_exe>" & start "" "<current_exe>"`) chạy ẩn (`CREATE_NO_WINDOW`) rồi thoát tiến trình hiện tại để tự thay thế và mở lại bản mới.
- **UI (`src/components/SettingsView.tsx`, `src/App.tsx`):**
  - Trong tab Cài đặt, mục **Cập nhật ngang hàng (LAN Self-Update)** hiển thị phiên bản hiện tại (`v1.3.0`) và nút **"Đẩy bản cập nhật sang máy đang chọn"**.
  - Khi máy nhận tải xong bản cập nhật, hiện popup xác nhận **"Cập nhật lên vX.Y.Z & Khởi động lại ngay"**.

### 12.3. Nâng phiên bản & Kiểm chứng hoàn thiện toàn bộ 3 đợt
1. Nâng phiên bản trong `Cargo.toml`, `package.json`, và `src-tauri/tauri.conf.json` lên **`1.3.0`**.
2. Chạy `cargo test --workspace` — bổ sung unit test cho:
   - `QuickText` roundtrip & `Pause/Resume` & `cleanup_stale_part_files` trong `core-transfer`,
   - `WebDrop` token validation & QR SVG generation,
   - `check_firewall_ready` cập nhật thêm port `47823`.
3. Chạy `npm run build` (0 lỗi TypeScript / Vite).
4. Dừng tiến trình `ljruidrop.exe` đang chạy (nếu có), build bản Portable Release bằng `npx tauri build --no-bundle`, copy & đối chiếu SHA-256 ra **`D:\devprivateljrui\ljruidrop\release\ljruidrop.exe`**.
5. Chạy **`cargo clean`** sau khi copy xong để giữ thư mục dự án nhẹ (~175 MB).
