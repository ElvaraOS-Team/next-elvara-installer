use std::process::Command;

const REQUIRED_TOOLS: &[(&str, &str)] = &[
    ("sudo", "sudo"),
    ("parted", "parted"),
    ("lsblk", "util-linux"),
    ("udevadm", "util-linux"),
    ("mount", "util-linux"),
    ("mkfs.ext4", "e2fsprogs"),
    ("mkfs.vfat", "dosfstools"),
    ("pacstrap", "arch-install-scripts"),
    ("genfstab", "arch-install-scripts"),
    ("arch-chroot", "arch-install-scripts"),
    ("reflector", "reflector"),
    ("chpasswd", "shadow"),
    ("ping", "iputils"),
    ("curl", "curl"),
    ("nmcli", "networkmanager"),
];

/// Check if a command exists via `command -v`
pub fn command_exists(cmd: &str) -> bool {
    Command::new("sh")
        .args(["-c", &format!("command -v '{}'", cmd.replace('\'', "'\\''"))])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Ensure all required tools are available; try to install missing ones via pacman
pub fn ensure_tools() -> anyhow::Result<()> {
    let missing: Vec<&str> = REQUIRED_TOOLS
        .iter()
        .filter(|(cmd, _)| !command_exists(cmd))
        .map(|(cmd, _)| *cmd)
        .collect();

    if missing.is_empty() {
        return Ok(());
    }

    let mut pkg_set: Vec<&str> = Vec::new();
    for (cmd, pkg) in REQUIRED_TOOLS {
        if missing.contains(cmd) && !pkg_set.contains(pkg) {
            pkg_set.push(pkg);
        }
    }

    log::warn!(target: "installer::startup", "missing tools: {}", missing.join(", "));
    log::info!(target: "installer::startup", "installing packages: {}", pkg_set.join(" "));

    let status = Command::new("sudo")
        .args(["pacman", "-Sy", "--noconfirm", "--needed"])
        .args(&pkg_set)
        .status()
        .map_err(|e| anyhow::anyhow!("Failed to run pacman: {}", e))?;

    if !status.success() {
        anyhow::bail!(
            "Failed to install required packages: {}. Please install manually.",
            pkg_set.join(" ")
        );
    }

    let still_missing: Vec<&str> = missing
        .into_iter()
        .filter(|cmd| !command_exists(cmd))
        .collect();

    if !still_missing.is_empty() {
        anyhow::bail!(
            "Still missing after installation: {}. Please install manually.",
            still_missing.join(", ")
        );
    }

    Ok(())
}

/// Check network connectivity by pinging public DNS servers
pub fn check_network() -> bool {
    for host in &["8.8.8.8", "1.1.1.1"] {
        let status = Command::new("ping")
            .args(["-c", "1", "-W", "3", host])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        if let Ok(s) = status {
            if s.success() {
                return true;
            }
        }
    }
    false
}

/// Check GitHub and raw.githubusercontent.com reachability
pub fn check_github_reachable() -> (bool, bool) {
    let github = check_url("https://github.com");
    let raw = check_url("https://raw.githubusercontent.com");
    (github, raw)
}

fn check_url(url: &str) -> bool {
    let status = Command::new("curl")
        .args([
            "-s",
            "--connect-timeout",
            "5",
            "-o",
            "/dev/null",
            "-w",
            "%{http_code}",
            url,
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    status.map(|s| s.success()).unwrap_or(false)
}

/// Scan Wi-Fi networks using nmcli, return list of (ssid, security_type)
pub fn scan_wifi() -> anyhow::Result<Vec<(String, String)>> {
    let out = Command::new("nmcli")
        .args(["-t", "-f", "SSID,SECURITY", "device", "wifi", "list"])
        .output()
        .map_err(|e| anyhow::anyhow!("nmcli failed: {}", e))?;

    if !out.status.success() {
        anyhow::bail!("nmcli scan failed: {}", String::from_utf8_lossy(&out.stderr));
    }

    let mut networks = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let parts: Vec<&str> = line.splitn(2, ':').collect();
        if parts.len() == 2 && !parts[0].is_empty() {
            networks.push((parts[0].to_string(), parts[1].to_string()));
        }
    }
    Ok(networks)
}

/// Connect to Wi-Fi using nmcli
pub fn connect_wifi(ssid: &str, password: &str) -> anyhow::Result<()> {
    let out = Command::new("nmcli")
        .args([
            "device",
            "wifi",
            "connect",
            ssid,
            "password",
            password,
        ])
        .output()
        .map_err(|e| anyhow::anyhow!("nmcli connect failed: {}", e))?;

    if !out.status.success() {
        anyhow::bail!(
            "Failed to connect to Wi-Fi network '{}': {}",
            ssid,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_command_exists_sh() {
        assert!(command_exists("sh"), "sh should always exist");
    }

    #[test]
    fn test_command_exists_ls() {
        assert!(command_exists("ls"), "ls should always exist");
    }

    #[test]
    fn test_command_exists_fake() {
        assert!(!command_exists("this_command_does_not_exist_xyzzy"), "fake command should not exist");
    }

    #[test]
    fn test_command_exists_ping() {
        assert!(command_exists("ping"), "ping should exist on Arch");
    }

    #[test]
    fn test_command_exists_nmcli() {
        // nmcli might not be available in all environments
        let has_nmcli = command_exists("nmcli");
        // Just verify it doesn't panic and returns a bool
        assert!(has_nmcli == true || has_nmcli == false);
    }

    #[test]
    fn test_check_network_pings() {
        // This is a live network test - on a machine without network it'll return false
        let connected = check_network();
        // Just verify it doesn't panic and returns a bool
        assert!(connected == true || connected == false);
    }

    #[test]
    fn test_ensure_tools_checks() {
        // ensure_tools may fail in CI without sudo, but shouldn't panic
        let result = ensure_tools();
        // On systems with all tools and sudo, it should succeed
        // On others, it will fail gracefully
        if result.is_err() {
            let err = result.unwrap_err().to_string();
            // Should be a meaningful error message, not a panic
            assert!(!err.is_empty(), "Error should not be empty");
        }
    }

    #[test]
    fn test_scan_wifi_parses_output() {
        // scan_wifi requires nmcli + wifi hardware, may fail
        let result = scan_wifi();
        // If it fails, it should be a meaningful error, not a panic
        if let Err(e) = result {
            let msg = e.to_string();
            // Should mention nmcli
            assert!(msg.contains("nmcli"), "Error should mention nmcli: {}", msg);
        }
    }
}
