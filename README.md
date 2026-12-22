# SoulTomato · 番茄钟

把剩余时间放在 Mac 菜单栏。点一下开始专注，时间到了再休息，工作时不用一直开着计时窗口。

**macOS 14+** · [AGPL-3.0-only](LICENSE) · [灵魂软件工厂](https://soul.wamodel.com/)

[下载预览版](https://github.com/aeeo/soul-tomato/releases/latest) · [在线体验](https://soul.wamodel.com/tomato/) · [从源码构建](#从源码构建) · [提交需求](mailto:hearhear@foxmail.com)

[![SoulTomato 网页交互演示（示例数据）](docs/demo.gif)](https://soul.wamodel.com/tomato/)

*网页交互演示，使用示例数据。点击图片可以亲自试用。*

## 能做什么

- **菜单栏倒计时**：剩余时间与当前阶段放在菜单栏，不用一直开着计时窗口。
- **专注与休息轮换**：默认 25 分钟专注、5 分钟短休，每完成 4 轮进入 15 分钟长休。专注、短休、长休和间隔都能调整，新时长从下一阶段生效。
- **暂停、跳过与重置**：专注中可以暂停或跳过；只有完整的专注才计入今日完成，跳过专注会进入短休。
- **阶段提醒**：每个阶段结束时提醒一次，可在设置里关闭。

## 安装

到 [Releases](https://github.com/aeeo/soul-tomato/releases/latest) 下载 `SoulTomato-<版本>.zip` 或 `.dmg`（arm64 + x86_64），解压或打开后把应用拖进「应用程序」。要求 macOS 14 或更高版本。

预览包是 ad-hoc 签名、未公证的：首次打开会被 Gatekeeper 拦下，需要到「系统设置 → 隐私与安全性」点「仍要打开」，或在 Finder 里右键 App →「打开」→「仍要打开」。升级后可能需要重新授权。

发布页同时提供 `SHA256SUMS`；下载后可在文件所在目录运行 `shasum -a 256 -c SHA256SUMS --ignore-missing` 校验。

## 开始第一轮

点开菜单栏选择开始。专注时可以暂停或跳过，阶段结束时会提醒一次。设置中的新时长从下一阶段生效。

| 专注 | 短休息 | 长休息 | 长休息间隔 |
| --- | --- | --- | --- |
| 25 分钟 | 5 分钟 | 15 分钟 | 每 4 轮 |

上表是默认值，均可调整。也可以从终端查看当前阶段和剩余时间：

```bash
build/SoulTomato.app/Contents/MacOS/soul-tomato status --json
```

## 权限与隐私

- 不需要辅助功能或屏幕录制权限。
- 完成提醒通过 `osascript` 发系统通知，通知身份由系统里的「脚本编辑器」或终端决定；收不到时检查对应通知设置。
- 状态与配置保存在 `~/Library/Application Support/soul-tomato/`（`state.json`、`config.json`）；不联网、不收集遥测。

## 从源码构建

需要 macOS 14 或更高版本、Xcode Command Line Tools、Rust 1.88 或更高版本及 Cargo、Node.js 24。以下命令从克隆仓库开始，在 Mac 上生成本机架构的应用。

```bash
git clone https://github.com/aeeo/soul-tomato.git
cd soul-tomato
cargo test --locked --manifest-path src-tauri/Cargo.toml
cargo build --release --locked --manifest-path src-tauri/Cargo.toml
bash scripts/build-app.sh
open build/SoulTomato.app
```

构建脚本会在本机签名。找不到本地签名身份时使用 ad-hoc 签名，重新构建后可能需要重新授权。

## 命令行与 MCP

```bash
build/SoulTomato.app/Contents/MacOS/soul-tomato status --json
build/SoulTomato.app/Contents/MacOS/soul-tomato start
build/SoulTomato.app/Contents/MacOS/soul-tomato pause
build/SoulTomato.app/Contents/MacOS/soul-tomato config get
```

`soul-tomato` 还支持 `resume`、`skip`、`reset`、`open`，以及 `config set --work 25 --short 5 --long 15 --rounds 4 --notify on`。`--mcp-list` 列出九个工具：`soultomato_status`、`soultomato_start`、`soultomato_pause`、`soultomato_resume`、`soultomato_skip`、`soultomato_reset`、`soultomato_config_get`、`soultomato_config_set`、`soultomato_open`；`--mcp-stdio` 启动 stdio 服务。CLI、MCP 与界面读写同一份 `state.json`。

## 反馈与许可

欢迎把使用场景和想要的功能发到 [hearhear@foxmail.com](mailto:hearhear@foxmail.com)，我们会在当天答复。提交问题时请注明 macOS 版本，并移除日志中的个人信息。

本项目以 [GNU AGPL v3.0 only](LICENSE)（`AGPL-3.0-only`）发布。Copyright © 2026 aeeo。
