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

    eprintln!("Missing tools: {}", missing.join(", "));
    eprintln!("Installing via pacman: {}", pkg_set.join(" "));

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
    let status = Command::new("nmcli")
        .args([
            "device",
            "wifi",
            "connect",
            ssid,
            "password",
            password,
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|e| anyhow::anyhow!("nmcli connect failed: {}", e))?;

    if !status.success() {
        anyhow::bail!("Failed to connect to Wi-Fi network '{}'", ssid);
    }
    Ok(())
}
