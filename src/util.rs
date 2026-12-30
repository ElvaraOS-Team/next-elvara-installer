use std::process::Command;

/// Check if a command exists via `command -v`
pub fn command_exists(cmd: &str) -> bool {
    Command::new("sh")
        .args([
            "-c",
            &format!("command -v '{}'", cmd.replace('\'', "'\\''")),
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Validate dependencies before changing partitions.
pub fn preflight(fs: &str, efi: bool) -> anyhow::Result<()> {
    anyhow::ensure!(cfg!(target_os = "linux"), "仅支持在 Linux 中安装");
    let mkfs = format!("mkfs.{fs}");
    for tool in [
        "sudo",
        "parted",
        "lsblk",
        "udevadm",
        "mount",
        "umount",
        "pacstrap",
        "arch-chroot",
        "genfstab",
        "findmnt",
        mkfs.as_str(),
    ] {
        anyhow::ensure!(command_exists(tool), "缺少工具 {tool}");
    }
    anyhow::ensure!(!efi || command_exists("mkfs.vfat"), "未安装 dosfstools");
    super::disk::sudo(&["true"])?;
    let out = Command::new("findmnt")
        .args(["-rn", "-o", "TARGET"])
        .output()?;
    anyhow::ensure!(
        out.status.success()
            && !String::from_utf8_lossy(&out.stdout)
                .lines()
                .any(|s| s == "/mnt" || s.starts_with("/mnt/")),
        "无法确认 /mnt 空闲，请检查挂载状态"
    );
    anyhow::ensure!(check_network(), "网络不可用");
    Ok(())
}
pub fn check_network() -> bool {
    [
        "https://mirrors.ustc.edu.cn/archlinux/core/os/x86_64/core.db",
        "https://archlinux.org",
    ]
    .iter()
    .any(|url| {
        Command::new("curl")
            .args(["-fsIL", "--max-time", "6", url])
            .output()
            .is_ok_and(|o| o.status.success())
    })
}

/// Scan Wi-Fi networks using nmcli, return list of (ssid, security_type)
pub fn scan_wifi() -> anyhow::Result<Vec<(String, String)>> {
    let out = Command::new("nmcli")
        .args(["-t", "-f", "SSID,SECURITY", "device", "wifi", "list"])
        .output()
        .map_err(|e| anyhow::anyhow!("nmcli failed: {}", e))?;

    if !out.status.success() {
        anyhow::bail!(
            "nmcli scan failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let mut networks = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let parts: Vec<&str> = line.rsplitn(2, ':').collect();
        if parts.len() == 2 && !parts[1].is_empty() {
            networks.push((
                parts[1].replace(r"\:", ":").replace(r"\\", r"\"),
                parts[0].to_string(),
            ));
        }
    }
    Ok(networks)
}

/// Connect to Wi-Fi using nmcli
pub fn connect_wifi(ssid: &str, password: &str) -> anyhow::Result<()> {
    let mut cmd = Command::new("nmcli");
    cmd.args(["--wait", "25", "device", "wifi", "connect", ssid]);
    if !password.is_empty() {
        cmd.args(["password", password]);
    }
    let status = cmd
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|e| anyhow::anyhow!("nmcli connect failed: {}", e))?;

    if !status.success() {
        anyhow::bail!("Failed to connect to Wi-Fi network '{}'", ssid);
    }
    Ok(())
}
