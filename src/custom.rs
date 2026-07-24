#![allow(dead_code)]
/// 自定义安装步骤
/// 修改此文件以添加安装后的自定义操作（编译时嵌入二进制）。
/// 返回 `Ok(true)`：执行了自定义操作并完成。
/// 返回 `Ok(false)`：没有配置自定义操作，安装程序将跳过此阶段。
/// 返回 `Err(...)`：自定义操作失败，安装程序将停止并显示错误。
use std::process::Command;

#[allow(unused_variables)]
pub fn run(mount_point: &str, user_password: &str) -> Result<bool, String> {
    log::info!(target: "installer::custom", "未配置自定义安装操作");
    // 示例：安装自定义包、复制配置文件、执行脚本等
    // chroot(mount_point, &["pacman", "-S", "--noconfirm", "vim"])?;
    // write_file(mount_point, "/etc/custom.conf", b"setting=value\n")?;
    // return Ok(true);
    Ok(false)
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
    use std::io::Write;
    let full_path = format!("{}{}", mount_point, path);
    if let Some(parent) = std::path::Path::new(&full_path).parent() {
        let status = Command::new("sudo")
            .args(["mkdir", "-p"])
            .arg(parent)
            .status()
            .map_err(|e| format!("failed to create {}: {}", parent.display(), e))?;
        if !status.success() {
            return Err(format!("failed to create {}: {}", parent.display(), status));
        }
    }
    let mut child = Command::new("sudo")
        .args(["tee", &full_path])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("failed to write {}: {}", full_path, e))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(content)
            .map_err(|e| format!("failed to send contents to {}: {}", full_path, e))?;
    }
    let status = child
        .wait()
        .map_err(|e| format!("failed waiting for {} write: {}", full_path, e))?;
    if !status.success() {
        return Err(format!("failed to write {}: {}", full_path, status));
    }
    log::info!(target: "installer::custom", "写入 {full_path}");
    Ok(())
}
