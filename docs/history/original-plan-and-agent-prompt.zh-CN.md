# Mac 系统监控工具：确认方案与 Claude Code 提示词

Nov 30, 2026 · @Hongmiao Yang

## 已确认的决定

工具用纯 Rust 实现，界面通过 objc2 直接调用 AppKit 自绘，只在你这台 M4 MacBook Air 上本地运行。

| 事项 | 决定 |
| --- | --- |
| 语言 | 全部 Rust，不混 Swift 或 Objective-C 源文件 |
| 界面路线 | 路线 A：`objc2` 绑定 AppKit，Core Graphics 自绘 |
| 目标机器 | MacBook Air，M4，无风扇 |
| 目标系统 | macOS Golden Gate 27.2.1，只支持 Apple Silicon |
| 显示位置 | 菜单栏、点击弹出的详情面板、桌面层窗口 |
| 分发方式 | 本地自用，不上 App Store，不开沙盒，ad-hoc 签名 |
| 首要约束 | 稳定和省资源优先于功能数量 |
| 工程名 | 暂定 `mac-monitor`，可改 |
| 实施方式 | 由 Claude Code 分期实施，提示词在文末 |

明确不做的事：

- 不支持 Intel Mac。
- 不联网，不做遥测，不把历史数据写入磁盘。
- 不用 WidgetKit 小组件，不用 Electron、Tauri 或任何 Rust GUI 框架。
- 不需要 sudo，不安装特权助手或内核扩展。
- 不做风扇控制和结束进程这类会改变系统状态的操作，工具只读。

## 监控指标

第一版监控十类指标，其中温度和整机功耗依赖苹果未公开的接口，是主要风险所在。

| 类别 | 显示内容 | 数据来源 | 采样间隔 |
| --- | --- | --- | --- |
| CPU | 总使用率、每核使用率（性能核和能效核分组）、负载 | `host_processor_info`；核类型读 IORegistry 的 `cluster-type` | 1–2 秒 |
| 内存 | 已用和总量、内存压力、swap | `host_statistics64`、`vm.swapusage`、`kern.memorystatus_vm_pressure_level` | 2 秒 |
| 存储 | 各卷已用和可用空间、读写速率 | 容量读 `NSURL` 的卷容量键；读写读 `IOBlockStorageDriver` 统计 | 容量 60 秒，读写 2 秒 |
| 网络 | 上下行速率 | `sysctl` 的 `NET_RT_IFLIST2`，64 位计数 | 1–2 秒 |
| 温度 | CPU、GPU、SSD、电池 | IOHID 温度传感器和 SMC，主次由第 0 期探测决定 | 3–5 秒 |
| 热状态 | 系统是否因过热降频 | `NSProcessInfo.thermalState` 的变化通知 | 事件驱动 |
| GPU | 使用率 | `IOAccelerator` 的 `PerformanceStatistics` | 2 秒 |
| 电池 | 电量、充电状态、循环次数、健康度、充放电功率 | `IOPSCopyPowerSourcesInfo`、`AppleSmartBattery` 注册表属性 | 30 秒 |
| 整机功耗 | 系统总功率 | SMC 的 `PSTR` 键 | 5 秒 |
| 进程 | CPU 和内存占用前 5 | `/bin/ps`，只在详情面板打开时运行 | 3–5 秒 |

M4 的 MacBook Air 是 4 个性能核加 6 个能效核（[Apple 规格页](https://support.apple.com/en-au/122209)）。核心数、核类型和传感器列表都在运行时读取，不写死。

三处显示的默认内容，界面文字用简体中文：

- 菜单栏：CPU 使用率和 CPU 温度，单行文字，固定宽度。
- 详情面板：上表全部内容。
- 桌面窗口：CPU、内存、存储、网络、温度、电池各一行，CPU 带一条迷你曲线。

相对之前讨论的三处调整：

- 去掉风扇转速，这台机器没有风扇。
- 去掉 CPU 和 GPU 的分项功耗。macOS 27 起，这组计数器对没有苹果私有授权的进程不再更新，替代办法依赖随芯片和系统版本变化的内部编号（[Stats #3740](https://github.com/exelban/stats/issues/3740)、[macmon #142](https://github.com/vladkens/macmon/pull/142)）。整机功耗走 SMC，同一份报告里读数正常。
- 电池温度改从 IOHID 的电池传感器读。原来读电池温度的注册表属性在 macOS 27 上取不到了（[一位开发者在 Apple 论坛的反馈](https://developer.apple.com/forums/thread/844418)）。

## 架构与工程结构

数据单向流动：后台线程采集并写入一份快照，主线程只读快照，值变了才重绘。

&#91;embedded content: 三层架构 · 后台线程、快照存储、主线程\]

调度器是省资源的关键：它只让到期的采集器运行，并根据界面是否可见停掉用不到的采集。

工程结构如下。Claude Code 可以调整细节，但 `unsafe` 必须集中在 `ffi` 和 `ui` 两个模块。

```text
mac-monitor/
├── Cargo.toml
├── CLAUDE.md
├── .claude/context/        # 计划、决定、探测结论、进度
├── src/
│   ├── main.rs             # 启动、命令行、组装模块
│   ├── sampler/            # cpu memory disk network thermal gpu battery power process
│   ├── store.rs            # 快照 + 环形缓冲
│   ├── scheduler.rs        # 定时、分级采样、按可见性启停
│   ├── ui/                 # status_item popover desktop draw menu
│   ├── ffi/                # mach iokit hid smc，带 RAII 封装
│   ├── config.rs           # 设置（NSUserDefaults）
│   └── probe.rs            # 传感器探测
├── bundle/Info.plist       # LSUIElement，无 Dock 图标
└── scripts/                # bundle.sh measure.sh
```

依赖只有三组：

| 依赖 | 用途 |
| --- | --- |
| `objc2` 及其框架 crate、`dispatch2` | 调用 AppKit、Foundation、Core Graphics、IOKit、GCD |
| `libc` | mach 和 sysctl 调用 |
| `serde`、`serde_json` | 只用于探测和自检的 JSON 输出 |

`objc2` 当前是 0.6.5，2026-10-05 发布（[docs.rs](https://docs.rs/crate/objc2/latest)），框架 crate 是 0.3.x。

三个命令行模式让 Claude Code 不看屏幕也能验证：`--probe` 列出全部传感器，`--dump-once` 输出一轮快照，`--selftest` 无界面运行并统计每个采集器的耗时和失败次数。

## 性能与稳定性

资源预算是验收条件：菜单栏和桌面窗口同时显示时，平均 CPU 不超过 0.5%，内存不超过 30 MB。

| 项目 | 预算 | 测量方法 |
| --- | --- | --- |
| 平均 CPU，面板关闭 | ≤ 0.5% | `top -l 60 -s 1 -pid <pid>` 取平均 |
| 平均 CPU，面板打开 | ≤ 2% | 同上 |
| 内存占用 | ≤ 30 MB，目标 15–25 MB | `footprint <pid>` |
| 30 分钟内存增长 | ≤ 1 MB，且 `leaks` 报告 0 泄漏 | 起止各测一次 |
| 空闲唤醒 | ≤ 3 次/秒 | `top` 的 `idlew` 列 |
| MenuBarAgent 的 CPU 增量 | ≤ 0.3% | 工具运行和退出后各测 60 秒 |
| 采集耗时 | 平均每秒合计 ≤ 2 毫秒 | `--selftest` 输出 |
| 电源断言 | 0 个 | `pmset -g assertions` |

CPU 百分比按活动监视器的口径，单核满载为 100%。这些数字是设计目标，还没有实测。达不到时 Claude Code 必须报告实测值，不能降低标准后宣称通过。

省资源的规则：

- 单个定时器，容差不小于 10%，各指标按自己的间隔采样。
- 没有界面在显示的指标不采集，进程列表、磁盘读写、GPU 都按需启停。
- 屏幕关闭、锁屏、切换用户时暂停全部采集。
- 低电量模式下间隔加倍。
- 值在显示精度上没变就不重绘。
- 菜单栏项固定宽度，文字没变不更新，最快每 2 秒一次。
- 桌面窗口被遮挡时不重绘，背景不用毛玻璃，不用动画。
- 温度每次只读选定的少量传感器。单次 IOHID 读取约 1 毫秒，全量读一遍要几十毫秒（[Stat Space 作者的说明](https://dev.to/zernonia/reading-apple-silicon-temperatures-watts-and-clocks-without-sudo-1658)）。

稳定性的规则：

- 任何读取失败只让对应项显示“—”，连续失败后退避到每 60 秒重试一次。
- 温度只接受 10–120 °C 的读数，范围外的丢弃。
- 后台每一轮采集包在 `catch_unwind` 里，一个采集器出错不影响其他。
- 系统对象全部用 RAII 封装释放。
- 不持有阻止睡眠的电源断言，不申请任何隐私权限。
- 睡眠唤醒、显示器插拔后自行恢复，唤醒后丢弃第一个差值样本。

## 分期计划

分四期。第 0 期的探测结果决定温度模块怎么写，所以必须先做。

| 期 | 交付物 | 验收标准 |
| --- | --- | --- |
| 0 探测 | 命令行探测工具；空闲和满载两份传感器清单；传感器选用说明 | 至少找到一个 CPU 温度来源，满载 60 秒内比空闲高 5 °C 以上；确认 GPU、电池、整机功耗能否读到 |
| 1 核心 | CPU、内存、存储、网络的采集；快照和调度；菜单栏和详情面板 | 与活动监视器对照，CPU 10 秒平均相差不超过 3 个百分点，内存已用相差不超过 5%；资源预算达标 |
| 2 传感器和桌面 | 温度、热状态、GPU、电池、整机功耗、磁盘读写；桌面窗口 | 温度在 10–120 °C 且随负载变化；桌面窗口在所有桌面空间可见、不抢焦点、被遮挡时不重绘；资源预算达标 |
| 3 完善 | 设置菜单和持久化；阈值变色；进程列表；打包成 .app；登录时启动；30 分钟稳定性测试 | 重启应用后设置保留；登录后自动出现；内存增长不超过 1 MB 且无泄漏；睡眠唤醒后显示正常 |

每期结束时 Claude Code 提交代码、更新进度记录、报告每条验收标准的实测结果，然后停下等你确认。如果第 0 期找不到可用的温度来源，它会停下来给出备选方案，由你决定。

## 风险与待验证项

最大的风险是 macOS 27 改动了传感器和菜单栏的底层实现，下面各项都要在你的机器上实测后才能定案。

| 风险 | 已知情况 | 应对 |
| --- | --- | --- |
| CPU、GPU 温度来源 | 传感器名称和 SMC 键因芯片而异。有报告称 macOS 27.0.1 的 M1 上 SMC 读不到 CPU 温度，IOHID 仍可用（[FanBar #97](https://github.com/helson-lin/FanBar/pull/97)）。另一份问题报告的复现步骤是在 MacBook Air M4、macOS 27.2.1 上把 CPU 温度放进菜单栏，间接说明同配置下能读到，读数是否准确没有提（[Stats #3767](https://github.com/exelban/stats/issues/3767)） | 第 0 期实测；两条路径都测，主次由结果决定；都读不到时只显示热状态 |
| 停放核心的占位读数 | M4 Pro 上被停放的核心返回 -4、0、5 或固定 40 这类假值，曾把 Stats 的 CPU 平均温度拉到 15 °C 左右（[Stats #3692](https://github.com/exelban/stats/issues/3692)） | 过滤 10–120 °C；探测时对比空闲和满载，剔除不随负载变化的传感器；CPU 温度取最高值 |
| 电池温度 | 原来的注册表属性在 macOS 27 上取不到（[一位开发者在 Apple 论坛的反馈](https://developer.apple.com/forums/thread/844418)） | 改读 IOHID 电池传感器，读不到就不显示 |
| 菜单栏更新 | macOS 27 把整个菜单栏渲染成一个窗口（[Brow 的说明](https://brow-app.com/blog/macos-27-menu-bar)）。一份 27.0 测试版的报告称，状态栏项的一次例行更新让系统的 MenuBarAgent 进程卡死，正式版是否修复没有说明（[CodexBar #2306](https://github.com/steipete/CodexBar/issues/2306)） | 固定宽度，文字不变不更新，最快 2 秒一次；验收时测 MenuBarAgent 的 CPU |
| 详情面板定位 | 菜单栏改成单窗口后，弹出面板能否正常锚定在状态栏项下方，我没有找到资料 | 先用 NSPopover，不正常就改用无边框面板按点击位置定位 |
| 私有接口失效 | IOHID 温度接口和 SMC 都未公开，系统更新可能改动。Macs Fan Control 升级到 macOS 27 后丢了大部分温度传感器，原因未说明（[问题报告](https://github.com/crystalidea/macs-fan-control/issues/913)） | 接口集中在 `ffi` 模块；失效时显示“—”；保留 `--probe` 供系统升级后复查 |
| objc2 接口变化 | 网上的旧示例可能对不上当前版本 | 以 docs.rs 当前文档为准，不凭记忆写 |
| 登录时启动 | ad-hoc 签名每次重新构建都会变，SMAppService 的注册可能失效 | 先试 SMAppService，失效则改用 LaunchAgent |
| App Nap | 只有菜单栏项可见时，系统可能对应用节流，让采样变慢 | 用 `--selftest` 测定时抖动；必要时退出 App Nap，但不能阻止系统睡眠 |

最后两项和面板定位是我的推断，没有找到公开资料佐证，要靠实机验证。

## 给 Claude Code 的提示词

在一个空目录里启动 Claude Code，把下面整段贴进去。它会先检查环境、建立项目记忆，只做第 0 期，然后停下来报告。

```text
你要在这台 Mac 上从零实现一个本地系统监控工具，工程名暂定 mac-monitor。先完整读完本提示词，再动手。

# 目标
一个常驻的 macOS 工具，在菜单栏、点击弹出的详情面板、桌面层窗口三处显示 CPU、内存、存储、网络、温度、GPU、电池等实时信息。稳定和省资源排在第一位，功能数量排在其后。只供我本人在这台机器上使用。

# 目标环境
- MacBook Air，M4（4 个性能核 + 6 个能效核，无风扇），macOS Golden Gate 27.2.1。
- 只支持 Apple Silicon，不考虑 Intel 和旧系统。
- 核心数、核类型、传感器列表一律运行时读取，不写死。

# 已定的决定
不要更改。认为必须改时，先停下来问我。
1. 全部用 Rust，不写 Swift 或 Objective-C 源文件。
2. 界面用 objc2 系列 crate 直接调用 AppKit，自己绘制。不用 Tauri、Electron、egui、Slint、iced、winit、tao、tray-icon，也不用 WidgetKit。原因是这些框架会带来常驻的内存和渲染开销。
3. 允许的依赖：objc2 及其框架 crate（objc2-foundation、objc2-app-kit、objc2-core-foundation、objc2-core-graphics、objc2-quartz-core、objc2-io-kit，按需加 objc2-service-management 和 dispatch2）、libc，以及只用于探测和自检输出的 serde、serde_json。名称和版本以 crates.io 当前为准，用 cargo add 取最新兼容版。要加其他依赖，先问我。
4. 工具运行时不联网，不做遥测，不把历史数据写入磁盘。工具只读，不改变系统状态。
5. 不用 sudo，不装特权助手，不申请任何隐私权限（辅助功能、屏幕录制、完全磁盘访问）。如果实现中发现需要这些权限，说明方向错了，停下来告诉我。
6. 本地自用：ad-hoc 签名，不上架，不开沙盒。

# 开工前
1. 检查环境：xcode-select -p、cargo --version、rustc -vV（host 应为 aarch64-apple-darwin）、sw_vers。缺什么就停下来告诉我，不要自行安装全局工具。
2. 在当前目录初始化 git 仓库和 cargo 工程。每完成一个任务提交一次，提交信息写清做了什么。不要 push。
3. 建立项目记忆。每期结束都要更新，保证新会话能接着做：
   - CLAUDE.md：保持简短。写构建、测试、运行命令，上面的决定，以及指向 .claude/context/ 的索引。
   - .claude/context/plan.md：分期计划和验收标准。
   - .claude/context/decisions.md：实施中做出的决定和理由。
   - .claude/context/sensors.md：第 0 期的探测结论。
   - .claude/context/progress.md：当前进度、下一步、已知问题。
4. objc2 的接口变化较快。写界面代码前先查 docs.rs 上当前版本的文档和官方示例（define_class!、MainThreadMarker、NSStatusItem 等），不要凭记忆写。

# 架构
三层，数据单向流动。
- 采集层：每类指标一个采集器，全部运行在同一个后台执行上下文里（一个线程或一个串行队列，QoS 设为 utility）。IOHID 客户端、SMC 连接等系统句柄只在这个上下文里创建和使用。
- 数据层：一份快照，保存各指标的最新值和最近 60 个点的环形历史，只放在内存里。
- 展示层：菜单栏项、详情面板、桌面窗口，都在主线程，只读快照。
- 调度：单个定时器，基础间隔 1 秒，容差不小于 10%。每次触发时按各指标自己的间隔决定采哪些。采完后只有显示值发生变化，才通知主线程重绘。

建议的目录结构（细节可以调整，但 unsafe 必须集中在 ffi 和 ui 两个模块）：
  src/main.rs        启动 NSApplication（Accessory 策略）、解析命令行、组装模块
  src/sampler/       cpu memory disk network thermal gpu battery power process
  src/store.rs       快照和环形缓冲
  src/scheduler.rs   定时、分级采样、按可见性启停
  src/ui/            status_item popover desktop draw menu
  src/ffi/           mach iokit hid smc，带 RAII 封装
  src/config.rs      设置读写（NSUserDefaults）
  src/probe.rs       传感器探测
  bundle/Info.plist  LSUIElement = true
  scripts/           bundle.sh（生成并 ad-hoc 签名 .app）、measure.sh（资源测量）

三个命令行模式，供你不看屏幕也能验证：
- --probe：列出全部传感器和可读属性，输出 JSON。
- --dump-once：采集一轮，输出快照 JSON 后退出。
- --selftest N：无界面运行全部采集器 N 秒，输出每个采集器的调用次数、失败次数、平均和最大耗时，以及定时触发间隔的抖动。

# 指标和数据来源
下面的接口细节来自调研，没有在这台机器上验证过。标了“待验证”的，以实测为准。
- CPU：host_processor_info(PROCESSOR_CPU_LOAD_INFO) 两次采样的 tick 差。每次返回的数组都要 vm_deallocate，否则泄漏。核类型优先从 IORegistry 的 IODeviceTree:/cpus 各节点的 cluster-type 属性读（待验证），读不到再用 sysctl hw.nperflevels 和 hw.perflevelN.logicalcpu，不要假设核的排列顺序。负载用 getloadavg。间隔 1–2 秒。
- 内存：host_statistics64(HOST_VM_INFO64)，页大小用 host_page_size。“已用”的口径要和活动监视器的“已使用内存”对上（App 内存 + 联动内存 + 被压缩）。swap 读 sysctl vm.swapusage，压力读 kern.memorystatus_vm_pressure_level。间隔 2 秒。
- 存储：容量用 NSURLVolumeAvailableCapacityForImportantUsageKey 和 NSURLVolumeTotalCapacityKey，和访达的口径一致，间隔 60 秒。读写速率读 IOBlockStorageDriver 的 Statistics 属性里的累计字节数，间隔 2 秒。
- 网络：sysctl 的 NET_RT_IFLIST2，取 64 位收发字节数（getifaddrs 给的计数是 32 位，会回绕）。默认只统计 en 开头的接口，避免 VPN 流量重复计算。间隔 1–2 秒。
- 温度：走未公开接口，风险最大，所以先做第 0 期。两条路径都要探测，主次由探测结果决定；条件相当时优先 IOHID，因为传感器名称由系统给出，不用按芯片维护键表。
  - 路径一 IOHID：IOHIDEventSystemClientCreate、IOHIDEventSystemClientSetMatching（PrimaryUsagePage = 0xff00，PrimaryUsage = 5）、IOHIDEventSystemClientCopyServices、IOHIDServiceClientCopyEvent（事件类型 15）、IOHIDEventGetFloatValue（字段 15 << 16）。传感器名用 IOHIDServiceClientCopyProperty 取 Product 属性。常见名称有 pACC MTR Temp Sensor*、eACC MTR Temp Sensor*（CPU 核）、GPU MTR Temp Sensor*、SOC MTR Temp Sensor*、PMU tdie*、NAND CH0 temp（SSD）、gas gauge battery（电池）。这台机器实际有哪些，以探测为准。
  - 路径二 SMC：用 IOServiceMatching("AppleSMC") 找到服务并打开用户客户端，调用选择子 2，参数结构 80 字节，flt 类型是小端 Float32。键因芯片而异。枚举全部几千个键要零点几秒，只在 --probe 里做；运行时只按名字读选定的键。
  - 单次 IOHID 读取约 1 毫秒。运行时只读选定的传感器，不超过 8 个；全量列表只在详情面板打开时读。
  - 有效范围 10–120 °C。范围外的读数丢弃，沿用上一个有效值，持续无效就显示“—”。被停放的核心可能返回 0、5 或固定 40 这类占位值，所以探测时要对比空闲和满载，剔除不随负载变化的传感器。
  - “CPU 温度”取选定 CPU 传感器里有效读数的最高值，面板里同时给出平均值。
  - 间隔 3–5 秒。
- 热状态：NSProcessInfo.thermalState，订阅变化通知，不轮询。
- GPU：IOAccelerator 服务的 PerformanceStatistics 属性里的 Device Utilization %（待验证）。间隔 2 秒。
- 电池：电量和充电状态用 IOPSCopyPowerSourcesInfo。循环次数、健康度、电压、电流读 AppleSmartBattery 的注册表属性（待验证有哪些键）。macOS 27 上原来的 Temperature 属性取不到了，电池温度改用 IOHID 的电池传感器。间隔 30 秒。
- 整机功耗：SMC 的 PSTR 键（待验证）。读不到就不显示这一项。间隔 5 秒。
- 进程前 5：只在详情面板打开时，每 3–5 秒运行一次 /bin/ps。放到第 3 期。
- 不做：风扇（这台机器没有）；CPU 和 GPU 的分项功耗（macOS 27 上 IOReport 的 Energy Model 计数器对未授权进程不再更新，替代办法依赖随系统版本变化的内部编号）。
- 磁盘读写、GPU、进程列表这类只在面板或桌面窗口里出现的指标，没有界面在显示它们时不要采集。

参考实现：vladkens/macmon（Rust，MIT）和 exelban/stats（Swift，MIT）。可以读它们的源码了解接口用法。如果移植了具体代码，保留许可声明，并记到 decisions.md。

# 界面
- 菜单栏：用 NSStatusItem 的标准 button，attributedTitle 配等宽数字字体。默认显示 CPU 使用率和 CPU 温度，例如“CPU 12%  48°”。
  - 背景：macOS 27 把整个菜单栏渲染成一个窗口，状态栏项的更新要经过系统的 MenuBarAgent 进程；27.0 测试版上有过一次例行更新让它卡死的报告。
  - 因此：宽度固定，按最宽的可能文本算一次；文字没变就不更新；最快每 2 秒更新一次；不依赖悬停事件和跟踪区域，不在 button 里嵌自定义视图。
  - 这台机器的屏幕有刘海，菜单栏空间有限，默认文本要短。
- 详情面板：点击菜单栏项弹出，显示全部指标：每核使用率条（按性能核和能效核分组）、内存构成、各卷空间、网速、各项温度、GPU、电池、热状态。先试 NSPopover；如果在 macOS 27 上定位不正常，改用无边框 NSPanel，按点击位置定位。面板关闭后，只为面板服务的采集全部停止。
- 桌面窗口：无边框、背景透明的 NSWindow，层级在壁纸之上、桌面图标之下（可以从 kCGDesktopIconWindowLevelKey 对应的层级减 1 试起，以实测为准），默认不响应鼠标，出现在所有桌面空间，不出现在调度中心和 Cmd-Tab 里，不抢焦点。内容是 CPU、内存、存储、网络、温度、电池各一行，CPU 带一条迷你曲线。
  - 菜单里有“编辑位置”开关：打开后窗口临时升到普通层级并可拖动，关闭后钉回桌面层并保存位置。
  - 用窗口的 occlusionState 判断是否可见，不可见时不重绘。
  - 背景用半透明纯色圆角矩形，不用毛玻璃，不用任何动画。
- 设置：全部放在一个 NSMenu 里（右键点菜单栏项，或点面板里的按钮），不做单独的设置窗口。包括：菜单栏显示哪些指标、桌面窗口开关、编辑位置、刷新间隔（1、2、5 秒）、登录时启动、退出。用 NSUserDefaults 保存。
- 界面文字用简体中文，CPU、GPU、SSD 这类缩写保留。跟随系统的深浅色外观。
- 绘制：自定义 NSView。值在显示精度上没变，就不标记重绘。不用 CADisplayLink，不用快于每秒一次的定时器。

# 硬规则
1. 屏幕关闭、锁屏、切换用户时暂停全部采集。唤醒后重新建立基线，丢弃第一个差值样本。
2. 低电量模式下所有间隔加倍。
3. 任何读取失败都只让对应项显示“—”。连续失败 5 次后退避到每 60 秒重试一次。运行期代码不对系统调用的结果用 unwrap 或 expect。
4. 后台的每一轮采集包在 catch_unwind 里，一个采集器出错不影响其他，也不能让进程退出。release 配置保留 panic = "unwind"。
5. CoreFoundation 对象、io_object_t、mach 端口和内存一律用 RAII 封装释放。
6. 不创建阻止睡眠的电源断言。如果需要退出 App Nap 来保证定时准时，选仍允许系统空闲睡眠的方式，并用 pmset -g assertions 确认。
7. 显示器插拔、分辨率变化、睡眠唤醒之后，桌面窗口位置和菜单栏显示能自行恢复。
8. 错误日志写到 ~/Library/Logs/mac-monitor/，限速，文件不超过 1 MB。

# 资源预算
这些是验收条件。CPU 百分比按活动监视器的口径，单核满载为 100%。
- 菜单栏和桌面窗口都显示、面板关闭：60 秒平均 CPU ≤ 0.5%。
- 详情面板打开：60 秒平均 CPU ≤ 2%。
- 内存占用（footprint 报告的 phys_footprint）≤ 30 MB，目标 15–25 MB。
- 运行 30 分钟内存增长 ≤ 1 MB，leaks 报告 0 泄漏。
- 空闲唤醒 ≤ 3 次/秒（top 的 idlew 列）。
- 工具运行时和退出后，MenuBarAgent 的 60 秒平均 CPU 相差 ≤ 0.3%。
- --selftest 里，采集耗时平均每秒合计 ≤ 2 毫秒。
这些数字是设计目标，还没有实测过。达不到时如实报告实测值和原因，给出优化方案，不要降低标准后说通过。

# 分期
每期按“先写测试，再实现，再测量”的顺序做。纯逻辑必须有单元测试：差值和速率计算、环形缓冲、调度的到期判断、传感器名称分类和读数过滤、数值格式化、SMC 键编码和浮点解码。依赖硬件的测试标成 ignored，在本机用 cargo test -- --ignored 运行，断言读数落在合理范围内。

第 0 期：探测
- 实现 --probe，输出：机器和系统信息；核拓扑；全部 IOHID 温度传感器的名称和读数；SMC 能否打开、键总数、所有 T 开头的 flt 键以及 PSTR、PDTR 的读数；IOAccelerator 的 PerformanceStatistics 有哪些键；AppleSmartBattery 有哪些属性、是否还有 Temperature；thermalState。
- 空闲时运行一次。再制造约 60 秒的全核满载后运行一次，负载由你启动，也由你负责结束。两份结果存到 docs/probe/。
- 写 .claude/context/sensors.md：用哪些传感器代表 CPU、GPU、SSD、电池温度，依据是什么；哪些被剔除，为什么。
- 验收：至少有一个 CPU 温度来源，满载后比空闲高 5 °C 以上。如果 IOHID 和 SMC 都读不到温度，停下来给我几个备选方案，不要硬做。
- 做完停下，把结论报告给我。

第 1 期：核心采集、菜单栏、详情面板
- CPU、内存、存储容量、网络的采集器；快照、环形缓冲、调度器；--dump-once 和 --selftest。
- 菜单栏项和详情面板，面板此时只有这四类指标。菜单里先只放“退出”。
- 验收：与活动监视器对照，CPU 10 秒平均相差不超过 3 个百分点，内存已用相差不超过 5%，网速与 nettop 在同一量级；适用的资源预算全部达标（这一期还没有桌面窗口）。
- 做完停下报告。

第 2 期：传感器和桌面窗口
- 温度、热状态、GPU、电池、整机功耗、磁盘读写的采集器，并入面板。
- 桌面窗口和“编辑位置”。
- 验收：温度在 10–120 °C 且随负载变化；桌面窗口在所有桌面空间可见、不抢焦点、被全屏应用遮挡时不重绘；资源预算全部达标。
- 做完停下报告。

第 3 期：完善
- 设置菜单和持久化；阈值变色（温度或内存压力超限时菜单栏文字变色，不发通知）；进程前 5。
- scripts/bundle.sh 生成 MacMonitor.app 并 ad-hoc 签名，安装到 ~/Applications。
- 登录时启动：先试 SMAppService.mainApp。如果 ad-hoc 签名下注册失败，或重新构建后失效，改用 ~/Library/LaunchAgents 下的 plist（RunAtLoad，不设 KeepAlive）。
- 做 30 分钟稳定性测试，中间请我合盖睡眠再唤醒一次。
- 验收：重启应用后设置保留；登录后自动出现；内存增长和泄漏达标；睡眠唤醒后各项恢复正常。
- 最后写 README.md：功能、构建和安装、已知限制、系统升级后怎样用 --probe 复查传感器。

# 验证和汇报
- 你看不到屏幕。数值是否正确，用 --dump-once、--selftest 和系统自带工具（top、vm_stat、nettop、ioreg、pmset、footprint、leaks）验证。界面是否正确，列出检查清单请我确认。不要为了截图去申请屏幕录制权限。
- 需要带界面运行来测量时，把程序放到后台并设超时。测完后结束你启动的所有进程，包括负载。
- leaks、footprint 这类工具第一次附加到进程时，系统可能弹出开发者工具授权框。遇到就告诉我，由我来确认。
- 每期结束的报告包括：完成了什么；每条验收标准的实测结果，附命令和输出摘要；没达标或没验证的项，直接说明；下一期的风险。
- 本提示词里的接口细节可能过时或有误。与实机不符时以实机为准，把差异记到 decisions.md 并告诉我。
- 遇到要在几个方案里取舍、且会影响已定决定或资源预算的情况，停下来问我。其余细节自己决定并记录。

现在从“开工前”开始，然后做第 0 期，做完停下。
```

之后每一期，在同一目录开新会话，贴这一句：

```text
读 CLAUDE.md 和 .claude/context/ 下的全部文件，确认当前进度，然后做下一期。规则、资源预算和汇报方式不变，做完这一期停下来报告。
```
