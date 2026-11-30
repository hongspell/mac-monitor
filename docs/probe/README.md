# 第 0 期探测原始数据

| 文件 | 内容 |
| --- | --- |
| `idle.json` | 空闲时 `mac-monitor --probe` 的输出 |
| `load.json` | 10 个 `yes > /dev/null` 全核满载第 55 秒的探测 |
| `compare.json` | `mac-monitor --probe-compare idle.json load.json` 的输出 |
| `gpu_load.json` | Metal 计算负载（GPU 99–100%）第 40 秒的探测 |

结论见 `.claude/context/sensors.md`。序列号字段已打码。
B0* 键的 `value` 是改成小端解码之前生成的，以 `raw_hex` 为准（见 decisions.md D-004）。
