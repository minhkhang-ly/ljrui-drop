use crate::{build_lan_link_info, format_hwid, LanLinkInfo, PlatformError, PlatformProvider};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Default, Clone)]
pub struct UnixPlatform;

#[cfg(target_os = "macos")]
fn autostart_file_path() -> Option<PathBuf> {
    dirs::home_dir().map(|h| {
        h.join("Library")
            .join("LaunchAgents")
            .join("vn.id.ljrui.ljruidrop.plist")
    })
}

#[cfg(not(target_os = "macos"))]
fn autostart_file_path() -> Option<PathBuf> {
    dirs::config_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
        .map(|c| c.join("autostart").join("ljruidrop.desktop"))
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn decode_png_to_rgba(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), PlatformError> {
    let decoder = png::Decoder::new(Cursor::new(bytes));
    let mut reader = decoder
        .read_info()
        .map_err(|e| PlatformError::OsIntegration(format!("Lỗi đọc PNG: {}", e)))?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| PlatformError::OsIntegration(format!("Lỗi giải mã PNG: {}", e)))?;
    let raw = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => raw.to_vec(),
        png::ColorType::Rgb => raw
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => raw
            .chunks_exact(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => raw.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        other => {
            return Err(PlatformError::OsIntegration(format!(
                "Định dạng màu PNG không hỗ trợ: {:?}",
                other
            )));
        }
    };
    Ok((info.width, info.height, rgba))
}

#[cfg(target_os = "macos")]
fn probe_unix_lan_link() -> Option<LanLinkInfo> {
    let hw_out = Command::new("networksetup")
        .args(["-listallhardwareports"])
        .output()
        .ok()?;
    let hw_text = String::from_utf8_lossy(&hw_out.stdout);
    let mut best: Option<LanLinkInfo> = None;
    let mut current_port = String::new();

    for line in hw_text.lines() {
        let trimmed = line.trim();
        if let Some(port) = trimmed.strip_prefix("Hardware Port:") {
            current_port = port.trim().to_string();
        } else if let Some(dev) = trimmed.strip_prefix("Device:") {
            let iface = dev.trim().to_string();
            let is_wifi = current_port.to_ascii_lowercase().contains("wi-fi")
                || current_port.to_ascii_lowercase().contains("airport");
            let Ok(if_out) = Command::new("ifconfig").arg(&iface).output() else {
                continue;
            };
            let if_text = String::from_utf8_lossy(&if_out.stdout);
            if !if_text.contains("status: active") {
                continue;
            }
            let mbps = if if_text.contains("10G") {
                10_000
            } else if if_text.contains("2500base") {
                2500
            } else if if_text.contains("1000base") {
                1000
            } else if if_text.contains("100base") {
                100
            } else if is_wifi {
                866
            } else {
                1000
            };
            let info = build_lan_link_info(iface, current_port.clone(), mbps, is_wifi);
            if best
                .as_ref()
                .map(|b| info.link_speed_mbps > b.link_speed_mbps)
                .unwrap_or(true)
            {
                best = Some(info);
            }
        }
    }
    best
}

#[cfg(not(target_os = "macos"))]
fn probe_unix_lan_link() -> Option<LanLinkInfo> {
    let entries = fs::read_dir("/sys/class/net").ok()?;
    let mut best: Option<LanLinkInfo> = None;

    for entry in entries.flatten() {
        let iface = entry.file_name().to_string_lossy().to_string();
        let lower = iface.to_ascii_lowercase();
        if lower == "lo"
            || lower.starts_with("docker")
            || lower.starts_with("veth")
            || lower.starts_with("br-")
            || lower.starts_with("virbr")
            || lower.starts_with("tun")
            || lower.starts_with("tap")
            || lower.starts_with("tailscale")
            || lower.starts_with("zt")
        {
            continue;
        }
        let base = entry.path();
        let oper = fs::read_to_string(base.join("operstate"))
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if oper != "up" {
            continue;
        }
        let is_wifi = base.join("wireless").exists() || lower.starts_with("wl");
        let speed_mbps = fs::read_to_string(base.join("speed"))
            .ok()
            .and_then(|s| s.trim().parse::<i64>().ok())
            .filter(|&v| v > 0)
            .map(|v| v as u64)
            .unwrap_or(if is_wifi { 600 } else { 1000 });

        let desc = if is_wifi {
            format!("Wi-Fi ({})", iface)
        } else {
            format!("Ethernet ({})", iface)
        };
        let info = build_lan_link_info(iface, desc, speed_mbps, is_wifi);
        if best
            .as_ref()
            .map(|b| info.link_speed_mbps > b.link_speed_mbps)
            .unwrap_or(true)
        {
            best = Some(info);
        }
    }
    best
}

impl PlatformProvider for UnixPlatform {
    fn get_hwid(&self) -> Result<String, PlatformError> {
        let machine_id = fs::read_to_string("/etc/machine-id")
            .or_else(|_| fs::read_to_string("/var/lib/dbus/machine-id"))
            .unwrap_or_else(|_| self.get_device_name());
        Ok(format_hwid(&format!(
            "ljruidrop-unix-hwid-v1|{}",
            machine_id.trim()
        )))
    }

    fn get_device_name(&self) -> String {
        std::env::var("HOSTNAME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| fs::read_to_string("/etc/hostname").ok().map(|s| s.trim().to_string()))
            .or_else(|| {
                Command::new("hostname")
                    .output()
                    .ok()
                    .and_then(|o| String::from_utf8(o.stdout).ok())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| "Unix-Device".to_string())
    }

    fn get_default_download_dir(&self) -> PathBuf {
        dirs::download_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("LjruiDrop")
    }

    fn get_app_data_dir(&self) -> PathBuf {
        dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("ljruidrop")
    }

    fn set_auto_start(&self, enabled: bool, exe_path: &Path) -> Result<(), PlatformError> {
        let Some(path) = autostart_file_path() else {
            return Err(PlatformError::OsIntegration(
                "Không xác định được thư mục autostart người dùng".to_string(),
            ));
        };

        if !enabled {
            if path.exists() {
                fs::remove_file(&path).map_err(|e| PlatformError::OsIntegration(e.to_string()))?;
            }
            return Ok(());
        }

        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| PlatformError::OsIntegration(e.to_string()))?;
        }

        #[cfg(target_os = "macos")]
        let content = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key>\n  <string>vn.id.ljrui.ljruidrop</string>\n  <key>ProgramArguments</key>\n  <array>\n    <string>{}</string>\n    <string>--minimized</string>\n  </array>\n  <key>RunAtLoad</key>\n  <true/>\n</dict>\n</plist>\n",
            xml_escape(&exe_path.display().to_string())
        );

        #[cfg(not(target_os = "macos"))]
        let content = {
            let _ = xml_escape;
            format!(
                "[Desktop Entry]\nType=Application\nVersion=1.0\nName=LjruiDrop\nComment=Encrypted LAN Transfer\nExec=\"{}\" --minimized\nTerminal=false\nHidden=false\nNoDisplay=false\nX-GNOME-Autostart-enabled=true\n",
                exe_path.display()
            )
        };

        fs::write(&path, content).map_err(|e| PlatformError::OsIntegration(e.to_string()))?;
        Ok(())
    }

    fn is_auto_start_enabled(&self) -> bool {
        autostart_file_path().map(|p| p.is_file()).unwrap_or(false)
    }

    fn set_context_menu(&self, _enabled: bool, _exe_path: &Path) -> Result<(), PlatformError> {
        Ok(())
    }

    fn is_context_menu_enabled(&self) -> bool {
        false
    }

    fn check_firewall_ready(&self) -> bool {
        true
    }

    fn ensure_firewall_rules(&self) -> Result<bool, PlatformError> {
        Ok(true)
    }

    fn get_lan_link_info(&self) -> Option<LanLinkInfo> {
        probe_unix_lan_link()
    }

    fn capture_primary_screen_rgba(&self) -> Result<(u32, u32, Vec<u8>), PlatformError> {
        let tmp_path = std::env::temp_dir().join(format!("ljruidrop-snip-{}.png", std::process::id()));
        let tmp_str = tmp_path.to_string_lossy().to_string();

        #[cfg(target_os = "macos")]
        let captured = Command::new("screencapture")
            .args(["-x", "-t", "png", &tmp_str])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);

        #[cfg(not(target_os = "macos"))]
        let captured = {
            let attempts: &[(&str, &[&str])] = &[
                ("grim", &[tmp_str.as_str()]),
                ("gnome-screenshot", &["-f", tmp_str.as_str()]),
                ("import", &["-window", "root", tmp_str.as_str()]),
                ("scrot", &[tmp_str.as_str()]),
            ];
            let mut ok = false;
            for (cmd, args) in attempts {
                if Command::new(cmd)
                    .args(*args)
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false)
                {
                    ok = true;
                    break;
                }
            }
            ok
        };

        if !captured || !tmp_path.is_file() {
            let _ = fs::remove_file(&tmp_path);
            return Err(PlatformError::OsIntegration(
                "Không thể chụp màn hình (cần screencapture trên macOS hoặc grim/gnome-screenshot/imagemagick trên Linux)".to_string(),
            ));
        }

        let png_bytes = fs::read(&tmp_path)
            .map_err(|e| PlatformError::OsIntegration(format!("Lỗi đọc ảnh chụp tạm: {}", e)))?;
        let _ = fs::remove_file(&tmp_path);
        decode_png_to_rgba(&png_bytes)
    }

    fn available_disk_bytes(&self, path: &Path) -> Option<u64> {
        let target = if path.exists() {
            path
        } else {
            path.parent()?
        };
        let out = Command::new("df")
            .args(["-kP", &target.to_string_lossy()])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let line = text.lines().nth(1)?;
        let kb: u64 = line.split_whitespace().nth(3)?.parse().ok()?;
        Some(kb.saturating_mul(1024))
    }
}
