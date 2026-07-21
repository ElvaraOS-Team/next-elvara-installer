use std::process::Command;

fn sudo(args: &[&str]) -> anyhow::Result<()> {
    let out = Command::new("sudo")
        .args(args)
        .output()
        .map_err(|e| anyhow::anyhow!("Failed to run sudo {}: {}", args.join(" "), e))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        anyhow::bail!(
            "Command failed: sudo {}\nstdout: {}\nstderr: {}",
            args.join(" "),
            stdout,
            stderr
        );
    }
    Ok(())
}

/// Create partition table label (gpt for UEFI, msdos for BIOS)
pub fn create_label(target: &str, boot_mode: &str) -> anyhow::Result<()> {
    let label = if boot_mode.starts_with("uefi") { "gpt" } else { "msdos" };
    sudo(&["parted", "-s", target, "mklabel", label])
}

/// Create a partition
#[allow(clippy::too_many_arguments)]
pub fn create_part(
    target_disk: &str,
    part_label: &str,
    start: &str,
    end: &str,
    fs_type: &str,
    is_boot: bool,
    part_num: u32,
) -> anyhow::Result<()> {
    sudo(&["parted", "-s", target_disk, "mkpart", part_label, fs_type, start, end])?;
    if is_boot {
        sudo(&["parted", "-s", target_disk, "set", &part_num.to_string(), "boot", "on"])?;
    }
    Ok(())
}

/// Create filesystem on a partition
pub fn create_filesystem(target: &str, fs_type: &str) -> anyhow::Result<()> {
    match fs_type {
        "fat" | "vfat" => sudo(&["mkfs.vfat", "-F32", target]),
        "btrfs" => sudo(&["mkfs.btrfs", "-f", target]),
        "xfs" => sudo(&["mkfs.xfs", "-f", target]),
        "f2fs" => sudo(&["mkfs.f2fs", "-f", target]),
        _ => sudo(&["mkfs.ext4", "-F", target]),
    }
}

/// Mount root (and optionally EFI) partition
pub fn mount_disk(root: &str, efi: Option<&str>) -> anyhow::Result<()> {
    sudo(&["mount", root, "/mnt"])?;
    if let Some(efi_part) = efi {
        sudo(&["mount", "--mkdir", efi_part, "/mnt/boot"])?;
    }
    Ok(())
}

/// Wait for kernel to settle
pub fn udevadm_settle() -> anyhow::Result<()> {
    sudo(&["udevadm", "settle"])
}

/// Get last partition end position in MiB
pub fn get_last_part_end(disk_path: &str) -> anyhow::Result<String> {
    let out = run_output(&["sudo", "parted", "-s", "-m", disk_path, "unit", "MiB", "print"])?;
    let mut last_end = "1MiB".to_string();
    for line in out.lines() {
        let line = line.trim_end_matches(';');
        let parts: Vec<&str> = line.split(':').collect();
        if parts.len() >= 3 && parts[0].parse::<u32>().is_ok() {
            last_end = parts[2].trim().to_string();
        }
    }
    Ok(last_end)
}

fn run_output(args: &[&str]) -> anyhow::Result<String> {
    let out = Command::new(args[0])
        .args(&args[1..])
        .output()
        .map_err(|e| anyhow::anyhow!("Failed to run {}: {}", args.join(" "), e))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!("Command failed: {}\n{}", args.join(" "), stderr);
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}
