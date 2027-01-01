# 参与 Mori 开发

[首页](README.md) · [English](#contributing) · [开发者指南](docs/development.md)

## 报告一个问题

优先描述当时想做的事。例如“我在灵动岛里连记两条中文待办，第一条提交后，第二条的光标还停在上一条末尾”。这比单独说“输入框有问题”更容易复现。

请附上平台、系统与 Mori 版本、复现步骤、实际结果和预期结果。界面问题可补充显示缩放、窗口大小和输入法。连接问题可补充网络类型、是否曾配对和切换设备前后的状态。使用虚构内容复现，删除截图和日志中的个人信息。涉及凭据、未授权访问或隐私泄露时，改用[私下安全反馈](SECURITY.md)。

[使用问题模板](.github/ISSUE_TEMPLATE/bug_report.md) · [改动说明模板](.github/pull_request_template.md)

## 提交一个改动

1. 从当前源码创建开发分支，保持一次改动聚焦一个使用场景。说明原来的操作路径和变更后的路径。
2. 复用现有交互和视觉资源。常用操作直接作用于对象。移除重复入口时，保留键盘操作、读屏信息和必要的后果提示。
3. 用隔离数据验证相关场景。界面改动附正常状态和一个容易出错的状态。涉及删除或同步时，说明影响哪台设备、如何取消以及离线后的行为。
4. 暂存后执行 `./scripts/check-source.ps1` 和 `./scripts/check-release.ps1`。文档改动用 `python scripts/check-docs.py` 检查暂存区里的本地链接与首发入口。不要提交签名材料、模型权重、缓存、真实配对文件、个人背景图或日志。
5. 提交前用 Python 3.11 或更高版本运行 `python scripts/check-privacy.py` 检查暂存内容。在审查公开范围时加 `--history`，并按[开发与构建指南](docs/development.md#许可校验与发布说明)核对产物。
6. 在变更说明里列出验证范围、未覆盖的情形和新依赖的来源。仅文档改动无需重新构建应用。

请只提交你有权按项目适用许可贡献的内容。引入第三方代码、图标、字体或模型前，先确认使用和分发条件，并保留出处。详见[开发与构建指南](docs/development.md#许可校验与发布说明)。

## Contributing

[Bug report template](.github/ISSUE_TEMPLATE/bug_report.md) · [Pull request template](.github/pull_request_template.md)

After staging, run `python scripts/check-privacy.py` with Python 3.11 or later. Add `--history` on a full local clone before sharing a repository. Reports contain paths and line numbers. Review them privately.

[Developer guide](docs/development.md#developer-guide) · [Privacy](PRIVACY.md#english) · [Security](SECURITY.md#reporting-a-security-issue)

**Reporting a bug** — Describe the task you were trying to finish, then share your platform, system and Mori versions, steps, expected result and actual result. For input or layout problems, include scaling, window size and input method. Use fictional data and remove identifying details.

**Proposing a change** — Keep the change centered on one workflow. Explain how it affects the number of steps, the destination of files and any data on other devices. Preserve keyboard and screen-reader access. For a UI change, include screenshots of both a normal state and a relevant edge case.

**Checking your work** — Use isolated data and the narrowest tests that cover the changed behavior. Stage files, then run `./scripts/check-source.ps1` and `./scripts/check-release.ps1`. Document what you tested and what remains unverified. Do not include signing material, pairing files, model weights, personal logs or build output.

Contribute only material you have the right to share under the applicable terms. Identify the source, changes and license for each third-party addition.
