<p align="right"><a href="sensors.md">English</a> · 简体中文</p>

# 传感器

在 MacBook Air M4（Mac16,13，4 性能核 + 6 能效核，10 核 GPU）、macOS 27.2.1 上探测。原始数据（序列号已打码）：`docs/probe/idle.json`、`load.json`（全核满载第 55 秒）、`gpu_load.json`（Metal 计算负载第 40 秒）、`compare.json`。完整结论见 [.claude/context/sensors.md](../.claude/context/sensors.md)。

| 读数 | 来源 | 键 / 属性 | 备用 |
| --- | --- | --- | --- |
| CPU 温度 | **SMC** | `Tp01 Tp05 Tp09 Tp0D`（性能核）+ `Te05 Te0S Te09 Te0H`（能效核）；显示最大值，明细里有平均 | IOHID `PMU tdie*` 最大值，标为“SoC”（比核心温度低约 20 °C） |
| GPU 温度 | SMC，仅面板打开时 | `Tg0H Tg0L Tg0e Tg0k`（每对取较高）；GPU 断电时是占位值 → 显示“—” | — |
| SSD / 电池温度 | SMC，仅面板打开时 | `TH0x` / `TB0T` | IOHID NAND / gas gauge |
| 整机功耗 | SMC | `PSTR`（浮点，瓦） | — |
| GPU 使用率 | IOAccelerator | `PerformanceStatistics["Device Utilization %"]` | — |
| 电池 | IOPS + AppleSmartBattery | 电量/状态、`CycleCount`、`AppleRawMaxCapacity / DesignCapacity`、`Voltage`、`InstantAmperage` | — |
| 核类型 | IORegistry | `cpus/cpuN` 的 `cluster-type` | `hw.perflevel{0,1}.logicalcpu` |
| 热状态 | `NSProcessInfo.thermalState`（通知驱动） | — | — |

为什么选 SMC 而不是 IOHID：本机 IOHID 没有按核的 CPU/GPU 传感器；SMC 读一个键约 170–230 µs，IOHID 每个传感器约 1 ms（决定 D-003）。选中的键满载升高 16–24 °C；不随负载变化的键（保持的峰值、占位值）都剔除了。

## 系统升级后怎样复查

1. 空闲时：`mac-monitor --probe > idle.json`
2. 全核满载约 60 秒（例如开 `sysctl -n hw.ncpu` 个 `yes > /dev/null`），第 55 秒左右 `mac-monitor --probe > load.json`，然后结束负载。
3. `mac-monitor --probe-compare idle.json load.json`：选定的键应仍是 `responsive`（升高 ≥ 5 °C）。
4. `cargo test --release -- --ignored` 跑硬件测试，断言读数在合理范围。
5. 键失效时按对比结果更新 `src/sampler/temperature.rs` 的键表，并记到 `.claude/context/decisions.md`。

其他 Apple Silicon 芯片：从第 1 步开始，并对照 [exelban/stats](https://github.com/exelban/stats) 的键表。
