#!/usr/bin/env bash
# 组装可分发产物：dist/SoulTomato-<版本>.zip、.dmg 与 SHA256SUMS。
#
# 无 Developer ID，只做本机签名（ad-hoc）；首次打开需要在系统设置里放行。
#
# 环境变量：
#   UNIVERSAL=1        同时含 arm64 与 x86_64（默认 1）
#   BUILD_NUMBER=n     写入 CFBundleVersion（CI 用提交数）
#   EXPECTED_VERSION=  与 tauri.conf.json 不一致时失败（tag 校验用）

set -euo pipefail
cd "$(dirname "$0")/.."

VERSION="$(node -p "require('./src-tauri/tauri.conf.json').version")"
CARGO_VERSION="$(sed -n 's/^version = "\(.*\)"$/\1/p' src-tauri/Cargo.toml | head -1)"
if [ -z "$VERSION" ] || [ "$CARGO_VERSION" != "$VERSION" ]; then
  echo "error: tauri.conf.json ${VERSION} 与 Cargo.toml ${CARGO_VERSION} 版本不一致" >&2
  exit 1
fi
if [ -n "${EXPECTED_VERSION:-}" ] && [ "$EXPECTED_VERSION" != "$VERSION" ]; then
  echo "error: tag 版本 ${EXPECTED_VERSION} 与 tauri.conf.json ${VERSION} 不一致" >&2
  exit 1
fi

export UNIVERSAL="${UNIVERSAL:-1}"
if [ "$UNIVERSAL" != "1" ]; then
  echo "error: 发布包必须是通用二进制，UNIVERSAL 只能是 1（当前 $UNIVERSAL）" >&2
  exit 1
fi

cargo build --release --locked --manifest-path src-tauri/Cargo.toml --target aarch64-apple-darwin
cargo build --release --locked --manifest-path src-tauri/Cargo.toml --target x86_64-apple-darwin
mkdir -p src-tauri/target/release
lipo -create \
  src-tauri/target/aarch64-apple-darwin/release/soul-tomato \
  src-tauri/target/x86_64-apple-darwin/release/soul-tomato \
  -output src-tauri/target/release/soul-tomato
./scripts/build-app.sh

APP="build/SoulTomato.app"
BIN="$APP/Contents/MacOS/soul-tomato"
if [ ! -x "$BIN" ]; then
  echo "error: $BIN 不存在" >&2
  exit 1
fi
ARCHS="$(lipo -archs "$BIN")"
case " $ARCHS " in *" arm64 "*) ;; *) echo "error: 产物缺 arm64：$ARCHS" >&2; exit 1 ;; esac
case " $ARCHS " in *" x86_64 "*) ;; *) echo "error: 产物缺 x86_64：$ARCHS" >&2; exit 1 ;; esac
test "$(plutil -extract CFBundleShortVersionString raw "$APP/Contents/Info.plist")" = "$VERSION" \
  || { echo "error: Info.plist 版本与 tauri.conf.json 不一致" >&2; exit 1; }

rm -rf dist
mkdir -p dist
ditto -c -k --sequesterRsrc --keepParent "$APP" "dist/SoulTomato-${VERSION}.zip"

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
ditto "$APP" "$STAGE/SoulTomato.app"
ln -s /Applications "$STAGE/Applications"
hdiutil create \
  -volname "SoulTomato" \
  -srcfolder "$STAGE" \
  -ov -format UDZO \
  "dist/SoulTomato-${VERSION}.dmg" >/dev/null

(
  cd dist
  shasum -a 256 ./*.zip ./*.dmg > SHA256SUMS
)

echo "packaged ${VERSION}（${ARCHS}，构建号 $(plutil -extract CFBundleVersion raw -o - "$APP/Contents/Info.plist")）"
ls -lh dist
echo "note: ad-hoc 签名，未公证；首次打开需在系统设置里放行一次。"
