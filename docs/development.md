# 开发与构建指南

[首页](../README.md) · [English](#developer-guide) · [使用指南](guide.md) · [贡献指南](../CONTRIBUTING.md)

## 从干净源码构建

在 Windows x64 上准备 **PowerShell 7.2+**（系统仅有 Windows PowerShell 5.1 时可先运行 `winget install Microsoft.PowerShell`）、**Git** 和获许可的 **Visual Studio 2022 C++ 工具链**（勾选“使用 C++ 的桌面开发”，包含 MSVC x64、CMake、Ninja、Windows SDK；许可资格见[微软许可指南](https://www.microsoft.com/licensing/guidance/Visual-Studio)）。

在仓库根目录用 PowerShell 7 运行：

```powershell
./scripts/setup.ps1 -Target windows -Build
```

| 常用任务 | 命令 |
| --- | --- |
| 准备并构建 Windows + Android | `./scripts/setup.ps1 -Build` |
| 只准备环境不构建 | `./scripts/setup.ps1` |
| 指定已有 Android SDK | `./scripts/setup.ps1 -Target android -AndroidSdk 'D:\Android\Sdk' -Build` |
| 环境已就绪，日常离线构建 | `./scripts/build-native.ps1 -Target all` |
| 递增版本号与首页徽章 | `./scripts/bump-version.ps1 -Target windows -Part patch`（支持 `build/patch/minor/major`） |

- 工具版本与校验值固定在 [scripts/setup/tools.json](../scripts/setup/tools.json)（Rust 1.91.1、ONNX Runtime 1.23.2、Everything 1.4.1.1032、Gradle 8.14.3、Android SDK 36 / Build Tools 35.0.0 / NDK 28.2.13676358），下载与缓存全部落在被忽略的 `.tools/`，不改动系统 PATH 或本机已安装应用。
- 构建输出写入 `artifacts/native/` 下的新目录（Windows 为便携 x64 ZIP，不携带 VC 运行库 DLL；Android 为未签名 APK，需在本地独立签名后方可安装）。`Mori.exe --check-runtime` 可用于只读检查目标机 VC++ v14 x64 运行库。
- 版本清单统一由 [release-versions.json](../release-versions.json) 管理。
- 推送到 master 时，GitHub Actions 按构建号变化分别构建和校验 Windows、Android，普通提交只做轻量检查。只有在私有仓库手动运行 Native candidates 时才会保留未签名附件，有效期 7 天。自动构建不会签名或发布。

## 代码目录导航

Windows 桌面入口在 [mori.rs](../apps/rust/mori-windows/src/bin/mori.rs)，Android 通过 [应用工程](../apps/android/app) 调用 Rust JNI。

| 想修改的功能 | 入口目录 |
| --- | --- |
| 双击 Ctrl、快速启动与文件搜索 | [快速启动](../apps/rust/mori-windows/src/launcher.rs) · [搜索核心](../apps/rust/mori-core/src) · [桌面调用方](../apps/rust/mori-windows/src/workspace/desktop/window/launch.rs) |
| 任务栏灵动岛、混音与游戏音频 | [任务栏主体](../apps/rust/mori-island/src/capsule/desktop.rs) · [音频混音](../apps/rust/mori-island/src/playback/mixer.rs) · [桌面控制器](../apps/rust/mori-windows/src/workspace/desktop/window/island) |
| 待办与收纳盒 | [待办](../apps/rust/mori-windows/src/todo) · [收纳盒](../apps/rust/mori-windows/src/shelf) · [面板衔接](../apps/rust/mori-windows/src/workspace/desktop/window/island/cards.rs) |
| 磁盘占用扫描与安全检查 | [磁盘模块](../apps/rust/mori-windows/src/workspace/desktop/disk) · [面积图与渲染](../apps/rust/mori-windows/src/workspace/shell/disk.rs) |
| 截图、划词与翻译 | [截图](../apps/rust/mori-windows/src/capture) · [取词](../apps/rust/mori-windows/src/workspace/desktop/window/selection) · [翻译](../apps/rust/mori-windows/src/translation) |
| 局域网连接、文件传输与投屏 | [Windows 连接](../apps/rust/mori-windows/src/workspace/desktop/link) · [投屏](../apps/rust/mori-windows/src/mirror) · [Android](../apps/android/app/src/main/java/dev/mori) |
| 双端共享数据与同步协议 | [工作区](../apps/rust/mori-workspace/src) · [同步模块](../apps/rust/mori-sync/src) · [Android JNI](../apps/rust/mori-android/src) |

## 定向验证与离线演示

准备 Windows 环境后，可在当前 PowerShell 会话运行单个定向测试（例如验证灵动岛中文输入）：

```powershell
$env:PATH = "$PWD/.tools/mori-rust/toolchain/bin;$env:PATH"
$env:CARGO_HOME = "$PWD/.tools/mori-rust/cargo"
$env:CARGO_TARGET_DIR = "$PWD/.tools/mori-rust/windows-target"
cargo test --manifest-path apps/rust/mori-windows/Cargo.toml --lib --locked --offline -- island_chinese_entry --test-threads=1
```

- 全量原生回归：`./scripts/test-project.ps1 -Android`（涉及跨端协议改动时，参考 [InteropTest.kt](../apps/android/app/src/test/java/dev/mori/InteropTest.kt)，勿用个人工作区做破坏性回归）。
- 离线交互演示位于 [docs/showcase/index.html](showcase/index.html)，由 [tour.js](showcase/tour.js) 驱动，[render.cjs](showcase/render.cjs) 生成展示素材，[standalone.cjs](showcase/standalone.cjs) 可打包为单文件 HTML。

## 许可、校验与发布说明

提交改动前，暂存文件并运行以下门禁（同样在 [.github/workflows/native.yml](../.github/workflows/native.yml) 中自动执行）：

```powershell
./scripts/check-source.ps1
python scripts/check-docs.py
python scripts/check-privacy.py --history
./scripts/check-release.ps1 -PublicReview -Target windows
```

- **依赖与许可核查**：第三方组件与声明固定在 [THIRD_PARTY_NOTICES.txt](../THIRD_PARTY_NOTICES.txt)、[assets/notices/review.json](../assets/notices/review.json) 及 `assets/notices/`。升级或新增依赖后须重新核对许可与 SHA-256，切勿跳过 `check-notices.ps1`。
- **包校验与独立签名**：可使用 `./scripts/verify-package.ps1 -Directory <目录>` 核验候选包与 `build.json` / `SHA256SUMS` 一致性。Android 发行签名请在可信本地环境使用 `./scripts/sign-candidate.ps1`，切勿将签名密钥提交进仓库或 CI。维护者专用的 `release.ps1` / `restore-release.ps1` 会操作本机已安装版本，普通开发请使用 `build-native.ps1`。

---

## Developer guide

[English home](../README.en.md) · [Contributing](../CONTRIBUTING.md#contributing)

On Windows x64, install PowerShell 7.2+ (`winget install Microsoft.PowerShell`), Git, and Visual Studio 2022 C++ Build Tools (Desktop development with C++, MSVC x64, CMake, Ninja, Windows SDK). Run `./scripts/setup.ps1 -Target windows -Build` (or omit `-Target windows` for both platforms). All downloaded toolchains stay isolated under `.tools/`, and unsigned builds are written to `artifacts/native/`.

Start reading from [mori.rs](../apps/rust/mori-windows/src/bin/mori.rs), [mori-island](../apps/rust/mori-island/src/capsule/desktop.rs), [mori-workspace](../apps/rust/mori-workspace/src), [mori-sync](../apps/rust/mori-sync/src), and the [Android app](../apps/android/app/src/main/java/dev/mori).

Before committing, stage your changes and run `./scripts/check-source.ps1`, `python scripts/check-docs.py`, `python scripts/check-privacy.py`, and `./scripts/check-release.ps1 -PublicReview -Target windows`. Keep signing keys out of the repository and CI, use `./scripts/verify-package.ps1` to validate release batches, and reserve `release.ps1` for local maintainer deployment.
