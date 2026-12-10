# Changelog

All notable changes to this project are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.5.1] — 2026-12-10

### Removed
- **Low Power Mode** menu item. It could only switch the setting through a shortcut the user had to create by hand, and macOS offers no way for an unprivileged app to switch it directly. The battery card still shows whether Low Power Mode is on, and *System Tools → Battery Settings…* opens the page where it is changed.

## [0.5.0] — 2026-12-10

### Added
- Menu bar battery: a bolt after the percentage while charging, a plug while on power but not charging (full, or held at the charge limit).
- **Low Power Mode** in the menu: shows the current state and switches it by running a shortcut you create once (`MacMonitor Low Power`, one *Set Low Power Mode → Toggle* action); the menu item explains the setup when the shortcut is missing. The battery card details show the state too.
- *System Tools → Battery Settings…* opens the Battery page of System Settings.
- Values change colour when a resource is tight: CPU usage, memory use and disk use turn amber at 90 % and brick red at 95 % (menu bar and panel). Memory still also follows the system's pressure level, CPU the temperature.

### Changed
- Menu bar disk reads as used % instead of free GB, the same number as the Storage card.
- Menu bar text is larger and the items sit further apart in all three styles.

### Fixed
- CPU: no more one-off spikes (90 %+ on an idle machine) right after opening the panel, switching Spaces or changing a setting. Those events trigger an immediate sample; when it landed a few milliseconds after the previous one, usage was computed over a window too short to mean anything. A sample now needs at least 0.7 s since the last one; otherwise the previous value stays.
- Menu bar and panel no longer disagree while the panel is open: the menu bar now changes in the same round as the panel, with the exact same value (the ±2 deadband and the 2-second minimum gap only apply while the panel is closed).

## [0.4.0] — 2026-12-06

### Added
- Actions in a bar at the bottom of the panel (all three styles) and at the top of the menu:
  - **Uptime** — time since boot; also a row in the CPU card's details.
  - **Keep Screen On** — Off / 30 min / 1 h / 2 h / Until Turned Off. A standard display-sleep power assertion held only while the app runs: never saved, off at every launch, and released on lock, sleep or quit.
  - **Clean Screen** — covers every display in black; any key or click exits.
  - **System Tools** — opens Activity Monitor, Disk Utility or System Information.

### Changed
- Panel: the smart summary at the top is hidden by default; *Panel Summary Text* in the menu brings it back (the Correspondence style always has it).
- Menu bar: the ✻ mark is hidden by default; *Menu Bar Shows → ✻ Mark* brings it back. While hidden it still appears, coloured, during an alert, and when no module is selected.
- Instrument style: the serial numbers beside the card titles (`/ 00` … `/ 08`) are gone.
- The "read-only" promise is now "no lasting changes to the system": Keep Screen On is the one thing that affects system behaviour, and only while it is switched on.

## [0.3.0] — 2026-12-02

### Changed
- Menu bar: CPU, GPU and temperature only redraw when they move by 2 or more (power: 0.3 W) from what is shown, so the displayed number can lag by 1. Alert colours, memory, battery, network and disk still update immediately. Roughly halves menu bar redraws and takes about 0.1 percentage point off idle CPU (D-050).
- Panel/Widget Opacity sliders are now a custom control: the system slider could get stuck after being dragged to either end (D-056). Opacity also fades the system blur: 0 is fully see-through (like terminal transparency), 70 (the new default) is the previous look, 100 is solid. Before, only a tint over a full-strength blur changed, which was barely visible (D-051).
- The panel closes when another app comes to the front or the Space changes; Esc closes it: opening the panel now brings the app to the front, and closing it with Esc or the menu bar item returns focus to the previous app. Right-clicking the menu bar item no longer closes an open panel.
- The desktop widget keeps updating while the panel is open.
- Menu bar, Stacked style: label and value are left-aligned on the same edge and sit further apart; centred, the label looked off to the right of the digits (D-057).
- Storage card reads as used % (like Memory), with free/total on the sub line; the menu bar still shows free GB.
- Rates are written out as MB/s and KB/s in the panel and widget.
- Network and CPU charts show their time span, and the network chart its peak.
- Tighter spacing after full-width punctuation in Chinese text.
- Sparklines use a uniform time axis (2 s per step, last 2 minutes) and restart after sleep or lock instead of joining old and new samples (D-048).

### Added
- **Temperature Alert** setting: 75 / 85 (default) / 95 °C; the critical line is 10 °C above it.
- The menu bar ✻ turns amber or red on any alert, even for modules not shown in the menu bar.
- The summary mentions a temperature change of 8 °C or more over the last two minutes.
- Instrument and Field: the footer lists further processes when they fit.
- Accessibility: the menu bar item has a spoken label and a tooltip; the panel and the desktop widget expose their contents as text.
- "Menu Bar Shows" warns when the item is wide enough that macOS may hide it beside the notch.

### Fixed
- Memory with the display on: every panel redraw briefly added 54–63 MB of graphics memory (footprint swung between 31 and 85–99 MB). Static content is now drawn on the CPU into an IOSurface; the panel stays at 25–28 MB (D-052).
- With panel opacity at 0, clicks fell through the window, so cards and the options button could not be clicked.
- Summary could contradict itself during a CPU spike ("the CPU is at just 92%"); the number now agrees with the wording.
- Panel could open on the wrong display when one display is arranged above another.
- Desktop widget returns to its saved position when an external display is reconnected.
- Network rate stayed at 0 for up to several minutes after switching interfaces.
- Process list was empty under comma-decimal locales.
- English detail summaries ran off the panel; long volume names overlapped their values.
- Quitting while editing the widget position lost the new position.
- External exFAT/FAT/NTFS volumes showed as 100 % used.
- A stuck `ps` could stall all sampling; debug builds crashed on the first bitmap.
- Release binaries embedded absolute build paths (including the build machine's user name); `scripts/bundle.sh` now remaps them and refuses to package if any remain.
- Field style: the expanded process list did not refresh. Instrument style: a cell without a value drew a dash on top of its placeholder.

## [0.2.1] — 2026-12-01

### Fixed
- Expanded details: long names (e.g. "Macintosh HD") overlapped their values. Rows now fall back to one item per line when two columns don't fit (D-047).
- The summary's basis line was cut off when long; it now wraps.
- Instrument style: detail text sat about 3 pt from the edge of its glass background; it now has a 12 pt inset like the other styles.

## [0.2.0] — 2026-12-01

### Added
- **Menu bar metrics are configurable**: CPU, Memory, Temperature, GPU, Network (down/up), Battery, System power, Disk free — any combination in a fixed order; with none selected only the ✻ remains. Every value now says which module it belongs to.
- **Menu bar styles**: Stacked (label over value, hairline dividers that are geometrically centred), Glyph (drawn monochrome icons), Minimal (`C 10% · T 48°`). The item is drawn as an image, redrawn only when a value changes, with a fixed width per module set.
- **Desktop widget layouts**: Card, Strip, Column, Grid, for all three styles, via one shared layout engine; **Widget Shows** chooses its modules.
- **Panel Opacity / Widget Opacity** sliders (background tint only; text and graphics stay opaque; disabled under Reduce Transparency).
- Modules are sampled only when something shows them (GPU, power, network, battery, disk).

### Fixed
- Panel: NET and the process list showed “—” for 2–5 s after opening (first sample is only a baseline). A one-off follow-up sample 0.8 s later fills them in.
- Menu bar: the text “|” separator was not centred between the two values; replaced by a drawn hairline.
- Odometer digits are re-pinned to their final position when a roll finishes, so a widget that stops compositing mid-animation can't keep a half-rolled digit.

### Known issues
- With all 8 modules in the menu bar, panel-closed CPU is about 0.73 % (budget 0.5 %); the default set measures 0.44 %.

## [0.1.1] — 2026-12-01

### Fixed
- Clicking the menu bar item did not show the detail panel: the panel hid itself because the app is never activated (`hidesOnDeactivate`). Found on real hardware (D-042).
- Settings menu titles are now in one language only (no more “风格 / Style”); language options are named in the current UI language.

## [0.1.0] — 2026-12-01

First public release. Developed and measured on a MacBook Air M4 (macOS 27.2.1).

### Phase 0 — sensor probing
- `--probe` / `--probe-compare` to list every sensor and compare idle vs. full load; SMC chosen as the temperature source over IOHID (per-core CPU/GPU keys, cheaper reads), IOHID kept as a fallback.

### Phase 1 — core
- CPU, memory, volume capacity and network collectors; snapshot with 60-point history; one GCD timer whose period follows what is visible; `--dump-once` and `--selftest`.
- Menu bar item and detail panel (a borderless `NSPanel` — `NSPopover` cost ~100 MB peak).

### Phase 2 — sensors and desktop widget
- Temperatures, thermal state, GPU usage, battery, whole-system power, disk I/O.
- Desktop widget on every Space, below desktop icons; never takes focus; stops drawing when occluded.
- Budget work: partial redraws, 8-bit backing stores, slower refresh while the panel is closed.

### Phase 3 — polish
- Settings menu persisted in `NSUserDefaults`; threshold colours; top-5 processes; `scripts/bundle.sh` (ad-hoc signed `MacMonitor.app`); Launch at Login via `SMAppService` (LaunchAgent fallback).
- Root-caused an 84 MB graphics-memory spike to the non-activating panel style (D-034).

### Redesign
- Three switchable styles — **Instrument**, **Field**, **Correspondence** — sharing one display model.
- Conversational smart summary generated by local rules; English and Simplified Chinese (`src/i18n.rs`).
- Translucent material that follows the system transparency setting; data areas as a denser layer of the same glass; one-shot Core Animation motion (rolling digits, detent dial, star pulse, gust sweep); Reduce Motion respected.
- `--render-preview` (off-screen PNGs per style × appearance × language) and `--bench-material` / `scripts/bench_material.sh`.

### Known issues
- Panel-open memory peak 29–34 MB exceeds the 30 MB budget; panel-closed CPU sits at the 0.5% budget. WindowServer/GPU cost on a lit screen is unverified. See the README.

[0.5.1]: https://github.com/hongspell/mac-monitor/releases/tag/v0.5.1
[0.5.0]: https://github.com/hongspell/mac-monitor/releases/tag/v0.5.0
[0.4.0]: https://github.com/hongspell/mac-monitor/releases/tag/v0.4.0
[0.3.0]: https://github.com/hongspell/mac-monitor/releases/tag/v0.3.0
[0.2.1]: https://github.com/hongspell/mac-monitor/releases/tag/v0.2.1
[0.2.0]: https://github.com/hongspell/mac-monitor/releases/tag/v0.2.0
[0.1.1]: https://github.com/hongspell/mac-monitor/releases/tag/v0.1.1
[0.1.0]: https://github.com/hongspell/mac-monitor/releases/tag/v0.1.0
