#!/usr/bin/env bash
# 组装最小可运行的 SoulTomato.app：二进制 + Info.plist + 图标 + tools/mac-sign.mjs 签名。
# 不联网、不安装依赖；先跑 cargo build --release。
#
# 版本号从 src-tauri/tauri.conf.json 读出并写进 Info.plist；Cargo.toml 的版本也要一致。
#
# 环境变量：
#   BUILD_NUMBER=n  覆盖 CFBundleVersion
set -euo pipefail

cd "$(dirname "$0")/.."

BIN="src-tauri/target/release/soul-tomato"
APP="build/SoulTomato.app"
VERSION="$(node -p "require('./src-tauri/tauri.conf.json').version")"
BUILD_NUMBER="${BUILD_NUMBER:-1}"

if [[ ! -x "$BIN" ]]; then
  echo "缺少 $BIN；先运行：cargo build --release --manifest-path src-tauri/Cargo.toml" >&2
  exit 1
fi

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

cp "$BIN" "$APP/Contents/MacOS/soul-tomato"
chmod +x "$APP/Contents/MacOS/soul-tomato"
cp src-tauri/Info.plist "$APP/Contents/Info.plist"
plutil -replace CFBundleShortVersionString -string "$VERSION" "$APP/Contents/Info.plist"
plutil -replace CFBundleVersion -string "$BUILD_NUMBER" "$APP/Contents/Info.plist"
printf 'APPL????' > "$APP/Contents/PkgInfo"

# 统一签名入口：固定身份签出来的指定要求不随二进制变，
# 辅助功能授权才不用每次重建重来。找不到身份会退回 ad-hoc 并告警。
node tools/icons/mac.mjs "$APP"
node tools/mac-sign.mjs "$APP"

echo "$APP"
echo "版本 ${VERSION}，构建号 ${BUILD_NUMBER}"
