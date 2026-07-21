use std::os::unix::fs::PermissionsExt;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;

use slint::{Model, ModelRc, SharedString, StandardListViewItem, VecModel};

slint::include_modules!();

mod custom;
mod disk;
mod efi;
mod system;
mod util;

fn main() {
    // 注：不重新以 root 执行，GUI 不含特权操作。
    // 所有 disk/system 操作都内部调用 sudo。
    if let Err(e) = util::ensure_tools() {
        eprintln!("{}", e);
        std::process::exit(1);
    }
    run_gui();
}

fn append_log(weak: &slint::Weak<MainWindow>, msg: &str) {
    let msg = msg.to_string();
    let _ = weak.upgrade_in_event_loop(move |win| {
        let prev = win.get_log_text().to_string();
        win.set_log_text(format!("{}{}\n", prev, msg).into());
    });
}

fn run_gui() {
    let ui = MainWindow::new().unwrap();
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let weak = ui.as_weak();

    append_log(&weak, "安装程序已启动");

    ui.on_on_quit({
        let weak = weak.clone();
        move || {
            append_log(&weak, "用户退出安装程序");
            std::process::exit(0);
        }
    });

    ui.on_on_goto_network({
        let weak = weak.clone();
        move || {
            append_log(&weak, "切换到网络检测页面");
            let w = weak.clone();
            thread::spawn(move || check_network_loop(w));
        }
    });

    ui.on_on_retry_network({
        let weak = weak.clone();
        move || {
            append_log(&weak, "重新检测网络");
            let w = weak.clone();
            thread::spawn(move || check_network_loop(w));
        }
    });

    ui.on_on_connect_wifi({
        let weak = weak.clone();
        move || {
            append_log(&weak, "开始连接 Wi-Fi");
            let weak = weak.clone();
            let w2 = weak.clone();
            weak.upgrade_in_event_loop(move |win| {
                let ssid = win.get_selected_wifi_ssid().to_string();
                let pass = win.get_wifi_password_input().to_string();
                win.set_wifi_connecting(true);
                thread::spawn(move || {
                    match util::connect_wifi(&ssid, &pass) {
                        Ok(()) => {
                            append_log(&w2, &format!("Wi-Fi {} 连接成功", ssid));
                            thread::sleep(std::time::Duration::from_secs(3));
                            check_network_loop(w2);
                        }
                        Err(e) => {
                            w2.upgrade_in_event_loop(move |win| {
                                win.set_wifi_connecting(false);
                                let prev = win.get_log_text().to_string();
                                win.set_log_text(format!("{}连接失败: {}\n", prev, e).into());
                            }).ok();
                        }
                    }
                });
            }).ok();
        }
    });

    ui.on_on_disk_page_shown({
        let weak = weak.clone();
        move || {
            append_log(&weak, "切换到磁盘选择页面，正在扫描磁盘...");
            let weak = weak.clone();
            thread::spawn(move || {
                let disks = efi::get_disk_data().unwrap_or_default();
                let items: Vec<StandardListViewItem> = disks
                    .iter()
                    .map(|d| {
                        let model = if d.model.is_empty() {
                            String::new()
                        } else {
                            format!(" - {}", d.model)
                        };
                        let name = d.name.trim_start_matches("/dev/");
                        StandardListViewItem::from(
                            SharedString::from(format!("/dev/{}{}  ({})", name, model, d.size)),
                        )
                    })
                    .collect();
                weak.upgrade_in_event_loop(move |win| {
                    let model = ModelRc::from(Rc::new(VecModel::from(items)));
                    win.set_disk_list_model(model);
                }).ok();
            });
        }
    });

    ui.on_on_part_page_shown({
        let weak = weak.clone();
        move || {
            append_log(&weak, "切换到分区设置页面");
            let weak = weak.clone();
            weak.upgrade_in_event_loop(move |win| {
                let idx = win.get_disk_selected();
                if idx < 0 {
                    return;
                }
                let disks = efi::get_disk_data().unwrap_or_default();
                if let Some(disk) = disks.get(idx as usize) {
                    let mut items: Vec<StandardListViewItem> = Vec::new();
                    for child in &disk.children {
                        let fs = if child.fstype.is_empty() {
                            "未知".into()
                        } else {
                            child.fstype.clone()
                        };
                        let name = child.name.trim_start_matches("/dev/");
                        items.push(StandardListViewItem::from(SharedString::from(format!(
                            "/dev/{}  ({} fs: {})", name, child.size, fs
                        ))));
                    }
                    let last_label = if disk.children.is_empty() { "清空磁盘并自动分区" } else { "清空磁盘重装" };
                    items.push(StandardListViewItem::from(SharedString::from(last_label)));
                    let model = ModelRc::from(Rc::new(VecModel::from(items)));
                    win.set_part_list_model(model);
                    win.set_part_selected(-1);
                }
            }).ok();
        }
    });

    ui.on_on_fs_selected(move |_idx| {});

    ui.on_on_start_install({
        let weak = weak.clone();
        let cancel = cancel_flag.clone();
        move || {
            append_log(&weak, "开始安装");
            cancel.store(false, Ordering::Relaxed);
            let weak = weak.clone();
            let c = cancel.clone();
            thread::spawn(move || {
                let result = run_install(weak.clone(), c);
                weak.upgrade_in_event_loop(move |win| {
                    win.set_installing(false);
                    match result {
                        Ok(()) => {
                            win.set_install_success(true);
                            win.set_current_page(7);
                        }
                        Err(e) => {
                            win.set_install_success(false);
                            win.set_install_error(e.into());
                            win.set_current_page(7);
                        }
                    }
                }).ok();
            });
        }
    });

    ui.on_on_cancel_install({
        let weak = weak.clone();
        let cancel = cancel_flag.clone();
        move || {
            append_log(&weak, "用户取消安装");
            cancel.store(true, Ordering::Relaxed);
        }
    });

    ui.on_on_reboot({
        let weak = weak.clone();
        move || {
            append_log(&weak, "重启系统");
            std::process::Command::new("sudo").args(["reboot"]).spawn().ok();
        }
    });

    ui.run().unwrap();
}

fn check_network_loop(weak: slint::Weak<MainWindow>) {
    append_log(&weak, "正在检测网络连接...");
    let connected = util::check_network();
    append_log(&weak, if connected { "网络已连接" } else { "网络不可达" });
    let weak2 = weak.clone();
    weak.upgrade_in_event_loop(move |win| {
        win.set_network_checking(false);
        win.set_network_connected(connected);
        let prev = win.get_log_text().to_string();
        if connected {
            win.set_log_text(format!("{}✓ 网络连接正常\n", prev).into());
        } else {
            win.set_log_text(format!("{}未检测到网络连接，正在扫描 Wi-Fi...\n", prev).into());
            thread::spawn(move || {
                let networks = util::scan_wifi().unwrap_or_default();
                let items: Vec<StandardListViewItem> = networks
                    .iter()
                    .map(|(ssid, sec)| {
                        let sec_str = if sec.is_empty() || sec == "--" {
                            "开放"
                        } else {
                            sec.as_str()
                        };
                        StandardListViewItem::from(SharedString::from(format!("{}  ({})", ssid, sec_str)))
                    })
                    .collect();
                weak2.upgrade_in_event_loop(move |win| {
                    let model = ModelRc::from(Rc::new(VecModel::from(items)));
                    win.set_wifi_list_model(model);
                }).ok();
            });
        }
    }).ok();
}

struct InstallConfig {
    disk_name: String,
    boot_mode: String,
    use_existing_index: Option<usize>,
    fs_type: String,
    username: String,
    password: String,
    hostname: String,
    timezone: String,
    kb_layout: String,
    use_mirrors: bool,
}

fn build_config(win: &MainWindow) -> Option<InstallConfig> {
    let disk_idx = win.get_disk_selected();
    if disk_idx < 0 {
        return None;
    }
    let disks = efi::get_disk_data().ok()?;
    let disk = disks.get(disk_idx as usize)?;

    let part_selected = win.get_part_selected() as usize;
    let has_children = !disk.children.is_empty();
    let use_existing_index = if has_children && part_selected < disk.children.len() {
        Some(part_selected)
    } else {
        None
    };

    let fs_items: Vec<SharedString> = win.get_fs_list().iter().collect();
    let fs_idx = win.get_fs_index() as usize;
    let fs_type = fs_items.get(fs_idx).map(|s| s.to_string()).unwrap_or_else(|| "ext4".into());

    let tz_items: Vec<SharedString> = win.get_timezone_list().iter().collect();
    let tz_idx = win.get_timezone_index() as usize;
    let timezone = tz_items.get(tz_idx).map(|s| s.to_string()).unwrap_or_else(|| "Asia/Shanghai".into());

    let kb_items: Vec<SharedString> = win.get_kb_layout_values().iter().collect();
    let kb_idx = win.get_kb_layout_index() as usize;
    let kb_layout = kb_items.get(kb_idx).map(|s| s.to_string()).unwrap_or_else(|| "us".into());

    Some(InstallConfig {
        disk_name: disk.name.clone(),
        boot_mode: efi::get_boot_mode(),
        use_existing_index,
        fs_type,
        username: win.get_username().to_string(),
        password: win.get_password().to_string(),
        hostname: win.get_hostname().to_string(),
        timezone,
        kb_layout,
        use_mirrors: win.get_use_mirrors(),
    })
}

type ProgressFn = Box<dyn Fn(f32, String, String) + Send>;

fn read_config(weak: &slint::Weak<MainWindow>) -> Option<InstallConfig> {
    let result = Arc::new(std::sync::Mutex::new(None));
    let result_clone = result.clone();
    weak.upgrade_in_event_loop(move |win| {
        *result_clone.lock().unwrap() = build_config(&win);
    })
    .ok()?;
    Arc::try_unwrap(result).ok()?.into_inner().ok()?
}

fn run_install(weak: slint::Weak<MainWindow>, cancel: Arc<AtomicBool>) -> Result<(), String> {
    let config = read_config(&weak).ok_or("无效的配置")?;

    let cb: ProgressFn = Box::new({
        let weak = weak.clone();
        move |pct: f32, step: String, log: String| {
            let _ = weak.upgrade_in_event_loop(move |win| {
                win.set_progress(pct);
                win.set_step_text(step.into());
                let prev = win.get_log_text().to_string();
                win.set_log_text(format!("{}{}\n", prev, log).into());
            });
        }
    });

    do_install(&config, &cb, &cancel)
}

fn do_install(
    config: &InstallConfig,
    progress: &ProgressFn,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let raw_disk = &config.disk_name;

    progress(0.0, "准备磁盘...".into(), "准备磁盘分区...".into());

    if cancel.load(Ordering::Relaxed) {
        return Err("安装已取消".into());
    }

    let (disk_root, disk_efi) = match &config.use_existing_index {
        Some(part_idx) => {
            let disks = efi::get_disk_data().map_err(|e| e.to_string())?;
            let disk = disks
                .iter()
                .find(|d| d.name == *raw_disk)
                .ok_or("无法找到磁盘")?;
            let child = &disk.children[*part_idx];
            let efi_part = efi::get_efi_part(raw_disk.trim_start_matches("/dev/"));
            disk::create_filesystem(&child.name, &config.fs_type).map_err(|e| e.to_string())?;
            (child.name.clone(), efi_part)
        }
        None => setup_disk_partitions(raw_disk, &config.boot_mode, &config.fs_type, progress, cancel)?,
    };

    if cancel.load(Ordering::Relaxed) {
        return Err("安装已取消".into());
    }

    progress(0.15, "挂载文件系统...".into(), "挂载分区...".into());
    disk::mount_disk(&disk_root, disk_efi.as_deref()).map_err(|e| e.to_string())?;

    progress(
        0.20,
        "安装基础系统...".into(),
        "开始 pacstrap 安装基础系统...".into(),
    );
    if config.use_mirrors {
        progress(0.20, "配置镜像源...".into(), "配置国内镜像源...".into());
        let _ = system::configure_mirrors();
    }
    system::install_base("/mnt").map_err(|e| e.to_string())?;
    system::generate_fstab("/mnt").map_err(|e| e.to_string())?;

    if cancel.load(Ordering::Relaxed) {
        return Err("安装已取消".into());
    }

    progress(0.50, "配置系统...".into(), "配置系统区域设置...".into());
    system::write_system_file("/mnt", "/etc/locale.gen", "zh_CN.UTF-8 UTF-8\n")
        .map_err(|e| e.to_string())?;
    let _ = system::chroot(&["locale-gen"]);
    system::write_system_file("/mnt", "/etc/locale.conf", "LANG=zh_CN.UTF-8\n")
        .map_err(|e| e.to_string())?;
    let _ = system::chroot(&[
        "ln",
        "-sf",
        &format!("/usr/share/zoneinfo/{}", config.timezone),
        "/etc/localtime",
    ]);
    system::write_system_file("/mnt", "/etc/hostname", &format!("{}\n", config.hostname))
        .map_err(|e| e.to_string())?;
    system::write_system_file(
        "/mnt",
        "/etc/hosts",
        &format!(
            "127.0.0.1   localhost\n::1         localhost\n127.0.1.1   {}.localdomain   {}\n",
            config.hostname, config.hostname
        ),
    )
    .map_err(|e| e.to_string())?;
    system::write_system_file(
        "/mnt",
        "/etc/vconsole.conf",
        &format!("KEYMAP={}\n", config.kb_layout),
    )
    .map_err(|e| e.to_string())?;

    progress(0.60, "创建用户...".into(), "创建用户账户...".into());
    system::create_user("/mnt", &config.username).map_err(|e| e.to_string())?;
    system::set_passwd("/mnt", &config.username, &config.password)
        .map_err(|e| e.to_string())?;
    system::set_passwd("/mnt", "root", &config.password)
        .map_err(|e| e.to_string())?;
    system::write_system_file("/mnt", "/etc/sudoers.d/wheel", "%wheel ALL=(ALL:ALL) ALL\n")
        .map_err(|e| e.to_string())?;
    let _ = std::fs::set_permissions(
        "/mnt/etc/sudoers.d/wheel",
        std::fs::Permissions::from_mode(0o440),
    );

    progress(
        0.70,
        "启用 NetworkManager...".into(),
        "启用 NetworkManager...".into(),
    );
    let _ = system::chroot(&["systemctl", "enable", "NetworkManager"]);

    progress(
        0.75,
        "重建 initramfs...".into(),
        "重建 initramfs...".into(),
    );
    system::regenerate_initramfs();

    progress(
        0.80,
        "安装引导程序...".into(),
        "安装 GRUB...".into(),
    );
    let boot_mode = &config.boot_mode;
    if boot_mode == "boot" {
        system::chroot(&["grub-install", "--target=i386-pc", raw_disk])
            .map_err(|e| e.to_string())?;
    } else {
        let target = if boot_mode == "uefi" {
            "--target=x86_64-efi"
        } else {
            "--target=i386-efi"
        };
        system::chroot(&["grub-install", target, "--efi-directory=/boot", "--bootloader-id=GRUB"])
            .map_err(|e| e.to_string())?;
    }
    system::chroot(&["grub-mkconfig", "-o", "/boot/grub/grub.cfg"])
        .map_err(|e| e.to_string())?;

    progress(
        0.90,
        "执行自定义操作...".into(),
        "执行自定义安装步骤...".into(),
    );
    custom::run("/mnt", &config.password);

    progress(
        0.95,
        "卸载文件系统...".into(),
        "卸载文件系统...".into(),
    );
    system::umount_all();

    progress(1.0, "安装完成！".into(), "✓ ElvaraOS 安装完成！".into());
    Ok(())
}

fn setup_disk_partitions(
    raw_disk: &str,
    boot_mode: &str,
    fs_type: &str,
    progress: &ProgressFn,
    cancel: &AtomicBool,
) -> Result<(String, Option<String>), String> {
    let label_type = if boot_mode.starts_with("uefi") {
        "GPT"
    } else {
        "MBR"
    };
    progress(
        0.05,
        "创建分区表...".into(),
        format!("创建分区表 ({})...", label_type),
    );

    for _ in 0..2 {
        let _ = std::process::Command::new("sudo")
            .args(["umount", "-R", "/mnt"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        let _ = std::process::Command::new("sudo")
            .args(["umount", "-Rl", "/mnt"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }

    disk::create_label(raw_disk, boot_mode).map_err(|e| e.to_string())?;

    if cancel.load(Ordering::Relaxed) {
        return Err("安装已取消".into());
    }

    if boot_mode == "boot" {
        progress(0.08, "创建分区...".into(), "创建 BIOS 引导分区...".into());
        disk::create_part(raw_disk, "primary", "1MiB", "100%", "ext4", true, 1)
            .map_err(|e| e.to_string())?;
        disk::udevadm_settle().map_err(|e| e.to_string())?;
        let root = efi::get_partition_path(raw_disk, 1);
        progress(
            0.10,
            "格式化...".into(),
            format!("格式化 {} 为 {}...", root, fs_type),
        );
        disk::create_filesystem(&root, fs_type).map_err(|e| e.to_string())?;
        Ok((root, None))
    } else {
        progress(
            0.08,
            "创建 EFI 分区...".into(),
            "创建 EFI 系统分区 (512MiB)...".into(),
        );
        disk::create_part(raw_disk, "primary", "1MiB", "513MiB", "fat32", false, 1)
            .map_err(|e| e.to_string())?;
        progress(0.09, "创建根分区...".into(), "创建根分区...".into());
        disk::create_part(raw_disk, "primary", "513MiB", "100%", fs_type, false, 2)
            .map_err(|e| e.to_string())?;
        let _ = std::process::Command::new("sudo")
            .args(["parted", "-s", raw_disk, "set", "1", "esp", "on"])
            .status();
        disk::udevadm_settle().map_err(|e| e.to_string())?;
        let efi_part = efi::get_partition_path(raw_disk, 1);
        let root = efi::get_partition_path(raw_disk, 2);
        progress(
            0.10,
            "格式化...".into(),
            format!("格式化 EFI 分区 ({}) 和根分区 ({})...", efi_part, root),
        );
        disk::create_filesystem(&efi_part, "fat").map_err(|e| e.to_string())?;
        disk::create_filesystem(&root, fs_type).map_err(|e| e.to_string())?;
        Ok((root, Some(efi_part)))
    }
}
