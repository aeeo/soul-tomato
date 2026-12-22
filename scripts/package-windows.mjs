#!/usr/bin/env node
/**
 * 组装 Windows x64 便携版：
 *   build/windows-x64/soul-tomato.exe + README.txt + LICENSE（暂存）
 *   dist/SoulTomato-<version>-windows-x64.zip
 *   dist/SHA256SUMS-windows-x64
 *
 * 未签名、仅 x64；不做 MSI / 自动更新 / ARM64。只在 Windows 上运行，
 * macOS 请用 scripts/package.sh。只用 Node 内置模块与系统 tar（失败回退 PowerShell）。
 *
 * 环境变量：
 *   EXPECTED_VERSION=  与 tauri.conf.json 不一致时失败（tag 校验用）
 */
import { spawnSync } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const PROJECT = path.dirname(path.dirname(fileURLToPath(import.meta.url)));

function fail(message) {
  console.error(`error: ${message}`);
  process.exit(1);
}

function run(command, args, options = {}) {
  const result = spawnSync(command, args, {
    cwd: PROJECT,
    stdio: 'inherit',
    ...options,
  });
  if (result.error) fail(`无法运行 ${command}：${result.error.message}`);
  return result;
}

if (process.platform !== 'win32') {
  fail(
    `scripts/package-windows.mjs 只能在 Windows 上运行（当前 ${process.platform}）；` +
      'macOS 请用 scripts/package.sh'
  );
}
if (process.arch !== 'x64') {
  fail(
    `scripts/package-windows.mjs 只产出 Windows x64 包；当前 Node 架构是 ${process.arch}，` +
      '请在 x64 Windows（或 x64 Node）上构建，避免把 ARM64 产物命名为 x64'
  );
}

const config = JSON.parse(
  fs.readFileSync(path.join(PROJECT, 'src-tauri/tauri.conf.json'), 'utf8')
);
const cargo = fs.readFileSync(path.join(PROJECT, 'src-tauri/Cargo.toml'), 'utf8');
const cargoVersion = (cargo.match(/^version\s*=\s*"([^"]+)"/m) || [])[1];
const version = config.version;
if (!version || cargoVersion !== version) {
  fail(`tauri.conf.json ${version} 与 Cargo.toml ${cargoVersion} 版本不一致`);
}
if (process.env.EXPECTED_VERSION && process.env.EXPECTED_VERSION !== version) {
  fail(`tag 版本 ${process.env.EXPECTED_VERSION} 与 tauri.conf.json ${version} 不一致`);
}

console.log(`[package-windows] 构建 SoulTomato ${version}（x64 release）`);
run('cargo', [
  'build',
  '--release',
  '--locked',
  '--manifest-path',
  path.join(PROJECT, 'src-tauri/Cargo.toml'),
]);

const exe = path.join(PROJECT, 'src-tauri/target/release/soul-tomato.exe');
if (!fs.existsSync(exe)) fail(`缺少构建产物 ${exe}`);

// 暂存目录
const stage = path.join(PROJECT, 'build/windows-x64');
fs.rmSync(stage, { recursive: true, force: true });
fs.mkdirSync(stage, { recursive: true });
fs.copyFileSync(exe, path.join(stage, 'soul-tomato.exe'));

const readme = `SoulTomato ${version} Windows x64 便携版
==========================================

未签名、未公证的预览包（AGPL-3.0-only，见 LICENSE）。
仅支持 Windows 10 1903 及以上 / Windows 11 x64；不含 ARM64、MSI、自动更新。

首次运行
--------
- 浏览器/资源管理器可能提示 SmartScreen「Windows 已保护你的电脑」，
  点「更多信息」→「仍要运行」。这是未签名程序的预期提示。
- 需要 Microsoft Edge WebView2 Runtime：Windows 11 自带；Windows 10 通常随
  Edge 已安装，缺失时从微软官网安装 Evergreen Runtime。
- 双击 soul-tomato.exe 启动。程序常驻系统托盘，不打开主窗口。

使用
----
- 左键/右键托盘图标打开菜单：开始、暂停、继续、跳过、重置、今日完成、
  显示/隐藏小浮窗、设置、退出。Windows 托盘不支持显示标题文字，剩余时间
  与阶段写在托盘菜单第一行、tooltip 和右上角小浮窗里。
- 小浮窗无边框、置顶、不抢焦点、不占任务栏；按住卡片可拖动，× 关闭后会
  记住位置（%APPDATA%\\soul-tomato\\float.json），可从托盘菜单「显示小浮窗」
  重新打开。设置窗里也有「显示小浮窗」开关。
- 阶段结束提醒：Windows 版在右下角显示应用内提示窗（置顶、不抢焦点、约 7 秒
 自动隐藏，也可点「知道了」）。它不是 Windows 通知中心 / 操作中心的通知；
 关闭「完成时提醒」后不再显示。失败只写 stderr，不会静默重试。
- 数据目录：%APPDATA%\\soul-tomato\\（state.json、config.json、float.json、
  state.lock、gui.lock）。可用 SOUL_TOMATO_HOME 覆盖。不联网、不收集遥测；
  文件权限依赖当前用户配置文件目录的 ACL（不使用 Unix 0600）。

命令行与 MCP
------------
命令行与界面是同一个 soul-tomato.exe（release 为无控制台窗口的 GUI 子系统；
直接输入到 cmd / PowerShell 时会附加父控制台并输出，被管道/重定向或 MCP
客户端拉起时走继承的标准句柄）：

  soul-tomato.exe status --json
  soul-tomato.exe start | pause | resume | skip | reset
  soul-tomato.exe config get [--json]
  soul-tomato.exe config set --work 25 --short 5 --long 15 --rounds 4 --notify on|off
  soul-tomato.exe open
  soul-tomato.exe --mcp-list
  soul-tomato.exe --mcp-stdio

--mcp-list 列出 9 个 MCP 工具；--mcp-stdio 启动 stdio MCP 服务。CLI、MCP 与
界面读写同一份 state.json；跨进程唤醒使用 Local\\ 命名事件，不监听任何端口。

许可
----
GNU AGPL v3.0 only。源码与问题反馈见 https://github.com/aeeo/soul-tomato
`;
// 带 BOM，老版本记事本也能正确识别 UTF-8 中文。
fs.writeFileSync(path.join(stage, 'README.txt'), `\uFEFF${readme.replace(/\n/g, '\r\n')}`);

const license = path.join(PROJECT, 'LICENSE');
if (fs.existsSync(license)) {
  fs.copyFileSync(license, path.join(stage, 'LICENSE'));
}

// 打包 zip：优先系统 tar（Windows 10 1803+ 自带 bsdtar），失败回退 PowerShell。
const dist = path.join(PROJECT, 'dist');
fs.rmSync(dist, { recursive: true, force: true });
fs.mkdirSync(dist, { recursive: true });
const zipName = `SoulTomato-${version}-windows-x64.zip`;
const zipPath = path.join(dist, zipName);
const members = ['soul-tomato.exe', 'README.txt'];
if (fs.existsSync(license)) members.push('LICENSE');

let tar = spawnSync('tar', ['-a', '-cf', zipPath, '-C', stage, ...members], {
  cwd: PROJECT,
  stdio: 'inherit',
});
if (tar.error || tar.status !== 0 || !fs.existsSync(zipPath)) {
  console.warn('[package-windows] tar 打包失败，改用 PowerShell Compress-Archive');
  fs.rmSync(zipPath, { force: true });
  const escaped = (value) => value.replace(/'/g, "''");
  const ps = spawnSync(
    'powershell.exe',
    [
      '-NoProfile',
      '-NonInteractive',
      '-Command',
      `Compress-Archive -Path '${escaped(path.join(stage, '*'))}' -DestinationPath '${escaped(zipPath)}' -Force`,
    ],
    { cwd: PROJECT, stdio: 'inherit' }
  );
  if (ps.error || ps.status !== 0 || !fs.existsSync(zipPath)) {
    fail('无法生成 zip：系统 tar 与 PowerShell Compress-Archive 都失败');
  }
}

const digest = crypto.createHash('sha256').update(fs.readFileSync(zipPath)).digest('hex');
const sumsName = 'SHA256SUMS-windows-x64';
fs.writeFileSync(path.join(dist, sumsName), `${digest}  ${zipName}\n`);

const zipSize = (fs.statSync(zipPath).size / (1024 * 1024)).toFixed(2);
const exeSize = (fs.statSync(path.join(stage, 'soul-tomato.exe')).size / (1024 * 1024)).toFixed(2);
console.log(`[package-windows] 已生成 dist/${zipName}（${zipSize} MB，exe ${exeSize} MB）`);
console.log(`[package-windows] 已生成 dist/${sumsName}`);
console.log(`[package-windows] 暂存 build/windows-x64/：${members.join(', ')}`);
console.log(`[package-windows] 未签名、仅 x64；未生成 MSI / 自动更新 / ARM64。`);
