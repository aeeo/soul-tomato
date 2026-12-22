# SoulTomato · 番茄钟

把剩余时间放在 Mac 菜单栏或 Windows 托盘与小浮窗。点一下开始专注，时间到了再休息，工作时不用一直开着计时窗口。

**macOS 14+（菜单栏）· Windows 10 1903+ / 11 x64（托盘 + 小浮窗，未签名便携版）** · [AGPL-3.0-only](LICENSE) · [灵魂软件工厂](https://soul.wamodel.com/)

[下载预览版](https://github.com/aeeo/soul-tomato/releases/latest) · [在线体验](https://soul.wamodel.com/tomato/) · [从源码构建](#从源码构建) · [提交需求](mailto:hearhear@foxmail.com)

[![SoulTomato 网页交互演示（示例数据）](docs/demo.gif)](https://soul.wamodel.com/tomato/)

*网页交互演示，使用示例数据。点击图片可以亲自试用。*

## 能做什么

- **菜单栏 / 托盘倒计时**：macOS 直接把剩余时间与当前阶段放在菜单栏；Windows 托盘不支持标题文字，剩余时间与阶段放在托盘菜单第一行、tooltip 和右上角的小浮窗里。
- **专注与休息轮换**：默认 25 分钟专注、5 分钟短休，每完成 4 轮进入 15 分钟长休。专注、短休、长休和间隔都能调整，新时长从下一阶段生效。
- **暂停、跳过与重置**：专注中可以暂停或跳过；只有完整的专注才计入今日完成，跳过专注会进入短休。
- **阶段提醒**：每个阶段结束时提醒一次，可在设置里关闭。macOS 用系统通知；Windows 用应用内提示窗。
- **小浮窗（Windows）**：无边框、透明、置顶、不占任务栏、不抢键盘焦点；显示阶段、剩余时间与运行/暂停状态。按住卡片可拖动，× 关闭后可从托盘菜单「显示小浮窗」重新打开。

## 安装

到 [Releases](https://github.com/aeeo/soul-tomato/releases/latest) 下载对应平台的预览包。

### macOS

下载 `SoulTomato-<版本>.zip` 或 `.dmg`（arm64 + x86_64），解压或打开后把应用拖进「应用程序」。要求 macOS 14 或更高版本。

预览包是 ad-hoc 签名、未公证的：首次打开会被 Gatekeeper 拦下，需要到「系统设置 → 隐私与安全性」点「仍要打开」，或在 Finder 里右键 App →「打开」→「仍要打开」。升级后可能需要重新授权。

### Windows（x64 预览，未签名）

下载 `SoulTomato-<版本>-windows-x64.zip`，解压后双击 `soul-tomato.exe`。要求 Windows 10 1903 及以上或 Windows 11，x64；需要 Microsoft Edge WebView2 Runtime（Windows 11 自带，Windows 10 通常随 Edge 已安装，缺失时从微软官网安装 Evergreen Runtime）。

预览包未签名、未公证：首次运行可能被 SmartScreen 拦下，点「更多信息」→「仍要运行」。不做 MSI、自动更新、代码签名与 ARM64。Windows 版与 macOS 版共用同一个 Rust 状态机、CLI 与内置 MCP。

发布页同时提供 `SHA256SUMS`（macOS）与 `SHA256SUMS-windows-x64`（Windows）；macOS 可在文件所在目录运行 `shasum -a 256 -c SHA256SUMS --ignore-missing` 校验，Windows 用 PowerShell `Get-FileHash .\SoulTomato-<版本>-windows-x64.zip -Algorithm SHA256` 对照。

## 开始第一轮

macOS：点开菜单栏选择开始。Windows：双击 `soul-tomato.exe` 后看系统托盘，托盘菜单可开始、暂停、继续、跳过、重置、显示/隐藏小浮窗、设置与退出。专注时可以暂停或跳过，阶段结束时会提醒一次。设置中的新时长从下一阶段生效。

| 专注 | 短休息 | 长休息 | 长休息间隔 |
| --- | --- | --- | --- |
| 25 分钟 | 5 分钟 | 15 分钟 | 每 4 轮 |

上表是默认值，均可调整。也可以从终端查看当前阶段和剩余时间：

```bash
# macOS
build/SoulTomato.app/Contents/MacOS/soul-tomato status --json
# Windows（构建产物或解压后的目录）
build\windows-x64\soul-tomato.exe status --json
```

## 权限与隐私

- 不需要辅助功能或屏幕录制权限。
- macOS 完成提醒通过 `osascript` 发系统通知，通知身份由系统里的「脚本编辑器」或终端决定；收不到时检查对应通知设置。
- Windows 完成提醒是应用内提示窗（置顶、不抢焦点、约 7 秒自动隐藏，也可点「知道了」），**不是 Windows 通知中心 / 操作中心的通知**，不依赖系统通知权限或勿扰模式；`notify=false` 时不显示，创建或显示失败只把错误写到 stderr，不静默重试。小浮窗同样不抢焦点、不占任务栏。
- macOS 状态与配置保存在 `~/Library/Application Support/soul-tomato/`（`state.json`、`config.json`、`state.lock`、`gui.lock`，文件权限 0600/目录 0700）。
- Windows 数据保存在 `%APPDATA%\soul-tomato\`（`state.json`、`config.json`、`float.json`、`state.lock`、`gui.lock`）；`float.json` 只记录小浮窗位置，显隐记在 `config.json` 的 `showFloat`。Windows 没有 Unix 权限位，文件可见性依赖当前用户配置文件目录的 ACL。两边都可用 `SOUL_TOMATO_HOME` 覆盖数据目录。
- 不联网、不收集遥测，也不监听任何 TCP/UDP 端口。跨进程唤醒 macOS 用 `SIGUSR1`/`SIGUSR2`，Windows 用当前登录会话的 `Local\` 命名事件（CLI/MCP 写完状态后通知同一数据目录的 GUI，不建网络服务）。
- 状态、配置与浮窗位置都只写本地文件；配置原子替换并在修改前保留最近 10 份 `config.json.bak.*`。

## 从源码构建

### macOS

需要 macOS 14 或更高版本、Xcode Command Line Tools、Rust 1.88 或更高版本及 Cargo、Node.js 24。以下命令从克隆仓库开始，在 Mac 上生成本机架构的应用。

```bash
git clone https://github.com/aeeo/soul-tomato.git
cd soul-tomato
cargo test --locked --manifest-path src-tauri/Cargo.toml
cargo build --release --locked --manifest-path src-tauri/Cargo.toml
bash scripts/build-app.sh
open build/SoulTomato.app
```

构建脚本会在本机签名。找不到本地签名身份时使用 ad-hoc 签名，重新构建后可能需要重新授权。发布打包用 `EXPECTED_VERSION=<版本> bash scripts/package.sh`，产出 `dist/SoulTomato-<版本>.zip`、`.dmg` 与 `SHA256SUMS`。

### Windows

需要 Windows 10 1903+ / Windows 11 x64、Rust 1.88 或更高版本（`x86_64-pc-windows-msvc`）、MSVC Build Tools（C++ 桌面生成工具）、WebView2 Runtime 与 Node.js 24。

```powershell
git clone https://github.com/aeeo/soul-tomato.git
cd soul-tomato
cargo test --locked --manifest-path src-tauri/Cargo.toml
node scripts/package-windows.mjs
```

`package-windows.mjs` 会执行 `cargo build --release --locked`，把 `soul-tomato.exe`、`README.txt`（未签名/仅 x64/Windows 版本说明）与 `LICENSE` 暂存到 `build\windows-x64\`，然后生成 `dist\SoulTomato-<版本>-windows-x64.zip` 与 `dist\SHA256SUMS-windows-x64`。脚本只在 x64 Windows 上运行（非 x64 宿主会直接报错退出，避免把 ARM64 产物命名成 x64），macOS 不会被它影响。

CI 的 `ci.yml` 保留 macOS `check`，并新增 Windows job（`windows-latest`：`cargo test --locked`、打包、上传 zip 与校验文件 artifact）。`release.yml` 在 macOS 发布之外增加 Windows job：macOS `release` job 创建/更新 release 后，Windows job 构建并上传 zip 与 `SHA256SUMS-windows-x64`，上传成功后再把 Windows 未签名 x64 预览说明追加到 release notes。CI/Release 工作流只在推分支或打 `v*` tag 后由 GitHub Actions 实际运行。

## 命令行与 MCP

```bash
# macOS
build/SoulTomato.app/Contents/MacOS/soul-tomato status --json
build/SoulTomato.app/Contents/MacOS/soul-tomato start
build/SoulTomato.app/Contents/MacOS/soul-tomato pause
build/SoulTomato.app/Contents/MacOS/soul-tomato config get

# Windows
build\windows-x64\soul-tomato.exe status --json
build\windows-x64\soul-tomato.exe start
build\windows-x64\soul-tomato.exe pause
build\windows-x64\soul-tomato.exe config get
```

`soul-tomato` 还支持 `resume`、`skip`、`reset`、`open`，以及 `config set --work 25 --short 5 --long 15 --rounds 4 --notify on`。`--mcp-list` 列出九个工具：`soultomato_status`、`soultomato_start`、`soultomato_pause`、`soultomato_resume`、`soultomato_skip`、`soultomato_reset`、`soultomato_config_get`、`soultomato_config_set`、`soultomato_open`；`--mcp-stdio` 启动 stdio 服务。CLI、MCP 与界面读写同一份 `state.json`。

Windows 的 release exe 是 GUI 子系统，不带控制台窗口。直接输入在 cmd / PowerShell 里时，CLI 与 `--mcp-list` 会 `AttachConsole(ATTACH_PARENT_PROCESS)` 并接上 `CONOUT$`，所以示例命令可直接看到输出；被管道/重定向、被 MCP 客户端作为子进程拉起时使用继承的标准句柄（已有有效句柄时不会覆盖），stdout 输出 JSON/协议，日志走 stderr。若在完全没有控制台且未重定向的宿主里运行 CLI 子命令（例如计划任务），输出不可见，请重定向到文件。没有 GUI 在运行时执行 `open` 会拉起当前 exe 的 GUI 模式；GUI 已在运行时则通过命名事件让它打开设置窗，不会互相拉起。

## Windows 限制与时钟语义

- **托盘标题**：Tauri/Windows 托盘不支持标题文字，因此 Windows 版不依赖 `set_title`；剩余时间与阶段显示在托盘菜单第一项、tooltip 和小浮窗里。
- **完成提醒**：应用内提示窗，不是系统通知中心，不会进入 Windows 通知历史，也不受勿扰/专注助手规则影响；未做通知中心集成。便携版没有安装器与开始菜单快捷方式，未注册 AppUserModelID 的 Windows toast 通知可能不显示或显示成其他应用身份，因此不依赖系统通知通道，保证提醒真实可见；`notify=false` 时不显示。浮窗/提醒窗初始化或显示失败只写 stderr，不拖垮托盘与 CLI/MCP。
- **计时**：Windows 用 `QueryUnbiasedInterruptTime`（睡眠/休眠不计入），macOS 用 `CLOCK_UPTIME_RAW`；跨天按本地日期（Windows 用 `SystemTimeToTzSpecificLocalTime` 把给定时间换算成当前时区，当前时刻与 `GetLocalTime` 一致；macOS 用 `localtime_r`）清零今日完成数。
- **重启判定**：Windows 用注册表 `HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management\PrefetchParameters\BootId`（DWORD，每次成功启动递增，微软 OEM HVCI 文档说明）作为本次开机标识（`win-boot-<BootId>`）：睡眠/休眠不改它，真实重启后变化。只有读不到 BootId 时才退回 `SystemTimeOfDayInformation.BootTime`（墙钟秒值）；该兜底可能受修改墙钟影响（改时钟后可能误判重启），仅作最后兜底，Windows 10 1903+/11 正常可读 BootId。`SystemBootEnvironmentInformation.BootIdentifier` 是 BCD 安装标识（重启不变），本程序不再用它判断开机。Windows 快速启动（Fast Startup）是休眠恢复，预期沿用同一 BootId 并按睡眠处理、不计入番茄。macOS 继续用 `kern.bootsessionuuid`，旧 state 兼容逻辑保留。**本机未实际重启、睡眠/休眠或改墙钟来验证这些语义**（需要重启或管理员权限），当前只有代码路径与单元测试覆盖（`FakeClock` 模拟重启/睡眠/改墙钟；Windows 真机测试验证 BootId 可读且同一次开机内稳定、BootTime 与当前时间/无偏 uptime 的关系、`local_day` 与 `GetLocalTime` 一致）。
- **浮窗与提醒窗位置**：默认放在主显示器工作区（浮窗右上、提醒右下）；浮窗位置以物理像素记在 `float.json`，如果记录的位置不在任何当前显示器内（换显示器/改分辨率）会回到默认位置。不同 DPI 缩放、多显示器拖动与关闭按钮等交互仍待 Windows 真机人工验收。
- **未签名**：便携 zip 未签名，会触发 SmartScreen；不做 MSI、自动更新、ARM64。不做任务清单、统计图表、跨设备同步与自启。

## 反馈与许可

欢迎把使用场景和想要的功能发到 [hearhear@foxmail.com](mailto:hearhear@foxmail.com)，我们会在当天答复。提交问题时请注明 macOS 或 Windows 版本，并移除日志中的个人信息。

本项目以 [GNU AGPL v3.0 only](LICENSE)（`AGPL-3.0-only`）发布。Copyright © 2026 aeeo。
