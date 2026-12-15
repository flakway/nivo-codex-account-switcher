<p align="center"><img src="assets/hero.svg" alt="NIVO Codex Account Switcher" width="100%"></p>
<p align="center"><a href="../README.md">English</a> · <a href="README.ru.md">Русский</a> · <a href="README.it.md">Italiano</a> · <b>简体中文</b></p>

# 在一处管理你的 Codex 账户

NIVO 是用 Rust 编写的 Windows Codex 账户切换工具。查看剩余额度和重置时间，管理账户，并切换 CLI 与 Codex Desktop 使用的登录信息。界面灵感来自 Material You，提供鸢尾、薄荷、玫瑰配色，以及浅色、深色和跟随系统主题。

![NIVO 演示账户](assets/accounts-light.png)

截图中的账户均为虚构示例。

## 开始使用

1. 安装 Codex CLI 并登录。
2. 从[发布页面](https://github.com/jgchkcu-maker/nivo-codex-account-switcher/releases/latest)下载 `Nivo-Windows-x64.zip`，解压并运行 `Nivo.exe`。
3. 导入当前登录信息，或选择添加账户，通过浏览器登录。
4. 选择目标账户的切换按钮并确认。

若无法找到 CLI，请将 `NIVO_CODEX` 设置为 `codex.exe` 的绝对路径。

> [!IMPORTANT]
> 切换时会关闭 Codex Desktop；如果它原本正在运行，则会重新启动。请先保存工作。已经运行的 CLI 会话会保留原来的登录信息。

## 功能

- 每周和五小时额度、重置时间及托盘百分比。
- 英语、俄语、意大利语和简体中文。
- 账户备注、排序、切换确认，以及失败时恢复之前的登录信息。
- 开机启动、系统托盘和减少动画。

`Ctrl+1` 打开账户，`Ctrl+2` 打开设置，`Escape` 关闭对话框。无需登录即可预览：`Nivo.exe --demo --chinese`。

## 数据与构建

仓库不包含真实账户、令牌、会话或个人设置。账户保存在本机，其中的登录数据不由 NIVO 加密。详见[隐私与存储](PRIVACY.md)、[完整指南](REFERENCE.md)和[翻译贡献](../CONTRIBUTING.md)。

构建需要 Windows x64、PowerShell 7、带 rustfmt 的 Rust stable GNU，以及 MinGW-w64（`gcc` 和 `windres` 位于 `PATH`）。

```powershell
git clone https://github.com/jgchkcu-maker/nivo-codex-account-switcher.git
cd nivo-codex-account-switcher
./build.ps1
```

本项目独立开发，与 OpenAI 或 Google 无关联。采用 [MIT](../LICENSE) 许可证。
