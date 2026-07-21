#![allow(dead_code)]
/// 自定义安装步骤
/// 修改此文件以添加安装后的自定义操作（编译时嵌入二进制）
use std::process::Command;

#[allow(unused_variables)]
pub fn run(mount_point: &str, user_password: &str) {
    eprintln!("请修改 src/custom.rs 以进行自定义操作");
    // 示例：安装自定义包、复制配置文件、执行脚本等
    // let _ = chroot(mount_point, &["pacman", "-S", "--noconfirm", "vim"]);
    // let _ = write_file(mount_point, "/etc/custom.conf", b"setting=value\n");
}

fn chroot(mount_point: &str, args: &[&str]) -> Result<(), String> {
    let mut cmd = vec!["sudo", "arch-chroot", mount_point];
    cmd.extend_from_slice(args);
    let status = Command::new(cmd[0])
        .args(&cmd[1..])
        .status()
        .map_err(|e| format!("Failed to run chroot: {}", e))?;
    if !status.success() {
        return Err(format!("chroot command failed: {}", args.join(" ")));
    }
    Ok(())
}

fn write_file(mount_point: &str, path: &str, content: &[u8]) -> Result<(), String> {
    use std::fs;
    use std::io::Write;
    let full_path = format!("{}{}", mount_point, path);
    if let Some(parent) = std::path::Path::new(&full_path).parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir error: {}", e))?;
    }
    let mut f = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&full_path)
        .map_err(|e| format!("open error: {}", e))?;
    f.write_all(content).map_err(|e| format!("write error: {}", e))?;
    eprintln!("写入 {}", full_path);
    Ok(())
}
