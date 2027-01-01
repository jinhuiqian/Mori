<p align="center">
  <img src="assets/brand/icon.svg" width="96" height="96" alt="Mori">
</p>

<h1 align="center">Mori</h1>

<p align="center">
  <a href="release-versions.json"><img src="docs/versions.svg" width="415" alt="Windows 和 Android 版本 · GPL-3.0-only"></a>
</p>

<p align="center">
  <strong>Mori 是一款面向 Windows 的桌面效率工具箱，支持与 Android 手机互联。</strong><br>
  任务栏记待办，双击 Ctrl 启动应用，F1 截图。
</p>

<!-- mori:install:start -->
<p align="center">
  <a href="https://github.com/jinhuiqian/Mori/releases/download/v1.0.0/Mori-1.0.0-windows-x64.zip" title="下载 Windows x64 · ZIP"><img width="158" src="docs/showcase/download-windows.svg" alt="下载 Windows x64 ZIP"></a>
  <a href="https://github.com/jinhuiqian/Mori/releases/download/v1.0.0/Mori-1.0.0-android.apk" title="下载 Android 10+ · APK"><img width="158" src="docs/showcase/download-android.svg" alt="下载 Android APK"></a><br>
  <a href="#安装与更新">安装说明</a> · <a href="docs/guide.md">使用指南</a> · <a href="README.en.md" lang="en">English</a>
</p>
<!-- mori:install:end -->

<picture>
  <source media="(max-width: 600px) and (prefers-reduced-motion: reduce)" srcset="docs/showcase/compact-zh.webp">
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/showcase/cover-zh.webp">
  <source media="(max-width: 600px)" srcset="docs/showcase/compact-loop-zh.webp">
  <img src="docs/showcase/loop-zh.webp" width="100%" alt="Mori 快速启动、截图标注与桌面贴图，在任务栏直接添加和完成待办">
</picture>

## 在任务栏记待办

鼠标移到任务栏的「待办」上，写下「给耳机充电」，按 <kbd>Enter</kbd> 保存。今天还剩几件事，看一眼任务栏就知道。做完了，在原处勾掉。

- **需要提醒时再选时间。** 在主窗口点待办旁的「… → 安排时间」，选好时间即可。要分类，直接点标签图标。
- **把没做完的事接着做。** 打开「未完成清单」，可以分别看今天、逾期和之后的待办。昨天落下的事，可以直接移到今天。
- **重复的事只需记一次。** 把每天、工作日或每周要做的事设成固定待办。多个步骤可以列成清单，逐项勾选。

[设置提醒与标签](docs/guide.md#记录和管理待办) · [查看固定清单](docs/showcase/ui/desktop-todo-checklist.png)

## 快速启动与截图

**不用回桌面找图标。** 连按两下 <kbd>Ctrl</kbd>，最近打开的应用、固定的工具和常用设置就在眼前。每天都要用的几个应用、窗口布局和浏览器标签页，还可以存成[工作环境](docs/guide.md#回到上次的工作环境)，下次一起打开。

**把参考图留在手边。** 按 <kbd>F1</kbd> 框选屏幕，画框或加箭头，点图钉就能一边看图一边操作。剪贴板里已有图片时，按 <kbd>F3</kbd> 直接贴出。双击关闭，误关后按 <kbd>F4</kbd> 原位找回。

[截图、贴图与录屏](docs/guide.md#处理文字和截图) · [快速启动与文件选择](docs/guide.md#找到文件并交出去)

## Android 手机互联

在电脑上记下「取快递」，把提醒设在下午三点半。出门后在手机上勾掉，回到同一局域网，电脑上的待办也会更新。

<picture>
  <source media="(max-width: 600px)" srcset="docs/showcase/sync-compact.webp">
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/showcase/sync-still.webp">
  <img src="docs/showcase/sync.webp" width="100%" alt="已配对的 Windows 和 Android 显示同一条取快递提醒和相同的剪贴板内容">
</picture>

- **待办互通**　文字、提醒、附件和完成状态双向同步。手机桌面小组件能直接看今天的待办，离线新增的内容重连后再同步。
- **剪贴板互通**　两端都能翻看普通文字历史。开启「跨设备粘贴」后，手机上复制的地址可以直接粘贴到电脑，反过来也一样。应用标记为敏感的内容只留在本机。
- **手机投屏**　在电脑点「邀请投屏」，手机确认后就能在大屏上看。声音和键鼠控制可分别开启。
- **浏览手机相册**　授权后，从电脑「设备 → 手机相册」浏览照片和视频。要一张新照片，手机点「文件 → 拍照」，拍完自动发往电脑。
- **文件互传**　双向传输支持断点续传。电脑上的链接也能从收纳盒发到手机打开。
- **验证码与通知**　单独授权后，短信验证码会出现在任务栏，默认遮挡，悬停查看、点击复制。电脑安装 Codex 桌面版并连接手机后，可按需把 Codex 提醒转发到手机。

Windows 可独立使用，无需账号。要连接手机，两个设备接入同一局域网后，选择电脑名称并核对安全码。每台手机单独授权，一次同步一台。**移除手机会保留电脑资料。**

[配对与换机](docs/guide.md#连接安卓手机) · [投屏与跨设备粘贴](docs/guide.md#在两台设备之间接着做) · [相册与拍照](docs/guide.md#从手机拍照直传) · [短信验证码](docs/guide.md#电脑收手机验证码) · [隐私与权限](PRIVACY.md)

## 任务栏灵动岛

歌名和波形留在任务栏。鼠标移到歌名上切歌，移到待办上看提醒，移到会眨眼的双眼上换耳机。移开后，面板自动收起。

<picture>
  <source media="(max-width: 600px)" srcset="docs/showcase/ui/shelf.png">
  <img src="docs/showcase/islands.webp" width="100%" alt="从任务栏展开播放控制面板和分栏收纳盒">
</picture>

- **收纳盒**　把来自不同窗口的文件放进同一栏，凑齐后整栏拖出。从资源管理器直接拖入普通文件会移动原件，8 秒内可撤销。**按住 <kbd>Ctrl</kbd> 拖入可保留原件。**
- **音乐与游戏音频**　滚轮调音量，单独静音或独听某个应用。网易云音乐和 QQ 音乐可开启桌面歌词，有逐字时间轴时跟随人声高亮。
- **双眼面板**　切换扬声器和麦克风，查找、配对、连接蓝牙设备，查看支持上报电量的耳机和鼠标。展开面板可用图片或 GIF 作背景，每张图单独记住亮度。

[收纳盒用法](docs/guide.md#凑齐材料再发送) · [歌词与音频设备](docs/guide.md#在任务栏处理小事) · [自定义背景](docs/guide.md#自定义面板背景)

## 处理文字、图片和文件

- **剪贴板与收藏夹**　把多条记录合并复制，提取链接、整理段落、复制 Markdown 表格。收藏的文件移动后可重新定位。
- **截图历史与录屏**　按图中文字找回截过的图。还支持窗口截图、滚动长截图、取色、识别二维码，以及录制 MP4 和 GIF。
- **划词与截图翻译**　支持中英日韩，文字识别在本机完成。内置词典可直接使用，离线长句翻译共用一份按需下载的模型（约 363 MB），也可手动选择 Google 在线翻译。[翻译方式](docs/guide.md#翻译与取词)
- **文件搜索与选择**　快速启动里按路径区分同名文件，直接拖到目标窗口。上传时在文件对话框旁选最近文件、截图或收纳盒里的文件。另存时点常用文件夹跳转，保留文件名。
- **批量处理**　收纳盒支持图片压缩、缩放、转换、拼接、图片转 PDF、PDF 合并拆分、提取音频、截取 GIF、打包 ZIP、批量重命名和生成二维码。
- **磁盘占用**　用排行和面积图定位大文件、重复文件。按 <kbd>Space</kbd> 预览，移入回收站前检查误删风险。[腾出磁盘空间](docs/guide.md#腾出磁盘空间)

<details>
<summary>查看文件选择助手和截图历史</summary>

![快速启动按路径区分同名文件，文件选择助手列出常用文件夹和最近文件](docs/showcase/search.webp)

普通搜索还包括命令和非敏感收藏。剪贴板与待办需主动进入后再搜。[启用文件搜索](docs/guide.md#找到文件并交出去)

![在剪贴板的图片历史中按日期和内容查找截图](docs/showcase/ui/desktop-images-kept.png)

</details>

## 安装与更新

<!-- mori:availability:start -->
[查看 Mori 1.0.0 发行说明与 SHA-256 校验值](https://github.com/jinhuiqian/Mori/releases/tag/v1.0.0)
<!-- mori:availability:end -->

- **Windows x64**　将便携包完整解压到空文件夹，双击 **`Mori.exe`** 即可。若缺少识字或本地翻译所需的运行库，启动时会提示。Windows 包未签名，请先[核对 SHA-256](docs/guide.md#核对下载文件)。
- **Android 10 及以上，可选**　安装以 `-android.apk` 结尾的签名包。电脑点「设备 → 连接手机」，手机点「连接电脑」。
- **手动更新**　Windows 在「设置 → 运行」，Android 在「设置 → 软件更新」。只在你点「检查更新」时查询 GitHub 正式版。若提示版本不兼容，更新另一端即可恢复同步。

[安装、备份与卸载](docs/guide.md#安装与更新) · [参与讨论](https://github.com/jinhuiqian/Mori/discussions) · [反馈问题](https://github.com/jinhuiqian/Mori/issues)

## 从源码开始

准备 Windows x64、PowerShell 7.2+、Git 和 Visual Studio 2022 C++ 工具链，在项目根目录运行下列命令。若系统自带 PowerShell 5.1，可先用 `winget install Microsoft.PowerShell` 安装新版。

```powershell
./scripts/setup.ps1 -Target windows -Build
```

去掉 `-Target windows` 可同时构建 Windows ZIP 和 Android 未签名 APK。后续计划包括英文界面、更多播放器和蓝牙外设支持，欢迎参与。

[开发与构建](docs/development.md) · [参与贡献](CONTRIBUTING.md) · [安全反馈](SECURITY.md)

## 许可

Mori 自有代码采用 [GPL-3.0-only](LICENSE)。[品牌与图形](assets/notices/shared/Artwork.txt)、[第三方组件](THIRD_PARTY_NOTICES.txt)与[可选翻译模型及在线服务](PRIVACY.md#哪些操作会联网)各有适用条款。

---

<p align="center">感谢 <a href="https://linux.do/"><strong>LINUX DO</strong></a> 社区为开源作者提供交流与分享的空间。</p>

<p align="center"><sub>Powered by VoxNexus</sub></p>
