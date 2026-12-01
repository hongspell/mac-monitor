# mac-monitor

本机自用的 macOS 系统监控工具（菜单栏 + 详情面板 + 桌面窗口），纯 Rust + objc2/AppKit。
目标机：MacBook Air M4（4P+6E，无风扇），macOS 27.2.1，仅 Apple Silicon。

## 命令
- 构建：`cargo build --release`
- 测试：`cargo test`；依赖硬件的测试：`cargo test --release -- --ignored`
- 探测传感器：`./target/release/mac-monitor --probe > out.json`
- 对比空闲/满载：`./target/release/mac-monitor --probe-compare idle.json load.json`
- 一轮快照：`./target/release/mac-monitor --dump-once`；无界面自检：`--selftest 60`
- 界面模式：`./target/release/mac-monitor`；测预算用 `--ui-open-panel` / `--ui-desktop-visible` / `--ui-all`（`MACMON_PANEL_DELAY` 秒）；`MACMON_TRACE=1` 记录桌面窗口重绘/可见性（D-024）
- 打包安装：`scripts/bundle.sh`（MacMonitor.app → ~/Applications）；登录项：`mac-monitor --login-item status|on|off`（从 .app 里运行）
- 资源测量：`scripts/measure.sh 60 <pid> [<MenuBarAgent pid>]`；leaks 前先用 get-task-allow 重签副本（decisions D-017）

## 已定决定（不得更改，要改先问用户）
1. 全部 Rust，不写 Swift/ObjC 源文件。
2. 界面用 objc2 系列 crate 直接调 AppKit 自绘；不用任何 Rust GUI 框架、Tauri、Electron、WidgetKit。
3. 依赖仅限：objc2 及其框架 crate、dispatch2、libc；serde/serde_json 只用于探测和自检输出。加别的先问。
4. 不联网、不遥测、不把历史写盘；只读，不改系统状态。
5. 不用 sudo、不装特权助手、不申请任何隐私权限。
6. ad-hoc 签名，不上架，不开沙盒。
7. `unsafe` 只能出现在 `src/ffi/` 和 `src/ui/`。运行期代码不对系统调用结果 unwrap/expect。

## 规则
- 每期结束：提交、更新 `.claude/context/progress.md`、按验收标准报告实测值，然后停下等用户确认。
- 只 push 到 origin（hongspell/mac-monitor，公开仓库）；push 前检查有无隐私数据（本机路径、邮箱、序列号、令牌）。提交身份用 GitHub noreply 邮箱。资源预算达不到如实报告，不降标准。
- 接口细节与实机不符时以实机为准，记到 `decisions.md`。

## 项目记忆（新会话先读）
- `.claude/context/plan.md` 分期计划与验收标准、资源预算
- `.claude/context/decisions.md` 实施中的决定和理由
- `.claude/context/sensors.md` 第 0 期探测结论：用哪些传感器、剔除哪些
- `.claude/context/progress.md` 当前进度、下一步、已知问题
- 原始方案：`docs/history/original-plan-and-agent-prompt.zh-CN.md`
