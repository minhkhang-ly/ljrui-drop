# PLAN.md — LjruiDrop v1.4.1: Seamless In-App Auto-Update, Windows NSIS Installer, First-Run Setup Wizard & New App Icon

## 1. Mục tiêu
1. **Sửa triệt để In-App Auto-Update (1 chạm, không còn lỗi để lại `ljruidrop.update.exe`):**
   - Bấm cập nhật ngay tại giao diện → tải file kèm thanh tiến trình → xác thực SHA-256 → **tự động đóng app, chờ PID thoát hẳn, ghi đè `ljruidrop.exe` (có vòng lặp retry & fallback UAC nếu cài ở thư mục hệ thống), và tự mở lại app mới** mà không bắt người dùng bấm thêm modal hay tự mở file tải về.
2. **Bộ cài đặt Windows chuyên nghiệp (NSIS Setup `.exe`) + Trình thiết lập lần đầu (First-Run Setup Wizard):**
   - Đóng gói bộ cài đặt chuẩn Windows (`LjruiDrop_1.4.1_x64-setup.exe`) cho phép người dùng chọn **thư mục cài đặt ứng dụng**, tự tạo Desktop/Start Menu shortcut và Uninstaller.
   - Bổ sung màn hình **Thiết lập lần đầu (Onboarding Wizard)** khi mở app lần đầu tiên sau khi cài đặt để hỏi người dùng chọn **thư mục lưu tệp nhận về (`download_dir`)**, tùy chọn phân loại theo ngày, tự khởi động cùng Windows và menu chuột phải.
3. **Cập nhật Avatar/Icon mới từ `picture/logo-ljruidrop.png`:**
   - Sinh lại toàn bộ bộ icon Tauri (`src-tauri/icons/*`, bao gồm `icon.ico` cho `.exe`, bộ cài NSIS và System Tray) và cập nhật `public/logo-ljruidrop.png`.
4. **Cập nhật phiên bản `1.4.1` & đẩy code lên Git (`origin main`).**

---

## 2. Phân tích nguyên nhân gốc (Root Cause)
- **Lỗi update không tự thay thế file cũ:** Tại `src-tauri/src/commands.rs` (dòng 717–725), `apply_staged_update` đang chạy:
  ```bat
  ping 127.0.0.1 -n 2 >nul & move /Y "<staged>" "<current>" & start "" "<current>"
  ```
  - `ping -n 2` chỉ chờ ~1 giây, chưa kịp để Tauri + WebView2 thoát và nhả khóa file `ljruidrop.exe` → `move /Y` thất bại, để lại `release/ljruidrop.update.exe` khiến người dùng phải tự bấm vào file mới.
  - Ngoài ra `move /Y` không xử lý được trường hợp khác ổ đĩa (khi fallback sang `%APPDATA%`) hoặc thư mục cần quyền Admin (`Program Files`).
- **Trải nghiệm update 2 bước gây khó chịu:** Tại `src/App.tsx` (dòng 612–629) và `src-tauri/src/commands.rs` (dòng 662), sau khi tải bản GitHub về, app lại bật `AppUpdateModal` bắt người dùng xác nhận lần thứ 2 thay vì áp dụng và khởi động lại ngay.
- **Thiếu bộ cài đặt chuyên nghiệp:** `LjruiDrop-Manager.bat` chỉ build `--no-bundle` (portable), `tauri.conf.json` chưa cấu hình `bundle.windows.nsis`, và app chưa có màn hình Onboarding hỏi thư mục lưu file khi mới cài.

---

## 3. Kế hoạch triển khai chi tiết

### Phần A: Cập nhật Icon / Avatar mới
1. **Tạo bộ icon Tauri từ `picture/logo-ljruidrop.png`:**
   - Chạy lệnh: `npx tauri icon picture/logo-ljruidrop.png` để cập nhật toàn bộ `src-tauri/icons/*` (`icon.ico`, `32x32.png`, `128x128.png`, `128x128@2x.png`, `icon.icns`, `Square*Logo.png`).
2. **Cập nhật logo hiển thị trên UI (`public/logo-ljruidrop.png`):**
   - Copy/resize `picture/logo-ljruidrop.png` sang `public/logo-ljruidrop.png` (nếu có công cụ resize hoặc dùng PowerShell `System.Drawing` resize về `512x512` PNG để giảm dung lượng từ 4.2MB xuống <300KB; fallback copy trực tiếp nếu không resize được).
3. **Dọn file rác:** Xóa `release/ljruidrop.update.exe` còn sót từ lần update lỗi trước.

### Phần B: Sửa triệt để In-App Auto-Update (1 chạm)
1. **`src-tauri/src/github_update.rs` (dòng 146–157):**
   - Khi lọc asset `.exe` từ GitHub Release để auto-update tại giao diện:
     - Ưu tiên chính xác `ljruidrop.exe`.
     - Nếu fallback tìm `.exe` khác, **bỏ qua** các file có tên chứa `setup` hoặc `installer` (tránh tải nhầm bộ cài NSIS thay vì binary `ljruidrop.exe`).
2. **`src-tauri/src/commands.rs`:**
   - **`download_github_update` (dòng 637–664):** Bỏ dòng `let _ = app.emit("ljruidrop://app-update-ready", payload.clone());` để không tự bật `AppUpdateModal` (modal chỉ dành cho LAN Self-Update do máy khác đẩy sang).
   - **`apply_staged_update` (dòng 687–735):** Viết lại hoàn toàn cơ chế tự thay thế trên Windows:
     - Lấy `let pid = std::process::id();`
     - Tạo file script PowerShell tạm trong `std::env::temp_dir().join(format!("ljruidrop-updater-{}.ps1", pid))` (UTF-8).
     - Nội dung script PowerShell thực hiện tuần tự:
       1. `Wait-Process -Id $TargetPid -Timeout 15 -ErrorAction SilentlyContinue` (chờ tiến trình Tauri cũ thoát hẳn).
       2. Vòng lặp tối đa 30 lần (mỗi lần `Start-Sleep -Milliseconds 300`):
          - Thử `Copy-Item -LiteralPath $Staged -Destination $Current -Force -ErrorAction Stop`.
          - Nếu thành công: xóa `$Staged`, thoát vòng lặp.
          - Nếu lỗi `UnauthorizedAccessException` (cài ở `Program Files`): gọi 1 lần `Start-Process powershell -Verb RunAs -WindowStyle Hidden -Wait -ArgumentList ...` để copy có quyền Admin, rồi thoát vòng lặp.
       3. Đợi `Start-Sleep -Milliseconds 400`, khởi chạy lại app mới: `Start-Process -FilePath $Current`.
       4. Dọn dẹp chính file script tạm (`Remove-Item -LiteralPath $MyInvocation.MyCommand.Path -Force -ErrorAction SilentlyContinue`).
     - Spawn `powershell.exe` với `["-NoProfile", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-File", &script_path]` và `.creation_flags(CREATE_NO_WINDOW)`.
     - Gọi `app.exit(0);` ngay sau khi spawn thành công.
3. **`src/App.tsx` (dòng 612–653, 789–797) & `src/components/SettingsView.tsx` (dòng 341–373):**
   - Trong `handleDownloadGithubUpdate()` (`src/App.tsx`):
     - Sau khi `invoke<AppUpdateReadyEvent>("download_github_update", ...)` hoàn tất & xác thực SHA-256 thành công:
     - KHÔNG gọi `setPendingUpdate(ready)` nữa.
     - Set trạng thái `applyingUpdate = true`, hiện toast `"Đã xác thực SHA-256 vX.Y.Z — đang cài đặt & khởi động lại..."`, và **gọi thẳng** `await invoke("apply_staged_update", { stagedPath: ready.staged_path })`.
   - Tại nút pill cập nhật góc trên (`src/App.tsx` dòng 789–797): hiển thị rõ `"Cập nhật v{latest}"` (khi bấm sẽ mở tab Settings hoặc nếu đang tải thì hiển thị phần trăm `%`).
   - Tại `SettingsView.tsx`: truyền thêm prop `applyingUpdate: boolean` để khi vừa tải xong nút đổi chữ thành `"Đang cài đặt & khởi động lại..."` và giữ thanh tiến trình ở 100% cho tới khi app tự tắt & mở lại bản mới.

### Phần C: Bộ cài đặt NSIS chuyên nghiệp & First-Run Setup Wizard
1. **`src-tauri/tauri.conf.json`:**
   - Bump `"version": "1.4.1"`.
   - Cập nhật khối `"bundle"`:
     ```json
     "bundle": {
       "active": true,
       "targets": ["nsis"],
       "icon": [
         "icons/32x32.png",
         "icons/128x128.png",
         "icons/128x128@2x.png",
         "icons/icon.icns",
         "icons/icon.ico"
       ],
       "windows": {
         "nsis": {
           "installerIcon": "icons/icon.ico",
           "installMode": "currentUser",
           "languages": ["English"],
           "displayLanguageSelector": false
         }
       }
     }
     ```
     *(Ghi chú: Tauri v2 NSIS template mặc định hiển thị đầy đủ trang chọn thư mục cài đặt `Choose Install Location`, tạo shortcut Desktop/Start Menu và đăng ký Uninstall trong Windows. Dùng `currentUser` giúp người dùng cài tự do vào bất kỳ thư mục nào và auto-update 1 chạm không bị UAC làm phiền.)*
2. **Trạng thái `onboarding_completed` (`src-tauri/src/state.rs` & `src/types.ts`):**
   - `src-tauri/src/state.rs` (dòng 26–46): Thêm field vào `AppSettings`:
     ```rust
     #[serde(default = "default_true")]
     pub onboarding_completed: bool,
     ```
     - Khi `settings.json` **đã tồn tại** (người dùng cũ nâng cấp lên): `default_true` tự động là `true` → không làm phiền.
     - Khi `settings.json` **chưa tồn tại** (người dùng mới cài đặt lần đầu, dòng 384–396): khởi tạo `onboarding_completed: false` → tự động mở Setup Wizard!
   - `src/types.ts` (dòng 118–130): Thêm `onboarding_completed: boolean;` vào `AppSettings`.
3. **Component `src/components/OnboardingWizard.tsx` (tạo mới):**
   - Thiết kế đồng bộ giao diện Obsidian Precision (dark glass panel, có logo mới `/logo-ljruidrop.png`, tiêu đề `"Chào mừng đến với LjruiDrop"`).
   - Cho phép thiết lập ngay trong 1 màn hình gọn gàng, chuyên nghiệp:
     - **Thư mục lưu tệp nhận về (`download_dir`)**: hiển thị đường dẫn mặc định + nút `"Chọn thư mục..."` dùng dialog chọn folder native (`open({ directory: true })`).
     - **Phân loại tệp theo ngày (`organize_by_date`)**: toggle gọn gàng (tự tạo thư mục `YYYY-MM-DD`).
     - **Tự động khởi động cùng Windows (`auto_start`)** & **Menu chuột phải Windows Explorer (`context_menu_enabled`)**.
     - **Tự động lưu tệp từ thiết bị chung mạng (`auto_accept`)**.
   - Nút **"Hoàn tất & Bắt đầu sử dụng"** gọi `onComplete(nextSettings)` → lưu `settings.json` với `onboarding_completed: true`.
4. **Tích hợp vào `src/App.tsx`:**
   - Khi `settings && !settings.onboarding_completed`, render `<OnboardingWizard ... />` overlay lên trên giao diện chính cho đến khi người dùng hoàn tất thiết lập.
5. **Cập nhật `LjruiDrop-Manager.bat` & bump version:**
   - Bump `version = "1.4.1"` trong `Cargo.toml` và `"version": "1.4.1"` trong `package.json`.
   - Cập nhật `LjruiDrop-Manager.bat` để hỗ trợ build cả **NSIS Installer** (`npx tauri build --bundles nsis`) và copy:
     - `target\release\bundle\nsis\LjruiDrop_1.4.1_x64-setup.exe` → `release\LjruiDrop-Setup.exe`
     - `target\release\ljruidrop.exe` → `release\ljruidrop.exe`
     - Tự tạo `release\ljruidrop.exe.sha256` để sẵn sàng upload lên GitHub Releases.

---

## 4. Phạm vi KHÔNG được đụng tới
- Không thay đổi giao thức mã hóa, bắt tay X25519/Ed25519/PSK hay logic truyền file trong `crates/core-crypto` và `crates/core-transfer`.
- Không thay đổi logic Web Drop QR (`src-tauri/src/web_drop.rs`) và Clipboard RAM history.
- Không commit các file tạm/rác (`agy_result.txt`, `agy_error.txt`, `release/ljruidrop.update.exe`, `private-keys/*`).

---

## 5. Lệnh kiểm tra, build & cập nhật Git
1. Sinh lại icon:
   ```powershell
   npx tauri icon picture/logo-ljruidrop.png
   ```
2. Kiểm tra unit test & frontend build:
   ```powershell
   cargo test --workspace
   npm run build
   ```
3. Build bộ cài đặt NSIS & file portable:
   ```powershell
   npx tauri build --bundles nsis
   ```
   Copy `target\release\ljruidrop.exe` → `release\ljruidrop.exe`, tính SHA-256 ghi vào `release\ljruidrop.exe.sha256`, và copy file `*-setup.exe` → `release\LjruiDrop-Setup.exe`.
4. Kiểm tra `git status` và commit + push lên GitHub:
   ```powershell
   git add -A
   git status
   git commit -m "Release v1.4.1: 1-click in-app auto-update, NSIS installer, first-run setup wizard & updated app icon"
   git push origin main
   ```
