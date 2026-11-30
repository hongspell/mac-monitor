# 进度

## 当前状态（2026-11-30）
- 开工前：完成。环境：CommandLineTools（`/Library/Developer/CommandLineTools`，没有完整 Xcode）、cargo/rustc 1.99.1、host aarch64-apple-darwin、macOS 27.2.1（26B131）。
- **第 0 期：完成，等用户确认后才进入第 1 期。**
  - `--probe`、`--probe-compare` 可用；结果在 `docs/probe/`；结论在 `sensors.md`。
  - 验收：CPU 温度（SMC Tp/Te）满载 10 秒内升高 13.5 °C，55 秒时升高 20.4 °C；GPU 温度、电池、整机功耗（PSTR）、GPU 使用率都能读到。

## 代码现状
- `src/ffi/`：cf、iokit（IoObject/IoConnect RAII）、hid、smc、sysctl、power。
- `src/sampler/thermal.rs`：名称分类、10–120 °C 过滤、空闲/满载对比，有单元测试。
- `src/probe.rs`：探测和对比，序列号打码。
- 测试：`cargo test` 11 个通过；`cargo test --release -- --ignored` 1 个硬件测试通过。

## 下一步（第 1 期）
CPU、内存、存储容量、网络采集器；store（快照 + 60 点环形缓冲）；scheduler；`--dump-once`、`--selftest N`；NSStatusItem 菜单栏项和详情面板；菜单只有“退出”。
写界面代码前先查 docs.rs 上 objc2 0.6.x / objc2-app-kit 0.3.x 的当前文档。

## 已知问题和注意事项
- `src/ffi/smc.rs` 的 `read()` 每次都先调 key_info（2 次内核调用）；运行时应缓存每个键的 KeyInfo。
- IOHID 扫描在满载时变慢（64 → 170 ms），只有探测和面板全量列表才扫描。
- GPU 温度在 GPU 空闲时没有读数（见 decisions D-006）。
- 没有完整 Xcode，只有 CommandLineTools；`leaks`、`footprint`、`swiftc` 都在 /usr/bin，够用。
