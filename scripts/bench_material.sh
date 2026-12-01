#!/bin/bash
# 材质方案测量（docs/design/material-bench.md）。
# 用法：scripts/bench_material.sh [秒数=60] [遍数=2] [风格="0 1 2"]（0 仪器、1 场、2 来信）
# 每个方案 × 面 × 风格：本进程 CPU（top）、WindowServer CPU 增量、GPU 占用增量（IOAccelerator Device Utilization %）、
# footprint 峰值、空闲唤醒。基线是同一时段内不运行本程序时测的 WindowServer 和 GPU。
# 屏幕必须亮着、解锁；锁屏时合成开销测不出来（D-034），结果标“未验证”。
set -uo pipefail
cd "$(dirname "$0")/.."
secs=${1:-60}; runs=${2:-2}; styles=${3:-"0 1 2"}
bin=./target/release/mac-monitor
tmp=$(mktemp -d)
WS=$(pgrep -x WindowServer | head -1)
locked=$(ioreg -n Root -d1 | grep -c '"CGSSessionScreenIsLocked"=Yes' || true)
names=(仪器 场 来信)

gpu_avg() { # 每秒读一次 Device Utilization %，输出平均
  local n=$1 sum=0 v
  for _ in $(seq 1 "$n"); do
    v=$(ioreg -r -d 1 -c IOAccelerator | grep -o '"Device Utilization %"=[0-9]*' | head -1 | grep -o '[0-9]*$')
    sum=$((sum + ${v:-0})); sleep 1
  done
  echo "scale=2; $sum / $n" | bc
}
cpu_of() { # 从 measure.sh 的输出里取某个 pid 的 avg_cpu / idle_wakeups
  grep "pid=$2 " "$1" | sed -E "s/.*$3=([0-9.]+).*/\1/"
}

base() {
  scripts/measure.sh "$secs" "$WS" > "$tmp/base.txt" 2>/dev/null & local m=$!
  local g; g=$(gpu_avg "$secs"); wait $m
  echo "$(cpu_of "$tmp/base.txt" "$WS" avg_cpu) $g"
}

echo "# 材质测量 $(date '+%F %T')  秒数=$secs 遍数=$runs  锁屏=$([ "$locked" -gt 0 ] && echo 是（结果未验证） || echo 否)"
read -r ws0 gpu0 < <(base)
echo "基线：WindowServer ${ws0}%  GPU ${gpu0}%"
echo
echo "| 风格 | 面 | 方案 | 本进程 CPU | WindowServer 增量 | GPU 增量 | footprint 峰值 | 空闲唤醒/秒 |"
echo "| --- | --- | --- | --- | --- | --- | --- | --- |"
for st in $styles; do
  defaults write mac-monitor Style -int "$st"
  for cfg in "panel A" "panel B" "panel C" "panel A full" "desktop A" "desktop D" "desktop A full"; do
    set -- $cfg; surface=$1; scheme=$2; full=${3:-}
    c=0; w=0; g=0; pk=0; wk=0
    for _ in $(seq 1 "$runs"); do
      MACMON_FULL_REDRAW=$([ "$full" = full ] && echo 1 || echo 0) $bin --bench-material "$scheme" "$surface" $((secs + 10)) >/dev/null 2>&1 & P=$!
      sleep 6
      scripts/measure.sh "$secs" "$P" "$WS" > "$tmp/m.txt" 2>/dev/null & m=$!
      gg=$(gpu_avg "$secs"); wait $m
      footprint -p "$P" -j "$tmp/f.json" >/dev/null 2>&1
      pp=$(python3 -c "import json;print(json.load(open('$tmp/f.json'))['processes'][0]['auxiliary']['phys_footprint_peak']/1048576)" 2>/dev/null || echo 0)
      kill "$P" 2>/dev/null; wait "$P" 2>/dev/null
      c=$(echo "$c + $(cpu_of "$tmp/m.txt" "$P" avg_cpu)" | bc)
      w=$(echo "$w + $(cpu_of "$tmp/m.txt" "$WS" avg_cpu) - $ws0" | bc)
      g=$(echo "$g + $gg - $gpu0" | bc)
      pk=$(echo "$pk + $pp" | bc)
      wk=$(echo "$wk + $(cpu_of "$tmp/m.txt" "$P" idle_wakeups_per_s)" | bc)
    done
    label="$scheme$([ "$full" = full ] && echo '（整体重绘，E 关）' || echo '')"
    printf "| %s | %s | %s | %.3f%% | %+.3f%% | %+.2f%% | %.1f MB | %.2f |\n" "${names[$st]}" "$surface" "$label" \
      "$(echo "scale=4; $c / $runs" | bc)" "$(echo "scale=4; $w / $runs" | bc)" "$(echo "scale=4; $g / $runs" | bc)" \
      "$(echo "scale=2; $pk / $runs" | bc)" "$(echo "scale=2; $wk / $runs" | bc)"
  done
done
defaults write mac-monitor Style -int 0
rm -rf "$tmp"
