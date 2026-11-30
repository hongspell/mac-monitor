# 实施中的决定

格式：编号、日期、决定、理由。与方案文档或提示词的差异都记在这里。

## D-001 2026-11-30 工程名和目录
cargo 包名 `mac-monitor`，放在现有目录 `macmon-lite/` 根上（不再套一层子目录）。方案文档保留在仓库根。

## D-002 2026-11-30 依赖
- `objc2-core-foundation 0.3.2`：CF 类型和 `CFRetained` RAII。
- `objc2-foundation 0.3.2`（关闭默认特性，只开 `std NSProcessInfo NSString`）：读 thermalState 和低电量模式。
- `libc 0.2`，`serde 1` + `serde_json 1`（只用于探测输出）。
- IOKit、IOHID（未公开）、AppleSMC 的 C 函数在 `src/ffi/` 里手写 `extern` 声明，没有引入 `objc2-io-kit`：
  未公开的 IOHID 函数它本来也没有，手写声明更少、编译更快。第 1 期如果要用公开 IOKit 接口较多，再评估是否加它。
- `mach_task_self()`：libc 的封装函数已弃用（建议换 mach2 crate），改为直接声明全局变量 `mach_task_self_`，不加依赖。

## D-003 2026-11-30 温度主来源选 SMC，不选 IOHID（与提示词“条件相当时优先 IOHID”的差异）
条件并不相当：
- 本机 IOHID **没有按核命名的 CPU/GPU 传感器**（只有 PMU die/板温、电池、NAND），提示词列的 `pACC/eACC/GPU/SOC MTR` 名称在 M4 + macOS 27.2.1 上不存在。
- SMC 有按核的 CPU（Tp/Te）和 GPU（Tg）温度，满载升高 16–26 °C。
- SMC 按名读取约 170 µs/键，IOHID 约 1 ms/传感器，SMC 更省。
- 整机功耗 PSTR 本来就要开 SMC 连接，全走 SMC 只需一个系统句柄。
备用：SMC 打不开或读数全无效时，CPU 退回 IOHID `PMU tdie*` 最大值，界面标“SoC”。
具体键见 sensors.md。

## D-004 2026-11-30 SMC 整数按小端解码
提示词只说 flt 是小端。实测 `B0AV`（ui16）小端解码 = 12 064 mV，与注册表电压 11 894–12 095 mV 吻合；大端是 8239，不合理。
所以 ui16/ui32/si16 都按小端，只有 `#KEY` 按大端（按大端得 2287，逐个索引读取 0 失败）。

## D-005 2026-11-30 SMC 结构和选择子
80 字节 `KeyData`、选择子 2、命令 5/8/9、服务名 `AppleSMCKeysEndpoint`，参照 vladkens/macmon（MIT）和 exelban/stats（MIT）的公开实现按布局重写，没有复制代码。
CPU/GPU 键表与 exelban/stats `Modules/Sensors/values.swift` 的 M4 表一致（这是对照，不是复制代码）。

## D-006 2026-11-30 GPU 温度占位值不算失败
GPU 空闲时 Tg* 返回 -4.5 / 0.1。第 2 期实现时，“全部 Tg 无效”应显示“—”，但**不计入**连续失败次数、不触发 60 秒退避，否则 GPU 一开始工作也要等 60 秒才显示。

## D-007 2026-11-30 探测输出打码序列号
探测 JSON 存进仓库，凡键名含 “serial” 的值（任意类型）一律替换为 `<redacted>`。

## D-008 2026-11-30 GPU 负载用一次性 Swift 程序
为验证 GPU 温度，在 scratchpad（仓库外）用 swiftc 编了一个 Metal 计算负载，跑 45 秒后自行退出。它不是项目源码，不违反“全部 Rust”。
