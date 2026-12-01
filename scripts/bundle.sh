#!/bin/bash
# 生成 MacMonitor.app（ad-hoc 签名，不开沙盒）并安装到 ~/Applications。
# 用法：scripts/bundle.sh [--no-install]
# 如果 MacMonitor 正在运行，安装前会先让它退出（安装完不会自动启动）。
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --release

out=target/bundle/MacMonitor.app
rm -rf "$out"
mkdir -p "$out/Contents/MacOS"
cp bundle/Info.plist "$out/Contents/Info.plist"
cp target/release/mac-monitor "$out/Contents/MacOS/mac-monitor"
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
