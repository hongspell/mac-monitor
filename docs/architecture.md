<p align="right">English · <a href="architecture.zh-CN.md">简体中文</a></p>

# Architecture

## Process and threads

One process, two places where work happens:

- **Utility queue** (GCD, QoS utility): one dispatch timer drives the `Scheduler` (`src/scheduler.rs`), which decides which collectors are due given what is visible (menu bar only / desktop widget / open panel) and the refresh interval. The `Engine` (`src/engine.rs`) runs them, updates the `Snapshot` (latest values + 60-point timestamped history, `src/store.rs`), builds display models and sends them to the main thread **only when something visible changed**.
- **Main thread**: AppKit. `src/ui/app.rs` owns the status item, the panel window, the desktop window and the settings menu, and applies updates.

Collection pauses on display sleep, screen lock, user switch and system sleep (timer stretched to an hour); on resume, baselines are rebuilt so the first sample isn't a bogus delta.

## Modules

| Path | Role |
| --- | --- |
| `src/ffi/` | Hand-written bindings: SMC, IOHID, IOKit, Mach, sysctl, power sources, SMAppService. All `unsafe` FFI lives here. |
| `src/sampler/` | Collectors: CPU, memory, volumes, network, temperature/thermal, GPU, battery, disk I/O, processes. |
| `src/scheduler.rs`, `src/engine.rs`, `src/runtime.rs` | Timing, sampling and the queue/main-thread bridge. |
| `src/dash.rs` | Display models (`DashModel`, `DeskModel`) — pure functions of the snapshot and language, quantised to display precision so unchanged values don't redraw. |
| `src/insight.rs` | Smart-summary rules and the English/Chinese sentence templates. |
| `src/i18n.rs` | `enum Key` + two static tables; `t()` / `tf()`. |
| `src/ui/theme/` | Shared palette, fonts, drawing helpers and animated parts (star, odometer digits, summary voice); one renderer per style (`instrument.rs`, `field.rs`, `correspondence.rs`) implementing `PanelRenderer` / `DeskRenderer`. |
| `src/ui/panel.rs`, `src/ui/desktop.rs` | Host views: hold the model and the current renderer; static content bypasses `drawRect`: it is drawn on the CPU with CoreGraphics into the view's own 8-bit IOSurface (two, alternating) that becomes the backing layer's contents, moving parts live in a Core Animation layer tree that is torn down and rebuilt when the style or appearance changes. |
| `src/ui/material.rs` | Data-area material schemes A/B/C/D. |
| `src/ui/ca.rs` | Minimal Core Animation wrapper via `msg_send!` (no extra crate). |
| `src/ui/preview.rs` | `--render-preview`: off-screen rendering of every style. |

## Drawing and motion rules

- Each module changes only its own dirty rectangle; digits, ticks, pointers, the star and the summary are separate small layers.
- Motion is Core Animation only (no `CADisplayLink`, no app timers faster than 1 s, no per-frame `drawRect`), always one-shot, only while visible, and disabled under *Reduce Motion*.
- The menu bar is plain text with a fixed width and no animation (on macOS 27 menu bar updates go through MenuBarAgent).

## Development environment variables

| Variable | Effect |
| --- | --- |
| `MACMON_TRACE=1` | log desktop-widget redraws, visibility and system events |
| `MACMON_PANEL_DELAY=<s>` | delay before measurement modes auto-open the panel |
| `MACMON_MATERIAL=A\|B\|C\|D` | data-area material scheme (overrides the `Material` default) |
| `MACMON_NO_VIBRANCY=1` | inactive (non-blurring) outer material, for comparison |
| `MACMON_NO_FADE=1` | disable the desktop widget's update animations |
| `MACMON_FULL_REDRAW=1` | invalidate the whole view on every update (comparison for partial redraws) |
| `MACMON_MENU_DEADBAND=0` | update the menu bar image on any change (comparison for the ±2 deadband) |
| `MACMON_CPU_MIN_WINDOW=0` | compute CPU usage over any window, however short (comparison for the 0.7 s minimum) |
| `MACMON_OPEN_PANEL=1` | open the panel after launch in normal (non-measurement) mode, for scripted checks of the close logic |
| `MACMON_OPEN_MENU=N` | pop up the settings menu N times after launch (for screenshots of menu contents) |
| `MACMON_KEEP_AWAKE=<tag>` | switch Keep Screen On to that choice 1.5 s after launch (0 off, 1–3 timed, 4 until turned off); check with `pmset -g assertions` |
| `MACMON_LOW_POWER=1` | run the Low Power Mode toggle 1.5 s after launch (switches the real setting, or shows the setup alert) |
| `MACMON_CLEAN_SCREEN=<s>` | enter Clean Screen 2 s after launch and leave it after that many seconds |
| `MACMON_SLIDER_CHECK=<png>` | drive the opacity slider's mouse handlers in an off-screen window (including a lost mouse-up), trace each step and render it to a PNG |
| `MACMON_STYLE_CYCLE=<n>` | switch style every 2 s, n times (memory checks) |
| `MACMON_APPEARANCE=light\|dark` | force appearance |
| `MACMON_SNAPSHOT=<png>`, `MACMON_SNAPSHOT_DELAY_MS` | save the open panel's layer tree as a PNG |
