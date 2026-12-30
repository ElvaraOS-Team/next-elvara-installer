use crate::disk::sudo;
use std::io::Write;
use std::process::{Command, Stdio};
const CUSTOM_PACKAGES: &str = include_str!("../custom/packages.txt");

pub fn chroot(args: &[&str]) -> anyhow::Result<()> {
    let mut full = vec!["arch-chroot", "/mnt"];
    full.extend_from_slice(args);
    sudo(&full)
}

fn pipe(args: &[&str], data: &[u8]) -> anyhow::Result<()> {
    let mut child = Command::new("sudo")
        .arg("-n")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    let written = child.stdin.take().unwrap().write_all(data);
    let status = child.wait()?;
    written?;
    anyhow::ensure!(status.success(), "{} 执行失败 ({status})", args.join(" "));
    Ok(())
}
pub fn write_system_file(mount_point: &str, path: &str, content: &str) -> anyhow::Result<()> {
    pipe(
        &["tee", &format!("{mount_point}{path}")],
        content.as_bytes(),
    )
}
pub fn configure_mirrors() -> anyhow::Result<()> {
    let path = "/etc/pacman.d/mirrorlist";
    let current = std::fs::read_to_string(path)?;
    let mut text = String::new();
    for host in [
        "mirrors.ustc.edu.cn",
        "mirrors.bfsu.edu.cn",
        "mirrors.aliyun.com",
        "mirrors.zju.edu.cn",
        "mirrors.tuna.tsinghua.edu.cn",
    ] {
        text.push_str(&format!(
            "Server = https://{host}/archlinux/$repo/os/$arch\n"
        ));
    }
    let preferred = text.clone();
    for line in current
        .lines()
        .filter(|l| !preferred.lines().any(|p| p == l.trim()))
    {
        text.push_str(line);
        text.push('\n');
    }
    if text != current {
        pipe(&["tee", path], text.as_bytes())?;
    }
    Ok(())
}
pub fn generate_fstab(mount_point: &str) -> anyhow::Result<()> {
    let out = Command::new("sudo")
        .args(["-n", "genfstab", "-U", mount_point])
        .output()?;
    anyhow::ensure!(
        out.status.success() && !out.stdout.is_empty(),
        "genfstab: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    write_system_file(mount_point, "/etc/fstab", std::str::from_utf8(&out.stdout)?)
}
pub fn create_user(_mount_point: &str, username: &str) -> anyhow::Result<()> {
    chroot(&[
        "useradd",
        "-m",
        "-G",
        "wheel",
        "-s",
        "/usr/bin/fish",
        username,
    ])
}
pub fn set_passwd(mount_point: &str, user: &str, password: &str) -> anyhow::Result<()> {
    pipe(
        &["arch-chroot", mount_point, "chpasswd"],
        format!("{user}:{password}\n").as_bytes(),
    )
}
pub fn install_base(mount_point: &str, fs: &str) -> anyhow::Result<()> {
    let mut args = vec!["pacstrap", "-K", mount_point];
    args.extend(
        CUSTOM_PACKAGES
            .lines()
            .flat_map(|line| line.split('#').next().unwrap().split_whitespace()),
    );
    match fs {
        "ext4" => {}
        "xfs" => args.push("xfsprogs"),
        "f2fs" => args.push("f2fs-tools"),
        "btrfs" => args.push("btrfs-progs"),
        _ => anyhow::bail!("不支持的文件系统"),
    }
    download("", || sudo(&args))
}

pub(crate) fn transfer_error(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    [
        "operation too slow",
        "failed retrieving file",
        "failed to retrieve some files",
        "could not retrieve some files",
        "无法获取某些文件",
        "获取文件失败",
        "connection timed out",
    ]
    .iter()
    .any(|msg| lower.contains(msg))
}

fn reorder(text: &str, error: &str, cn: bool) -> Option<String> {
    let mut lines: Vec<_> = text.lines().collect();
    let mut active = !cn;
    let mut servers = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let line = line.trim();
        if line.starts_with('[') {
            active = cn && line == "[archlinuxcn]";
        }
        if !active {
            continue;
        }
        if let Some(url) = line.strip_prefix("Server = https://") {
            let host = url.split('/').next().unwrap();
            let failed = error.lines().any(|l| transfer_error(l) && l.contains(host));
            servers.push((i, failed));
        }
    }
    let mut sorted = servers.clone();
    sorted.sort_by_key(|s| s.1);
    if sorted == servers {
        return None;
    }
    let original = lines.clone();
    for ((i, _), (j, _)) in servers.into_iter().zip(sorted) {
        lines[i] = original[j];
    }
    Some(lines.join("\n") + "\n")
}

pub fn download(root: &str, mut run: impl FnMut() -> anyhow::Result<()>) -> anyhow::Result<()> {
    for attempt in 1..=3 {
        let Err(e) = run() else { return Ok(()) };
        let error = e.to_string();
        if attempt == 3 || !transfer_error(&error) {
            return Err(e);
        }
        for path in ["/etc/pacman.d/mirrorlist", "/etc/pacman.conf"] {
            let file = format!("{root}{path}");
            if std::path::Path::new(&file).is_symlink() {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            if let Some(new) = reorder(&text, &error, path.ends_with(".conf")) {
                write_system_file(root, path, &new)?;
                crate::disk::log(format!("{file} 已降低故障镜像优先级\n"));
            }
        }
        crate::disk::log(format!("下载失败，等待重试（第 {} / 3 次）\n", attempt + 1));
        std::thread::sleep(std::time::Duration::from_secs(5 * attempt));
    }
    unreachable!()
}

#[cfg(test)]
mod network_tests {
    use super::*;
    #[test]
    fn slow_mirror() {
        let err = "错误：无法从 mirrors.bfsu.edu.cn : Operation too slow 获取文件 opencc";
        let a = "Server = https://mirrors.bfsu.edu.cn/archlinux\n";
        let b = "Server = https://mirrors.aliyun.com/archlinux\n";
        assert_eq!(
            reorder(&format!("{a}{b}"), err, false),
            Some(format!("{b}{a}"))
        );
        assert_eq!(reorder(a, err, false), None);
        let conf = format!("[archlinuxcn]\n{a}{b}[shorin-arch]\n{a}");
        assert_eq!(
            reorder(&conf, err, true),
            Some(format!("[archlinuxcn]\n{b}{a}[shorin-arch]\n{a}"))
        );
        assert!(!transfer_error("invalid signature"));
    }
}
