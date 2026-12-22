# SoulTomato · 番茄钟

把剩余时间放在 Mac 菜单栏。点一下开始专注，时间到了再休息，工作时不用一直开着计时窗口。

**macOS 14+** · [AGPL-3.0-only](LICENSE) · [灵魂软件工厂](https://soul.wamodel.com/)

[下载预览版](https://github.com/aeeo/soul-tomato/releases/latest) · [从源码构建](#从源码构建) · [在线体验](https://soul.wamodel.com/#tomato) · [提交需求](mailto:hearhear@foxmail.com)

[![SoulTomato 网页交互演示（示例数据）](docs/demo.gif)](https://soul.wamodel.com/#tomato)

*动图取自网页演示，使用示例数据。点击图片可以亲自试用。*

## 安装

到 [Releases](https://github.com/aeeo/soul-tomato/releases/latest) 下载 `SoulTomato-<版本>.zip` 或 `.dmg`（arm64 + x86_64），解压或打开后把应用拖进「应用程序」。

预览包是 ad-hoc 签名、未公证的：首次打开会被 Gatekeeper 拦下，需要到「系统设置 → 隐私与安全性」点「仍要打开」，或在 Finder 里右键 App →「打开」→「仍要打开」。升级后可能需要重新授权。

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

## 开始第一轮

点开菜单栏选择开始。专注时可以暂停或跳过，阶段结束时会提醒一次。设置中的新时长从下一阶段生效。

| 专注 | 短休息 | 长休息 | 长休息间隔 |
| --- | --- | --- | --- |
| 25 分钟 | 5 分钟 | 15 分钟 | 每 4 轮 |

上表是默认值，均可调整。也可以从终端查看当前阶段和剩余时间。

```bash
build/SoulTomato.app/Contents/MacOS/soul-tomato status --json
```

## 反馈与许可

欢迎把使用场景和想要的功能发到 [hearhear@foxmail.com](mailto:hearhear@foxmail.com)，我们会在当天答复。提交问题时请注明 macOS 版本，并移除日志中的个人信息。

本项目以 [GNU AGPL v3.0 only](LICENSE)（`AGPL-3.0-only`）发布。Copyright © 2026 aeeo。
