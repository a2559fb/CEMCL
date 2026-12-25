# 下载

## 最新版本

<ReleaseDownloads locale="zh" channel="stable" />

<div class="download-notes">
  <p>macOS：支持 macOS 11.0+（Apple Silicon / Intel）；应用采用临时签名、未公证，首次运行如被拦截可在「隐私与安全性」中允许，或执行 <code>xattr -cr /Applications/CEMCL.app</code>。</p>
  <p>Linux：基于 Ubuntu 22.04 构建，兼容较旧 glibc。</p>
</div>

## GitHub CI

来自 `main` 分支的开发构建，未经充分测试；历史产物见 [GitHub Actions](https://github.com/a2559fb/CEMCL/actions)。

<ReleaseDownloads locale="zh" channel="prerelease" />

## 从源码构建

### 1. 环境要求
- 稳定版 [Rust](https://www.rust-lang.org/) 工具链
- Linux 构建依赖（以 Debian / Ubuntu 为例）：
  ```sh
  sudo apt-get update
  sudo apt-get install -y pkg-config libfontconfig1-dev libfreetype-dev \
    libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev
  ```

### 2. 编译
```sh
git clone https://github.com/a2559fb/CEMCL.git
cd CEMCL

# Debug
cargo build

# Release
cargo build --release
```

### 3. 打包（可选）
产物输出至 `dist/`：
```sh
# Linux（deb、rpm、Arch，需 nfpm）
sh packaging/linux/package.sh

# macOS（DMG）
sh packaging/macos/package.sh

# Windows（安装程序，需 Inno Setup 6）
pwsh packaging/windows/package.ps1
```
