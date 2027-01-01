<p align="center">
  <img src="assets/brand/icon.svg" width="96" height="96" alt="Mori">
</p>

<h1 align="center">Mori</h1>

<p align="center">
  <a href="release-versions.json"><img src="docs/versions.svg" width="415" alt="Windows and Android versions · GPL-3.0-only"></a>
</p>

<p align="center">
  <strong>Mori is a desktop productivity toolkit for Windows with an optional Android companion.</strong><br>
  Add tasks on the taskbar, tap Ctrl twice to launch apps or press F1 to capture your screen.
</p>

<!-- mori:install:start -->
<p align="center">
  <a href="https://github.com/jinhuiqian/Mori/releases/download/v1.0.0/Mori-1.0.0-windows-x64.zip" title="Download Windows x64 · ZIP"><img width="158" src="docs/showcase/download-windows.svg" alt="Download Windows x64 ZIP"></a>
  <a href="https://github.com/jinhuiqian/Mori/releases/download/v1.0.0/Mori-1.0.0-android.apk" title="Download Android 10+ · APK"><img width="158" src="docs/showcase/download-android.svg" alt="Download Android APK"></a><br>
  <a href="#install-and-update">Install</a> · <a href="docs/guide.md#quick-start">Guide</a> · <a href="README.md" lang="zh-CN">中文</a>
</p>
<!-- mori:install:end -->

<picture>
  <source media="(max-width: 600px) and (prefers-reduced-motion: reduce)" srcset="docs/showcase/compact-en.webp">
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/showcase/cover-en.webp">
  <source media="(max-width: 600px)" srcset="docs/showcase/compact-loop-en.webp">
  <img src="docs/showcase/loop-en.webp" width="100%" alt="Launch apps, mark and pin a screenshot, then add and complete a task on the Windows taskbar">
</picture>

## Keep today's tasks on the taskbar

Hover over Tasks, type “Charge headphones” and press <kbd>Enter</kbd>. The taskbar shows how many items are left today. Tick one off right there when you're done.

- **Add reminders when you need them.** Open the task's menu in the main window and choose 安排时间 to pick a time. Click the tag icon to organize it.
- **Catch up on unfinished work.** Open 未完成清单 to see overdue, current and upcoming tasks. Move unfinished items to today.
- **Make a reusable checklist.** Set tasks to repeat daily, on weekdays or every week. Check off each step as you go.

[Set reminders and tags](docs/guide.md#manage-tasks) · [View a recurring checklist](docs/showcase/ui/desktop-todo-checklist.png)

## Quick Launch and screenshots

**Open apps without returning to the desktop.** Tap <kbd>Ctrl</kbd> twice to see recent apps, pinned tools and common settings. Save apps, window positions and supported browser tabs as a [workspace](docs/guide.md#resume-a-workspace) to open them together next time.

**Keep a reference in sight.** Press <kbd>F1</kbd> to capture an area, mark it with a box or arrow and click the pin to keep it on screen. Press <kbd>F3</kbd> to pin an image from the clipboard. Double-click to close it or press <kbd>F4</kbd> to restore it in place.

[Capture, pin and record](docs/guide.md#work-with-text-images-and-tasks) · [Quick Launch and file dialogs](docs/guide.md#find-and-send-a-file)

## Pick up where you left off on Android

Set a 3:30 pm reminder on your PC to pick up a package. Check it off on your phone while you're out. When both devices are back on the same local network, the task updates on your PC.

<picture>
  <source media="(max-width: 600px)" srcset="docs/showcase/sync-compact.webp">
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/showcase/sync-still.webp">
  <img src="docs/showcase/sync.webp" width="100%" alt="The same sample tasks and clipboard entries on paired Windows and Android devices">
</picture>

- **Tasks** sync both ways, including reminders, attachments and completion. See today's list in an Android widget. Offline additions sync when you reconnect.
- **Clipboard history** lets you revisit copied text on either device. With cross-device paste enabled, copy an address on your phone and paste it into a desktop app, or go the other way. Items marked sensitive by the source app stay on that device.
- **Screen mirroring** starts from 邀请投屏 on Windows. Approve sharing on your phone. Turn on audio or mouse and keyboard control independently.
- **Phone albums** let you browse approved photos and videos under 设备 → 手机相册 on the PC. For a new photo, open 文件 → 拍照 on Android and take the shot to send it straight to Windows.
- **File transfers** resume in either direction. Send a link from the Windows shelf to open it on your phone.
- **Codes and notifications** — With permission, SMS codes appear masked on the taskbar. Hover to reveal a code and click to copy it. To forward Codex notifications, install the Codex desktop app on Windows and connect your phone first.

Mori works on Windows without a phone or an account. To pair, select your computer by name on the same local network and compare the security codes. Authorize each phone separately. One phone syncs at a time. **Removing a phone keeps your PC data intact.**

[Pair, share and switch phones](docs/guide.md#connect-an-android-phone) · [Privacy and permissions](PRIVACY.md#english)

## The taskbar island

The track title and waveform stay on your taskbar. Hover over the title to skip a track, the task count to see reminders or the blinking eyes to switch headphones. Move away to close the panel.

<picture>
  <source media="(max-width: 600px)" srcset="docs/showcase/ui/shelf.png">
  <img src="docs/showcase/islands.webp" width="100%" alt="Music controls and the file shelf expand from the taskbar island">
</picture>

- **File shelf** — Gather files from different windows, then drag out a whole column at once. Dropping a regular file from Explorer moves it. You have eight seconds to undo the move. **Hold <kbd>Ctrl</kbd> to keep the original.**
- **Music and game audio** — Scroll to change the volume, mute an app or listen to one app in isolation. Desktop lyrics for NetEase Cloud Music and QQ Music follow individual words when timing data is available.
- **The eyes** open audio controls, Bluetooth pairing and battery levels for supported headphones and mice. Set an image or GIF as the panel background and save a brightness level for each image.

[Using the shelf](docs/guide.md#find-and-send-a-file) · [Lyrics, audio and backgrounds](docs/guide.md#on-the-taskbar)

## Text, images and files

- **Clipboard and favorites** — Combine copied items, extract links, clean up paragraphs, copy Markdown tables and relink moved files.
- **Screenshot history and recording** — Search captured images by recognized text, capture windows and scrolling pages, sample colors, scan QR codes or record MP4 and GIF clips.
- **Translation** — Translate selections and screenshots across Chinese, English, Japanese and Korean. OCR runs locally. Use the built-in dictionary, download the optional 363 MB offline model for longer text or choose Google online translation.
- **File search and selection** — Check the folder to tell files apart, then drag the right one out of Quick Launch. Pick recent files, screenshots and shelf items next to supported file dialogs. Jump to a pinned folder in Save As without losing the filename.
- **Batch tools** — Compress, resize, convert or stitch images, turn images into PDFs, merge or split PDFs, extract audio, create GIFs and QR codes, build ZIP archives and rename files in batches.
- **Disk usage** — Find large files and duplicates in a ranked list and treemap. Press <kbd>Space</kbd> to preview and review the safety checks before moving items to the Recycle Bin. [Free up space](docs/guide.md#disk-usage)

<details>
<summary>See the file dialog helper and screenshot history</summary>

![Quick Launch shows the paths of matching files beside the file dialog helper’s pinned folders and recent files](docs/showcase/search.webp)

Quick Launch also searches commands and non-sensitive favorites. Open clipboard history or tasks explicitly to search them. [Enable file search](docs/guide.md#find-and-send-a-file)

![Search screenshot history in the clipboard by date or recognized text](docs/showcase/ui/desktop-images-kept.png)

</details>

## Install and update

<!-- mori:availability:start -->
[Mori 1.0.0 release notes and SHA-256 checksums](https://github.com/jinhuiqian/Mori/releases/tag/v1.0.0)
<!-- mori:availability:end -->

- **Windows x64** — Extract the entire ZIP to an empty folder and double-click **`Mori.exe`**. Mori prompts you if OCR or offline translation needs the Visual C++ runtime. The Windows package is unsigned. [Check its SHA-256](docs/guide.md#installation) before opening it.
- **Android 10+ (optional)** — Install the signed `-android.apk`. Open 设备 → 连接手机 on Windows and tap 连接电脑 on Android.
- **Manual updates** — Select 检查更新 under 设置 → 运行 on Windows or 设置 → 软件更新 on Android. If sync pauses because the protocols differ, update the other device.

The app interface is currently in Chinese. [Installation, backup and removal](docs/guide.md#installation) · [Discussions](https://github.com/jinhuiqian/Mori/discussions) · [Report a bug](https://github.com/jinhuiqian/Mori/issues)

## Build locally

Use Windows x64, PowerShell 7.2+, Git and Visual Studio 2022 C++ Build Tools. From the repository root, run the following command.

```powershell
./scripts/setup.ps1 -Target windows -Build
```

Omit `-Target windows` to build both the Windows ZIP and an unsigned Android APK. Planned improvements include an English interface and support for more music players and Bluetooth devices.

[Developer guide](docs/development.md#developer-guide) · [Contributing](CONTRIBUTING.md#contributing) · [Security](SECURITY.md#reporting-a-security-issue)

## License

Mori’s own code is licensed under [GPL-3.0-only](LICENSE). [Artwork](assets/notices/shared/Artwork.txt), [third-party components](THIRD_PARTY_NOTICES.txt) and [optional translation and online services](PRIVACY.md#english) have their own terms.

---

<p align="center">Thanks to the <a href="https://linux.do/"><strong>LINUX DO</strong></a> community for giving open source developers a place to share their work.</p>

<p align="center"><sub>Powered by VoxNexus</sub></p>
