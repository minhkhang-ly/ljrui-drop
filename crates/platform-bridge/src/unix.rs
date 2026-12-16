use crate::{format_hwid, LanLinkInfo, PlatformError, PlatformProvider};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone)]
pub struct UnixPlatform;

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

    fn set_auto_start(&self, _enabled: bool, _exe_path: &Path) -> Result<(), PlatformError> {
        // shortcut: Unix autostart stub, implement XDG/LaunchAgent when targeting Linux/macOS
        Ok(())
    }

    fn is_auto_start_enabled(&self) -> bool {
        false
    }

    fn set_context_menu(&self, _enabled: bool, _exe_path: &Path) -> Result<(), PlatformError> {
        // shortcut: Unix file-manager context menu stub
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
        // shortcut: Unix LAN speed probe stub; read /sys/class/net/*/speed when targeting Linux
        None
    }

    fn capture_primary_screen_rgba(&self) -> Result<(u32, u32, Vec<u8>), PlatformError> {
        Err(PlatformError::OsIntegration(
            "Chụp màn hình Ctrl+Shift+S hiện chỉ hỗ trợ trên Windows".to_string(),
        ))
    }
}
