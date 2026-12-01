# MacMonitor（mac-monitor）

本机自用的 macOS 系统监控工具：菜单栏、点击弹出的详情面板、桌面层窗口三处显示 CPU、内存、存储、网络、温度、GPU、电池等实时信息。
纯 Rust，界面用 objc2 直接调 AppKit 自绘。稳定和省资源优先。

只支持 Apple Silicon，在 MacBook Air M4（4P+6E，无风扇）、macOS 27.2.1 上开发和实测。

## 功能

- **三套界面风格**（设置菜单“风格 / Style”切换，立即生效）：
  - **仪器 Instrument**（默认）：一块精密仪表面板，编号表头（CPU / 01 …）、里程表数字、刻度盘、示波器小窗、LED 核心柱，陶土橙指针。
  - **场 Field**：面板是一块点阵马赛克，每个区域用点编码自己的数据（CPU 地形、按比例点亮、从下往上填），更新时一阵“风”扫过。
  - **来信 Correspondence**：面板是你的 Mac 写给你的一封短信，衬线体的话 + 排版驱动的账目，结尾附言和署名。
  三套共用同一份数据，都有顶部的“智能摘要”（本地规则生成的一两句话，例如 “All calm. Xcode is the busiest app, with the CPU at just 10% …”），
  点模块展开明细，点摘要看“依据”。面板和桌面窗口跟随系统透明度（毛玻璃，“降低透明度”时自动变不透明）、深浅色、“减少动态效果”。
  设计稿：`docs/design/concepts/index.html`（HTML 交互原型）、`docs/design/spec.md`；预览图：`docs/design/preview/`。
- **菜单栏**：纯文字、固定宽度，按风格排版，例如 `✻ 010% | 48°`（可只显示 CPU 或温度）。
  CPU 温度 ≥ 85 °C、内存压力“警告”或系统热状态 Serious 时数字变琥珀色；≥ 95 °C、压力“严重”或热状态 Critical 时变砖红。不发通知。
- **桌面窗口**：壁纸之上、桌面图标之下，所有桌面空间可见，不响应鼠标、不抢焦点。CPU + 内存、温度、下载、电池。只在数值更新时做一次短过渡。
- **语言**：简体中文和英文，默认跟随系统（首选语言以 zh 开头用中文，其余英文），设置菜单可改。
- **设置菜单**（右键菜单栏项，或点面板里的“⋯”）：风格、语言、外观（跟随系统/浅色/深色）、菜单栏显示哪些指标、显示桌面窗口、编辑桌面窗口位置（打开后可拖动，关闭时保存位置）、
  刷新间隔 3/5/10 秒（只作用于面板关闭时；面板打开固定 2 秒）、登录时启动、退出。设置存在 NSUserDefaults（域 `local.macmonitor`）。

不做：风扇（这台机器没有）、CPU/GPU 分项功耗（macOS 27 上对未授权进程不再更新）、任何改变系统状态的操作。
不联网、不遥测、不把历史写盘；不需要 sudo、特权助手或任何隐私权限。

## 构建和安装

需要 Rust（aarch64-apple-darwin）和 Xcode 命令行工具（只用到 codesign、plutil）。

```bash
scripts/bundle.sh            # 构建、生成 MacMonitor.app、ad-hoc 签名、安装到 ~/Applications
open ~/Applications/MacMonitor.app
```

`scripts/bundle.sh --no-install` 只生成 `target/bundle/MacMonitor.app`。

登录时启动：在设置菜单里勾选“登录时启动”。优先用 SMAppService（会出现在“系统设置 > 通用 > 登录项”里）；
如果登记失败，改写 `~/Library/LaunchAgents/local.macmonitor.plist`。也可以命令行操作：

```bash
~/Applications/MacMonitor.app/Contents/MacOS/mac-monitor --login-item status
```

卸载：在菜单里取消“登录时启动”，退出，删除 `~/Applications/MacMonitor.app`，
需要时 `defaults delete local.macmonitor` 和删除 `~/Library/Logs/mac-monitor/`。

## 命令行

| 命令 | 用途 |
| --- | --- |
| `mac-monitor` | 界面模式 |
| `--probe` | 列出全部传感器和可读属性（JSON） |
| `--probe-compare idle.json load.json` | 对比空闲和满载的温度读数 |
| `--dump-once` | 采一轮，输出快照 JSON |
| `--selftest N` | 无界面运行全部采集器 N 秒，输出耗时和失败次数 |
| `--login-item status\|on\|off` | 查询或设置登录时启动 |
| `--render-preview <dir> [--theme …] [--lang …]` | 开发用：屏幕外把各风格的面板和桌面窗口（深/浅色 × 中/英）画成 PNG |
| `--ui-open-panel` / `--ui-desktop-visible` / `--ui-all` | 资源测量用：自动打开面板 / 把桌面窗口当作一直可见 / 两者 |

环境变量：`MACMON_TRACE=1` 在日志里记录桌面窗口重绘、可见性和系统事件；`MACMON_PANEL_DELAY=秒` 设置测量模式下自动打开面板的延迟；
`MACMON_NO_FADE=1` 关掉桌面窗口的更新动画、`MACMON_NO_VIBRANCY=1` 不用毛玻璃、`MACMON_STYLE_CYCLE=N` 每 2 秒换一次风格（测量对比用）；`MACMON_APPEARANCE=light|dark` 强制外观；
`MACMON_SNAPSHOT=<png>`（配合 `MACMON_SNAPSHOT_DELAY_MS`）在面板打开后把它的图层树存成 PNG（开发检查用）。
日志在 `~/Library/Logs/mac-monitor/mac-monitor.log`（限速，超过 1 MB 轮转）。

## 资源占用（实测，见 `.claude/context/progress.md`）

| 场景 | CPU（活动监视器口径） | 内存（phys_footprint） |
| --- | --- | --- |
| 菜单栏 + 桌面窗口，面板关闭 | 0.47–0.56%（三套风格，噪声约 ±0.1） | 17.6–18.6 MB，峰值 20–22 MB |
| 面板打开（最坏情况） | 0.75–1.06% | 常驻 22.6–23.6 MB，峰值 29.9–31.9 MB |

（三套风格改版后，在锁屏、显示器关闭时用测量模式测，见 progress.md；亮屏解锁时未复测。面板打开的峰值超出 30 MB 预算 0–1.9 MB，面板关闭 CPU 贴着 0.5%。）
30 分钟内存无增长、leaks 0；采集耗时约 1.5–1.8 ms/秒；空闲唤醒 < 1.7 次/秒；不持有电源断言。
屏幕关闭、锁屏、切换用户、系统睡眠时暂停全部采集。

## 已知限制

- 温度和整机功耗用的是未公开的 SMC 接口（IOHID 为备用），键名随芯片和系统版本变化，系统升级后可能失效（失效时显示“—”）。
- CPU 温度键、GPU 温度键是按 M4 MacBook Air 实测选的（见 `.claude/context/sensors.md`），换机器要重新探测。
- GPU 空闲断电时没有温度，显示“—”。
- 进程列表的 %CPU 来自 `ps`，是衰减平均，不是瞬时值；新接上的有线网卡最多约 30 次采样后才计入网速。
- 详情面板是普通的无边框面板（不是“不激活”面板，见 decisions.md D-034）：点面板里的按钮时本应用会被激活。
- 面板关闭时 CPU 约 0.40–0.48%，离 0.5% 预算余量很小。
- ad-hoc 签名：每次重新构建签名都会变；实测 SMAppService 登记在重建后仍有效，但未经注销验证真正开机自启。

## 系统升级后怎样复查传感器

1. 空闲时：`mac-monitor --probe > idle.json`
2. 全核满载约 60 秒（例如开 `sysctl -n hw.ncpu` 个 `yes > /dev/null`），第 55 秒左右 `mac-monitor --probe > load.json`，然后结束负载。
3. `mac-monitor --probe-compare idle.json load.json`：看 `sensors.md` 里选定的键是否仍是 `responsive`（满载升高 ≥ 5 °C）。
4. `cargo test --release -- --ignored` 跑硬件测试，断言读数在合理范围内。
5. 键失效时按对比结果更新 `src/sampler/temperature.rs` 里的键表，并记到 `decisions.md`。

## 开发

`cargo test`（纯逻辑单元测试）；`cargo test --release -- --ignored`（依赖硬件）；`scripts/measure.sh 60 <pid> [<MenuBarAgent pid>]` 测 CPU 和空闲唤醒。
项目记忆和决定记录在 `.claude/context/`；`unsafe` 只出现在 `src/ffi/` 和 `src/ui/`。

## 致谢

部分动效的命名和按压反馈参数（按下 45 ms、松开回弹曲线 cubic-bezier(.2,.9,.34,1.16) 的近似）借鉴自
[UI Moments](https://github.com/guanmo-ai/ui-moments)（MIT 许可），用 Core Animation 重新实现，没有使用它的代码。
