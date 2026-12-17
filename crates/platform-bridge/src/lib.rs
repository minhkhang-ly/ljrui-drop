#[cfg(target_os = "windows")]
pub mod windows;

#[cfg(not(target_os = "windows"))]
pub mod unix;

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LanLinkInfo {
    pub interface_name: String,
    pub adapter_description: String,
    pub link_speed_mbps: u64,
    pub is_wifi: bool,
    pub theoretical_max_mb_s: f64,
    pub tier: String,
    pub hint: String,
}

/// Builds a human-readable Vietnamese LAN speed hint from raw link speed in Mbps.
pub fn build_lan_link_info(
    interface_name: String,
    adapter_description: String,
    link_speed_mbps: u64,
    is_wifi: bool,
) -> LanLinkInfo {
    // Practical TCP/E2EE payload throughput is ~92% of wire rate for Ethernet and ~65% for Wi-Fi.
    let efficiency = if is_wifi { 0.65 } else { 0.92 };
    let theoretical_max_mb_s = ((link_speed_mbps as f64 * efficiency) / 8.0 * 10.0).round() / 10.0;
    let medium = if is_wifi { "Wi-Fi" } else { "Ethernet" };
    let (tier, hint) = if link_speed_mbps >= 2500 {
        (
            "ultra".to_string(),
            format!(
                "{} {:.1} Gbps — ước tính tối đa ~{:.0} MB/s",
                medium,
                link_speed_mbps as f64 / 1000.0,
                theoretical_max_mb_s
            ),
        )
    } else if link_speed_mbps >= 1000 {
        (
            "fast".to_string(),
            format!(
                "{} {:.1} Gbps — ước tính tối đa ~{:.0} MB/s",
                medium,
                link_speed_mbps as f64 / 1000.0,
                theoretical_max_mb_s
            ),
        )
    } else if link_speed_mbps >= 300 {
        (
            "good".to_string(),
            format!(
                "{} {} Mbps — ước tính tối đa ~{:.0} MB/s",
                medium, link_speed_mbps, theoretical_max_mb_s
            ),
        )
    } else {
        (
            "slow".to_string(),
            format!(
                "{} {} Mbps (~{:.0} MB/s) — nên dùng cáp Gigabit hoặc Wi-Fi 5GHz để nhanh hơn",
                medium, link_speed_mbps, theoretical_max_mb_s
            ),
        )
    };

    LanLinkInfo {
        interface_name,
        adapter_description,
        link_speed_mbps,
        is_wifi,
        theoretical_max_mb_s,
        tier,
        hint,
    }
}

#[derive(Debug, Error)]
pub enum PlatformError {
    #[error("failed to read hardware identifier: {0}")]
    HwidUnavailable(String),
    #[error("OS integration error: {0}")]
    OsIntegration(String),
}

pub trait PlatformProvider: Send + Sync {
    fn get_hwid(&self) -> Result<String, PlatformError>;
    fn get_device_name(&self) -> String;
    fn get_default_download_dir(&self) -> PathBuf;
    fn get_app_data_dir(&self) -> PathBuf;
    fn set_auto_start(&self, enabled: bool, exe_path: &Path) -> Result<(), PlatformError>;
    fn is_auto_start_enabled(&self) -> bool;
    fn set_context_menu(&self, enabled: bool, exe_path: &Path) -> Result<(), PlatformError>;
    fn is_context_menu_enabled(&self) -> bool;
    fn check_firewall_ready(&self) -> bool;
    fn ensure_firewall_rules(&self) -> Result<bool, PlatformError>;
    fn get_lan_link_info(&self) -> Option<LanLinkInfo>;
    fn capture_primary_screen_rgba(&self) -> Result<(u32, u32, Vec<u8>), PlatformError>;
    fn available_disk_bytes(&self, path: &Path) -> Option<u64>;
}

/// Formats a 32-byte BLAKE3 hash into `LD-XXXX-XXXX-XXXX-XXXX` (uppercase hex).
pub(crate) fn format_hwid(seed: &str) -> String {
    let hash = blake3::hash(seed.as_bytes());
    let hex_str = hex::encode_upper(&hash.as_bytes()[..8]);
    format!(
        "LD-{}-{}-{}-{}",
        &hex_str[0..4],
        &hex_str[4..8],
        &hex_str[8..12],
        &hex_str[12..16]
    )
}

#[cfg(target_os = "windows")]
pub type NativePlatform = windows::WindowsPlatform;

#[cfg(not(target_os = "windows"))]
pub type NativePlatform = unix::UnixPlatform;

pub fn native_platform() -> NativePlatform {
    NativePlatform::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hwid_format_matches_specification() {
        let id = format_hwid("test-machine-guid-12345");
        assert!(id.starts_with("LD-"));
        assert_eq!(id.len(), 22); // LD-XXXX-XXXX-XXXX-XXXX
        assert_eq!(id, format_hwid("test-machine-guid-12345"));
    }

    #[test]
    fn native_platform_returns_valid_hwid() {
        let p = native_platform();
        let hwid = p.get_hwid().expect("should compute local HWID");
        assert!(hwid.starts_with("LD-"));
        assert_eq!(hwid.len(), 22);
    }
}
