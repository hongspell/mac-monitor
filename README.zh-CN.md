<p align="right"><a href="README.md">English</a> · 简体中文</p>

# mac-monitor

一个轻量的 Apple Silicon Mac 系统监控工具：菜单栏读数、详情面板和桌面窗口，用 Rust 直接调用 AppKit 原生绘制。

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Platform: macOS 27+ · Apple Silicon](https://img.shields.io/badge/platform-macOS%2027%2B%20%C2%B7%20Apple%20Silicon-lightgrey.svg)](#安装)
[![Rust 2024](https://img.shields.io/badge/rust-2024%20edition-orange.svg)](https://www.rust-lang.org/)

<p align="center"><img src="docs/images/styles-panel-zh.png" alt="三套风格（仪器、场、来信）的详情面板，深色和浅色" width="860"></p>
<p align="center"><sub>详情面板，从左到右：<b>仪器</b>（默认）、<b>场</b>、<b>来信</b>；上面深色、下面浅色。用 <code>--render-preview</code> 在假壁纸上渲染。</sub></p>
<p align="center"><img src="docs/images/styles-desktop-zh.png" alt="三套风格的桌面窗口" width="860"></p>

## 功能

- **菜单栏**：纯文字、固定宽度，例如 `010% | 48°`（CPU 使用率和 CPU 最高温度，可只显示其一）。平时数字是普通颜色，真的紧张了才变琥珀/砖红：CPU 使用率、内存占用、磁盘已用到 90/95 %，CPU 温度到 85/95 °C，内存压力，系统热状态严重，电量低于 20/10 %。电量在充电时带闪电，接着电源但没在充时带插头。不发通知。
- **详情面板**（点菜单栏项）：CPU（总量、性能核/能效核平均、每核柱、60 秒曲线）、内存、温度、网络、存储、电池、GPU 和整机功耗、占用最多的进程。每个模块一个主数值 + 一个图形，点开看明细。
- **智能摘要**：面板顶部一两句对话口吻的话（默认不显示，在菜单里打开“面板文字摘要”），由**本地规则**生成（不联网、不用模型），例如“一切平稳。Xcode 用得最多，CPU 只用了 10%，温度 48°，不用担心。”点一下看依据。
- **桌面窗口**：在壁纸之上、桌面图标之下，所有桌面空间可见，不抢焦点；CPU + 内存、温度、下载、电池。
- **三套可切换的风格**（设置 → 风格），共用同一份数据：
  - **仪器**：精密仪表面板——带表头的格子、里程表滚动数字、逐格点亮的刻度盘、示波器小窗、核心 LED 柱、陶土橙指针。
  - **场**：面板是一块点阵马赛克，每个区域用点编码自己的数据（CPU 地形、按比例点亮），每次更新有一阵“风”扫过。
  - **来信**：面板像 Mac 写给你的一封短信——衬线体的摘要、排版驱动的读数账目、附言和署名。
- **视觉语言**：暖色纸面、唯一的陶土橙强调色只用于实时数据、衬线体摘要；跟随系统透明度的半透明材质（数据区是同一种玻璃更密的一层），深浅色都适配。
- **克制的动效**：只有一次性的 Core Animation 过渡（滚动数字、刻度点亮、星芒“思考”、打开时摘要渐显），没有循环动画；系统“减少动态效果”打开时全部关闭。
- **几个常用动作**（面板底部一排按钮，菜单最上面也有）：已开机时长、**保持亮屏**（30 分钟 / 1 小时 / 2 小时 / 直到手动关闭）、**清洁屏幕**（全黑屏幕方便擦拭，按任意键或点击退出）、**系统工具**（活动监视器、磁盘工具、系统信息的入口）。
- **简体中文和英文**：默认跟随系统语言，可在设置里切换。

## 隐私

- **不联网、不遥测**，不检查更新。
- **不对系统做持久改动**：只读取。唯一的例外是“保持亮屏”：一个标准的电源断言（和 `caffeinate -d` 同一种），只在应用运行期间存在——每次启动都是关的；手动关闭、到时间、锁屏或睡眠、退出应用时都会结束。菜单里的“低电量模式”是本应用唯一会做的持久改动，而且只在你点它的时候：它运行一个你自己建的快捷指令（见下面的设置），不会自己去切。
- **不需要 sudo、特权助手或任何隐私权限**（不要屏幕录制、辅助功能、完全磁盘访问……）。
- 历史数据只在内存里；除了设置（`NSUserDefaults`，域 `local.macmonitor`）和 `~/Library/Logs/mac-monitor/` 里一个限速的小日志，不写磁盘。

## 安装

需要：Apple Silicon Mac、**macOS 27 或更新**（在 MacBook Air M4、macOS 27.2.1 上开发和测试）、Rust（stable，2024 edition）、Xcode 命令行工具（`codesign`、`plutil`）。

```bash
git clone https://github.com/hongspell/mac-monitor.git
cd mac-monitor
scripts/bundle.sh                 # 构建、生成 MacMonitor.app、ad-hoc 签名、安装到 ~/Applications
open ~/Applications/MacMonitor.app
```

`scripts/bundle.sh --no-install` 只生成 `target/bundle/MacMonitor.app`。

**下载的发布版**：只有 ad-hoc 签名、**没有公证**。第一次打开时右键 `MacMonitor.app` → **打开** → **打开**（或在“系统设置 → 隐私与安全性”里允许），之后就能正常打开。

卸载：在菜单里关掉“登录时启动”，退出，删除 `~/Applications/MacMonitor.app`；需要时 `defaults delete local.macmonitor` 并删除 `~/Library/Logs/mac-monitor/`。

## 使用和设置

左键点菜单栏项打开面板；右键（或点面板里的 **⋯**）打开设置：

| 设置 | 选项 |
| --- | --- |
| 风格 | 仪器（默认）· 场 · 来信 |
| 语言 | 跟随系统 · 简体中文 · English |
| 外观 | 跟随系统 · 浅色 · 深色 |
| 面板文字摘要 | 在面板顶部显示智能摘要（默认不显示；“来信”风格始终有） |
| 菜单栏显示 | CPU · 内存 · CPU 温度 · GPU · 网速（下载/上传）· 电池 · 整机功耗 · 磁盘已用百分比，任选，按这个固定顺序（默认 CPU + 温度；全不选时只剩 ✻）。**✻ 标记**：在最左边显示本应用的标记（默认不显示；有告警时仍会带颜色出现） |
| 菜单栏样式 | **上下叠放**（默认：每个数值上方一个小号大写标签，发丝竖线分隔）· **图标**（每个模块一个自绘单色图标）· **极简**（`C 10% · T 48°`） |
| 显示桌面窗口 / 编辑桌面窗口位置 | 编辑时可拖动，位置会保存（换排版后自动拉回屏幕内） |
| 桌面窗口排版 | **卡片**（默认：大号主读数 + 一行小格）· **横条** · **竖列** · **网格**（两列）；三套风格都支持全部排版 |
| 桌面窗口显示 | 同样 8 个模块，至少一个（默认 CPU、内存、温度、网速、电池） |
| 面板不透明度 / 桌面窗口不透明度 | 滑块 0–100%（默认 70%）。0 时背景完全透明（像终端的透明度），到 70 系统模糊和底色逐渐出现，70 到 100 底色变实；文字、数字和图形始终不透明；“降低透明度”打开时没有可见效果 |
| 温度告警线 | 75 / 85（默认）/ 95 °C：CPU 温度到多少算偏高（数值、菜单栏 ✻ 和摘要随之变色或换措辞）；危急线比它高 10 °C |
| 刷新间隔（面板关闭时） | 3 秒（默认）· 5 秒 · 10 秒；面板打开时固定 2 秒 |
| 登录时启动 | 用 `SMAppService`（失败时改用 LaunchAgent） |

面板底部那一排按钮和菜单最上面是动作，不是设置。面板里的“保持亮屏”只有开和关（开 = 直到手动关闭），定时的选项在菜单里：

| 项 | 作用 |
| --- | --- |
| 已开机 | 开机到现在的时长（CPU 卡片的明细里也有） |
| 保持亮屏 | 关闭 · 30 分钟 · 1 小时 · 2 小时 · 直到手动关闭：不让显示器因闲置熄灭；不保存，锁屏或睡眠时自动关掉。合盖仍然会睡眠 |
| 清洁屏幕 | 每块屏幕盖成全黑，方便看清灰尘和指纹；按任意键或点击退出 |
| 低电量模式 | 通过运行名为 `MacMonitor Low Power` 的快捷指令来切换系统的低电量模式。在“快捷指令”里建一次：只放一个动作“设定低电量模式”，设为“切换”。没有它时菜单项会说明这些步骤。不需要密码或权限 |
| 系统工具 | 打开活动监视器、磁盘工具、系统信息，或系统设置的“电池”页（充电上限在那里改） |

隐藏设置：数据区玻璃的实现方案 `defaults write local.macmonitor Material A|B|C|D`（默认 A）。

## 命令行

| 命令 | 用途 |
| --- | --- |
| `mac-monitor` | 界面模式 |
| `--probe` | 列出全部传感器和可读属性（JSON） |
| `--probe-compare idle.json load.json` | 对比空闲和满载的温度读数 |
| `--dump-once` | 采一轮，输出快照 JSON |
| `--selftest N` | 无界面运行全部采集器 N 秒，输出耗时 |
| `--login-item status\|on\|off` | 查询或设置登录时启动（从 .app 里运行） |
| `--render-preview <dir> [--theme instrument\|field\|correspondence\|all] [--lang zh\|en\|all]` | 屏幕外把面板和桌面窗口画成 PNG（开发用） |
| `--bench-material <A\|B\|C\|D> <panel\|desktop> <秒数>` | 用模拟数据做材质测量（开发用） |
| `--ui-open-panel` / `--ui-desktop-visible` / `--ui-all` | 测量模式：自动打开面板 / 把桌面窗口当作一直可见 / 两者 |

JSON 输出不翻译。开发用的环境变量（`MACMON_TRACE`、`MACMON_MATERIAL`、`MACMON_STYLE_CYCLE`、`MACMON_SNAPSHOT` 等）见 [docs/architecture.zh-CN.md](docs/architecture.zh-CN.md)。

## 资源占用

在 MacBook Air M4 上用上面的测量模式测（CPU 按活动监视器口径，内存是 `phys_footprint`）。

| 场景 | 预算 | 实测（三套风格） |
| --- | --- | --- |
| 菜单栏 + 桌面窗口，面板关闭 — CPU | ≤ 0.5% | 0.45–0.57%（噪声约 ±0.1）——**贴着或略超预算**（场最高） |
| 面板打开 — CPU | ≤ 2% | 0.80–1.13% |
| 面板关闭 — 内存（常驻 / 峰值） | ≤ 30 MB | 17.3–17.5 / 20–21 MB |
| 面板打开 — 内存（常驻 / 峰值） | ≤ 30 MB | 22.6–23.8 / **29.3–33.5 MB——超预算** |
| 30 分钟内存增长 | ≤ 1 MB | 无（23.5 → 23.5 MB） |
| 泄漏（`leaks`） | 0 | 0 |
| 空闲唤醒 | ≤ 3 次/秒 | 1.3–2.0 |
| 采集耗时（`--selftest`） | ≤ 2 ms/秒 | 约 1.8 ms/秒 |
| 电源断言 | 0 | 0 |

**如实说明**：当前界面的所有数据都是在锁屏、显示器关闭时测的，所以 WindowServer/GPU 的合成开销、以及只有亮屏解锁时才出现的图形内存都**未验证**。面板打开时的峰值超过 30 MB 预算，原因是每次重绘时面板后备缓冲的第二块被重新弄脏；这里如实记录，没有降低标准。显示器睡眠、锁屏、切换用户、系统睡眠时全部采集暂停。

## 传感器

温度和整机功耗来自未公开的 AppleSMC 接口（IOHID 为备用）；CPU 使用率来自 Mach 主机统计；GPU 使用率来自 IOAccelerator；电池来自 IOKit 电源；磁盘读写来自 IOBlockStorageDriver；进程来自 `ps`。SMC 键是在 M4 MacBook Air 上对比空闲和满载探测选出来的，见 [docs/sensors.zh-CN.md](docs/sensors.zh-CN.md)（含系统升级后怎样复查）。

## 已知限制

- SMC 键随芯片和系统版本变化，升级后读数可能显示“—”，需要更新键表（[docs/sensors.zh-CN.md](docs/sensors.zh-CN.md)）。只在 M4 MacBook Air 上验证过。
- 没有风扇读数（测试机没有风扇），没有 CPU/GPU 分项功耗（macOS 27 上对未授权进程不再更新）。
- GPU 空闲断电时温度显示“—”。
- 进程 %CPU 来自 `ps`，是衰减平均。
- 点面板会激活本应用（面板是普通无边框 `NSPanel`；“不激活”样式会让图形内存暴涨约 55 MB，见决定 D-034）。
- ad-hoc 签名每次重建都会变；“登录时启动”只验证到 `SMAppService` 状态为 Enabled。

## 架构

```mermaid
flowchart LR
  subgraph Q[utility 队列]
    S[调度器<br/>一个 GCD 定时器] --> C[采集器<br/>CPU · 内存 · SMC · IOKit · 网络 · 磁盘 · ps]
    C --> SN[快照 + 60 点历史]
    SN --> M[显示模型<br/>DashModel · DeskModel · insight · i18n]
  end
  M -- 变了才发 --> UI
  subgraph UI[主线程]
    MB[菜单栏文字]
    P[面板宿主] --> R1[渲染器：仪器 / 场 / 来信]
    D[桌面窗口宿主] --> R2[桌面渲染器]
    R1 --> L1[后备缓冲 + Core Animation 图层]
  end
```

纯逻辑（格式化、模型、摘要规则、调度）都有单元测试；`unsafe` 只在 `src/ffi/` 和 `src/ui/`。详见 [docs/architecture.zh-CN.md](docs/architecture.zh-CN.md)。

## 常见问题

**为什么不用 SwiftUI / Electron / Tauri / Rust GUI 框架？** 目标是尽可能小的资源占用，并完全掌控绘制和动画的开销，所以界面通过 `objc2` 直接调用 AppKit 和 Core Animation。

**需要什么权限吗？** 不需要。读取的公开/未公开内核和 IOKit 接口都不需要授权；可选的“预模糊壁纸”材质（D）只读取壁纸文件。

**Intel 或其他 Apple Silicon 芯片能用吗？** Intel 不行。其他 Apple Silicon 大概可以，但 SMC 温度键可能不同——运行 `--probe` 并参考 [docs/sensors.zh-CN.md](docs/sensors.zh-CN.md)。

**菜单栏里的“✻”是什么？** 本应用自己的标志（原创的八道星芒），代表摘要的“声音”。

**数字和活动监视器略有不同？** CPU 是采样间隔内的平均；内存“已使用”按活动监视器的口径（App + 联动 + 被压缩）。

## 这个项目是怎样做出来的

mac-monitor 由一个 AI 编程代理按分期计划从头完成（探测传感器 → 核心采集和面板 → 传感器和桌面窗口 → 设置、登录启动和打包 → 界面改版），每一期都有可测量的验收标准和资源预算。

## 参与贡献

欢迎提 issue 和 PR，见 [CONTRIBUTING.zh-CN.md](CONTRIBUTING.zh-CN.md) 和[行为准则](CODE_OF_CONDUCT.md)。报 bug 时请附上 `mac-monitor --dump-once` 的输出（传感器问题再附 `--probe`）。安全问题见 [SECURITY.zh-CN.md](SECURITY.zh-CN.md)。

## 许可

[MIT](LICENSE) © 2026 hongspell。第三方致谢见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

视觉设计是独立设计，与任何公司没有关联，也未获其认可。
