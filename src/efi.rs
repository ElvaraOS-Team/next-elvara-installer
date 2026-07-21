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
        if dev.dtype != "disk" {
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
