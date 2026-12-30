use crate::{
    disk::sudo,
    system::{chroot, write_system_file},
    InstallConfig, ProgressFn,
};
use anyhow::{ensure, Context, Result};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(serde::Deserialize, Debug)]
pub struct Profile {
    pub key: String,
    pub name: String,
    pub description: String,
    session: String,
    packages: String,
    files: String,
    manager: String,
    checks: Vec<String>,
}
pub fn profiles() -> Result<Vec<Profile>> {
    Ok(serde_json::from_str(include_str!(
        "../custom/desktops.json"
    ))?)
}

const HARDWARE: &str = include_str!("../custom/packages-hardware.txt");
const STORAGE: &str = include_str!("../custom/packages-storage.txt");
const DESKTOP: &str = include_str!("../custom/packages-desktop.txt");
const EXTRA: &str = include_str!("../custom/packages-extra.txt");

fn packages(text: &str) -> Result<Vec<&str>> {
    let mut names = vec![];
    for line in text.lines() {
        let name = line.split('#').next().unwrap().trim();
        if name.is_empty() {
            continue;
        }
        ensure!(
            name.as_bytes()[0].is_ascii_alphanumeric()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b)),
            "无效的软件包名 {name}"
        );
        if !names.contains(&name) {
            names.push(name)
        }
    }
    ensure!(!names.is_empty(), "软件包列表为空");
    Ok(names)
}
fn resources() -> Result<PathBuf> {
    // Cargo may put test executables outside the source tree.
    #[cfg(test)]
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    #[cfg(not(test))]
    let base = {
        let exe = std::env::current_exe()?;
        let dir = exe.parent().context("无法定位安装器目录")?;
        if cfg!(debug_assertions) && !dir.join("custom/shorin-arch-setup").exists() {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        } else {
            dir.to_owned()
        }
    };
    let root = base.join("custom/shorin-arch-setup");
    let key = root.join("resources/shorin-arch/shorin-arch.asc");
    let meta = key
        .metadata()
        .with_context(|| format!("无法读取 {}，请检查 Shorin 子模块或安装包", key.display()))?;
    ensure!(
        meta.is_file() && meta.len() > 0,
        "无效的 Shorin 密钥文件 {}",
        key.display()
    );
    Ok(root)
}
fn wallpapers(key: &str) -> bool {
    matches!(
        key,
        "shorinniri" | "shorindmsgit" | "caelestia" | "minimallabwc" | "shorinnocniri"
    )
}
fn minimal(key: &str) -> bool {
    matches!(key, "minimalniri" | "minimallabwc")
}
fn app_list(root: &Path, kde: bool) -> Result<String> {
    let files: &[&str] = if kde {
        &["kde-common-applist.txt", "kde-applist.txt"]
    } else {
        &["common-applist.txt"]
    };
    let mut s = String::new();
    for file in files {
        s += &std::fs::read_to_string(root.join(file))?;
        s.push('\n')
    }
    Ok(s)
}
pub fn preflight(p: &Profile, apps: bool) -> Result<()> {
    for text in [include_str!("../custom/packages.txt"), HARDWARE, STORAGE] {
        packages(text)?;
    }
    if p.key == "none" {
        return Ok(());
    }
    let root = resources()?;
    packages(DESKTOP)?;
    packages(&p.packages.replace(' ', "\n"))?;
    for (needed, name) in [
        (!p.files.is_empty(), p.files.as_str()),
        (wallpapers(&p.key), "resources/Wallpapers"),
        (minimal(&p.key), "resources/minimal-gtk-3.0"),
    ] {
        ensure!(!needed || root.join(name).is_dir(), "缺少桌面资源 {name}");
    }
    if apps {
        packages(EXTRA)?;
        packages(&app_list(&root, p.key == "kde")?)?;
    }
    Ok(())
}
fn output(cmd: &[&str]) -> Result<String> {
    let out = Command::new("sudo")
        .args(["-n", "arch-chroot", "/mnt"])
        .args(cmd)
        .output()?;
    ensure!(
        out.status.success(),
        "{}: {}",
        cmd.join(" "),
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(String::from_utf8(out.stdout)?.trim().into())
}
fn write(file: &str, value: &str) -> Result<()> {
    write_system_file("/mnt", file, value)
}
fn read(file: &str) -> Result<String> {
    Ok(std::fs::read_to_string(format!("/mnt{file}"))?)
}
fn grub(key: &str, value: &str) -> Result<()> {
    let text = read("/etc/default/grub")?;
    let lines = text
        .lines()
        .filter(|l| !l.starts_with(&format!("{key}=")))
        .collect::<Vec<_>>()
        .join("\n");
    write("/etc/default/grub", &format!("{lines}\n{key}={value}\n"))
}
fn pac(names: &[&str]) -> Result<()> {
    crate::system::download("/mnt", || {
        chroot(&[&["pacman", "-S", "--needed", "--noconfirm"][..], names].concat())
    })
}
fn repos(root: &Path, t: &mut Target) -> Result<()> {
    let mut conf = read("/etc/pacman.conf")?;
    for (name,lines) in [("multilib","Include = /etc/pacman.d/mirrorlist"),("archlinuxcn","Server = https://mirrors.ustc.edu.cn/archlinuxcn/$arch\nServer = https://repo.archlinuxcn.org/$arch")]{
        if !conf.lines().any(|l|l.trim()==format!("[{name}]")){conf+=&format!("\n[{name}]\n{lines}\n")}
    }
    write("/etc/pacman.conf", &conf)?;
    chroot(&[
        "pacman",
        "-Syu",
        "--needed",
        "--noconfirm",
        "archlinuxcn-keyring",
    ])?;
    pac(&["yay", "paru"])?;
    let key = "/var/lib/elvara/shorin-arch.asc";
    sudo(&[
        "install",
        "-Dm644",
        root.join("resources/shorin-arch/shorin-arch.asc")
            .to_str()
            .context("资源路径无效")?,
        &format!("/mnt{key}"),
    ])?;
    let keys = output(&["gpg", "--batch", "--with-colons", "--show-keys", key])?;
    let fingerprint = "8ED9ABE61CDBAABAC4B6A694C9218E60C13B4BA8";
    ensure!(
        keys.lines().filter(|l| l.starts_with("pub:")).count() == 1
            && keys
                .lines()
                .find(|l| l.starts_with("fpr:"))
                .and_then(|l| l.split(':').nth(9))
                == Some(fingerprint),
        "Shorin 仓库签名密钥不匹配"
    );
    chroot(&["pacman-key", "--add", key])?;
    chroot(&["pacman-key", "--lsign-key", fingerprint])?;
    write(
        "/etc/pacman.conf",
        &format!("{conf}\n[shorin-arch]\nServer = https://repo.shorin.xyz/archlinux/$arch\n"),
    )?;
    if chroot(&["pacman", "-Sy", "--noconfirm"]).is_err() {
        write("/etc/pacman.conf", &conf)?;
        t.warn("Shorin 仓库无法同步，改用 AUR".into());
        chroot(&["pacman", "-Sy", "--noconfirm"])?;
    }
    chroot(&["pacman", "-Su", "--noconfirm"])
}
struct Target<'a> {
    cfg: &'a InstallConfig,
    progress: &'a ProgressFn,
    cancel: &'a AtomicBool,
    warnings: Vec<String>,
    stage: String,
    pct: f32,
}
impl Target<'_> {
    fn check(&self) -> Result<()> {
        ensure!(!self.cancel.load(Ordering::Relaxed), "已停止安装");
        Ok(())
    }
    fn step(&mut self, p: f32, name: &str) -> Result<()> {
        self.check()?;
        self.stage = name.into();
        self.pct = p;
        (self.progress)(p, name.into(), name.into());
        Ok(())
    }
    fn warn(&mut self, msg: String) {
        (self.progress)(self.pct, self.stage.clone(), format!("警告 · {msg}"));
        self.warnings.push(msg);
    }
    fn user(&self, args: &[&str]) -> Result<()> {
        let user = &self.cfg.username;
        let home = format!("/home/{user}");
        let mut cmd = vec![
            "runuser",
            "-u",
            user.as_str(),
            "--",
            "env",
            "-u",
            "DBUS_SESSION_BUS_ADDRESS",
            "-u",
            "XDG_RUNTIME_DIR",
            "-C",
            &home,
        ];
        let home_env = format!("HOME={home}");
        cmd.extend([home_env.as_str(), "GIT_TERMINAL_PROMPT=0"]);
        cmd.extend_from_slice(args);
        chroot(&cmd)
    }
    fn yay(&self, names: &[&str]) -> Result<()> {
        if names.is_empty() {
            return Ok(());
        }
        crate::system::download("/mnt", || {
            self.user(
                &[
                    &[
                        "yay",
                        "-S",
                        "--needed",
                        "--noconfirm",
                        "--answerdiff=None",
                        "--answerclean=None",
                    ][..],
                    names,
                ]
                .concat(),
            )
        })?;
        chroot(&[&["pacman", "-T"][..], names].concat())
    }
    fn optional(&mut self, names: &[&str], aur: bool) -> Result<()> {
        self.check()?;
        if names.is_empty() {
            return Ok(());
        }
        let r = if aur { self.yay(names) } else { pac(names) };
        if r.is_err() {
            if names.len() == 1 {
                self.warn(format!("可选软件安装失败 · {}", names[0]))
            } else {
                let (a, b) = names.split_at(names.len() / 2);
                self.optional(a, aur)?;
                self.optional(b, aur)?;
            }
        }
        Ok(())
    }
    fn deploy(&self, root: &Path, source: &str, dest: &str) -> Result<()> {
        let stage = output(&["mktemp", "-d", "/var/tmp/elvara.XXXXXXXX"])?;
        ensure!(
            stage.starts_with("/var/tmp/elvara.") && !stage[16..].contains('/'),
            "无效暂存路径"
        );
        let result = (|| -> Result<()> {
            sudo(&[
                "cp",
                "-a",
                root.join(source).to_str().context("资源路径无效")?,
                &format!("/mnt{stage}/data"),
            ])?;
            chroot(&["chmod", "-R", "a+rX,go-w", &stage])?;
            self.user(&[
                "rsync",
                "-rlc",
                "--safe-links",
                "--mkpath",
                &format!("{stage}/data/"),
                &format!("/home/{}/{dest}", self.cfg.username),
            ])
        })();
        chroot(&["rm", "-rf", "--", &stage])?;
        result
    }
    fn drivers(&mut self) -> Result<()> {
        let user = &self.cfg.username;
        if let Err(e) = self.yay(&["chwd-arch-git"]).and_then(|_| {
            ensure!(
                output(&["chwd", "--help"])?.contains("--build-user"),
                "chwd 不支持指定用户"
            );
            chroot(&["chwd", "-a", "--build-user", user])
        }) {
            self.warn(format!("请在重启前检查显卡驱动 · {e}"))
        }
        if Path::new("/mnt/usr/src").is_dir()
            && std::fs::read_dir("/mnt/usr/src")?
                .flatten()
                .any(|e| e.path().join("dkms.conf").exists())
        {
            for entry in std::fs::read_dir("/mnt/usr/lib/modules")? {
                let path = entry?.path();
                if std::fs::read_to_string(path.join("pkgbase"))
                    .unwrap_or_default()
                    .trim()
                    == "linux-zen"
                {
                    chroot(&[
                        "dkms",
                        "autoinstall",
                        "-k",
                        &path.file_name().unwrap().to_string_lossy(),
                    ])?;
                }
            }
        }
        Ok(())
    }

    fn desktop(&self, root: &Path) -> Result<()> {
        let p = &self.cfg.desktop;
        let key = p.key.as_str();
        self.yay(&p.packages.split_whitespace().collect::<Vec<_>>())?;
        self.check()?;
        if !p.files.is_empty() {
            self.deploy(root, &p.files, "")?
        }
        if wallpapers(key) {
            self.deploy(root, "resources/Wallpapers", "Pictures/Wallpapers/")?
        }
        if minimal(key) || key == "shorinnocniri" {
            self.yay(&["thunar-smart-actions-git"])?;
            chroot(&["pacman", "-T", "thunar-smart-actions-git>=r14"])?;
            let xml = ".config/xfce4/xfconf/xfce-perchannel-xml/thunar.xml";
            if self.user(&["test", "-f", xml]).is_ok() {
                self.user(&[
                    "sed",
                    "-i",
                    &format!("s#/home/shorin#/home/{}#g", self.cfg.username),
                    xml,
                ])?;
            }
        }
        if minimal(key) {
            self.deploy(root, "resources/minimal-gtk-3.0", ".config/gtk-3.0/")?
        }
        match key {
            "minimalniri" => self.user(&["touch", ".config/niri/output.kdl"])?,
            "shorinniri" => self.user(&["shorinniri", "init"])?,
            "shorindmsgit" => {
                self.user(&["shorindms", "init"])?;
                self.user(&[
                    "env",
                    "DMS_PRIVESC=sudo",
                    "dms-greeter",
                    "install",
                    "--yes",
                    "--compositor",
                    "niri",
                ])?;
            }
            "dms" => self.user(&[
                "dms",
                "setup",
                "headless",
                "--compositor",
                "niri",
                "--terminal",
                "kitty",
                "--stock-binds",
            ])?,
            "caelestia" => self.user(&[
                "dbus-run-session",
                "--",
                "caelestia",
                "install",
                "--noconfirm",
            ])?,
            "inir" => {
                self.user(&[
                    "git",
                    "clone",
                    "--depth",
                    "1",
                    "https://github.com/snowarch/inir.git",
                    "inir",
                ])?;
                self.user(&[
                    "dbus-run-session",
                    "--",
                    "./inir/setup",
                    "install",
                    "-y",
                    "--skip-sysupdate",
                ])?;
            }
            "end4" => {
                self.user(&["mkdir", "-p", ".cache"])?;
                self.user(&[
                    "git",
                    "clone",
                    "--depth",
                    "1",
                    "https://github.com/end-4/dots-hyprland.git",
                    ".cache/dots-hyprland",
                ])?;
                self.user(&[
                    "env",
                    "-C",
                    ".cache/dots-hyprland",
                    "UV_VENV_CLEAR=1",
                    "dbus-run-session",
                    "--",
                    "./setup",
                    "install",
                    "--force",
                    "--skip-sysupdate",
                    "--skip-plasmaintg",
                ])?;
            }
            "minimallabwc" | "gnome" | "kde" | "shorinnocniri" => {}
            _ => anyhow::bail!("未知桌面 {key}"),
        }
        if p.manager.starts_with("ly@") {
            pac(&["ly"])?
        }
        chroot(&["systemctl", "enable", &p.manager])?;
        chroot(&["systemctl", "set-default", "graphical.target"])
    }
    fn apps(&mut self, root: &Path) -> Result<()> {
        self.optional(&packages(EXTRA)?, false)?;
        let text = app_list(root, self.cfg.desktop.key == "kde")?;
        let mut names = packages(&text)?;
        let lazy = names.contains(&"lazyvim");
        if lazy {
            names.retain(|n| *n != "lazyvim");
            for dep in [
                "neovim",
                "ripgrep",
                "fd",
                "ttf-googlesanscode-nerd",
                "git",
                "tree-sitter-cli",
            ] {
                if !names.contains(&dep) {
                    names.push(dep)
                }
            }
        }
        self.optional(&names, true)?;
        if lazy
            && self
                .user(&[
                    "git",
                    "clone",
                    "--depth=1",
                    "https://github.com/LazyVim/starter",
                    ".config/nvim",
                ])
                .is_err()
        {
            self.warn("LazyVim 配置失败".into())
        }
        Ok(())
    }
    fn build(&mut self, root: &Path) -> Result<()> {
        let rule = "/etc/sudoers.d/zz-elvara-build";
        let expiry = output(&["date", "-u", "-d", "+12 hours", "+%Y%m%d%H%M%SZ"])?;
        let user = &self.cfg.username;
        chroot(&["mkdir", "/var/lib/elvara/build-lock"])?;
        let r = (|| -> Result<()> {
            chroot(&["test", "!", "-e", rule])?;
            let tmp = "/var/lib/elvara/build-lock/rule";
            write(
                tmp,
                &format!("{user} ALL=(root) NOTAFTER={expiry} NOPASSWD: /usr/bin/pacman\n"),
            )?;
            chroot(&["chmod", "0440", tmp])?;
            chroot(&["visudo", "-cf", tmp])?;
            chroot(&["ln", tmp, rule])?;
            let work = (|| -> Result<()> {
                self.user(&["sudo", "-n", "/usr/bin/pacman", "--version"])?;
                self.step(0.84, "安装硬件驱动")?;
                self.drivers()?;
                self.step(0.86, &format!("安装 {}", self.cfg.desktop.name))?;
                self.desktop(root)?;
                if self.cfg.apps {
                    self.step(0.89, "安装额外应用")?;
                    self.apps(root)?;
                }
                Ok(())
            })();
            chroot(&["rm", "-f", rule]).context("清理临时 pacman 授权失败")?;
            work
        })();
        chroot(&["rm", "-f", "/var/lib/elvara/build-lock/rule"])?;
        chroot(&["rmdir", "/var/lib/elvara/build-lock"])?;
        r
    }
    fn verify(&self) -> Result<()> {
        let p = &self.cfg.desktop;
        let mut args = vec!["pacman", "-T"];
        args.extend(p.packages.split_whitespace());
        chroot(&args)?;
        for f in &p.checks {
            self.user(&["test", "-e", &format!(".config/{f}")])?
        }
        ensure!(
            ["wayland-sessions", "xsessions"]
                .iter()
                .any(|d| Path::new(&format!("/mnt/usr/share/{d}/{}.desktop", p.session)).is_file()),
            "缺少桌面会话 {}",
            p.session
        );
        ensure!(
            output(&["systemctl", "is-enabled", &p.manager])? == "enabled"
                && output(&["systemctl", "get-default"])? == "graphical.target",
            "登录管理器或图形启动目标配置异常"
        );
        Ok(())
    }
    fn branding(&mut self) -> Result<()> {
        let tool = "/usr/local/bin/ElvaraOSTools";
        if !Path::new(tool).is_file() {
            self.warn("未发现 Live 工具箱，跳过品牌资源".into());
            return Ok(());
        }
        let mut files = vec![
            tool,
            "/usr/share/applications/elvara-os-tools.desktop",
            "/etc/profile.d/fcitx5.sh",
            "/etc/xdg/autostart/fcitx5.desktop",
            "/etc/default/earlyoom",
            "/etc/os-release",
        ]
        .into_iter()
        .map(PathBuf::from)
        .collect::<Vec<_>>();
        if let Ok(entries) = std::fs::read_dir("/usr/share/pixmaps") {
            files.extend(
                entries
                    .flatten()
                    .filter(|e| e.file_name().to_string_lossy().starts_with("elvara"))
                    .map(|e| e.path()),
            )
        }
        for path in files.into_iter().filter(|f| f.is_file()) {
            let src = path.to_str().context("图标路径无效")?;
            let dest = format!("/mnt{src}");
            sudo(&[
                "install",
                "-D",
                if src == tool { "-m755" } else { "-m644" },
                src,
                &dest,
            ])?;
        }
        Ok(())
    }
    fn install(&mut self) -> Result<()> {
        self.step(0.81, "检查账户并安装硬件与存储工具")?;
        let user = &self.cfg.username;
        let passwd = output(&["getent", "passwd", user])?;
        let fields: Vec<_> = passwd.split(':').collect();
        ensure!(
            fields.len() == 7
                && fields[0] == user
                && (1000..60000).contains(&fields[2].parse::<u32>()?)
                && fields[5] == format!("/home/{user}"),
            "账户或主目录无效"
        );
        ensure!(
            output(&["env", "LC_ALL=C", "passwd", "-S", user])?
                .split_whitespace()
                .nth(1)
                == Some("P"),
            "账户没有可用密码"
        );
        self.user(&["test", "-w", fields[5]])?;
        for group in [HARDWARE, STORAGE] {
            self.optional(&packages(group)?, false)?
        }
        if self.cfg.iwd {
            pac(&["iwd", "impala"])?;
            chroot(&["systemctl", "enable", "iwd"])?;
            chroot(&["mkdir", "-p", "/etc/NetworkManager/conf.d"])?;
            write(
                "/etc/NetworkManager/conf.d/iwd.conf",
                "[device]\nwifi.backend=iwd\n",
            )?;
        }
        if self.cfg.dualboot {
            match pac(&["os-prober", "exfatprogs", "fuse3"]).and_then(|_| output(&["os-prober"])) {
                Ok(s) if s.to_lowercase().contains("windows") => {
                    grub("GRUB_DISABLE_OS_PROBER", "false")?
                }
                _ => self.warn("未找到 Windows 或启动项检测失败".into()),
            }
        }
        if self.cfg.desktop.key != "none" {
            let root = resources()?;
            self.step(0.82, "配置软件仓库与桌面依赖")?;
            repos(&root, self)?;
            pac(&packages(DESKTOP)?)?;
            chroot(&["systemctl", "enable", "power-profiles-daemon"])?;
            chroot(&[
                "systemctl",
                "--global",
                "enable",
                "pipewire",
                "pipewire-pulse",
                "wireplumber",
            ])?;
            self.user(&["xdg-user-dirs-update"])?;
            self.build(&root)?;
            self.step(0.91, "验证桌面与登录服务")?;
            self.verify()?;
            let theme = root.join("grub-themes/1CyberGRUB-2077");
            if theme.join("theme.txt").is_file() {
                chroot(&["mkdir", "-p", "/usr/share/grub/themes"])?;
                sudo(&[
                    "cp",
                    "-a",
                    theme.to_str().context("主题路径无效")?,
                    "/mnt/usr/share/grub/themes/",
                ])?;
                grub(
                    "GRUB_THEME",
                    "\"/usr/share/grub/themes/1CyberGRUB-2077/theme.txt\"",
                )?;
            } else {
                self.warn("缺少 GRUB 主题".into())
            }
        }
        self.step(0.92, "配置 ElvaraOS 服务")?;
        chroot(&["systemctl", "enable", "earlyoom", "bluetooth"])?;
        self.branding()?;
        self.step(0.94, "重建并检查内核与 GRUB")?;
        refresh_boot()
    }
}
pub fn refresh_boot() -> Result<()> {
    chroot(&["mkinitcpio", "-P"])?;
    chroot(&["grub-mkconfig", "-o", "/boot/grub/grub.cfg"])?;
    let cfg = read("/boot/grub/grub.cfg")?;
    for name in ["vmlinuz-linux-zen", "initramfs-linux-zen.img"] {
        ensure!(
            std::fs::metadata(format!("/mnt/boot/{name}"))?.len() > 0 && cfg.contains(name),
            "启动文件或 GRUB 条目缺失 {name}"
        )
    }
    Ok(())
}
pub fn run(cfg: &InstallConfig, progress: &ProgressFn, cancel: &AtomicBool) -> Result<()> {
    let mut t = Target {
        cfg,
        progress,
        cancel,
        warnings: vec![],
        stage: String::new(),
        pct: 0.8,
    };
    let result = t.install();
    let outcome = if result.is_err() {
        "failed"
    } else if t.warnings.is_empty() {
        "configured"
    } else {
        "configured with warnings"
    };
    let report = serde_json::json!({"stage":t.stage,"result":outcome,"warnings":t.warnings,"desktop":cfg.desktop.key});
    write("/var/log/elvara-install.json", &report.to_string())?;
    if !t.warnings.is_empty() {
        (progress)(
            0.94,
            t.stage.clone(),
            format!("共 {} 条警告\n{}", t.warnings.len(), t.warnings.join("\n")),
        );
    }
    result.with_context(|| format!("安装阶段失败 · {}", t.stage))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_profiles() -> Result<()> {
        let p = profiles()?;
        assert_eq!(p.len(), 12);
        for item in p {
            preflight(&item, true).with_context(|| format!("预检失败 {}", item.key))?
        }
        Ok(())
    }
    #[test]
    fn invalid_package() {
        assert!(packages("--config").is_err());
        assert_eq!(packages("git # x\ngit").unwrap(), vec!["git"]);
    }
}
