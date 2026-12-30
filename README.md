# Next Elvara Installer

Rust + Slint 实现的 Arch Linux 安装器。安装逻辑参考 ElvaraInstaller 的 dev_custom 分支 d159149，桌面资源固定为 Shorin abd0af5。运行时无需 Python。

## 预览

    git submodule update --init --recursive
    cargo run --locked -- --preview
    cargo run --locked -- --preview --cli

Windows 默认预览，使用模拟设备。Linux 上省略 --preview 将进入真实安装流程。无显示环境时自动使用终端，也可以指定 --gui、--cli 或 --tty。

## 在 Arch 上构建

    bash package.sh

脚本初始化子模块，执行测试并生成 next-elvara-installer.tar.gz。将 ElvaraInstaller 与同级 custom 目录一起部署。包清单和桌面配置在构建时嵌入，修改后需重新编译。Shorin 资源从同级 custom/shorin-arch-setup 加载。

## 安装与验证

使用带有非交互 sudo 授权的 Arch Live 环境，确保 /mnt 空闲。需要 arch-install-scripts、parted、dosfstools、对应的 mkfs 工具、curl、NetworkManager 和 systemd。终端模式通过 systemd-ask-password 读取密码。

仅在备份后对目标设备操作。手动模式会格式化选定根分区，使用已有 EFI 分区时会写入 /boot。空闲空间模式需要 UEFI 和 GPT，使用最大连续空闲区域并额外创建 1 GiB EFI 分区。整盘模式会删除所有分区。停止安装无法回滚写入。

图形桌面会使用第三方仓库及 AUR。构建时会临时允许目标用户通过 sudo 调用 pacman，正常返回或报错时撤销。部分桌面配置需要访问 GitHub。安装报告位于目标系统 /var/log/elvara-install.json。

发布前建议先以空白虚拟盘验证 UEFI、BIOS 和图形登录，再用快照盘验证双系统。预览只模拟进度，无法验证驱动、仓库可达性和启动结果。
