# Mori 使用指南

[首页](../README.md) · [English](#quick-start) · [隐私与权限](../PRIVACY.md) · [开发与构建](development.md)

Mori 可以在 Windows 上独立使用。需要手机互联时，再安装 Android 端。

**第一次用，试试在任务栏记一件事。** 把鼠标移到灵动岛的「待办」上，点「添加待办」，写下要做的事，按回车。移开鼠标后面板收起，任务栏会显示今天还剩几件事。

[安装与更新](#安装与更新) · [待办](#记录和管理待办) · [快速启动](#找到文件并交出去) · [截图与贴图](#处理文字和截图) · [任务栏](#在任务栏处理小事) · [手机互联](#连接安卓手机) · [工作环境](#回到上次的工作环境) · [收纳盒](#凑齐材料再发送) · [磁盘占用](#腾出磁盘空间)

## 安装与更新

[下载 Windows x64 便携包](https://github.com/jinhuiqian/Mori/releases/download/v1.0.0/Mori-1.0.0-windows-x64.zip) · [下载 Android 安装包](https://github.com/jinhuiqian/Mori/releases/download/v1.0.0/Mori-1.0.0-android.apk) · [发行说明与校验值](https://github.com/jinhuiqian/Mori/releases/tag/v1.0.0)

- **Windows x64**　将 ZIP 完整解压到可写的空文件夹，双击 `Mori.exe`。请保留同目录下的配套文件。缺少运行库时，可以按提示从[微软官网下载 Visual C++ v14 x64](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist)，安装后点「重试」。也可以选「否」先使用其他工具。
- **Android 10 及以上（可选）**　安装文件名以 `-android.apk` 结尾的签名包。首次打开点「连接电脑」，选择同一局域网里的电脑，核对两端安全码。后续请直接打开同一来源的新版 APK，选择「更新」。**不要先卸载**，卸载可能丢失手机上尚未同步的内容。
- **手动检查更新**：Windows 在「设置 → 运行 → 检查更新」，Android 在「设置 → 软件更新 → 检查更新」。只在点击时检查正式版。若网络限制了检查，可直接打开[最新版本页](https://github.com/jinhuiqian/Mori/releases/latest)。

### 核对下载文件

在发布页展开 **SHA-256**，在下载目录用 PowerShell 逐位比对 64 位摘要（不区分大小写），不符请停止安装：

```powershell
Get-FileHash -Algorithm SHA256 -Path .\Mori-*.zip, .\Mori-*.apk | Format-List Path, Hash
```

### 备份与卸载

- **更新与备份**：退出 Mori 后备份工作区与个人文件；新版解压到空目录并放回原路径，保留旧目录里的 `MoriData\Translation`（如需继续用离线翻译模型），勿混入旧版 VC DLL。默认工作区在 `%LOCALAPPDATA%\Mori.Native`（旧版导入目录为 `%LOCALAPPDATA%\Mori.Native.Imported-<标识>`），部分加密数据依赖当前 Windows 账户。
- **卸载电脑端**：先在应用内暂停同步或解除配对，关闭「设置 → 运行」开机启动后退出 Mori。若曾启用内置文件索引，确认无其他副本使用后可用管理员 PowerShell 卸载独立实例服务（保留用户自己的普通 Everything）：

```powershell
$engine = Join-Path $env:ProgramFiles 'Mori\SearchRuntime\1.4.1.1032\Everything.exe'
& $engine -instance Mori.FileSearch -exit
& $engine -instance Mori.FileSearch -uninstall-service
```

如曾运行防火墙脚本，可先 `./scripts/allow-local-network.ps1 -Program '<原Mori.exe路径>' -Remove -WhatIf` 预览清理。确认备份后再移除程序文件或工作区目录。

## 记录和管理待办

**随手记。** 在灵动岛或主窗口的「添加待办」里输入「给耳机充电」，按回车就能保存。做完后点前面的方框。想改内容，在主窗口点待办文字。

**设提醒。** 在主窗口找到待办，点「… → 安排时间」。选择小时和分钟，点「确定」。已有提醒的待办直接点时间，就能修改或移除提醒。

![从待办的时间面板选择小时、分钟和重复周期](showcase/ui/set-time.png)

**选标签。** 新建时点输入框旁的「标签」。已经保存的待办，鼠标移上去会出现标签图标，点开即可选标签或关联人。

**找没做完的事。** 左侧日历可按日期查看。「未完成清单」可切换全部、今天、逾期和之后。打开「逾期」，可以把能改期的事项移到今天。

**重复的事。** 到「管理固定待办」添加重复事项。比如把每天要做的几件事列成清单，当天做完一项就勾一项。

<details>
<summary>查看固定待办示例</summary>

![展开固定待办并逐项勾选清单](showcase/ui/desktop-todo-checklist.png)

</details>

**需要留图时**，也可以在截图工具栏点「转为待办」。图片会随待办保存。已连接手机时，删除前请核对[同步与删除范围](../PRIVACY.md#本地存储删除与升级保护)。

## 找到文件并交出去

**快速启动。** 连按两下 Ctrl，点图标即可打开最近使用或已固定的项目。普通搜索可以找应用、命令、本机文件和非敏感收藏。只搜得到应用时，查看是否提示「启用文件搜索」，按提示启用本机 Everything 索引，等索引准备好再试。

**已经在上传或另存。** 在支持的 Windows 文件对话框右侧操作。

- 上传时，在「最近文件」或「收纳盒」里点要用的文件。遇到重名文件，先看下方的目录。
- 另存时，点常用文件夹名称跳转，点箭头浏览子目录。原来的文件名会保留，最后在原对话框确认保存。
- 经常要去同一处，点加号一次添加多个文件夹，或把文件夹拖入侧栏。也可以从最近文件固定所在目录。

![上传时可选最近的截图或不同目录里的同名文件](showcase/ui/picker-recent.png)

<details>
<summary>文件预览和快捷键限制</summary>

- **文件预览**　`.docx`、`.xlsx`、`.pptx` 只在本机提取有限的文字和表格，版式、公式计算和完整内容以原文件为准。表格取首个可见工作表中的已保存值。加密、损坏、过大或结构不支持的文件可能无法预览。对脚本和可执行文件，搜索、收藏和传输列表提供定位，不直接运行。
- **快捷键**　若双击 Ctrl 或 F1 / F3 / F4 显示「已占用」或「未生效」，在「设置 → 快捷键」中更换按键。下文使用默认值。

</details>

## 回到上次的工作环境

经常把项目目录、文档窗口和几个网页并排放？先摆好窗口，双击 Ctrl，打开搜索框旁的「工作环境」，选择「记录当前环境」。检查应用和网页清单，排除临时或敏感网址。保存后，下次从固定区或搜索打开。

- **窗口恢复**　普通应用按启动程序恢复，资源管理器尽量回到原本的本地文件夹。支持多显示器和窗口位置适配。应用自身的启动页、窗口策略或权限可能限制恢复。新应用依次启动，网页按小批次打开。电脑忙时会等待，可以随时停止，已有窗口不关闭。
- **浏览器网页**　Chrome、Edge 等浏览器以本机可读取的普通会话为准。最近打开的页面可能尚未写入，可自行补充。仅保存普通 HTTP/HTTPS 网址，由当前 Windows 账户加密。网页表单、登录状态和未保存的内容需要自己保管。

## 处理文字和截图

**回复时要用刚复制的几段话。** 从快速启动主动进入「剪贴板」查历史，多选文字后用换行或空格合并复制。反复用到的内容放进「收藏夹」。搜索到文字时，回车只复制，选择粘贴才会写入原窗口。普通搜索不会直接列出剪贴板历史和待办正文。

**字看得见，选不出来。** 按 F1 单击选窗或拖动框选，识别图中文字。外文也可以点「截图翻译」。能选中的文字直接划选，点双眼翻译。

### 翻译与取词

**Powered by VoxNexus**

- **本地翻译**：单词和常用短语命中内置词典即可显示；长句和截图共用一份可选的 VoxNexus 离线模型（约 363 MB，首次下载前可查看许可，支持暂停续传，也可在翻译菜单的「离线模型」中移除）。本地模型按需在独立进程加载，空闲约 20 秒自动释放。
- **Google 在线**：手动选用后仅发送本次待译文字（截图先在本机 OCR 只发文字）；本地失败不会自动切到在线。
- **框选直译与对照**：支持中英日韩切换、译图/原图/对照切换、「复制译文」与「贴译图」。已有截图可在图片历史中右键「翻译图片」。
- **取词机制**：优先读取应用选区文字；需要复制取词时会尝试恢复原剪贴板，无法恢复时优先尝试局部 OCR，仍需替换时会先询问。可在设置关闭「划词翻译」。

**贴图对照。** 按 F3 贴图，双击关闭。按 F4 从最近关闭的贴图开始逐张找回，保留位置、缩放、透明度和方向。原显示器已断开时，贴图会移到可见区域。当前会话最多记住 64 张，锁屏或退出后清空找回顺序，已从图片历史删除的贴图会跳过。若原来的截图或贴图快捷键已使用 F4，可在「设置 → 快捷键 → 找回贴图」另选按键。

<details>
<summary>截图标注、长截图、取色与录制</summary>

- F1 后右键或 Esc 取消。框选前按 C 取色。用文字工具在图上点选起笔位置，Enter 换行，Ctrl + Enter 完成，Esc 取消本次编辑。
- 内容超过一屏时用「滚动长截图」。要打开图里的链接，可以先用「识别二维码」核对内容。
- 需要演示操作时，从截图工具栏录制 MP4 或 GIF。在灵动岛暂停、保存或放弃录制。
- 在「剪贴板 → 图片」按日期、尺寸或已识别的文字找回截图。常用参考图可以保留。

</details>

## 凑齐材料再发送

**要保留原件，拖入收纳盒时按住 Ctrl。** 从资源管理器直接拖入普通文件会移动它，移入后 8 秒内可在面板顶部撤销。

把同一批材料拖到同一栏。拖文件可以换栏，拖栏名可以调顺序。用栏头的「拖出此栏全部文件」，一次带到支持文件拖放的窗口。

- 对方只收一个附件时，可以打包 ZIP，或把几张图用「图片转 PDF」按列表顺序合成一份。已有 PDF 可以合并，也可以只提取指定页。
- 图片太大时先压缩或调整尺寸。需要把一段操作发到聊天框时，可以从视频截取 GIF。
- 需要长期保留的文件可放在收藏夹。原文件移动后用「重新定位」修复引用。有托管副本时可「另存为」。

## 腾出磁盘空间

打开主窗口的「磁盘」，扫描分区或单个文件夹。左侧排行与右侧面积图联动。找旧安装包用「大文件」，怀疑下载过两次就看「重复文件」。大文件还可以按视频、压缩包、镜像或 90 天未改筛选。

选中条目按 Space 预览。按 Delete 先检查个人文件、目录最大子项、重复项保留的原件、最近 7 天的修改和回收站容量，再确认移入回收站。点「本次已释放」打开系统回收站核对或还原。

## 在任务栏处理小事

**开会前。** 指针停在双眼上，切换声音输出和麦克风。已配对的蓝牙设备可以尝试直接连接，找新设备再点「查找设备」。只有支持上报电量的外设才会显示电量。回到设备面板首页，右下角打开主窗口，右上角退出 Mori。

**听歌与游戏音频。** 在歌名或应用音频上悬停打开混音与播放面板，滚轮可直接调音量，支持静音与独听。使用网易云音乐或 QQ 音乐桌面版时，点「歌词」打开桌面歌词，拖动这个按钮调整位置。两个播放器分别记住开关，共用显示位置。歌词是否可用取决于歌曲匹配和时间轴。

<details>
<summary>桌面歌词如何跟随歌曲和屏幕布局</summary>

- **QQ 音乐**　首次使用时，在 Windows 版 QQ 音乐中播放一首歌，再打开灵动岛音乐面板，点「歌词」。Mori 从 Windows 媒体会话获取歌名、歌手和播放进度。开启后先用 QQ 音乐的逐行歌词，再用 AMLL 补充能对齐的逐字时间。两者都没有匹配结果时，再查询 LRCLIB。暂停时歌词隐藏，恢复播放后继续。若试听片段与完整曲目时长不符，Mori 不会把整曲歌词套在片段上。
- **多人歌曲**　有明确声部标记时，交替演唱用细微的字色差异区分。两个人同时唱不同的词时，主唱位置不变，另一个声部错开显示，各自按歌词时间出现与收尾。合唱同一句时只显示一份文字，汇合处笔画稍微加深。延后重复的句尾则在原字上轻轻提亮。缺少可靠标记时按普通单句显示，不根据歌手人数猜测。
- **歌词位置**　中间水平，两侧的歌词稍小，整句以同一透视角度向右上方延伸。自动选位会预估最多三句歌词的宽度，在当前显示器寻找合适的空隙。大窗口内连续两次检测到足够的侧边留白时，优先放在不影响操作的一侧。切回相同布局的窗口时，会先检查上次的位置是否仍然合适。最多记住六个窗口的位置，三分钟内可复用，记录只保留在本次运行的内存里。没有合适留白时，空桌面略高于正中，工作区铺满时优先放在下方居中。鼠标经过时歌词略微变淡。出现更合适的位置时会等到换句、分段或演唱停顿再移动，当前区域持续被占用时优先让开。前台窗口在另一块显示器上稳定后才跟随。手动固定的位置优先，固定位置和省电时不检测网页留白。移动或调整窗口大小时，歌词暂时隐去并暂停取色，松手后按进度恢复。系统移动窗口时，灵动岛暂停装饰动效，并推迟非必要的音频和布局查询。
- **歌词动效**　支持进程音频回环的 Windows 在歌词播放期间可单独分析当前音乐播放器进程及其子进程的输出，从低、中、高频强度估算重音、节奏和段落强弱。较密的短句减少提前露出的字和模糊，长音缓慢收尾，轻声段减弱光晕。明显的强拍与唱词起音相合时才局部加强笔画，每句最多一次，相隔至少 1.4 秒。连续乐句交接时保留尾音的亮度，间奏结束前的第一句轻轻显现。动效会参考相邻乐句的节奏、停顿和长音比例，使用电脑时会自动收轻。逐字时间来自歌词源。播放进度小幅波动时平滑校正，切歌、拖动进度与变速时按新进度显示。现场版会在本机更严格地比对网易云和补充来源的时间差，明显不符时保留原版歌词。只有多句的中频起音与歌词持续出现相近的偏差时，才会微调提亮时机，幅度最多 48 毫秒。换句时间保持不变。不读取麦克风，不保存或上传音频。静音、暂停、关闭歌词、关闭系统动画或省电时停止频段分析。接口不可用时沿用该播放器的音量峰值。

</details>

### 自定义面板背景

在 **设置 → 外观 → 展开面板背景** 点「添加」，选择 JPG、PNG 或 GIF。蓝框和勾号标出当前背景。点击其他缩略图就能切换，内置背景也可以随时换回来。

- **调亮或调暗**　选中自定义图后，拖动「背景亮度」。灵动岛自动展开预览，松手即可保存。每张图单独记忆亮度，拖动时按 <kbd>Esc</kbd> 可取消本次调整。
- **移除图片**　鼠标停在缩略图上，点右上角的 ×。只移除 Mori 保存的副本，原图不受影响。移除正在用的背景会恢复原色。
- **图片无法添加**　单张文件不超过 16 MB，最多保留 32 张。超大图片或过长的动图请先缩小尺寸或缩短时长。

## 连接安卓手机

1. 手机和电脑接入同一局域网。电脑打开「设备 → 连接手机」。**「配对并同步」会将电脑上的待办、附件和普通剪贴板历史与这台手机双向同步。** 请只与可信的手机配对。
2. 在 Android 端点「连接电脑」，点选电脑端显示的名称。两端安全码相同才点「一致，连接」。前台使用无需打开后台连接或短信权限。需要锁屏同步时再点「设置后台」。

没看到电脑名时，保持电脑配对窗口打开，检查两端是否连到同一局域网，手机会继续查找。若网络限制设备发现，在电脑端点「查看连接地址」，再到手机点「手动连接」。

**换手机或使用多台手机**　点击「设备」页的手机名称，选择「添加手机」，给新手机命名并确认同步。每台手机分别配对，电脑始终显示同一份资料。一次同步一台手机，切换后其他手机保留配对，轮到它们连接时再同步变更。

**暂停或移除**　点手机名称旁的「…」。移除旧手机时无需先切换过去。「暂停同步」会保留配对，重启后仍然暂停。「移除手机」会解除这台手机的配对，电脑的待办、附件、草稿和剪贴板都保留。已保存到手机的内容不会远程擦除。取消添加新手机会回到之前的连接。移除当前手机后，由你选择下一台。

**两端离线修改**　直接删除一条待办或普通剪贴板记录，其他已授权手机会在下次同步时更新。清空历史不会删除另一端离线新增的记录。待办在一端被删除、另一端又被修改时，优先保留修改。两端修改同一段文字时，电脑保留当前文字，另一版在「今天」里标为「冲突副本」。普通待办可在电脑上打开副本菜单，点「恢复这份文字」交换两版文字，原待办的日期、提醒和附件不变。

**提示更新另一端**　如果同步协议不兼容，待办和剪贴板历史会暂停，连接和传文件仍可用。更新另一端后会自动恢复，无需移除手机或重新配对。

### 电脑收手机验证码

在 Android「设置 → 验证码提醒」展开「短信接收」并授权。部分手机另有「通知访问 · 备用」，只处理默认短信应用的通知。手机本地提取验证码和来源标签，转给配对电脑。

Windows 灵动岛默认遮住数字。悬停查看，点击复制，再回登录框粘贴。Mori 不把临时验证码加入普通剪贴板历史。平时只传文件可以不授予这项权限。

### 从手机拍照直传

手机打开「文件 → 拍照」，核对目标电脑后按快门。照片直接进入发送队列，不另存到系统相册。电脑离线时可等待续传。

在电脑「设备 → 收到的文件」查看。电脑已解锁且仍选中这台手机时，收纳盒的「临时中转」里也会出现照片引用。移除引用会保留接收原件。

<details>
<summary>查看 Android 的待办和文件入口</summary>

<p align="center">
  <img width="36%" alt="Android 待办页" src="showcase/ui/android-home.png">
  <img width="36%" alt="Android 文件页右下角的拍照与发送文件按钮" src="showcase/ui/android-files.png">
</p>

两张示例在离线测试环境中录制，因此设备栏显示「等待网络」。

</details>

### 在两台设备之间接着做

- **接着粘贴。** 手机上为这台电脑开启跨设备粘贴。Windows 默认开启，按手机记住手动关闭的选择。断线后重连会沿用双方设置。关闭跨设备粘贴不会关闭普通历史同步。两端分别设置是否记录剪贴板，应用标记为敏感的内容只在本机保存。
- **拿到手机里的文件。** 从手机分享文件给 Mori，或授权电脑浏览选定的相册和文件夹。手机上想接着读电脑里的链接，从收纳盒选「手机打开」，再点手机通知。
- **在电脑上演示手机。** 在 Windows 点「邀请投屏」，手机确认共享。默认静音。声音与键鼠控制各自需要授权，控制还需开启 Mori 无障碍服务。演示结束后停止共享。
- **离开工位等 Codex。** 先在 Windows 安装 Codex 桌面版并连接手机，再在电脑设置中开启「同步 Codex 通知」，允许 Windows 通知访问。手机开启「Codex 提醒」。未连接手机或未检测到受支持的桌面版时开关不可用，已开启的开关仍可关闭。在手机「电脑消息」查看提问、确认或完成提醒。通知可能带正文，具体操作回到电脑处理。

[了解授权和数据去向](../PRIVACY.md)

---

## Quick start

[English home](../README.en.md) · [Privacy](../PRIVACY.md#english)

Mori works on Windows on its own. Install the Android app only if you want to connect your phone.

### Installation

[Download Windows x64 ZIP](https://github.com/jinhuiqian/Mori/releases/download/v1.0.0/Mori-1.0.0-windows-x64.zip) · [Download Android APK](https://github.com/jinhuiqian/Mori/releases/download/v1.0.0/Mori-1.0.0-android.apk) · [Release notes and checksums](https://github.com/jinhuiqian/Mori/releases/tag/v1.0.0)

The initial Windows ZIP is unsigned. Compare the SHA-256 of each download with its release notes before opening it.

```powershell
Get-FileHash -Algorithm SHA256 -Path .\Mori-*.zip, .\Mori-*.apk | Format-List Path, Hash
```

**First run on Windows.** Extract the entire ZIP to an empty writable folder and open `Mori.exe`. Keep the accompanying files in place. If prompted, install the [Visual C++ v14 x64 runtime](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist) and click Retry, or choose No to continue without OCR and offline translation.

**Shortcuts and updates.** The UI is in Chinese. If double-tap Ctrl or F1 / F3 / F4 conflicts with another app, change it in `设置 → 快捷键`. To check for updates manually, use `设置 → 运行 → 检查更新` on Windows or `设置 → 软件更新 → 检查更新` on Android.

**Backing up Windows data.** Exit Mori before backing up `%LOCALAPPDATA%\Mori.Native` or the existing `Mori.Native.Imported-…` folder for a previously imported profile. Keep your personal files and any downloaded translation weights in `MoriData\Translation` separately. Some encrypted data requires the same Windows account.

**Removing file search.** If you enabled the optional `Everything (Mori.FileSearch)` service, exit and uninstall only the verified `%ProgramFiles%\Mori\SearchRuntime\1.4.1.1032\Everything.exe` instance. See the [removal commands](#备份与卸载).

**Updating Android.** Open the newer APK from the same source and choose Update. Keep the existing app installed to preserve your pairing, permissions and any work that has yet to sync.

### Manage tasks

- Hover over 待办 on the taskbar or open the main window. Click 添加待办, type a task and press Enter. Tick the checkbox when you're done.
- To add a reminder, choose **… → 安排时间** on the task, select the hour and minute, then click 确定. Click an existing time to change or remove it.
- Click 标签 next to the input to choose a tag. For a saved task, hover over the row and click the tag icon.
- Use the calendar to look at a particular date. Open 未完成清单 for unfinished tasks and 逾期 for overdue items. Move eligible items to today or set up a recurring checklist in 管理固定待办.

[View the reminder controls](showcase/ui/set-time.png) · [View a recurring checklist](showcase/ui/desktop-todo-checklist.png)

### Find and send a file

Tap Ctrl twice to open Quick Launch. Click a recent or pinned app, or type a filename and check the path. Drag a file directly into your chat. If only apps appear, look for 启用文件搜索 (enable file search) and let the Everything index finish preparing.

In supported file dialogs, pick a recent file or an item from 收纳盒 (Shelf) on the right. Use the plus button or drag a folder onto the sidebar to save it. Click a folder name to jump there or an arrow to browse. Confirm Save As in the original dialog.

**Hold Ctrl when dropping files onto the shelf to keep the originals.** A normal drop from Explorer moves regular files. You have eight seconds to undo a move. Group files in one column and use its drag handle to take them together. You can also combine images into a PDF or pack files into a ZIP.

### Resume a workspace

Arrange your windows, tap Ctrl twice and open 工作环境 → 记录当前环境. Review the list of apps and web pages before saving. Open the saved workspace from search or your pins. Apps start in sequence. Windows and folders reopen where supported. Browser recovery uses accessible regular sessions, such as Chrome or Edge. Check for missing or sensitive URLs. This does not restore unsaved edits, form fields or sign-in state.

### Work with text, images and tasks

- Open Clipboard or Tasks explicitly to search those records. Select multiple text entries to copy them together with spaces or line breaks. Pressing Enter on a text result copies it. Pasting into the previous window takes a separate action.
- Press F1 to capture a window or region. Right-click or press Esc to cancel. Mark the part that needs work and choose 转为待办 to attach it to a task. For longer instructions, use scrolling capture or record a GIF or MP4. Both selections and captures support local OCR plus the optional ~363 MB offline VoxNexus translation model (or opt-in Google online translation).
- F3 pins a reference. Double-click to close it. F4 restores the last closed pin in place. Press again for the previous one. Locking the PC or exiting Mori clears the restore order.

### Disk usage

Open 磁盘 in the main window. Scan a drive or folder, then inspect the map, large files or duplicates. Press Space to preview and Delete to review the safety check before confirming a move to the Recycle Bin.

### On the taskbar

Hover over the eyes to switch audio, manage Bluetooth or check supported batteries. Open the main window from the lower right. Hover over the song title or active app/game audio for playback and mixer controls, or scroll the wheel for volume. On supported tracks, enable 歌词 (lyrics) separately for QQ Music and NetEase Cloud Music. Drag the lyrics button to reposition the text.

Under **设置 → 外观 → 展开面板背景**, select 添加 to add a JPEG, PNG or GIF. Click a thumbnail to switch. Drag 背景亮度 to preview the expanded island and release to save that image’s brightness. Press Esc while dragging to cancel. Hover and click × to remove the local copy. The original file stays in place.

### Connect an Android phone

1. On the same local network, open 设备 → 连接手机 on Windows. **配对并同步 syncs tasks, attachments and ordinary clipboard history in both directions.** Approve each phone separately. One phone syncs at a time. Switching or removing a phone leaves the desktop data and drafts in place.
2. Tap 连接电脑 on Android and choose the PC by name. Confirm only if the security codes match. If discovery is blocked, use 查看连接地址 on Windows and 手动连接 on the phone. Check the network, background access and paused sync before considering unpairing.
3. For SMS codes, open 设置 → 验证码提醒 on Android and allow 短信接收. The optional notification fallback handles only the default SMS app. The phone extracts the code and sender label locally. Hover to reveal the masked code on Windows or click to copy. Mori excludes temporary codes from its regular clipboard history.
4. For a photo, tap 文件 → 拍照, check the PC name and take the shot. It enters the transfer queue without a separate copy in the phone gallery. Find it in 设备 → 收到的文件. An unlocked PC with that phone selected also shows a reference in the shelf.
5. Allow cross-device paste per computer on the phone. Clipboard history sync is separate. For screen sharing, choose 邀请投屏 on the PC and approve on Android. Audio and remote control require separate permission. To forward Codex notifications, first install Codex for Windows and connect the phone. Grant notification access on Windows and enable Codex alerts on the phone. Alerts can include message text.

**Changing phones.** In 设备, click the phone name to add or select another phone. Use the menu next to an old phone to remove it without connecting to it first. If Mori asks you to update the other device, file transfers still work. Update both apps to resume task and clipboard history sync without pairing again.

**Conflicting edits.** If both devices change the same text offline, the PC keeps its current version. Look under 今天 for the task labeled 冲突副本. For a regular task, choose 恢复这份文字 from the copy’s menu to swap the two versions. The original task keeps its schedule, reminders and attachments.

[Review permissions and deletion scope](../PRIVACY.md#english)
