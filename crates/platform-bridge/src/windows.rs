use crate::{build_lan_link_info, format_hwid, LanLinkInfo, PlatformError, PlatformProvider};
use serde::Deserialize;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use winreg::enums::*;
use winreg::RegKey;

const RUN_KEY_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE_NAME: &str = "LjruiDrop";
const FILE_SHELL_KEY: &str = r"Software\Classes\*\shell\LjruiDropSend";
const DIR_SHELL_KEY: &str = r"Software\Classes\Directory\shell\LjruiDropSend";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const FW_RULE_UDP: &str = "LjruiDrop-Discovery-UDP-47821";
const FW_RULE_TCP: &str = "LjruiDrop-Transfer-TCP-47822";
const FW_RULE_WEBDROP: &str = "LjruiDrop-WebDrop-TCP-47823";

/// Parses `netsh advfirewall firewall show rule` output and returns true only if
/// an enabled inbound Allow rule covers Public (or Any) and Private profiles.
fn parse_netsh_rule_ready(stdout: &str) -> bool {
    let mut enabled_ok = true;
    let mut action_ok = true;
    let mut covers_public_and_private = false;

    for line in stdout.lines() {
        let Some((key, val)) = line.split_once(':') else {
            continue;
        };
        let key_l = key.trim().to_ascii_lowercase();
        let val_l = val.trim().to_ascii_lowercase();

        if key_l.contains("enabled") && val_l == "no" {
            enabled_ok = false;
        } else if key_l.contains("action") && val_l == "block" {
            action_ok = false;
        } else if key_l.contains("profile") {
            let has_any = val_l.contains("any");
            let has_pub_priv = val_l.contains("public") && val_l.contains("private");
            if has_any || has_pub_priv {
                covers_public_and_private = true;
            }
        }
    }

    enabled_ok && action_ok && covers_public_and_private
}

fn is_firewall_rule_ready(rule_name: &str) -> bool {
    let output = Command::new("netsh")
        .args([
            "advfirewall",
            "firewall",
            "show",
            "rule",
            &format!("name={}", rule_name),
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    match output {
        Ok(out) if out.status.success() => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            parse_netsh_rule_ready(&stdout)
        }
        _ => false,
    }
}

#[derive(Debug, Default, Clone)]
pub struct WindowsPlatform;

impl PlatformProvider for WindowsPlatform {
    fn get_hwid(&self) -> Result<String, PlatformError> {
        let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
        let crypto_key = hklm
            .open_subkey_with_flags(
                r"SOFTWARE\Microsoft\Cryptography",
                KEY_READ | KEY_WOW64_64KEY,
            )
            .map_err(|e| PlatformError::HwidUnavailable(e.to_string()))?;

        let machine_guid: String = crypto_key
            .get_value("MachineGuid")
            .map_err(|e| PlatformError::HwidUnavailable(e.to_string()))?;

        // Combine MachineGuid with stable CPU architecture/vendor info (not hostname, so renaming PC doesn't break license).
        let cpu_id = hklm
            .open_subkey_with_flags(
                r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
                KEY_READ | KEY_WOW64_64KEY,
            )
            .ok()
            .and_then(|k| k.get_value::<String, _>("ProcessorNameString").ok())
            .unwrap_or_default();

        let seed = format!("ljruidrop-win-hwid-v1|{}|{}", machine_guid.trim(), cpu_id.trim());
        Ok(format_hwid(&seed))
    }

    fn get_device_name(&self) -> String {
        std::env::var("COMPUTERNAME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Windows-PC".to_string())
    }

    fn get_default_download_dir(&self) -> PathBuf {
        dirs::download_dir()
            .unwrap_or_else(|| PathBuf::from(r"C:\Users\Public\Downloads"))
            .join("LjruiDrop")
    }

    fn get_app_data_dir(&self) -> PathBuf {
        dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("LjruiDrop")
    }

    fn set_auto_start(&self, enabled: bool, exe_path: &Path) -> Result<(), PlatformError> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (run_key, _) = hkcu
            .create_subkey(RUN_KEY_PATH)
            .map_err(|e| PlatformError::OsIntegration(e.to_string()))?;

        if enabled {
            let cmd = format!("\"{}\" --minimized", exe_path.display());
            run_key
                .set_value(RUN_VALUE_NAME, &cmd)
                .map_err(|e| PlatformError::OsIntegration(e.to_string()))?;
        } else {
            let _ = run_key.delete_value(RUN_VALUE_NAME);
        }
        Ok(())
    }

    fn is_auto_start_enabled(&self) -> bool {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        hkcu.open_subkey(RUN_KEY_PATH)
            .ok()
            .and_then(|k| k.get_value::<String, _>(RUN_VALUE_NAME).ok())
            .is_some()
    }

    fn set_context_menu(&self, enabled: bool, exe_path: &Path) -> Result<(), PlatformError> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if enabled {
            let exe_str = exe_path.display().to_string();
            let command_str = format!("\"{}\" --send \"%1\"", exe_str);
            for key_path in [FILE_SHELL_KEY, DIR_SHELL_KEY] {
                let (shell_key, _) = hkcu
                    .create_subkey(key_path)
                    .map_err(|e| PlatformError::OsIntegration(e.to_string()))?;
                shell_key
                    .set_value("", &"Gửi qua LjruiDrop")
                    .map_err(|e| PlatformError::OsIntegration(e.to_string()))?;
                shell_key
                    .set_value("Icon", &exe_str)
                    .map_err(|e| PlatformError::OsIntegration(e.to_string()))?;

                let (cmd_key, _) = shell_key
                    .create_subkey("command")
                    .map_err(|e| PlatformError::OsIntegration(e.to_string()))?;
                cmd_key
                    .set_value("", &command_str)
                    .map_err(|e| PlatformError::OsIntegration(e.to_string()))?;
            }
        } else {
            let _ = hkcu.delete_subkey_all(FILE_SHELL_KEY);
            let _ = hkcu.delete_subkey_all(DIR_SHELL_KEY);
        }
        Ok(())
    }

    fn is_context_menu_enabled(&self) -> bool {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        hkcu.open_subkey(FILE_SHELL_KEY).is_ok()
    }

    fn check_firewall_ready(&self) -> bool {
        is_firewall_rule_ready(FW_RULE_UDP)
            && is_firewall_rule_ready(FW_RULE_TCP)
            && is_firewall_rule_ready(FW_RULE_WEBDROP)
    }

    fn ensure_firewall_rules(&self) -> Result<bool, PlatformError> {
        if self.check_firewall_ready() {
            return Ok(true);
        }

        let cmd_script = build_firewall_netsh_script();

        let ps_script = format!(
            "try {{ $p = Start-Process -FilePath 'cmd.exe' -ArgumentList '{}' -Verb RunAs -WindowStyle Hidden -Wait -PassThru; exit $p.ExitCode }} catch {{ exit 1223 }}",
            cmd_script
        );

        let status = Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                &ps_script,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .map_err(|e| PlatformError::OsIntegration(format!("failed to invoke UAC for firewall: {}", e)))?;

        if !status.success() {
            // Exit code 1223 means the user cancelled UAC; app continues running normally.
            return Ok(self.check_firewall_ready());
        }

        Ok(self.check_firewall_ready())
    }

    fn get_lan_link_info(&self) -> Option<LanLinkInfo> {
        let ps_cmd = "Get-NetAdapter | Where-Object { $_.Status -eq 'Up' -and $_.MacAddress -and $_.InterfaceDescription -notmatch 'Loopback|Virtual|Hyper-V|WSL|TAP|VPN|ZeroTier|Tailscale|Bluetooth' } | Sort-Object Speed -Descending | Select-Object -First 1 Name,InterfaceDescription,LinkSpeed,Speed,NdisPhysicalMedium | ConvertTo-Json -Compress";
        let output = Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                ps_cmd,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        parse_net_adapter_json(&stdout)
    }
}

#[derive(Debug, Deserialize)]
struct PsNetAdapter {
    #[serde(rename = "Name")]
    name: Option<String>,
    #[serde(rename = "InterfaceDescription")]
    interface_description: Option<String>,
    #[serde(rename = "LinkSpeed")]
    link_speed: Option<String>,
    #[serde(rename = "Speed")]
    speed: Option<u64>,
    #[serde(rename = "NdisPhysicalMedium")]
    ndis_physical_medium: Option<u32>,
}

fn parse_link_speed_str_mbps(s: &str) -> Option<u64> {
    let trimmed = s.trim();
    let mut parts = trimmed.split_whitespace();
    let num: f64 = parts.next()?.parse().ok()?;
    let unit = parts.next()?.to_ascii_lowercase();
    let mbps = match unit.as_str() {
        "gbps" => num * 1000.0,
        "mbps" => num,
        "kbps" => num / 1000.0,
        _ => return None,
    };
    Some(mbps.round().max(1.0) as u64)
}

fn parse_net_adapter_json(raw: &str) -> Option<LanLinkInfo> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let adapter: PsNetAdapter = serde_json::from_str(trimmed).ok()?;
    let mbps = adapter
        .speed
        .filter(|&bps| bps >= 1_000_000)
        .map(|bps| bps / 1_000_000)
        .or_else(|| adapter.link_speed.as_deref().and_then(parse_link_speed_str_mbps))?;

    let name = adapter.name.unwrap_or_else(|| "LAN".to_string());
    let desc = adapter
        .interface_description
        .unwrap_or_else(|| name.clone());
    let combined_lower = format!("{} {}", name, desc).to_ascii_lowercase();
    let is_wifi = adapter.ndis_physical_medium == Some(9)
        || combined_lower.contains("wi-fi")
        || combined_lower.contains("wifi")
        || combined_lower.contains("wireless")
        || combined_lower.contains("wlan");

    Some(build_lan_link_info(name, desc, mbps, is_wifi))
}

fn build_firewall_netsh_script() -> String {
    format!(
        concat!(
            r#"/c netsh advfirewall firewall delete rule name="{udp}" >nul 2>&1"#,
            r#" & netsh advfirewall firewall delete rule name="{tcp}" >nul 2>&1"#,
            r#" & netsh advfirewall firewall delete rule name="{web}" >nul 2>&1"#,
            r#" & netsh advfirewall firewall add rule name="{udp}" dir=in action=allow protocol=UDP localport=47821 profile=any >nul"#,
            r#" & netsh advfirewall firewall add rule name="{tcp}" dir=in action=allow protocol=TCP localport=47822 profile=any >nul"#,
            r#" & netsh advfirewall firewall add rule name="{web}" dir=in action=allow protocol=TCP localport=47823 profile=any >nul"#
        ),
        udp = FW_RULE_UDP,
        tcp = FW_RULE_TCP,
        web = FW_RULE_WEBDROP,
    )
}

#[cfg(test)]
mod tests {
    use super::{
        build_firewall_netsh_script, parse_link_speed_str_mbps, parse_net_adapter_json,
        parse_netsh_rule_ready, FW_RULE_WEBDROP,
    };

    #[test]
    fn lan_link_speed_parser_handles_ethernet_and_wifi() {
        let eth_json = r#"{"Name":"Ethernet","InterfaceDescription":"Realtek Gaming GbE Family Controller","LinkSpeed":"1 Gbps","Speed":1000000000,"NdisPhysicalMedium":14}"#;
        let info = parse_net_adapter_json(eth_json).expect("should parse gigabit ethernet");
        assert_eq!(info.link_speed_mbps, 1000);
        assert!(!info.is_wifi);
        assert_eq!(info.tier, "fast");
        assert!(info.theoretical_max_mb_s >= 110.0);

        let slow_json = r#"{"Name":"Wi-Fi","InterfaceDescription":"Intel Wireless-AC","LinkSpeed":"100 Mbps","Speed":null,"NdisPhysicalMedium":9}"#;
        let info2 = parse_net_adapter_json(slow_json).expect("should fallback to LinkSpeed string");
        assert_eq!(info2.link_speed_mbps, 100);
        assert!(info2.is_wifi);
        assert_eq!(info2.tier, "slow");

        assert_eq!(parse_link_speed_str_mbps("2.5 Gbps"), Some(2500));
        assert_eq!(parse_link_speed_str_mbps("866.7 Mbps"), Some(867));
    }

    #[test]
    fn firewall_script_includes_webdrop_port_47823_profile_any() {
        let script = build_firewall_netsh_script();
        assert!(script.contains("localport=47821 profile=any"));
        assert!(script.contains("localport=47822 profile=any"));
        assert!(script.contains(FW_RULE_WEBDROP));
        assert!(script.contains("localport=47823 profile=any"));
    }

    #[test]
    fn netsh_parser_handles_webdrop_47823_rule() {
        let webdrop_rule = "\
Rule Name:                            LjruiDrop-WebDrop-TCP-47823
----------------------------------------------------------------------
Enabled:                              Yes
Direction:                            In
Profiles:                             Domain,Private,Public
Protocol:                             TCP
LocalPort:                            47823
Action:                               Allow
";
        assert!(parse_netsh_rule_ready(webdrop_rule));
    }

    #[test]
    fn netsh_parser_requires_public_and_private_profiles() {
        let private_only = "\
Rule Name:                            LjruiDrop-Discovery-UDP-47821
----------------------------------------------------------------------
Enabled:                              Yes
Direction:                            In
Profiles:                             Private
LocalIP:                              Any
RemoteIP:                             Any
Protocol:                             UDP
LocalPort:                            47821
Action:                               Allow
";
        assert!(
            !parse_netsh_rule_ready(private_only),
            "Private-only rule must not be considered ready for Public Wi-Fi"
        );

        let all_profiles = "\
Rule Name:                            LjruiDrop-Discovery-UDP-47821
----------------------------------------------------------------------
Enabled:                              Yes
Direction:                            In
Profiles:                             Domain,Private,Public
LocalIP:                              Any
Action:                               Allow
";
        assert!(parse_netsh_rule_ready(all_profiles));

        let any_profile = "\
Rule Name:                            LjruiDrop-Transfer-TCP-47822
Enabled:                              Yes
Profiles:                             Any
Action:                               Allow
";
        assert!(parse_netsh_rule_ready(any_profile));

        let disabled_rule = "\
Rule Name:                            LjruiDrop-Transfer-TCP-47822
Enabled:                              No
Profiles:                             Domain,Private,Public
Action:                               Allow
";
        assert!(!parse_netsh_rule_ready(disabled_rule));
    }
}
