#!/usr/bin/env bash
# 组装最小可运行的 SoulTomato.app：二进制 + Info.plist + 图标 + tools/mac-sign.mjs 签名。
# 不联网、不安装依赖；先跑 cargo build --release。
set -euo pipefail

cd "$(dirname "$0")/.."

BIN="src-tauri/target/release/soul-tomato"
APP="build/SoulTomato.app"

if [[ ! -x "$BIN" ]]; then
  echo "缺少 $BIN；先运行：cargo build --release --manifest-path src-tauri/Cargo.toml" >&2
  exit 1
fi

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

cp "$BIN" "$APP/Contents/MacOS/soul-tomato"
chmod +x "$APP/Contents/MacOS/soul-tomato"
cp src-tauri/Info.plist "$APP/Contents/Info.plist"
printf 'APPL????' > "$APP/Contents/PkgInfo"

# 统一签名入口：固定身份签出来的指定要求不随二进制变，
# 辅助功能授权才不用每次重建重来。找不到身份会退回 ad-hoc 并告警。
node tools/icons/mac.mjs "$APP"
node tools/mac-sign.mjs "$APP"

echo "$APP"