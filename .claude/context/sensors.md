# 第 0 期探测结论：传感器选用

测于 2026-11-30，MacBook Air M4（Mac16,13，4P+6E，10 核 GPU），macOS 27.2.1（26B131），电池供电。
原始数据：`docs/probe/idle.json`、`docs/probe/load.json`（10 个 `yes` 全核满载第 55 秒）、
`docs/probe/compare.json`（`--probe-compare` 输出）、`docs/probe/gpu_load.json`（Metal 计算负载第 40 秒）。

## 结论一览

| 指标 | 主来源 | 运行时读取的键 / 属性 | 备用 |
| --- | --- | --- | --- |
| CPU 温度 | **SMC** | `Tp01 Tp05 Tp09 Tp0D`（性能核）+ `Te05 Te0S Te09 Te0H`（能效核），共 8 个；取有效值最大者，面板另给平均值 | IOHID `PMU tdie*` 最大值（只能标为“SoC 温度”，不是核心温度） |
| GPU 温度 | SMC，**仅面板打开时** | 运行时只读 `Tg0H Tg0L Tg0e Tg0k`（每对较高的那个，D-018）；GPU 空闲时全部是占位值，显示“—” | 无 |
| SSD 温度 | SMC，仅面板 | `TH0x` | IOHID `NAND CH0 temp`（整数精度） |
| 电池温度 | SMC，仅面板 | `TB0T` | IOHID `gas gauge battery`（读数与 TB0T 相同） |
| 整机功耗 | SMC | `PSTR`（flt，瓦） | 注册表 `PowerTelemetryData.SystemLoad`（mW，更新慢，只作参考） |
| GPU 使用率 | IOAccelerator | `AGXAcceleratorG16G` 的 `PerformanceStatistics["Device Utilization %"]` | — |
| 电池 | IOPS + AppleSmartBattery | 电量/充电状态：`IOPSCopyPowerSourcesInfo`；循环 `CycleCount`；健康度 `BatteryData.AppleRawMaxCapacity / BatteryData.DesignCapacity`；电压 `Voltage`；电流 `InstantAmperage` | — |
| 核类型 | IORegistry | `IODeviceTree:/cpus/cpuN` 的 `cluster-type`（"E"/"P"）+ `logical-cpu-id` | `hw.perflevel{0,1}.logicalcpu` |
| 热状态 | NSProcessInfo | `thermalState`（整次测试都是 nominal） | — |

**IOHID 和 SMC 都能读到温度，但主来源选 SMC**，理由见下文和 decisions.md D-003。

## CPU 温度：依据

选定的 8 个键在空闲、满载第 10 秒和第 55 秒的读数（°C）：

| | Tp01 | Tp05 | Tp09 | Tp0D | Te05 | Te09 | Te0H | Te0S | 取最大 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 空闲 | 47.8 | 51.3 | 46.5 | 47.5 | 44.6 | 45.1 | 44.8 | 43.9 | 51.3 |
| 满载 10 s | 64.3 | 64.2 | 64.8 | 64.7 | 58.1 | 58.2 | 55.6 | 54.3 | 64.8 |
| 满载 55 s | 71.2 | 71.2 | 71.5 | 71.7 | 65.4 | 65.0 | 62.5 | 61.1 | 71.7 |

- **满载 10 秒内最大值升高 13.5 °C，55 秒时升高 20.4 °C**，远超验收要求的 5 °C。
- 每个选定键单独看也都升高 16–24 °C（compare.json 里判定为 `responsive`）。
- 这组键和 exelban/stats 给 M4 系列的 CPU 键表一致（stats 的 M4 表还有 `Tp0V Tp0Y Tp0b Tp0e`，用于 8 个性能核的 M4 Pro/Max；在本机也有效，但没必要读）。
- SMC 的 Tp/Te 键是三个一组：`Tp00 / Tp01 / Tp02`。前两个永远相差 7.1 °C（固定偏移，像是校准前后的值），第三个变化慢、空闲时偏高（62–68 °C），像是一段时间内的峰值。选每组的第二个，与 stats 一致。

### 剔除的 CPU 类键

| 键 | 原因 |
| --- | --- |
| `Tp0f Tp0Z Tp3P Tp3X`、`TCMz` | 空闲 78 °C、满载 76 °C，**不随负载变化**；像是保持的峰值/限值 |
| 每组第三个（`Tp02 Tp06 Tp0A Tp0E Tp0W Tp0c Tp1C Tp1G Tp1S Tp3T`，`Te06 Te0A Te0I Te0T Te0V Te0X`） | 空闲读数偏高且变化慢，像窗口峰值，不代表当前温度 |
| 每组第一个（`Tp00 Tp04 …`、`Te04 Te08 …`） | 和第二个只差固定 7.1 °C，信息重复 |
| `Ta00–Ta0S` | 固定 0 或 5 °C，占位值 |
| `Tz11–Tz1j`、`TVMD TVXs TVmd` | 固定 0 °C |

## GPU 温度：依据

- CPU 满载那次 GPU 空闲，全部 `Tg*` 都是 **-4.5 或 0.1**（占位值，10–120 °C 过滤会丢掉）。
- 用临时 Metal 计算负载（scratchpad 里的一次性 Swift 程序，**不在仓库里**）把 GPU 拉到 99–100% 后，全部 `Tg*` 变成有效值：
  10 秒时 61–73 °C，40 秒时 71–84 °C（`Tg0H` 83.0，`Tg0L` 83.4）。
- 结论：GPU 空闲（断电）时没有温度，显示“—”是正确行为，不算读取失败，**不应触发 5 次失败退避**。
- 选 stats 的 M4 GPU 键表 `Tg0G Tg0H Tg0K Tg0L Tg0d Tg0e Tg0j Tg0k`，取最大值。

## SSD、电池温度

- `TH0x`（= `TH0T`）：空闲 34.3 → 满载 38.8 °C（+4.6，SSD 离 CPU 较远，变化小是正常的）。IOHID `NAND CH0 temp` 33 → 37，整数精度。
- `TB0T`：29.3 → 30.3 °C。电池温度变化慢，不随 CPU 负载变化是正常的，不按“随负载变化”标准剔除。
  IOHID 有 6 个 `gas gauge battery` 服务，读数与 `TB0T/TB1T/TB2T` 相同。
- **AppleSmartBattery 注册表里确实已经没有 `Temperature` 键**（也没有 `VirtualTemperature`），与方案文档的说法一致。

## IOHID 路径实测（为什么不选它当主来源）

- 47 个温度服务，43 个有效。**没有** `pACC MTR` / `eACC MTR` / `GPU MTR` / `SOC MTR` 这类按核命名的传感器。
  只有 `PMU tdie1–14`、`PMU2 tdie1–10`（芯片 die 温度）、`PMU*/tdev*`（板上温度）、`PMU tcal`（固定 51.82，校准值）、
  `gas gauge battery` ×6、`NAND CH0 temp`、`als-temp`（读不到事件）。
- `PMU tdie*` 随负载上升 5–16 °C，可以作为 CPU 温度的**备用**来源，但它比 SMC 核心温度低约 20 °C（满载最大 51 °C 对 72 °C），只能标为“SoC 温度”。
- `PMU tdev1`、`PMU2 tdev1`、`PMU2 tdev3` 固定约 -22 °C，无效。
- 成本：单次读取平均 958 µs（300–2100 µs），全量扫描空闲 64 ms，满载时 116–188 ms。SMC 按名读一个键约 170 µs（含一次 key_info 调用，缓存后约减半）。

## 整机功耗

- `PSTR`：空闲 0.86 W，CPU 满载 11.7–13.1 W，GPU 满载 17.9–18.7 W。随负载变化合理。
- 交叉核对：满载第 55 秒注册表 `PowerTelemetryData.SystemLoad` = 11 990 mW，`PSTR` = 12.43 W。注册表的值约 40 秒才更新一次，不适合实时显示。
- `PDTR` 一直约 0.0005，不是整机功耗，不用。`PPBR`（空闲 5.7 → 满载 12.6）可能是电池侧功率，暂不使用。

## GPU 使用率

`IOAccelerator` 只有一个服务 `AGXAcceleratorG16G`，`PerformanceStatistics` 的键：
`Device Utilization %`、`Renderer Utilization %`、`Tiler Utilization %`、`In use system memory`、`Alloc system memory` 等。
空闲 0%，Metal 负载下 99–100%。

## 其他

- SMC：服务 `AppleSMCKeysEndpoint`，`IOServiceOpen` 不需要权限；共 2287 个键，flt 1020 个，T 开头 flt 186 个（162 个读数在 10–120 °C）。
  全量枚举 52–348 ms（首次冷启动最慢），只在 `--probe` 里做。
- SMC 整数类型是**小端**（`B0AV` 按小端 = 12 064 mV，与注册表电压一致），只有 `#KEY` 是大端。
  idle.json/load.json 里 `named_keys` 的 B0* 的 `value` 是改正前按大端解出来的，以 `raw_hex` 为准。
- 热状态整次测试都是 `nominal`；60 秒全核满载没有触发降频通知。
- 低电量模式：关闭。

## 系统升级后怎样复查

1. 空闲时：`./target/release/mac-monitor --probe > idle.json`
2. 全核满载约 60 秒（例如 `hw.ncpu` 个 `yes > /dev/null`），第 55 秒左右再探测一次 `load.json`，然后结束负载。
3. `./target/release/mac-monitor --probe-compare idle.json load.json`，看选定的键是否还是 `responsive`。
