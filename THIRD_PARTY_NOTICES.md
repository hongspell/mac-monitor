# Third-party notices

[中文](#中文) · English

mac-monitor contains **no third-party source code** beyond its Rust crate dependencies (see `Cargo.toml`; all are MIT/Apache-2.0).
The projects below were used as references for ideas, parameters or data layouts. Their licenses are reproduced as a courtesy.

## UI Moments — interaction parameters and motion ideas

- Project: <https://github.com/guanmo-ai/ui-moments> — MIT License, Copyright (c) 2026 guanmo-ai
- What was used (re-implemented from scratch, no code copied):
  - **Press feedback parameters**: pressed state reached within 45 ms; release with `cubic-bezier(.2,.9,.34,1.16)`.
    The HTML concept (`docs/design/concepts/index.html`) uses these values verbatim; the native app uses the 45 ms press timing and
    approximates the release curve with `CASpringAnimation` (stiffness 320, damping 24, mass 1) in `src/ui/ca.rs`.
  - **Motion ideas** (names and behaviour, re-implemented with Core Animation): Odometer Stepper (rolling digits, `src/ui/theme/mod.rs`),
    Detent Dial (tick-by-tick lighting, `src/ui/theme/instrument.rs`), Breath Orb (the star's one-shot "thinking" pulse),
    Dot Field (the one-shot diagonal sweep in the Field style, `src/ui/theme/field.rs`).
  - HTML concept only (not in the native app): Tide Progress, Paper Fold, Article Skeleton shimmer.

## exelban/stats and vladkens/macmon — SMC reference

- <https://github.com/exelban/stats> — MIT License, Copyright (c) 2019 Serhiy Mytrovtsiy
- <https://github.com/vladkens/macmon> — MIT License, Copyright (c) 2024 vladkens
- What was used: the public AppleSMC call layout (80-byte key data struct, selector and command numbers) and the list of M4 CPU/GPU
  temperature keys were cross-checked against these projects; the Rust code in `src/ffi/smc.rs` and `src/sampler/temperature.rs`
  was written independently (see `.claude/context/decisions.md` D-005).

## MIT License text (applies to the projects above)

```
Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

---

## 中文

mac-monitor 除了 `Cargo.toml` 里的 Rust 依赖（均为 MIT/Apache-2.0）之外，**不包含任何第三方源代码**。下列项目只作为思路、参数或数据布局的参考，出于礼貌附上许可。

- **UI Moments**（<https://github.com/guanmo-ai/ui-moments>，MIT，Copyright (c) 2026 guanmo-ai）：
  按压反馈参数（45 ms 内按下、松开 `cubic-bezier(.2,.9,.34,1.16)`；HTML 概念稿原样使用，原生用 `CASpringAnimation` 近似）；
  动效思路（里程表数字、刻度盘逐格点亮、星芒呼吸、点阵扫风）用 Core Animation 重新实现；潮汐进度、纸张展开、骨架屏扫光只出现在 HTML 概念稿。没有复制代码。
- **exelban/stats**（MIT，Copyright (c) 2019 Serhiy Mytrovtsiy）、**vladkens/macmon**（MIT，Copyright (c) 2024 vladkens）：
  AppleSMC 调用布局和 M4 温度键表与它们对照过；`src/ffi/smc.rs`、`src/sampler/temperature.rs` 是独立编写的（D-005）。
