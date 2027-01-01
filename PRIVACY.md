# 隐私、权限与联网说明

[返回首页](README.md) · [English](#english) · [使用指南](docs/guide.md)

Mori 可以在 Windows 上完全独立使用。需要手机互联时，在两端核对设备名与安全码后配对。**仅与可信设备配对。** 待办、附件和普通剪贴板历史会双向同步。应用没有标记为敏感的文字也可能含有个人信息。

## 哪些操作会联网

| 操作 | 接收方与内容 | 你的控制方式 |
| --- | --- | --- |
| 搜索、截图 OCR、本地词典与已安装本地模型推理 | 完全在本机完成 | 普通搜索不列出剪贴板历史、待办正文或敏感收藏。 |
| 下载离线翻译模型 | GitHub 及其分发服务收到模型文件请求与常规网络信息（不含待译文字） | 手动下载，约 363 MB，无需登录。 |
| 选择「Google 在线」翻译 | `translate.googleapis.com` 收到本次待译文字（HTTPS 查询参数）与目标语言；截图先在本机 OCR，只发送文字 | 新选区默认本地处理；本地失败不会自动改用在线翻译。 |
| 开启网易云音乐歌词 | `music.163.com` 收到已确认的歌曲编号；缺少逐字时间轴时向 `api.amll.dev` 查询同一编号 | 默认关闭；关闭后停止查询并清空内存中的歌词。 |
| 开启 QQ 音乐歌词 | 按歌名和歌手查询 `c.y.qq.com` 与 `api.amll.dev`；两者都无可用时间轴时查询 `lrclib.net`（附带 Mori 名称、版本与项目地址作为 User-Agent） | 独立开关，默认关闭；时长在本机核对，不发送账号、Cookie 或音频，关闭即清空。 |
| 局域网配对、同步、传文件与投屏 | 仅在局域网内与已授权配对设备通信 | 核对设备名与安全码；可随时暂停同步；跨设备粘贴有独立开关；投屏结束后停止共享。 |
| 同步 Codex 通知 | 已配对手机收到 Windows 端新的 Codex 提醒（可能含通知正文） | 需先开启 Windows 通知访问；双端各有独立开关。 |
| 手动检查更新 | 公开版通过 `github.com` 查询最新正式版和对应平台的安装包，必要时从 `api.github.com` 读取发行列表（不发送本机版本、配对资料或个人内容）；私有版 Android 从配对电脑获取 | 仅点击「检查更新」时触发，无后台轮询、无弹窗、无自动下载。 |

> **离线翻译模型（Powered by VoxNexus）**：单词与短语直接使用内置词典，长句与截图共用可选的本地 VoxNexus 权重（约 363 MB）。下载与分发须遵守随包附带的 [VoxNexus 社区许可](assets/native/Translation/VoxNexus/LICENSE)、[Gemma 条款](https://ai.google.dev/gemma/terms) 及第三方声明。Google 网页翻译、网易云与 QQ 音乐歌词均使用公开网页接口，可用性与限流由对应服务方决定，Mori 仅在内存中使用歌词，不随包分发任何用户文本或歌词。

## 本地存储、删除与升级保护

- **电脑资料与手机授权**　每台手机分别授权，一次同步一台。切换或移除手机不会删除电脑资料，也不会远程擦除手机上保存的副本。直接删除同步内容后，其他已授权手机会在下次同步时更新。待办有并发修改时优先保留修改，文字冲突会生成带「冲突副本」标签的待办，同样参与同步。
- **剪贴板**　记录开关由各端独立管理。应用标记为敏感的内容只在本机选择开启后记录，不参与历史同步或跨设备粘贴。关闭记录不会清空已有历史。清空历史只会同步删除当时已见的普通记录，另一端的敏感记录和离线新增记录不受此操作影响。电脑固定项保留。删除记录时可在倒计时内撤销，清空历史无法撤销。历史最多保留 30 天、1000 条或约 20 MB，达到任一限制都会清理旧记录。
- **Windows 本地目录**：默认工作区位于 `%LOCALAPPDATA%\Mori.Native`（旧版导入目录为 `%LOCALAPPDATA%\Mori.Native.Imported-<标识>`），可选翻译模型位于程序旁的 `MoriData\Translation`，自定义面板背景副本仅存本机工作区且不同步。部分数据受当前 Windows 账户加密保护。
- **升级前自动保护**：安装更高构建号首次启动时，Mori 会在本机保存一份最近一次升级前的校验副本（Windows 位于工作区内 `.mori-upgrade`，Android 位于私有 `no_backup/mori-upgrade`），不参与同步；它仅用于保护升级迁移，不能替代个人数据备份。
- **Android 存储与备份**：应用已声明排除系统云备份与换机迁移，更换手机请重新配对。

## Android 权限（全部按需授权）

| 功能 | 授权范围与边界 |
| --- | --- |
| 拍照直传 | 仅在拍照页使用相机；快门即排队发送，不另存系统相册。 |
| 相册与文件夹共享 | 受系统授权范围限制，且需在 Mori 中按电脑单独开启。 |
| 短信验证码 | 支持短信接收或备用通知访问（仅读取当前用户默认短信应用）；本地提取验证码后发往电脑，默认遮挡数字且不进普通剪贴板历史。 |
| 投屏与控制 | 录屏前需在手机确认；默认静音，声音与无障碍键鼠控制分别独立授权。 |
| 后台连接与提醒 | 前台服务、通知、闹钟与电池优化设置用于维持后台连接与准时提醒。 |
| 连接自检 | 仅保留最近 30 条固定字段事件；复制时标记为敏感内容，跳过实时跨设备粘贴。 |

## 屏幕、取词与音频处理

- 划词翻译优先读取系统选区文字；若需通过复制取词，Mori 会尝试恢复原剪贴板，无法恢复时优先尝试局部 OCR 或先征求确认。
- 桌面歌词仅在本机低频采样极少数背景点亮度以调整字色与留白避让，不识别文字、不截屏、不上传像素；歌词动效仅分析当前音乐播放器进程音频输出，不读麦克风、不保存或上传音频。
- 反馈问题前请使用虚构数据，遮挡账号、验证码、配对码、路径与通知正文；安全漏洞请看 [SECURITY.md](SECURITY.md)。

---

## English

[Home](README.en.md) · [Quick Start](docs/guide.md#quick-start)

Mori works on Windows without a phone or cloud account. Approve each phone separately to sync tasks, attachments and ordinary clipboard history in both directions. Unmarked text and screenshots may still contain personal information.

### Network Activity

- **Local by default**: Search, screenshot OCR, built-in dictionaries, disk scanning, and installed local translation weights run entirely on your PC.
- **Optional offline model**: Downloading the ~363 MB VoxNexus translation model requests the release file from GitHub manually (no sign-in, no user text sent).
- **Optional online services (all opt-in)**:
  - **Google online translation** (`translate.googleapis.com`): sends only the requested text and target language when explicitly chosen; local failures never silently fall back online.
  - **Desktop lyrics** (`music.163.com`, `c.y.qq.com`, `api.amll.dev`, `lrclib.net`): off by default per player; queries use track ID or title/artist only, cached solely in memory, cleared when turned off.
  - **Manual update check** uses `github.com` to check the latest release and platform package, with `api.github.com` as a fallback. Only clicking **检查更新** starts a check. No installed version or personal data is sent.
- **Local network pairing**: Discovery, sync, file transfer, screen mirroring, and optional Codex notifications stay on your LAN with explicit device & security-code confirmation.

### Storage, Deletion & Android Permissions

- Windows keeps one set of data and syncs one approved phone at a time. Removing a phone leaves existing copies on both devices. Deletions propagate to other authorized phones on their next sync. If a deletion conflicts with an edit, Mori keeps the edit. Conflicting task text is saved as a separate task labeled 冲突副本 and also syncs.
- Each device controls its own clipboard recording. Entries marked sensitive by the source app stay on that device and are recorded only if you opt in. Clearing history removes corresponding ordinary records on other devices while preserving their offline additions and sensitive entries. Windows pins remain on the PC. History is limited to 30 days, 1,000 entries or about 20 MB, whichever comes first.
- Windows data lives in `%LOCALAPPDATA%\Mori.Native` (and optional translation weights in `MoriData\Translation` next to the app), partially protected by your Windows account. Android excludes app data from cloud backup and device transfer—re-pair on a new phone.
- On upgrade to a higher build, Mori writes a local pre-upgrade checkpoint (`.mori-upgrade` on Windows, `no_backup/mori-upgrade` on Android) solely to guard migrations.
- Android permissions (camera, gallery/folder access, SMS/notification verification codes, screen cast audio/accessibility control, background service) are each opt-in and scoped per paired PC. Temporary SMS codes are masked on Windows and excluded from ordinary clipboard history.
- Desktop lyrics sample only a few local brightness points for contrast/placement and analyze player audio output where supported—never reading the microphone or uploading screen/audio data.

Use fictional data in bug reports and omit paths, codes, or personal folders. For vulnerabilities, see [SECURITY.md](SECURITY.md#reporting-a-security-issue).
