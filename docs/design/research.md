# 同类产品设计调研

> 说明：本项目的视觉设计是独立设计，与 Anthropic 没有任何关联，也未获其认可；文中“Claude 风格”只是开发过程中对视觉方向（暖色纸面、陶土橙强调色、衬线体摘要）的内部称呼，没有使用任何 Claude/Anthropic 标志。
> Note: this is an independent design, not affiliated with or endorsed by Anthropic. "Claude style" is only an internal nickname for the visual direction (warm paper tones, terracotta accent, serif summary); no Claude/Anthropic logos are used.

> 2026-12-01。凡标【未核实】的，都没能从官网、README 或源码里确认。exelban/stats 和 eul 的尺寸来自 GitHub 源码。

## iStat Menus 7（Bjango，付费）
- 7.0 改版的重点是 Combined 模式：把几个指标合成一个菜单栏项，下拉里的各区块可以增删和排序，适合刘海屏笔记本。
- 菜单栏新增“标签和数值上下叠放”的样式，一个菜单栏项放两个数，宽度不变。
- 详情区块：CPU 有分核占用、历史图、负载和频率；内存、网络有历史图。电池区块按放电、充电、充满三种状态显示不同内容，只给当前状态需要的信息。
- 主题可选强调色和深浅色；7.5 在 macOS 27 上用了 Liquid Glass 菜单，能效核、性能核可以分别配色。
- 圆角、间距、动效：官网没写【未核实】。
- 来源：https://bjango.com/mac/istatmenus/ ・ https://www.macrumors.com/2024/07/31/istat-menus-7-0-brings-new-features

## exelban/stats（开源）
- 每个模块一个菜单栏项、一个弹出面板。面板宽 280，边距 8，圆角 6，进程行高 22（`Kit/constants.swift`）。
- CPU 面板自上而下：120 pt 高的仪表区（线宽 10 的环形图，中间写百分比，旁边是温度和频率）→ 70 pt 高的折线图（180 点）和分核柱状图 → 明细、负载 → 进程前 N。一个大数字配一张图，其余往下放，层级清楚。
- 菜单栏小部件 13 种：Mini、LineChart（渐变填充可开关）、BarChart、PieChart、NetworkChart、Speed、Stack、Tachometer、Battery、Label、Text、Dot、Memory。
- 配色可选：跟随系统强调色、单色、按占用率变色、按内存压力变色（绿/橙/红）、按核簇区分。
- README 提到 Sensors 和 Bluetooth 两个模块最耗资源。
- 来源：https://github.com/exelban/stats

## Sensei（Cindori）
- 主窗口左侧栏（Dashboard / Utilities / Hardware），右侧是卡片式分区。
- CPU 和内存用环形图，旁边是实时进程排行；存储用条形图；GPU 用实时曲线；温度图按蓝到红渐变上色。
- 菜单栏 Monitor 的小部件可拖拽编辑（官网说法）；有深浅色和主题。
- 动效：没找到描述【未核实】。
- 来源：https://cindori.com/sensei ・ https://www.macstories.net/stories/sensei-a-beautifully-designed-dashboard-and-set-of-utilities-for-your-mac/

## TG Pro（Tunabelly）
- 每个传感器一行：名称、读数、一条 0–105 °C 的横条；最高温用细竖线标在横条上，悬停才弹出具体数值。
- 横条阈值色：< 90 °C 绿，90–99 °C 黄，≥ 100 °C 红。只有越过阈值才换色。
- 左侧硬件列表可以选 All 或按部件筛选。菜单栏数值可横排（字大）或竖排（字小、省宽度）。
- 来源：https://www.tunabellysoftware.com/tgpro/ ・ https://www.tunabellysoftware.com/support/tgpro_tutorial/

## eul（gao-sun/eul，开源）
- SwiftUI，支持深色模式，带 Big Sur 桌面小组件（CPU、内存、电池、网络）。最后推送 2024-05。
- CPU 区块里一条 35×20 的迷你折线；区块高度固定 102，注释说是为了防止下拉菜单抖动。
- 进度条 4 pt 高、圆角 4，底色 `controlBackground`、前景 `.primary`，完全单色。
- 菜单左右内边距 15，上下 8，区块间距 12，标题 12 pt semibold；菜单里关了动画（`.animation(.none)`）。
- 来源：https://github.com/gao-sun/eul

## btop（aristocratos/btop，终端）
- 用框分模块，可开圆角；preset 切换显示哪些框。
- 图形三档：braille（精度最高）、block（精度减半）、tty（兼容最好），每个框可单独设。
- 主题用三段渐变：每个指标有 `*_start/_mid/_end` 三色，例如 tokyo-night 的 CPU 是 `#9ece6a → #e0af68 → #f7768e`；框线统一低调的 `#565f89`。进程列表可逐行变暗。
- 默认 `update_ms = 2000`，官方建议不低于 2000 ms。
- 来源：https://github.com/aristocratos/btop ・ https://github.com/aristocratos/btop/blob/main/themes/tokyo-night.theme

## Raycast System Monitor 扩展
- 两个命令：普通视图（System Info、CPU、Memory、Disk、Power、Network 分页）和菜单栏命令（每 10 秒刷新）。
- 菜单栏和下拉只有文字，用模板定制（如 `↓ <DOWN>/s ↑ <UP>/s`），每个指标可切换“已用/剩余”。
- 按需采集：后台只更新 CPU 和存储，其余要打开菜单才采。没有图表，密度最低。
- 来源：https://github.com/raycast/extensions/tree/main/extensions/system-monitor

## 补充：Glances
- 四级告警色：绿 OK、蓝 CAREFUL、品红 WARNING、红 CRITICAL；只有着色的项进入告警视图。我们的“智能摘要”分级（平稳/较高/注意/警告）借了这个思路。
- 来源：https://glances.readthedocs.io/en/latest/aoa/index.html

## 补充：动效的代价
- MacStories 用 Sensei 观察到：Apple“家庭”App 里转动的风扇图标，只要在屏幕上可见，就占了 Mac mini 约 75% 的 GPU。常驻循环动画在“一直可见”的窗口里代价很大。
- 来源：同上 MacStories 文章

---

## 对本次改版的结论
1. **每区一个主数字。** 学 stats：一个环形图或大数字配一条迷你图，明细和进程往下放或点开才显示。
2. **默认单一强调色，越阈值才换色。** eul 的单色细条 + TG Pro 的明确阈值：平时只用青→紫渐变，橙/红专门用来报警。
3. **科技感 = 渐变 + 暗色框线。** 借 btop 的 start/end 渐变，只给曲线、环、细条上渐变；框线、分隔线用低饱和灰蓝。霓虹描边只给“智能摘要”一张卡。
4. **区块高度固定。** 学 eul：卡片高度固定，数值变化不引起重排和抖动；展开是用户点击才发生。
5. **按状态显示内容。** 学 iStat Menus 的电池区块：放电显示剩余时间，充电显示充满时间，已接电源只写“已接电源”。
6. **汇总代替明细。** 每核数字改成性能核/能效核两组平均 + 热力格；内存构成、全部卷、全部温度、电池健康折叠到“展开”里。
7. **按需采集**（我们已经这样做）：面板关闭时只采菜单栏和桌面窗口需要的项。
8. **动效克制。** eul 干脆关掉；Home App 的风扇是反例。只做一次性过渡；唯一的循环动画（摘要卡光晕）只在面板可见时跑，关面板即停；桌面窗口没有循环动画。
9. **菜单栏保持纯文字**（与用户约束一致），可以借 iStat Menus/TG Pro 的思路用小号标签 + 等宽数字压缩宽度，但不做叠放图形。
