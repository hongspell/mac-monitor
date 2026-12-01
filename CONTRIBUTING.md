<p align="right">English · <a href="CONTRIBUTING.zh-CN.md">简体中文</a></p>

# Contributing to mac-monitor

Thanks for your interest! mac-monitor is a small, opinionated project: native, read-only and frugal with resources. Contributions that keep it that way are very welcome.

## Ground rules (from [CLAUDE.md](CLAUDE.md))

1. All Rust — no Swift/Objective-C sources.
2. The UI calls AppKit/Core Animation directly through the `objc2` crates; no GUI frameworks, Tauri, Electron or WidgetKit.
3. Dependencies are limited to the `objc2` family, `dispatch2`, `libc`, and `serde`/`serde_json` (probe and self-test output only). Ask in an issue before adding anything else.
4. No network, no telemetry, no history written to disk; read-only — never change system state.
5. No sudo, no privileged helper, no privacy permissions.
6. `unsafe` only in `src/ffi/` and `src/ui/`. Runtime code never `unwrap`/`expect`s results of system calls.
7. Resource budgets are acceptance criteria (see the README's *Resource usage*). If a change makes a budget worse, measure and say so in the PR.

## Development

```bash
cargo build --release
cargo test                      # pure-logic unit tests (run in CI)
cargo test --release -- --ignored   # hardware-dependent tests (run locally on a Mac)
cargo clippy -- -D warnings
cargo fmt --check
./target/release/mac-monitor --render-preview /tmp/preview   # look at your UI change without launching the app
scripts/measure.sh 60 <pid>     # CPU and idle wake-ups of a running instance
```

Measure UI changes with the screen **on and unlocked** — compositing cost and some graphics memory do not show up while the screen is locked (decision D-034).

## Pull requests

- One topic per PR; describe what changed and why, and include measurements for anything that touches drawing, sampling or scheduling.
- Add or update unit tests for pure logic (formatting, models, insight rules, scheduling).
- UI text lives in `src/i18n.rs`: every new key needs both English and Simplified Chinese (a unit test enforces this).
- Record non-obvious decisions in `.claude/context/decisions.md`.

## Reporting bugs

Please use the issue templates and attach `mac-monitor --dump-once` output (and `--probe` for sensor problems; serial numbers are redacted automatically). Mention your Mac model and macOS version.

## Code of Conduct

This project follows the [Contributor Covenant](CODE_OF_CONDUCT.md).
