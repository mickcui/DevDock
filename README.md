# DevDock

轻量级 Windows WSLC 镜像与容器管理工具。

A lightweight Windows desktop GUI for managing WSLC images and containers.

## 功能

### 镜像管理

- 查看本地 WSLC 镜像
- 按镜像名称和镜像 ID 筛选
- 在应用内拉取镜像；底部状态栏只用一行提示操作进度、成功或失败原因，不显示完整命令或逐层日志
- 多选并批量删除镜像
- 右键复制镜像名称或镜像 ID
- 显示标签、大小和创建时间

### 容器管理

- 查看运行中和已停止的容器
- 按容器名称和镜像名称筛选
- 从本地镜像创建容器并在后台启动，可选填容器名称和端口映射（如 `8080:80`）
- 使用首列复选框多选，或用表头复选框全选当前筛选结果；点击行可单选
- 单选时可启动或停止容器；删除前会提示选中数量，确认后强制删除全部已选容器（含筛选隐藏项）
- 列表纵向滚动条固定在右侧，横向滚动条固定在底部，内容超出对应方向时显示
- 在独立终端打开运行中容器的 `/bin/sh`
- 查看容器状态、端口映射和缩略 ID；右键可复制容器名称或完整 ID

### 设置

- 切换浅色或深色主题
- 重新检测本机 WSLC，在侧栏查看检测到的版本

## 系统要求

- Windows 10 或 Windows 11
- 支持 WSL 2 的系统环境
- [WSLC](https://github.com/microsoft/WSL) 容器命令行工具

DevDock 启动时优先使用 `%ProgramFiles%\WSL\wslc.exe`；如果该文件不存在，则按命令名 `wslc` 查找。程序通过 `--version` 检测 WSLC。若状态栏提示未检测到 WSLC，请手动安装或更新到包含 `wslc.exe` 的 WSL 版本，然后在「设置」中点击「重新检测 WSLC」，回到镜像或容器列表点击「刷新」。DevDock 不会代为安装 WSL。

## 安装与更新

从 [GitHub Releases](https://github.com/mickcui/DevDock/releases) 下载 `DevDock-<版本>-windows-x64.zip`，解压后运行 `DevDock.exe`。如需校验下载文件，可将 ZIP 的 SHA256 与同一 Release 提供的 `.sha256` 文件比对。

当前版本不支持应用内更新。升级时，请先退出 DevDock，再用新版发布包中的 `DevDock.exe` 替换旧文件。

## 数据来源

镜像列表来自：

```powershell
wslc images --no-trunc --format json
```

容器列表来自：

```powershell
wslc ls --all --no-trunc --format json
```

镜像删除、容器启动、停止、删除和 Shell 操作同样通过本机 `wslc` 命令执行。容器 Shell 使用：

```powershell
wslc exec --interactive --tty <容器 ID> /bin/sh
```

## 从源码构建

### 准备环境

1. 安装最新稳定版 [Rust](https://www.rust-lang.org/tools/install)。
2. 安装 Visual Studio Build Tools，并启用 C++ 桌面开发工具链。
3. 克隆仓库。

```powershell
git clone https://github.com/mickcui/DevDock.git
cd DevDock
```

### 开发构建

```powershell
cargo run
```

### Release 构建

```powershell
cargo build --release
```

生成的程序位于：

```text
target\release\DevDock.exe
```

Windows Release 构建会从 `assets/logo.svg` 自动生成多尺寸图标并嵌入 EXE。

## 技术栈

- [Rust](https://www.rust-lang.org/)
- [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui)
- [GPUI Component](https://github.com/longbridge/gpui-component)
- [Serde](https://serde.rs/)

## 注意事项

- DevDock 当前仅支持 Windows。
- 删除容器时会使用 `wslc remove --force`，运行中的容器也会被强制删除。
- 删除镜像或容器前，请确认其中没有需要保留的数据。
- Shell 默认在独立终端中执行 `/bin/sh`，不包含 Shell 的精简容器镜像无法使用该功能。
- DevDock 不包含 WSLC 本身，WSLC 的安装和运行受 Microsoft WSL 要求约束。

## License

本项目基于 [MIT License](LICENSE) 开源。
