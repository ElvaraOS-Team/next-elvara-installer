use std::fs;

/// Returns boot mode: "uefi", "uefi32", or "boot" (BIOS/CSM)
pub fn get_boot_mode() -> String {
    match fs::read_to_string("/sys/firmware/efi/fw_platform_size") {
        Ok(val) if val.trim() == "64" => "uefi".into(),
        Ok(_) => "uefi32".into(),
        Err(_) => "boot".into(),
    }
}

const EFI_GUID: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";

pub struct DiskInfo {
    pub name: String,
    pub model: String,
    pub size: String,
    pub children: Vec<PartInfo>,
}

#[derive(Clone)]
pub struct PartInfo {
    pub name: String,
    pub fstype: String,
    pub size: String,
    pub parttype: String,
}

/// Parse lsblk JSON output into DiskInfo list
pub fn get_disk_data() -> anyhow::Result<Vec<DiskInfo>> {
    let out = std::process::Command::new("lsblk")
        .args(["-J", "-o", "NAME,TYPE,SIZE,FSTYPE,PARTTYPE"])
        .output()?;
    if !out.status.success() {
        anyhow::bail!("lsblk failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    #[derive(serde::Deserialize)]
    struct LsblkRoot {
        blockdevices: Vec<LsblkDevice>,
    }
    #[derive(serde::Deserialize)]
    struct LsblkDevice {
        name: String,
        #[serde(rename = "type")]
        dtype: String,
        size: String,
        fstype: Option<String>,
        parttype: Option<String>,
        children: Option<Vec<LsblkDevice>>,
    }
    let root: LsblkRoot = serde_json::from_slice(&out.stdout)?;

    let mut disks = Vec::new();
    for dev in root.blockdevices {
        if dev.dtype != "disk" || is_install_device_blacklisted(&dev.name) {
            continue;
        }
        let model = get_device_model(&dev.name).unwrap_or_default();
        let children = dev.children.unwrap_or_default();
        let parts: Vec<PartInfo> = children
            .iter()
            .filter(|c| c.dtype == "part")
            .map(|c| PartInfo {
                name: format!("/dev/{}", c.name),
                fstype: c.fstype.clone().unwrap_or_default(),
                size: c.size.clone(),
                parttype: c.parttype.clone().unwrap_or_default(),
            })
            .collect();
        disks.push(DiskInfo {
            name: format!("/dev/{}", dev.name),
            model,
            size: dev.size,
            children: parts,
        });
    }
    Ok(disks)
}

fn is_install_device_blacklisted(name: &str) -> bool {
    ["loop", "zram", "sr", "fd", "ram"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

fn get_device_model(name: &str) -> Option<String> {
    let out = std::process::Command::new("udevadm")
        .args(["info", "--query=property", &format!("--name=/dev/{}", name)])
        .output()
        .ok()?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    for line in stdout.lines() {
        if let Some(val) = line.strip_prefix("ID_MODEL=") {
            return Some(val.replace('_', " "));
        }
    }
    None
}

/// Find existing EFI partition on a device
pub fn get_efi_part(dev_name: &str) -> Option<String> {
    let disks = get_disk_data().ok()?;
    for disk in disks {
        let raw = disk.name.trim_start_matches("/dev/");
        if raw == dev_name || disk.name == dev_name {
            for part in &disk.children {
                if part.parttype == EFI_GUID {
                    return Some(part.name.clone());
                }
            }
        }
    }
    None
}

pub fn get_partition_path(disk: &str, num: u32) -> String {
    if disk.contains("nvme") || disk.contains("mmcblk") || disk.contains("nbd") {
        format!("{}p{}", disk, num)
    } else {
        format!("{}{}", disk, num)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_partition_path_sda() {
        assert_eq!(get_partition_path("/dev/sda", 1), "/dev/sda1");
        assert_eq!(get_partition_path("/dev/sda", 5), "/dev/sda5");
    }

    #[test]
    fn test_partition_path_nvme() {
        assert_eq!(get_partition_path("/dev/nvme0n1", 1), "/dev/nvme0n1p1");
        assert_eq!(get_partition_path("/dev/nvme0n1", 2), "/dev/nvme0n1p2");
    }

    #[test]
    fn test_partition_path_mmcblk() {
        assert_eq!(get_partition_path("/dev/mmcblk0", 1), "/dev/mmcblk0p1");
    }

    #[test]
    fn test_partition_path_nbd() {
        assert_eq!(get_partition_path("/dev/nbd0", 1), "/dev/nbd0p1");
    }

    #[test]
    fn test_partition_path_virtio() {
        assert_eq!(get_partition_path("/dev/vda", 1), "/dev/vda1");
    }

    #[test]
    fn test_install_device_blacklist() {
        for name in ["loop0", "zram0", "sr0", "fd0", "ram0"] {
            assert!(is_install_device_blacklisted(name));
        }
        for name in ["sda", "vda", "nvme0n1", "mmcblk0"] {
            assert!(!is_install_device_blacklisted(name));
        }
    }

    #[test]
    fn test_boot_mode_returns_string() {
        let mode = get_boot_mode();
        // Should always return one of the three valid values
        assert!(
            mode == "uefi" || mode == "uefi32" || mode == "boot",
            "Unexpected boot mode: {}",
            mode
        );
    }

    #[test]
    fn test_disk_data_struct_sizes() {
        let info = DiskInfo {
            name: "/dev/sda".into(),
            model: "Test Disk".into(),
            size: "100G".into(),
            children: vec![
                PartInfo {
                    name: "/dev/sda1".into(),
                    fstype: "ext4".into(),
                    size: "50G".into(),
                    parttype: "0x83".into(),
                },
            ],
        };
        assert_eq!(info.name, "/dev/sda");
        assert_eq!(info.children.len(), 1);
        assert_eq!(info.children[0].fstype, "ext4");
    }

    #[test]
    fn test_get_disk_data_runs() {
        // Integration test: lsblk must be available on any Linux system
        let result = get_disk_data();
        assert!(result.is_ok(), "get_disk_data failed: {:?}", result.err());
        let disks = result.unwrap();
        // Should find at least the root disk
        assert!(!disks.is_empty(), "No disks found by lsblk");
        for disk in &disks {
            assert!(disk.name.starts_with("/dev/"), "Disk name should start with /dev/");
            assert!(!disk.size.is_empty(), "Disk size should not be empty");
        }
    }
}
