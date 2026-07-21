use std::fs::{self, OpenOptions};
use std::io::Write;

use std::path::Path;
use std::process::Command;

const CUSTOM_PACKAGES: &str = include_str!("../custom/packages.txt");

fn sudo(args: &[&str]) -> anyhow::Result<()> {
    let out = Command::new("sudo")
        .args(args)
        .output()
        .map_err(|e| anyhow::anyhow!("Failed to run sudo {}: {}", args.join(" "), e))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!("Command failed: sudo {}\n{}", args.join(" "), stderr);
    }
    Ok(())
}

fn sudo_output(args: &[&str]) -> anyhow::Result<String> {
    let out = Command::new("sudo")
        .args(args)
        .output()
        .map_err(|e| anyhow::anyhow!("Failed to run sudo {}: {}", args.join(" "), e))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!("Command failed: sudo {}\n{}", args.join(" "), stderr);
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn arch_chroot(args: &[&str]) -> anyhow::Result<()> {
    let mut full = vec!["arch-chroot", "/mnt"];
    full.extend_from_slice(args);
    sudo(&full)
}

fn write_file(path: &str, content: &str) -> anyhow::Result<()> {
    if let Some(parent) = Path::new(path).parent() {
        fs::create_dir_all(parent)?;
    }
    let mut f = OpenOptions::new().create(true).write(true).truncate(true).open(path)?;
    f.write_all(content.as_bytes())?;
    Ok(())
}

/// Detect country via IP geolocation for mirror selection
fn detect_country() -> Option<String> {
    let map: [(&str, &str); 26] = [
        ("CN", "China"), ("TW", "Taiwan"), ("HK", "Hong Kong"),
        ("JP", "Japan"), ("KR", "South Korea"), ("SG", "Singapore"),
        ("US", "United States"), ("GB", "United Kingdom"), ("DE", "Germany"),
        ("FR", "France"), ("NL", "Netherlands"), ("SE", "Sweden"),
        ("NO", "Norway"), ("FI", "Finland"), ("DK", "Denmark"),
        ("PL", "Poland"), ("CZ", "Czechia"), ("AT", "Austria"),
        ("CH", "Switzerland"), ("RU", "Russia"), ("UA", "Ukraine"),
        ("AU", "Australia"), ("NZ", "New Zealand"), ("CA", "Canada"),
        ("BR", "Brazil"), ("IN", "India"),
    ];
    for url in &["https://ipinfo.io/country", "https://ip2c.org/s"] {
        if let Ok(body) = run_cmd_output(&["curl", "-s", "--connect-timeout", "5", url]) {
            let cc = if body.contains(';') {
                body.split(';').nth(1).unwrap_or("").trim()
            } else {
                body.trim()
            };
            if cc.len() == 2 && cc.chars().all(|c| c.is_ascii_alphabetic()) {
                for (code, name) in &map {
                    if *code == cc {
                        return Some(name.to_string());
                    }
                }
            }
        }
    }
    None
}

fn run_cmd_output(args: &[&str]) -> anyhow::Result<String> {
    let out = Command::new(args[0])
        .args(&args[1..])
        .output()
        .map_err(|e| anyhow::anyhow!("Failed to run {}: {}", args.join(" "), e))?;
    if !out.status.success() {
        anyhow::bail!("Command failed: {}", args.join(" "));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Configure pacman mirrors using reflector
pub fn configure_mirrors() -> anyhow::Result<()> {
    let country = detect_country();
    let mut args: Vec<String> = vec![
        "reflector".into(), "-a".into(), "12".into(), "-f".into(), "10".into(),
        "--sort".into(), "rate".into(), "--verbose".into(),
        "--save".into(), "/etc/pacman.d/mirrorlist".into(),
    ];
    if let Some(c) = country {
        args.push("-c".into());
        args.push(c);
    }
    let cmd: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    sudo(&cmd)
}

/// Install base system using pacstrap
pub fn install_base(mount_point: &str) -> anyhow::Result<()> {
    let packages = parse_packages();
    let mut args = vec!["pacstrap", "-K", mount_point];
    for pkg in &packages {
        args.push(pkg.as_str());
    }
    sudo(&args)
}

fn parse_packages() -> Vec<String> {
    pkgs_from_text(CUSTOM_PACKAGES)
}

fn pkgs_from_text(text: &str) -> Vec<String> {
    let result: Vec<String> = text
        .lines()
        .filter_map(|line| {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() { None } else { Some(line.to_string()) }
        })
        .flat_map(|line| {
            line.split_whitespace().map(|s| s.to_string()).collect::<Vec<_>>()
        })
        .collect();
    if result.is_empty() {
        vec![
            "base".into(), "linux".into(), "linux-firmware".into(), "vim".into(),
            "sudo".into(), "grub".into(), "efibootmgr".into(), "networkmanager".into(),
        ]
    } else {
        result
    }
}

/// Generate fstab
pub fn generate_fstab(mount_point: &str) -> anyhow::Result<()> {
    let out = run_cmd_output(&["genfstab", "-U", mount_point])?;
    let path = format!("{}/etc/fstab", mount_point);
    let mut f = OpenOptions::new().create(true).append(true).open(&path)?;
    f.write_all(out.as_bytes())?;
    Ok(())
}

/// Create user account
pub fn create_user(_mount_point: &str, username: &str) -> anyhow::Result<()> {
    arch_chroot(&["useradd", "-m", "-G", "wheel", "-s", "/usr/bin/fish", username])
}

/// Set password via chpasswd
pub fn set_passwd(mount_point: &str, user: &str, password: &str) -> anyhow::Result<()> {
    let mut cmd = Command::new("sudo");
    cmd.args(["arch-chroot", mount_point, "chpasswd"]);
    let mut child = cmd
        .stdin(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| anyhow::anyhow!("Failed to spawn chpasswd: {}", e))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(format!("{}:{}\n", user, password).as_bytes())?;
    }
    let status = child.wait()?;
    if !status.success() {
        anyhow::bail!("chpasswd failed for user {}", user);
    }
    Ok(())
}

/// Rebuild initramfs (best-effort)
pub fn regenerate_initramfs() {
    let _ = arch_chroot(&["mkinitcpio", "-P"]);
}

/// Unmount all filesystems
pub fn umount_all() {
    let _ = Command::new("sudo").args(["umount", "-R", "/mnt"]).status();
    let _ = Command::new("sudo").args(["umount", "-Rl", "/mnt"]).status();
}

pub fn write_system_file(mount_point: &str, path: &str, content: &str) -> anyhow::Result<()> {
    write_file(&format!("{}{}", mount_point, path), content)
}

pub fn chroot(args: &[&str]) -> anyhow::Result<()> {
    arch_chroot(args)
}
