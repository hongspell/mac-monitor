#!/bin/bash
# 生成 MacMonitor.app（ad-hoc 签名，不开沙盒）并安装到 ~/Applications。
# 用法：scripts/bundle.sh [--no-install]
# 如果 MacMonitor 正在运行，安装前会先让它退出（安装完不会自动启动）。
set -euo pipefail
cd "$(dirname "$0")/.."

# 打包用的构建把本机路径改写掉：编译器会把依赖源码的绝对路径（含用户名）写进二进制（panic 位置信息），
# 而 .app 会公开发布。用单独的 target 目录，免得和平时的 `cargo build --release` 因为编译参数不同互相重编。
RUSTFLAGS="--remap-path-prefix=$HOME=~ --remap-path-prefix=$PWD=. ${RUSTFLAGS:-}" \
  CARGO_TARGET_DIR=target/dist cargo build --release
bin=target/dist/release/mac-monitor
if strings "$bin" | grep -q "$HOME"; then
  echo "二进制里还有本机路径（$HOME），不打包" >&2
  exit 1
fi

out=target/bundle/MacMonitor.app
rm -rf "$out"
mkdir -p "$out/Contents/MacOS"
cp bundle/Info.plist "$out/Contents/Info.plist"
cp "$bin" "$out/Contents/MacOS/mac-monitor"
plutil -lint "$out/Contents/Info.plist" >/dev/null
codesign --force --sign - --identifier local.macmonitor --timestamp=none "$out"
codesign --verify --strict "$out"
echo "已生成 $out"

if [ "${1:-}" = "--no-install" ]; then
  exit 0
fi

dest="$HOME/Applications/MacMonitor.app"
if pgrep -f "$dest/Contents/MacOS/mac-monitor" >/dev/null; then
  pkill -f "$dest/Contents/MacOS/mac-monitor" || true
  sleep 1
fi
mkdir -p "$HOME/Applications"
rm -rf "$dest"
cp -R "$out" "$dest"
codesign --verify --strict "$dest"
echo "已安装到 $dest"
