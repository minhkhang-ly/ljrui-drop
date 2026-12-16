<p align="center">
  <img src="public/logo-ljruidrop.png" alt="LjruiDrop Logo" width="140" height="140" />
</p>

<h1 align="center">LjruiDrop</h1>

<p align="center">
  Encrypted LAN file, clipboard, and quick-note transfer tool built with Rust and Tauri v2.<br/>
  Single-file Windows portable executable with zero setup, end-to-end encryption, and multi-gigabit LAN throughput.
</p>

---

## Overview

LjruiDrop moves large files, folders, screenshots, clipboard items, and short links between computers on the same local network without cloud uploads, accounts, or manual setup. Copy `ljruidrop.exe` to each Windows machine on your LAN and open it; devices find each other automatically and transfer over parallel encrypted TCP streams.

Created and maintained by **Ly Minh Khang**.

## What is in v1.4.0

- **End-to-end encryption with 1 GB automatic session rekeying:** Every LAN connection performs an ephemeral X25519 key exchange authenticated by Ed25519 device identities and a 256-bit pre-shared build key, derives directional AES-256-GCM keys with BLAKE3, and ratchets keys automatically after every 1 GiB of plaintext.
- **Security Shield telemetry:** Invalid UDP discovery beacons (bad HMAC or stale timestamp) and unauthorized TCP handshakes are silently dropped and counted live in the Security Shield badge.
- **Parallel chunked transfer & Smart Bypass LZ4:** Files above 16 MB stream across up to 4 concurrent TCP connections in 4 MB BLAKE3-verified chunks with pre-allocation, pause/resume, bandwidth capping, and automatic LZ4 bypass for already-compressed extensions (`.mp4`, `.mkv`, `.zip`, `.jpg`, `.png`, `.pdf`, and similar).
- **Web Drop QR (anti-hijack):** Share files with a phone or tablet over a browser without installing a mobile app. Each QR session uses a 128-bit random token, expires automatically after 10 minutes, and blocks new devices until approved on the PC.
- **RAM-only Clipboard History (20 items):** Stores the 20 most recent text and PNG clipboard snapshots strictly in memory with 1-click restore or resend; nothing is written to disk and the buffer clears on exit.
- **Hot Drop Folder watcher:** Drop any file into a watched folder and LjruiDrop automatically sends it to the selected online peer once writing finishes.
- **LAN Link Speed Hint:** Probes the active Windows network adapter to show link speed (Ethernet/Wi-Fi) and estimated practical throughput right in the header and sidebar.
- **GitHub Releases & LAN self-update:** Check `minhkhang-ly/ljrui-drop` releases from inside Settings, download the portable binary with SHA-256 verification, and self-replace in one click—or push the current executable directly to another PC over LAN.

## Workspace structure

```text
ljruidrop/
├── crates/
│   ├── core-crypto/       # X25519 + Ed25519 + PSK handshake, AES-256-GCM (1GB rekey), BLAKE3, HMAC
│   ├── core-transfer/     # Stealth UDP discovery, parallel TCP chunk engine, Smart Bypass LZ4, Security Shield
│   ├── platform-bridge/   # Windows HWID, Firewall rules, Auto-start, Explorer context menu, LAN link speed
│   └── keygen-cli/        # Offline Ed25519 key & license CLI utility
├── src-tauri/             # Tauri v2 host, commands, Web Drop HTTP server, GitHub updater, Hot Drop, RAM clipboard
└── src/                   # React 19 + TypeScript + Tailwind CSS Obsidian Precision UI
```

## Building from source

Requirements: Rust toolchain (`cargo`), Node.js (`npm`), and Windows WebView2 runtime.

```powershell
npm install
cargo test --workspace
npm run build
npx tauri build --no-bundle
```

The single-file portable Windows binary is written to `target\release\ljruidrop.exe`.

## License & Copyright

Copyright (c) 2026 **Ly Minh Khang**.  
Licensed under the [MIT License](LICENSE).
