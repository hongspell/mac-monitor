# 进度

## 当前状态（2026-11-30）
- 开工前：完成。环境：CommandLineTools（没有完整 Xcode）、cargo/rustc 1.99.1、aarch64-apple-darwin、macOS 27.2.1（26B131）。
- 第 0 期：完成，用户已确认（温度主来源 SMC，IOHID 备用）。
- **第 1 期：完成，等用户确认后才进入第 2 期。** 界面效果需要用户按检查清单目测。

## 第 1 期验收实测（2026-11-30，电池供电，非低电量模式）
| 项 | 预算 | 实测 |
| --- | --- | --- |
| CPU 10 秒平均与对照差 | ≤ 3 个百分点 | 空闲 19.61 vs top 20.16（−0.55）；4 个 yes 负载 62.31 vs 62.44（−0.13） |
| 内存已用差 | ≤ 5% | 19.734 GB vs vm_stat 同口径 19.732 GB（0.01%）；活动监视器待用户目测 |
| 网速 | 与 nettop 同量级 | 下载 2 MB/s 时：本工具 2236 KB/s，netstat 2232 KB/s，nettop 2291 KB/s |
| 面板关闭 60 秒平均 CPU | ≤ 0.5% | 0.397%（另一次 0.422%） |
| 面板打开 60 秒平均 CPU | ≤ 2% | 1.340% |
| phys_footprint | ≤ 30 MB | 面板关闭 15 MB（峰值 16）；面板打开 21 MB（峰值 30） |
| leaks | 0 | 面板关闭、打开各 0（get-task-allow 重签副本） |
| 空闲唤醒 | ≤ 3 次/秒 | 0.00–0.12 次/秒（top IDLEW 首尾差） |
| MenuBarAgent CPU 增量 | ≤ 0.3% | 运行时 0.133%，退出后 0.102%，差 0.03；（首轮：0.210 vs 0.098，差 0.11） |
| --selftest 采集耗时 | ≤ 2 ms/s | 0.795 ms/s（60 秒，面板视为打开，全部采集器） |
| 电源断言 | 0 | 0（pmset -g assertions 里没有本进程） |
| 锁屏暂停 | — | 发 screenIsLocked 后 30 秒 CPU 时间 0 ms；解锁后恢复 |
| 30 分钟内存增长 | ≤ 1 MB | 第 3 期做 |

## 代码现状
- `src/ffi/`：cf、iokit、hid、smc、sysctl（含 NET_RT_IFLIST2）、power、mach（CPU tick、VM 统计、负载）、volume（NSFileManager/NSURL）、dispatch（utility 队列 + 单个定时器）。
- `src/sampler/`：cpu（核类型来自 IORegistry）、memory、network、disk（容量）、thermal（第 0 期的纯逻辑）。
- `src/scheduler.rs` 纯调度逻辑；`src/engine.rs` 持有采集器和快照，catch_unwind；`src/runtime.rs` 队列 + 定时器；
  `src/store.rs` 快照 + 60 点环形缓冲；`src/view.rs` 快照 → 显示模型；`src/format.rs`；`src/log.rs`（~/Library/Logs/mac-monitor，限速，1 MB 轮转）。
- `src/ui/`：app（Accessory、菜单栏项、无边框 NSPanel 面板、菜单、睡眠/锁屏通知）、panel（自绘视图）。
- `scripts/measure.sh`：top 取平均 CPU 和空闲唤醒。
- 测试：`cargo test` 47 个通过；`cargo test --release -- --ignored` 5 个硬件测试通过。

## 下一步（第 2 期）
温度（SMC 主、IOHID 备用，键见 sensors.md）、热状态通知、GPU、电池、整机功耗 PSTR、磁盘读写；并入面板；桌面窗口和“编辑位置”。
菜单栏文字加温度后重算固定宽度（D-012）。GPU 占位值不计失败（D-006）。SMC 运行时缓存 KeyInfo。

## 已知问题和注意事项
- 详情面板用 NSPanel 而不是 NSPopover（D-011），外观没有弹出框的小箭头。
- 面板打开时内存峰值 30 MB，正好在预算线上；第 2 期面板内容变多，要再测。
- 面板关闭时 CPU 0.40%，离 0.5% 预算余量不大；第 2 期加温度（菜单栏要用，面板关闭时也采）和桌面窗口后要重新测，必要时把菜单栏间隔放到 3 秒。
- CGWindowList 报告的窗口尺寸约为 AppKit 坐标的 0.9 倍（27 上坐标空间不同），定位以 AppKit 的 frame 为准。
- 卷容量第一次读约 16 ms（每 60 秒一次，只在面板打开时）。
- `smc.rs` 的 `read()` 每次先调 key_info，第 2 期运行时要缓存。
- 没有完整 Xcode；`leaks`、`footprint`、`sample` 在 /usr/bin。
