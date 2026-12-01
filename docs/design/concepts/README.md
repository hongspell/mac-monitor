# 界面概念稿（HTML）

> 说明：本项目的视觉设计是独立设计，与 Anthropic 没有任何关联，也未获其认可；文中“Claude 风格”只是开发过程中对视觉方向（暖色纸面、陶土橙强调色、衬线体摘要）的内部称呼，没有使用任何 Claude/Anthropic 标志。
> Note: this is an independent design, not affiliated with or endorsed by Anthropic. "Claude style" is only an internal nickname for the visual direction (warm paper tones, terracotta accent, serif summary); no Claude/Anthropic logos are used.

`index.html` 是单文件、无外部资源的高保真原型，用浏览器直接打开。只用来选方向；选定后用原生代码（objc2 + Core Animation）重写，
再用 `--render-preview` 对照它验收。

左下角“控制”可切换：概念 1/2/3 × 面板/桌面窗口/菜单栏 × 深色/浅色 × 中文/English × 场景（平静/编译中/内存紧张/过热），
以及“模拟数据更新（每 2 秒）”“跳一次”“降低透明度”“减少动态效果”“重播打开”。点卡片/条目展开明细，点摘要展开“依据”。
数据沿用 `dash::typical_snapshot`；摘要规则沿用 `src/insight.rs` 的片段与阈值，换成对话口吻（中英两套）。

## 三个概念

| | 1 来信 Correspondence | 2 仪器 Instrument | 3 场 Field |
| --- | --- | --- | --- |
| 核心想法 | 面板是你的 Mac 写给你的一封短信：星芒 + 衬线体对话，数据写进句子里，配词语大小的迷你图；下面是排版驱动的“账目”，结尾附言和署名 | 一块精密仪表面板：发丝线把模块分成编号表头（CPU / 01），里程表数字、刻度盘、示波器小窗、LED 核心柱；橙色只在指针和点亮的刻度上 | 面板是一块由点阵组成的“马赛克”：7 个宽窄交错的区域，区域之间留无点的空隙（不用边框）。每个区域用点编码自己的数据：CPU 和网络是地形（横轴时间、纵轴量），内存/GPU/存储/电池是按比例点亮的点阵（waffle，从右下角开始），温度从下往上填；CPU 区底部一排核心点。读数浮在各区左上角，带一层轻微的半透明底。高负载的点更大、变陶土橙，空闲是淡墨点 |
| 记忆点 | 一封带署名的信；数字嵌在句子里 | 编号表头 + 陶土橙指针 + 十字定位标 | 整块面板都是数据点阵，更新时“起风” |
| 星芒 | 信头，摘要变化时“思考” | 状态窗里的指示灯旁 | 场的“意识”，大号 |
| 衬线体 | 整段信件、条目注释、附言 | 只在状态窗的摘要和明细小结 | 摘要、明细小结 |

三个都有：半透明材质（模拟 NSVisualEffectView）、“降低透明度”时换不透明纯色、墨色结构 + 陶土橙数据、中英双语、骨架屏、按压反馈。

## 动效对照（HTML → Core Animation，全部一次性；骨架屏只在没数据时）

| 动效 | 概念 | HTML 实现 | Core Animation 实现 | 来源 |
| --- | --- | --- | --- | --- |
| 面板打开淡入 + 0.97 缩放 | 全部 | CSS keyframes 220 ms | 根图层 opacity + transform.scale 动画 | — |
| 摘要流式出现 | 全部 | 逐字 span 淡入，总长约 500 ms | CATextLayer + 渐变遮罩层的 bounds.width / locations 动画（左到右） | Claude |
| 星芒“思考”（呼吸 + 转 45°） | 全部 | keyframes 1.2 s，只在摘要变化时 | CAShapeLayer：transform.rotation + transform.scale + opacity 的 CAAnimationGroup | UI Moments Breath Orb |
| 里程表数字 | 全部（2 最明显） | 每位一列 0–9，translateY 280 ms 弹簧 | 每位一个 CALayer 条带（预渲染 0–9 的 CATextLayer），position.y 动画；CASpringAnimation 或 timingFunction (.2,.9,.34,1.16) | UI Moments Odometer Stepper |
| 刻度盘逐格点亮 | 2（温度）、1/2 的刻度尺 | 每格 stroke transition，错开 15 ms | 每格一个 CAShapeLayer（31 格），strokeColor 动画 beginTime 错开 15 ms；或一个 CAReplicatorLayer + instanceDelay | UI Moments Detent Dial |
| 点阵吹风 | 3 | Canvas 只在 700 ms 内逐帧画，之后静止 | 点阵用 CAReplicatorLayer（行 × 列两级，instanceDelay 产生对角线延迟）+ transform.scale 一次性动画；或一张后备缓冲 + 一层斜向扫过的遮罩 | UI Moments Dot Field |
| 潮汐前沿 | 1/2 的电池 | SVG animate 600 ms 一次 | 前沿一个 CAShapeLayer，path 关键帧动画一次 | UI Moments Tide Progress |
| 明细纸张展开 | 全部 | rotateX + scaleY 220 ms | 明细层 transform（m34 透视 + rotateX）+ shadowOpacity 动画 | UI Moments Paper Fold |
| 骨架屏 | 全部 | 渐变 background-position 循环，约 1.3 s 后换成数据 | 渐变层 locations 动画，数据到达就移除；唯一允许的循环，只在无数据时 | UI Moments Article Skeleton |
| 按压反馈 | 全部 | :active 45 ms 到 0.78，松开 cubic-bezier(.2,.9,.34,1.16) | mouseDown 时 opacity 0.78（45 ms），mouseUp 用同一曲线回弹 | UI Moments 交互参数 |
| 悬停 | 全部 | 标题变陶土橙 + 细下划线 | 一个 CALayer 的 bounds.width / opacity 隐式动画 | — |

UI Moments：https://github.com/guanmo-ai/ui-moments（MIT 许可）。这里只借用动效名称和派发方转述的按压参数，没有复制它的代码；
原生实现如果直接使用它的缓动或时长，要在 decisions.md 和 README 里注明来源和许可。

“减少动态效果”：页面尊重 `prefers-reduced-motion`，也有手动开关；原生读 `NSWorkspace.accessibilityDisplayShouldReduceMotion`，打开时全部关闭。

## 原生实现的难点和资源预算风险

预算不变：面板关 ≤ 0.5% CPU、开 ≤ 2%，峰值 ≤ 30 MB，30 分钟增长 ≤ 1 MB，泄漏 0，空闲唤醒 ≤ 3/s。现状（第二段，锁屏实测）：
面板关 0.44–0.50%（几乎没有余量），面板开峰值 28.2–30.3 MB（偶尔超 0.3 MB）。任何方向都要先把这两项的余量找回来。

- **毛玻璃（NSVisualEffectView）**：用户明确要求跟随系统透明度，面板和桌面窗口都可以用。风险：
  - 内存：效果视图本身由 WindowServer 合成，但 D-011（NSPopover 的玻璃材质峰值到 100 MB）和 D-034（窗口样式导致 GPU 内存 +55 MB）都说明
    窗口材质可能把图形内存记在本进程名下。必须在**屏幕亮着、解锁**时测，锁屏下测不出来。
  - CPU：模糊在 WindowServer 里做，本进程不增加；但桌面窗口常驻可见，壁纸或下面的窗口一变 WindowServer 就要重新模糊——要测 WindowServer 增量。
  - 半透明底上的文字要保证对比度；“降低透明度”打开时 NSVisualEffectView 会自动变不透明。
- **概念 1 来信**：最省。主体是文字排版（一个后备缓冲），图形很少；词语大小的迷你图可以直接画进文字行。难点是 CoreText 排版
  （中英混排、数字和迷你图嵌在句子里、对齐基线），以及流式出现的遮罩动画。英文最长时面板约 670 pt，接近 680 上限。
- **概念 2 仪器**：中等。里程表每位一个条带图层：面板约 8 个主数值 × 2–3 位 ≈ 20 个条带，每个条带是 0–9 的文字（可预渲染成一张
  小位图共用 contents，避免每位一块缓冲）；刻度盘 31 格 + 刻度尺 51 格，用 CAReplicatorLayer 只算一层。LED 10 格。
  风险在图层数量增多后的事务提交开销（面板关闭时不受影响，面板打开时 2 秒一次，预计可控）。
- **概念 3 场**：最贵，风险最大。
  - 点阵如果每点一个 CALayer：面板约 28 × 50 ≈ 1400 层，提交和合成都不可接受。必须用 CAReplicatorLayer（行 × 列两级复制，
    每个实例的大小/亮度不能单独随数据变化），或者把整张点阵画进后备缓冲（每次数据变化重画约 1400 个点，2 秒一次，CPU 约 1–3 ms），
    “起风”用一层斜向扫过的遮罩/高光做一次性动画，而不是逐点动画。
  - 点阵要按读数“领地”着色、在文字下面挖空，这些都要在应用侧计算，面板打开时的 CPU 会明显高于概念 1、2。
  - 桌面窗口版的点阵常驻可见：只在数值变化时重画（3–10 秒一次），不做起风，否则会一直消耗。
  - 和毛玻璃叠加时，半透明点阵 + 模糊底的对比度难调。
- **三个概念共同**：中英双语（`src/i18n.rs` 的 Key 表）、对话式摘要模板、衬线体（New York 没有中文字形，中文衬线回退要在原生里实测，
  不好看就指定 Songti SC），骨架屏，按压反馈。菜单栏保持纯文字。
