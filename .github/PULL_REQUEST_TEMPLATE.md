## What and why / 改了什么、为什么

<!-- Link the issue if there is one. 有 issue 请关联。 -->

## Checklist / 检查

- [ ] `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test` pass
- [ ] No new dependencies (or discussed in an issue first) / 没加依赖（或已先在 issue 讨论）
- [ ] `unsafe` only in `src/ffi/` or `src/ui/`; no `unwrap`/`expect` on system-call results at runtime
- [ ] Still read-only, offline, no privacy permissions / 仍然只读、不联网、不申请权限
- [ ] UI changes: screenshots (light/dark, zh/en) and `--render-preview` checked / 界面改动附截图
- [ ] Resource impact measured if the sampling or drawing path changed (`scripts/measure.sh`) / 改了采集或绘制路径时附资源实测
- [ ] Both README.md and README.zh-CN.md (and docs) updated if behaviour changed / 行为变化时中英文文档都已更新
