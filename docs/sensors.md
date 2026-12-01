<p align="right">English · <a href="sensors.zh-CN.md">简体中文</a></p>

# Sensors

Probed on a MacBook Air M4 (Mac16,13, 4 P-cores + 6 E-cores, 10-core GPU), macOS 27.2.1. Raw data (serial numbers redacted): `docs/probe/idle.json`, `load.json` (all cores loaded, 55 s), `gpu_load.json` (Metal compute load, 40 s), `compare.json`. Full notes in Chinese: [.claude/context/sensors.md](../.claude/context/sensors.md).

| Reading | Source | Keys / properties | Fallback |
| --- | --- | --- | --- |
| CPU temperature | **SMC** | `Tp01 Tp05 Tp09 Tp0D` (P-cores) + `Te05 Te0S Te09 Te0H` (E-cores); max shown, average in details | IOHID `PMU tdie*` max, labelled “SoC” (~20 °C lower than core temps) |
| GPU temperature | SMC, panel open only | `Tg0H Tg0L Tg0e Tg0k` (hotter of each pair); placeholders while the GPU is power-gated → “—” | — |
| SSD / battery temperature | SMC, panel open only | `TH0x` / `TB0T` | IOHID NAND / gas gauge |
| Whole-system power | SMC | `PSTR` (float, watts) | — |
| GPU usage | IOAccelerator | `PerformanceStatistics["Device Utilization %"]` | — |
| Battery | IOPS + AppleSmartBattery | charge/state, `CycleCount`, `AppleRawMaxCapacity / DesignCapacity`, `Voltage`, `InstantAmperage` | — |
| Core types | IORegistry | `cpus/cpuN` `cluster-type` | `hw.perflevel{0,1}.logicalcpu` |
| Thermal state | `NSProcessInfo.thermalState` (notification-driven) | — | — |

Why SMC over IOHID: IOHID on this machine has no per-core CPU/GPU sensors, and an SMC read costs ~170–230 µs vs ~1 ms per IOHID sensor (decision D-003). Selected keys rose 16–24 °C under load; keys that didn't respond (held peaks, placeholders) were dropped.

## Re-checking after a macOS upgrade

1. At idle: `mac-monitor --probe > idle.json`
2. Load all cores for ~60 s (e.g. run `sysctl -n hw.ncpu` copies of `yes > /dev/null`); around second 55: `mac-monitor --probe > load.json`; stop the load.
3. `mac-monitor --probe-compare idle.json load.json` — the selected keys should still be `responsive` (≥ 5 °C rise).
4. `cargo test --release -- --ignored` runs hardware tests that assert readings are in plausible ranges.
5. If keys broke, update the key table in `src/sampler/temperature.rs` from the comparison and record it in `.claude/context/decisions.md`.

On other Apple Silicon chips, start from step 1 and compare against [exelban/stats](https://github.com/exelban/stats)' key tables.
