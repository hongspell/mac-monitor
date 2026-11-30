#!/bin/bash
# 资源测量：对一个或多个进程跑 `top -l N+1 -s 1`，输出平均 CPU（活动监视器口径，单核满载 = 100%）
# 和每秒空闲唤醒次数（top 的 IDLEW 是累计值，取首尾差 / 秒数）。
# 用法：scripts/measure.sh <秒数> <pid> [pid...]
set -euo pipefail
secs=${1:?秒数}; shift
[ $# -ge 1 ] || { echo "至少给一个 pid" >&2; exit 2; }
args=()
for p in "$@"; do args+=(-pid "$p"); done
top -l $((secs + 1)) -s 1 "${args[@]}" -stats pid,cpu,idlew,command \
  | awk -v secs="$secs" '
    $1 == "PID" { sample++; next }
    sample >= 1 && $1 ~ /^[0-9]+$/ {
      pid = $1; name[pid] = $4
      if (!(pid in first)) first[pid] = $3
      last[pid] = $3
      # 第一组是进程启动以来的累计值，不计入平均。
      if (sample >= 2) { cpu[pid] += $2; n[pid]++ }
    }
    END {
      for (p in name)
        printf "pid=%s name=%s avg_cpu=%.3f%% samples=%d idle_wakeups_per_s=%.2f\n",
          p, name[p], (n[p] ? cpu[p] / n[p] : 0), n[p], (last[p] - first[p]) / secs
    }'
