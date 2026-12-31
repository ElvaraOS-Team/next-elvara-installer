use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

// Each installer worker owns its log sink. Password and file writes use a separate pipe.
type Sink = Box<dyn Fn(String)>;
thread_local! {static LOG:std::cell::OnceCell<Sink>=std::cell::OnceCell::new();}
pub fn log_to(f: impl Fn(String) + 'static) {
    LOG.with(|slot| {
        let _ = slot.set(Box::new(f));
    });
}
pub(crate) fn log(line: String) {
    LOG.with(|slot| match slot.get() {
        Some(f) => f(line),
        None => eprintln!("{line}"),
    });
}
pub fn sudo(args: &[&str]) -> anyhow::Result<()> {
    let (reader, writer) = std::io::pipe()?;
    let mut child = Command::new("sudo")
        .arg("-n")
        .args(args)
        .stdin(Stdio::null())
        .stdout(writer.try_clone()?)
        .stderr(writer)
        .spawn()?;
    let mut recent = std::collections::VecDeque::new();
    let mut batch = String::new();
    let mut last = std::time::Instant::now();
    let mut error = None;
    for row in BufReader::new(reader).split(b'\n') {
        let bytes = match row {
            Ok(v) => v,
            Err(e) => {
                error = Some(e);
                break;
            }
        };
        let line = String::from_utf8_lossy(&bytes);
        let line = line.trim().rsplit('\r').next().unwrap_or_default();
        if line.is_empty() {
            continue;
        }
        let line: String = line.chars().take(600).collect();
        batch.push_str(&line);
        batch.push('\n');
        if recent.len() == 24 {
            recent.pop_front();
        }
        recent.push_back(line);
        if last.elapsed().as_millis() >= 150 || batch.len() > 8192 {
            log(std::mem::take(&mut batch));
            last = std::time::Instant::now();
        }
    }
    if !batch.is_empty() {
        log(batch)
    }
    let status = child.wait()?;
    if let Some(e) = error {
        return Err(e.into());
    }
    anyhow::ensure!(
        status.success(),
        "{} ({status})\n{}",
        args.join(" "),
        recent.into_iter().collect::<Vec<_>>().join("\n")
    );
    Ok(())
}

/// Create partition table label (gpt for UEFI, msdos for BIOS)
pub fn create_label(target: &str, boot_mode: &str) -> anyhow::Result<()> {
    let label = if boot_mode.starts_with("uefi") {
        "gpt"
    } else {
        "msdos"
    };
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
    sudo(&[
        "parted",
        "-s",
        target_disk,
        "mkpart",
        part_label,
        fs_type,
        start,
        end,
    ])?;
    if is_boot {
        sudo(&[
            "parted",
            "-s",
            target_disk,
            "set",
            &part_num.to_string(),
            "boot",
            "on",
        ])?;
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

/// Wait for kernel to settle
pub fn udevadm_settle() -> anyhow::Result<()> {
    sudo(&["udevadm", "settle"])
}

use anyhow::{ensure, Context, Result};
use std::collections::BTreeMap;
const MIB: u64 = 1024 * 1024;
type Map = BTreeMap<u32, (u64, u64)>;
#[derive(Debug, PartialEq)]
struct Layout {
    used: Map,
    free: (u64, u64),
}
fn parse_layout(device: &str, text: &str) -> Result<Layout> {
    let mut used = Map::new();
    let mut free = (0, 0);
    let mut gpt = false;
    for line in text.lines() {
        let row: Vec<_> = line.trim_end_matches(';').split(':').collect();
        if row[0] == device {
            gpt = row.get(5) == Some(&"gpt");
            continue;
        }
        if row.len() < 4 {
            continue;
        }
        let bytes = |s: &str| -> Result<u64> {
            Ok(s.strip_suffix('B').context("未知分区单位")?.parse()?)
        };
        let a = bytes(row[1])?;
        let b = bytes(row[2])?.checked_add(1).context("分区边界溢出")?;
        if row.len() == 5 && row[4] == "free" {
            let r = (a.div_ceil(MIB), b / MIB);
            if r.1.saturating_sub(r.0) > free.1 - free.0 {
                free = r
            }
        } else {
            used.insert(row[0].parse()?, (a, b));
        }
    }
    ensure!(gpt, "需要 GPT 分区表");
    Ok(Layout { used, free })
}
fn layout(d: &str) -> Result<Layout> {
    let out = Command::new("sudo")
        .args([
            "-n", "env", "LC_ALL=C", "parted", "-sm", d, "unit", "B", "print", "free",
        ])
        .output()?;
    ensure!(
        out.status.success(),
        "读取分区表失败 {}",
        String::from_utf8_lossy(&out.stderr)
    );
    parse_layout(d, &String::from_utf8(out.stdout)?)
}
fn added(before: &Map, after: &Map, a: u64, b: u64) -> Result<u32> {
    ensure!(
        before.len() + 1 == after.len() && before.iter().all(|(k, v)| after.get(k) == Some(v)),
        "其他分区发生变化，已停止格式化"
    );
    let (&number, &bounds) = after
        .iter()
        .find(|(k, _)| !before.contains_key(k))
        .context("未找到新增分区")?;
    ensure!(bounds == (a * MIB, b * MIB), "新增分区边界与计划不符");
    Ok(number)
}
fn span((a, b): (u64, u64), gib: Option<u64>) -> Result<(u64, u64, u64)> {
    let mid = a + 1024;
    let end = match gib {
        Some(n) => n
            .checked_mul(1024)
            .and_then(|v| mid.checked_add(v))
            .context("容量超出范围")?,
        None => b,
    };
    ensure!(
        mid < end && end <= b,
        "最大连续空闲空间不足，需要额外 1 GiB 用于 EFI"
    );
    Ok((a, mid, end))
}
pub fn allocate(d: &str, size: Option<u64>, fs: &str) -> Result<(String, Option<String>)> {
    let before = layout(d)?;
    let (a, mid, end) = span(before.free, size)?;
    let create = |start, end, kind: &str| {
        create_part(
            d,
            "primary",
            &format!("{start}MiB"),
            &format!("{end}MiB"),
            kind,
            false,
            1,
        )
    };
    create(a, mid, "fat32")?;
    let first = layout(d)?;
    let esp = added(&before.used, &first.used, a, mid)?;
    create(mid, end, "ext4")?;
    let last = layout(d)?;
    let root = added(&first.used, &last.used, mid, end)?;
    sudo(&["parted", "-s", d, "set", &esp.to_string(), "esp", "on"])?;
    udevadm_settle()?;
    ensure!(layout(d)?.used == last.used, "分区表发生变化");
    let root = crate::efi::get_partition_path(d, root);
    let esp = crate::efi::get_partition_path(d, esp);
    let disks = crate::efi::get_disk_data()?;
    let disk = disks.iter().find(|x| x.name == d).context("目标磁盘离线")?;
    for name in [&esp, &root] {
        ensure!(
            disk.children
                .iter()
                .any(|p| &p.name == name && p.available()),
            "新分区不存在或已占用 {name}"
        );
    }
    create_filesystem(&esp, "fat")?;
    create_filesystem(&root, fs)?;
    Ok((root, Some(esp)))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn check_layout() {
        let data="BYT;\n/dev/sda:1B:scsi:512:512:gpt:disk:;\n2:0B:1048575B:1048576B:ext4::;\n1:1048576B:4294967295B:4293918720B:free;";
        let l = parse_layout("/dev/sda", data).unwrap();
        assert_eq!(span(l.free, Some(2)).unwrap(), (1, 1025, 3073));
        assert!(span(l.free, Some(3)).is_err());
        assert!(parse_layout("/dev/sdb", data).is_err());
        let mut after = l.used.clone();
        after.insert(1, (MIB, 1025 * MIB));
        assert_eq!(added(&l.used, &after, 1, 1025).unwrap(), 1);
        after.remove(&2);
        assert!(added(&l.used, &after, 1, 1025).is_err());
    }
}

fn busy_mount(msg: &str) -> bool {
    msg.contains("target is busy")
        || msg.contains("目标忙")
        || msg.contains("device or resource busy")
}

pub fn unmount_target() -> anyhow::Result<()> {
    let mut diagnostic = String::new();
    for attempt in 1..=4 {
        let Err(e) = sudo(&["env", "LC_ALL=C", "umount", "-R", "/mnt"]) else {
            log("已正常卸载 /mnt\n".into());
            return Ok(());
        };
        if !busy_mount(&e.to_string()) {
            return Err(e);
        }
        if attempt == 1 || attempt == 4 {
            // Inspect only real mount points. Never use fuser -k on the Live system.
            let _ = sudo(&["findmnt", "-R", "-o", "TARGET,SOURCE,FSTYPE", "/mnt"]);
            diagnostic.clear();
            for mount in ["/mnt/boot", "/mnt"] {
                if let Ok(out) = Command::new("sudo")
                    .args(["-n", "env", "LC_ALL=C", "fuser", "-vmM", mount])
                    .current_dir("/")
                    .output()
                {
                    if out.status.success() {
                        diagnostic.push_str(&String::from_utf8_lossy(&out.stderr));
                        diagnostic.push_str(&String::from_utf8_lossy(&out.stdout));
                        diagnostic.push('\n');
                    }
                }
            }
            if diagnostic.is_empty() {
                diagnostic.push_str(
                    "未识别占用者，请检查 sudo findmnt -R /mnt 及 sudo fuser -vmM /mnt\n",
                );
            }
            log(diagnostic.clone());
        }
        if attempt == 1 {
            // pacstrap -K may leave helpers using the new keyring even on failure.
            let home = "/mnt/etc/pacman.d/gnupg";
            if std::fs::canonicalize(home).is_ok_and(|path| path == std::path::Path::new(home)) {
                log("尝试释放目标系统 pacman 密钥环后台服务…\n".into());
                if let Err(err) = sudo(&[
                    "timeout",
                    "5",
                    "gpgconf",
                    "--homedir",
                    home,
                    "--kill",
                    "all",
                ]) {
                    log(format!("目标密钥环清理未完成：{err}\n"));
                }
            }
        }
        if attempt == 4 {
            log("/mnt 仍忙，尝试同步数据并延迟卸载…\n".into());
            return lazy_unmount(sudo, || {
                let out = Command::new("findmnt")
                    .args(["-rn", "-o", "TARGET"])
                    .output()?;
                anyhow::ensure!(
                    out.status.success() && !out.stdout.is_empty(),
                    "无法读取挂载表"
                );
                Ok(String::from_utf8_lossy(&out.stdout).into_owned())
            })
            .map_err(|err| anyhow::anyhow!("延迟卸载或验证失败：{err}\n{e}\n{diagnostic}"));
        }
        std::thread::sleep(std::time::Duration::from_secs(attempt));
    }
    unreachable!()
}

#[test]
fn busy_detection() {
    assert!(busy_mount("umount: /mnt: target is busy."));
    assert!(busy_mount("umount: /mnt: 目标忙。"));
    assert!(!busy_mount("umount: /mnt: permission denied"));
}

fn lazy_unmount(
    mut run: impl FnMut(&[&str]) -> anyhow::Result<()>,
    mounts: impl FnOnce() -> anyhow::Result<String>,
) -> anyhow::Result<()> {
    run(&["sync", "-f", "/mnt"])?;
    run(&["umount", "-Rl", "/mnt"])?;
    let targets = mounts()?;
    anyhow::ensure!(
        !targets
            .lines()
            .any(|s| s == "/mnt" || s.starts_with("/mnt/")),
        "/mnt 或其子挂载点仍在挂载表中"
    );
    log("已延迟卸载 /mnt。后台进程可能仍占用磁盘，请关机后再拔盘，重试安装前请重启。\n".into());
    Ok(())
}

#[test]
fn lazy_cleanup() {
    let mut calls = Vec::new();
    lazy_unmount(
        |args| {
            calls.push(args.join(" "));
            Ok(())
        },
        || Ok("/\n/mnt2\n".into()),
    )
    .unwrap();
    assert_eq!(calls, ["sync -f /mnt", "umount -Rl /mnt"]);
    for mount in ["/mnt", "/mnt/boot"] {
        assert!(lazy_unmount(|_| Ok(()), || Ok(mount.into())).is_err());
    }
    assert!(lazy_unmount(|_| anyhow::bail!("sync failed"), || unreachable!()).is_err());
    assert!(lazy_unmount(
        |args| {
            anyhow::ensure!(args[0] == "sync", "umount failed");
            Ok(())
        },
        || unreachable!()
    )
    .is_err());
    assert!(lazy_unmount(|_| Ok(()), || anyhow::bail!("findmnt failed")).is_err());
}
