<p align="right"><a href="CONTRIBUTING.md">English</a> · 简体中文</p>

# 参与贡献

感谢关注！mac-monitor 是一个小而有主见的项目：原生、只读、省资源。欢迎保持这些特点的贡献。

## 基本规则（见 [CLAUDE.md](CLAUDE.md)）

1. 全部 Rust，不写 Swift/ObjC 源文件。
2. 界面用 `objc2` 系列 crate 直接调 AppKit/Core Animation；不用任何 GUI 框架、Tauri、Electron、WidgetKit。
3. 依赖仅限 objc2 系列、`dispatch2`、`libc`；`serde`/`serde_json` 只用于探测和自检输出。加别的依赖先开 issue 讨论。
4. 不联网、不遥测、不把历史写盘；只读，不改系统状态。
5. 不用 sudo、不装特权助手、不申请任何隐私权限。
6. `unsafe` 只能在 `src/ffi/` 和 `src/ui/`；运行期代码不对系统调用结果 `unwrap`/`expect`。
7. 资源预算是验收标准（见 README 的“资源占用”）。改动让某项预算变差时，请实测并在 PR 里写明。

## 开发

```bash
cargo build --release
cargo test                          # 纯逻辑单元测试（CI 会跑）
cargo test --release -- --ignored   # 依赖硬件的测试（在 Mac 上本地跑）
cargo clippy -- -D warnings
cargo fmt --check
./target/release/mac-monitor --render-preview /tmp/preview   # 不启动应用也能看界面改动
scripts/measure.sh 60 <pid>         # 测运行中实例的 CPU 和空闲唤醒
```

界面改动请在**屏幕亮着、解锁**时测量——锁屏时测不出合成开销和部分图形内存（决定 D-034）。

## Pull Request

- 一个 PR 一个主题；说明改了什么、为什么；涉及绘制、采集、调度的改动附上实测数据。
- 纯逻辑（格式化、模型、摘要规则、调度）请补充或更新单元测试。
- 界面文字在 `src/i18n.rs`：新增的每个 Key 都要有中英文（有单元测试检查）。
- 不显然的决定记到 `.claude/context/decisions.md`。

## 报告问题

请用 issue 模板，并附上 `mac-monitor --dump-once` 的输出（传感器问题再附 `--probe`，序列号会自动打码），以及 Mac 型号和 macOS 版本。

## 行为准则

本项目遵循 [Contributor Covenant](CODE_OF_CONDUCT.md)。
