use anyhow::{ensure, Result};
use serde::Deserialize;

pub fn get_boot_mode() -> &'static str {
    match std::fs::read_to_string("/sys/firmware/efi/fw_platform_size") {
        Ok(val) if val.trim() == "32" => "uefi32",
        _ if std::path::Path::new("/sys/firmware/efi").exists() => "uefi",
        _ => "boot",
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    #[serde(rename = "type")]
    kind: String,
    pub size: String,
    pub model: Option<String>,
    serial: Option<String>,
    uuid: Option<String>,
    partuuid: Option<String>,
    pub fstype: Option<String>,
    parttype: Option<String>,
    ro: bool,
    mountpoints: Vec<Option<String>>,
    #[serde(default)]
    pub children: Vec<Device>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Plan {
    Whole,
    Add(Option<u64>),
    Partition { root: String, esp: Option<String> },
}

impl Device {
    fn efi(&self) -> bool {
        matches!(
            self.parttype
                .as_deref()
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str(),
            "c12a7328-f81f-11d2-ba4b-00a0c93ec93b" | "0xef" | "ef"
        )
    }
    fn idle(&self) -> bool {
        !self.ro && self.mountpoints.iter().all(Option::is_none)
    }
    pub fn available(&self) -> bool {
        self.kind == "part" && self.idle() && self.children.is_empty()
    }
    pub fn esps(&self) -> Vec<String> {
        self.children
            .iter()
            .filter(|d| d.efi() && d.available() && d.fstype.as_deref() == Some("vfat"))
            .map(|d| d.name.clone())
            .collect()
    }
    pub fn choose(&self, mode: i32, index: i32, uefi: bool, esp: i32, size: &str) -> Result<Plan> {
        ensure!(self.kind == "disk" && self.idle(), "磁盘正在使用或只读");
        match mode {
            0 => {
                let root = self
                    .roots()
                    .nth(index as usize)
                    .ok_or_else(|| anyhow::anyhow!("请选择可用根分区"))?
                    .name
                    .clone();
                let selected = if uefi {
                    Some(
                        self.esps()
                            .get(esp as usize)
                            .cloned()
                            .ok_or_else(|| anyhow::anyhow!("请选择有效的 FAT EFI 分区"))?,
                    )
                } else {
                    None
                };
                Ok(Plan::Partition {
                    root,
                    esp: selected,
                })
            }
            1 => {
                ensure!(
                    uefi && self.idle() && self.children.iter().all(Device::available),
                    "新增分区需要 UEFI 和未占用磁盘"
                );
                let n = if size.trim().is_empty() {
                    None
                } else {
                    let v = size.trim().parse::<u64>()?;
                    ensure!(v > 0, "分区大小必须为正整数");
                    Some(v)
                };
                Ok(Plan::Add(n))
            }
            2 => {
                ensure!(
                    index == -1 && self.children.iter().all(Device::available),
                    "存在活动分区或选择冲突，不能清空磁盘"
                );
                Ok(Plan::Whole)
            }
            _ => anyhow::bail!("请选择分区方案"),
        }
    }
    pub fn roots(&self) -> impl Iterator<Item = &Device> {
        self.children.iter().filter(|p| p.available() && !p.efi())
    }
}

fn parse(json: &[u8]) -> Result<Vec<Device>> {
    #[derive(Deserialize)]
    struct List {
        blockdevices: Vec<Device>,
    }
    Ok(serde_json::from_slice::<List>(json)?
        .blockdevices
        .into_iter()
        .filter(|d| d.kind == "disk")
        .collect())
}
pub fn get_disk_data() -> Result<Vec<Device>> {
    let out = std::process::Command::new("lsblk")
        .args([
            "-Jp",
            "-o",
            "NAME,TYPE,SIZE,MODEL,SERIAL,UUID,PARTUUID,FSTYPE,PARTTYPE,RO,MOUNTPOINTS",
        ])
        .output()?;
    ensure!(
        out.status.success(),
        "lsblk: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    parse(&out.stdout)
}
pub fn get_partition_path(disk: &str, n: u32) -> String {
    format!(
        "{}{}{n}",
        disk,
        if disk.ends_with(|c: char| c.is_ascii_digit()) {
            "p"
        } else {
            ""
        }
    )
}
pub fn sample() -> Device {
    parse(br#"{"blockdevices":[{"name":"/dev/nvme0n1","type":"disk","size":"256G","model":"Elvara Virtual SSD","ro":false,"mountpoints":[null],"children":[
    {"name":"/dev/nvme0n1p1","type":"part","size":"1G","parttype":"0xef","fstype":"vfat","ro":false,"mountpoints":[null]},
    {"name":"/dev/nvme0n1p2","type":"part","size":"255G","fstype":"ext4","ro":false,"mountpoints":[null]}]}]}"#).unwrap().remove(0)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_only() {
        let d = sample();
        for i in [-1, 1, 2, 99] {
            assert!(d.choose(0, i, true, 0, "").is_err());
        }
        assert_eq!(
            d.choose(0, 0, true, 0, "").unwrap(),
            Plan::Partition {
                root: "/dev/nvme0n1p2".into(),
                esp: Some("/dev/nvme0n1p1".into())
            }
        );
        assert_eq!(d.choose(2, -1, true, 0, "").unwrap(), Plan::Whole);
        assert!(d.choose(2, 0, true, 0, "").is_err());
        assert!(d.choose(1, -1, false, 0, "").is_err());
        assert_eq!(d.choose(1, -1, true, 0, "25").unwrap(), Plan::Add(Some(25)));
    }
    #[test]
    fn busy_or_missing() {
        let mut d = sample();
        d.children[1].mountpoints.push(Some("/".into()));
        for mode in 0..=2 {
            assert!(d.choose(mode, -1, true, 0, "").is_err());
        }
        d.children[1].mountpoints.clear();
        d.children.remove(0);
        assert!(d.choose(0, 0, true, 0, "").is_err());
    }
}
