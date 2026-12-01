# 进度

## 当前状态（2026-12-01）
- 开工前：完成。环境：CommandLineTools（没有完整 Xcode）、cargo/rustc 1.99.1、aarch64-apple-darwin、macOS 27.2.1（26B131）。
- 第 0 期：完成，用户已确认（温度主来源 SMC，IOHID 备用）。
- 第 1 期：完成，已验收。
- **第 2 期：完成，等确认后才进入第 3 期。** 界面效果需要按检查清单目测；测量时屏幕处于锁屏（D-027）。

## 第 2 期验收实测（2026-12-01，接电源，非低电量模式，屏幕锁定，用测量开关）
| 项 | 预算 | 实测 |
| --- | --- | --- |
| 温度范围、随负载变化 | 10–120 °C，随负载变 | CPU 最高：冷却后 42.2 °C，10 个 yes 满载 40 秒 65.7 °C（+23.5）；GPU 39–54、SSD 29–35、电池 27–28 °C；--ignored 硬件测试断言全部在范围内 |
| 桌面窗口层级 | 壁纸之上、图标之下 | CGWindowList：layer −2147483604 = 桌面图标层（−2147483603）− 1 |
| 桌面窗口被遮挡时不重绘 | 不重绘 | 锁屏遮罩盖住时 occlusion 不可见：60+ 秒只有启动时 1 次绘制，桌面专用采集未启动（MACMON_TRACE 日志）；解锁后全屏应用遮挡待目测 |
| 面板关闭 + 桌面可见 60 秒 CPU | ≤ 0.5% | 0.358%、0.430%（两次）；初版 2 秒周期 0.557% 超标 → 改 3 秒（D-025） |
| 面板打开 60 秒 CPU | ≤ 2% | 0.703%、0.723%、0.815%；初版 1 秒周期 1.74–2.01% → 改 2 秒（D-025） |
| phys_footprint | ≤ 30 MB | 面板关闭 17.4 MB（峰值 20.4）；面板打开常驻 22–23 MB，**峰值 29.3–30.5 MB（最坏情况贴线/略超）**，见 D-026 |
| leaks | 0 | 两种模式各 0（get-task-allow 重签副本） |
| 空闲唤醒 | ≤ 3 次/秒 | 面板关闭 1.42–1.60；打开 1.62–2.23 |
| MenuBarAgent CPU 增量 | ≤ 0.3% | 不运行 0.107%，运行 0.127%（+0.02）；锁屏下测的，解锁后需复测 |
| --selftest 采集耗时 | ≤ 2 ms/s | 60 秒 1.192 ms/s，120 秒 1.423 ms/s（面板和桌面都视为可见）；初版 2.26 → 少读 SMC 键、网速按序号读（D-018、D-019） |
| 电源断言 | 0 | 0 |
| 启动时已锁屏 | 暂停 | 20 秒 CPU 时间 0 |

## 代码现状
- `src/ffi/`：cf（类型化字典读取）、iokit（property_dict）、hid（HidTemps 运行期备用）、smc（KeyInfo 缓存、read_value）、
  sysctl（iflist2_for 按序号）、power（internal_battery）、session（启动时锁屏状态）、mach、volume、dispatch。
- `src/sampler/`：cpu、memory、network（按序号跟踪活跃 en 接口）、disk（容量）、diskio、gpu、battery、temperature（SMC/IOHID、Hold、PSTR、ThermalLevel）、thermal（第 0 期纯逻辑）。
- `src/scheduler.rs` 9 个采集项，Mode{panel_open, desktop, low_power}；`src/engine.rs` 按模式启停、清旧值，发 menu/panel/desktop 三种更新。
- `src/view.rs`：PanelModel、DesktopModel、局部重绘的 dirty 计算；`src/geometry.rs` 桌面窗口位置。
- `src/ui/`：app（菜单“编辑桌面窗口位置”、遮挡/屏幕变化/热状态通知、NSUserDefaults 存位置）、panel（单视图，按分区局部重绘）、desktop。
- 测量开关：`--ui-open-panel`、`--ui-desktop-visible`、`--ui-all`，`MACMON_PANEL_DELAY`、`MACMON_TRACE`。
- 测试：`cargo test` 69 个通过；`cargo test --release -- --ignored` 10 个硬件测试通过；clippy 无警告。

## 下一步（第 3 期）
设置菜单和持久化（菜单栏指标、桌面窗口开关、刷新间隔 1/2/5 秒——注意 D-025 的预算余量）、阈值变色、进程前 5、bundle.sh、登录启动、30 分钟稳定性、README。

## 已知问题和注意事项
- **面板打开时内存峰值 29.3–30.5 MB**（最坏情况：面板打开且桌面窗口强制可见），常驻 22–23 MB。第 3 期加进程列表会更高，需要先处理：
  可选方案：面板打开时桌面窗口暂停更新；缩短面板高度；进程列表放折叠区。
- 面板关闭 CPU 0.36–0.43%，余量 0.07–0.14 个百分点；第 3 期“刷新间隔 1 秒”选项会超预算，应在菜单里标明或不提供。
- CPU 采样面板关闭 3 秒、打开 2 秒（D-025），偏离提示词“1–2 秒”中的下限。
- 本期所有界面测量在锁屏状态下进行（D-027）；解锁后应复测面板关闭 CPU 和 MenuBarAgent 增量。
- 网速：新接上的有线网卡最多 30 次采样后才计入（D-019）。
- 卷容量第一次读约 17–39 ms（冷启动），之后每次约 5–15 ms（每 60 秒一次）。
- 没有完整 Xcode；`leaks`、`footprint`、`sample`、`vmmap` 在 /usr/bin，第 2 期都没弹授权框。
