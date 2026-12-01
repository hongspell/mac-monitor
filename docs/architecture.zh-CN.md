<p align="right"><a href="architecture.md">English</a> · 简体中文</p>

# 架构

## 进程和线程

一个进程，两处干活：

- **utility 队列**（GCD，QoS utility）：一个 dispatch 定时器驱动 `Scheduler`（`src/scheduler.rs`），按当前可见的部分（只有菜单栏 / 桌面窗口 / 面板打开）和刷新间隔决定哪些采集器到期；`Engine`（`src/engine.rs`）执行它们、更新 `Snapshot`（最新值 + 60 点带时间戳的历史，`src/store.rs`）、生成显示模型，**只在可见内容变化时**发给主线程。
- **主线程**：AppKit。`src/ui/app.rs` 管菜单栏项、面板窗口、桌面窗口和设置菜单，并应用更新。

显示器睡眠、锁屏、切换用户、系统睡眠时暂停采集（定时器拉长到 1 小时）；恢复时重建基线，第一轮不产生错误的差值。

## 模块

| 路径 | 作用 |
| --- | --- |
| `src/ffi/` | 手写绑定：SMC、IOHID、IOKit、Mach、sysctl、电源、SMAppService。FFI 的 `unsafe` 都在这里。 |
| `src/sampler/` | 采集器：CPU、内存、卷、网络、温度/热状态、GPU、电池、磁盘读写、进程。 |
| `src/scheduler.rs`、`src/engine.rs`、`src/runtime.rs` | 定时、采集、队列和主线程之间的桥。 |
| `src/dash.rs` | 显示模型（`DashModel`、`DeskModel`），快照和语言的纯函数，量化到显示精度，值没变就不重绘。 |
| `src/insight.rs` | 智能摘要规则和中英文句子模板。 |
| `src/i18n.rs` | `enum Key` + 两张静态表；`t()` / `tf()`。 |
| `src/ui/theme/` | 共用的色板、字体、绘图工具和动画部件（星芒、里程表数字、摘要的“声音”）；每套风格一个渲染器（`instrument.rs`、`field.rs`、`correspondence.rs`），实现 `PanelRenderer` / `DeskRenderer`。 |
| `src/ui/panel.rs`、`src/ui/desktop.rs` | 宿主视图：持有模型和当前渲染器；静态内容不走 drawRect，每次变化用 CoreGraphics 在 CPU 上画进自己的 IOSurface（8 位，两张轮换）并设成后备图层的内容，会动的放在 Core Animation 图层树里，换风格或外观时整棵拆掉重建。 |
| `src/ui/material.rs` | 数据区材质方案 A/B/C/D（见 `docs/design/material-bench.md`）。 |
| `src/ui/ca.rs` | 用 `msg_send!` 写的最小 Core Animation 封装（不加 crate）。 |
| `src/ui/preview.rs` | `--render-preview`：屏幕外渲染各风格。 |

## 绘制和动效规则

- 每个模块只让自己的脏矩形失效；数字、刻度、指针、星芒、摘要都是独立的小图层。
- 动效只用 Core Animation（不用 `CADisplayLink`、不用快于 1 秒的应用定时器、不逐帧 `drawRect`），只播一次、只在可见时、“减少动态效果”时关闭。
- 菜单栏纯文字、固定宽度、不做动画（macOS 27 上菜单栏更新要经过 MenuBarAgent）。

## 开发用环境变量

见英文版 [architecture.md](architecture.md#development-environment-variables) 的表格（变量名相同）。完整的决定记录（含实测）在 [.claude/context/decisions.md](../.claude/context/decisions.md)。
