# 实施中的决定

格式：编号、日期、决定、理由。与方案文档或提示词的差异都记在这里。

## D-001 2026-11-30 工程名和目录
cargo 包名 `mac-monitor`，放在现有目录 `macmon-lite/` 根上（不再套一层子目录）。方案文档保留在仓库根。

## D-002 2026-11-30 依赖
- `objc2-core-foundation 0.3.2`：CF 类型和 `CFRetained` RAII。
- `objc2-foundation 0.3.2`（关闭默认特性，只开 `std NSProcessInfo NSString`）：读 thermalState 和低电量模式。
- `libc 0.2`，`serde 1` + `serde_json 1`（只用于探测输出）。
- IOKit、IOHID（未公开）、AppleSMC 的 C 函数在 `src/ffi/` 里手写 `extern` 声明，没有引入 `objc2-io-kit`：
  未公开的 IOHID 函数它本来也没有，手写声明更少、编译更快。第 1 期如果要用公开 IOKit 接口较多，再评估是否加它。
- `mach_task_self()`：libc 的封装函数已弃用（建议换 mach2 crate），改为直接声明全局变量 `mach_task_self_`，不加依赖。

## D-003 2026-11-30 温度主来源选 SMC，不选 IOHID（与提示词“条件相当时优先 IOHID”的差异）
条件并不相当：
- 本机 IOHID **没有按核命名的 CPU/GPU 传感器**（只有 PMU die/板温、电池、NAND），提示词列的 `pACC/eACC/GPU/SOC MTR` 名称在 M4 + macOS 27.2.1 上不存在。
- SMC 有按核的 CPU（Tp/Te）和 GPU（Tg）温度，满载升高 16–26 °C。
- SMC 按名读取约 170 µs/键，IOHID 约 1 ms/传感器，SMC 更省。
- 整机功耗 PSTR 本来就要开 SMC 连接，全走 SMC 只需一个系统句柄。
备用：SMC 打不开或读数全无效时，CPU 退回 IOHID `PMU tdie*` 最大值，界面标“SoC”。
具体键见 sensors.md。

## D-004 2026-11-30 SMC 整数按小端解码
提示词只说 flt 是小端。实测 `B0AV`（ui16）小端解码 = 12 064 mV，与注册表电压 11 894–12 095 mV 吻合；大端是 8239，不合理。
所以 ui16/ui32/si16 都按小端，只有 `#KEY` 按大端（按大端得 2287，逐个索引读取 0 失败）。

## D-005 2026-11-30 SMC 结构和选择子
80 字节 `KeyData`、选择子 2、命令 5/8/9、服务名 `AppleSMCKeysEndpoint`，参照 vladkens/macmon（MIT）和 exelban/stats（MIT）的公开实现按布局重写，没有复制代码。
CPU/GPU 键表与 exelban/stats `Modules/Sensors/values.swift` 的 M4 表一致（这是对照，不是复制代码）。

## D-006 2026-11-30 GPU 温度占位值不算失败
GPU 空闲时 Tg* 返回 -4.5 / 0.1。第 2 期实现时，“全部 Tg 无效”应显示“—”，但**不计入**连续失败次数、不触发 60 秒退避，否则 GPU 一开始工作也要等 60 秒才显示。

## D-007 2026-11-30 探测输出打码序列号
探测 JSON 存进仓库，凡键名含 “serial” 的值（任意类型）一律替换为 `<redacted>`。

## D-008 2026-11-30 GPU 负载用一次性 Swift 程序
为验证 GPU 温度，在 scratchpad（仓库外）用 swiftc 编了一个 Metal 计算负载，跑 45 秒后自行退出。它不是项目源码，不违反“全部 Rust”。

## D-009 2026-11-30 第 1 期新增依赖
`objc2 0.6.5`、`objc2-app-kit 0.3.2`（关闭默认特性，按需开）、`dispatch2 0.3.1`、`block2 0.6.2`；
`objc2-foundation` 加开 `NSURL NSArray NSDictionary NSError NSValue NSFileManager NSNotification NSEnumerator NSDistributedNotificationCenter` 等特性。
都在提示词允许的 objc2 系列范围内（block2 是 objc2 的块支持，dispatch2 的定时器回调需要它）。没加 objc2-io-kit，理由同 D-002。

## D-010 2026-11-30 调度：单个 GCD 定时器，周期随可见性变化
- 采集在一个 QoS utility 的串行队列上；只有一个 dispatch 定时器源，容差 = 周期的 10%。
- 定时器周期 = 当前启用项的最短间隔：面板关闭 2 秒（只采 CPU，菜单栏用），面板打开 1 秒。低电量模式全部加倍。
  提示词说“基础间隔 1 秒”，面板关闭时没有 1 秒的项，按 1 秒唤醒只会空转，所以周期跟着最短间隔走。
- 间隔：CPU 关 2 s / 开 1 s；内存 2 s、网络 1 s、卷容量 60 s，只在面板打开时采（第 1 期只有面板显示它们）。
- 到期判断允许提前 1/4 周期，抵消定时器容差造成的早到。
- 屏幕睡眠、系统睡眠、锁屏（`com.apple.screenIsLocked` 分布式通知）、切换用户时暂停；暂停期间定时器改为 1 小时一次；恢复时清空 CPU/网络基线，第一轮只建立基线。
- 菜单栏文字在引擎里限速：变化了且距上次推送 ≥ 1.9 秒才推，否则下一轮再推。

## D-011 2026-11-30 详情面板改用无边框 NSPanel，不用 NSPopover
实测 NSPopover 在 macOS 27.2.1 上每次弹出时 phys_footprint 从 16 MB 跳到约 100 MB（峰值），回落后常驻 30–33 MB，超出 30 MB 预算。
逐项排除：不绘制内容、只画 ASCII 文字、不调 activate 时峰值都还在；不 show 弹出框则保持 16 MB。原因在 NSPopover 自身（推测是 27 的玻璃材质渲染）。
改为 `NSPanel`（Borderless + NonactivatingPanel，层级 NSPopUpMenuWindowLevel，不透明底色自绘圆角矩形，不用毛玻璃）：
常驻 21 MB、峰值 30 MB。定位：菜单栏项按钮的屏幕矩形，顶边贴菜单栏下沿、水平居中、限制在屏幕可见区内；取不到按钮窗口时用鼠标位置。
点面板外任意处（全局鼠标按下监视器，鼠标事件不需要辅助功能权限）或再点菜单栏项时关闭。这是提示词允许的备选方案，原因不是定位而是内存。

## D-012 2026-11-30 菜单栏第 1 期只显示 CPU
温度第 2 期才有，第 1 期菜单栏文字是 “CPU 12%”。百分比用 U+2007（数字等宽空格）左补齐到 4 个字符，固定宽度按 “CPU 100%” 计算一次。第 2 期加温度时要重算宽度。

## D-013 2026-11-30 内存“已使用”口径
已使用 = App 内存（internal − purgeable）+ 联动（wire）+ 被压缩（compressor），对应活动监视器的“已使用内存”。
与 vm_stat 用同一公式交叉核对差 0.01%；与活动监视器界面的对照需要用户目测（工具看不到屏幕）。

## D-014 2026-11-30 卷列表只取本地、可浏览的卷
`mountedVolumeURLs` 跳过隐藏卷，再只保留 `VolumeIsLocal && VolumeIsBrowsable`；网络卷读容量可能阻塞采集队列，直接跳过。容量用 `AvailableCapacityForImportantUsage`。

## D-015 2026-11-30 `--ui-open-panel` 测量开关
界面模式启动 1 秒后自动打开详情面板，只用于测“面板打开”的资源预算（工具不能点击屏幕）。

## D-016 2026-11-30 CPU 精度用 top 对照
提示词要求和活动监视器对照；工具看不到屏幕，用 `top -l 11 -s 1` 的 user+sys（与活动监视器同一组 host 计数）做 10 秒平均对照。与活动监视器界面的对照列入用户检查清单。

## D-017 2026-11-30 leaks 需要 get-task-allow
cargo 产物默认不可调试，`leaks` 报 “not debuggable” 只能扫只读内存。测量时把产物复制到 scratchpad，用带 `com.apple.security.get-task-allow` 的 ad-hoc 签名重签后再测（仓库里的构建不变）。

## D-018 2026-12-01 SMC 读取开销：KeyInfo 缓存几乎没用，改为少读键
第 0 期估计“缓存 KeyInfo 后约减半”。实测（P 核计时）：缓存后的读取仍是 186 µs/键，KeyInfo 本身只要 3.6 µs，
开销在 SMC 固件往返，与 KeyInfo 无关。utility 队列跑在能效核上约 190–230 µs/键。缓存照样保留（省一次调用），但真正的优化是少读：
- GPU 温度只读每对里较高的那个：`Tg0H Tg0L Tg0e Tg0k`。gpu_load.json 里 8 个键两两成对、每对第二个高约 4.5 °C，
  4 个的最大值 83.5 与 8 个的最大值 83.5 相同。
- SSD（TH0x）和电池（TB0T）温度变化慢，面板打开时每 4 次温度采样（16 秒）读一次，其间沿用。
- CPU 仍读 8 个键（菜单栏要用，取最大值和平均值）。
每次温度采样：面板关闭 8 个键；打开 12 个键（每 4 次多 2 个）。

## D-019 2026-12-01 网速按接口序号单独读取
全量 NET_RT_IFLIST2（本机 20 个接口、9 KB，含组播地址消息）每次 137 µs（P 核）；按序号只取 en0 41 µs。
做法：每 30 次采样取一次全量，记下“en 开头且计数不为 0”的接口及序号；其余时候只按序号取这些接口，
名字对不上（序号被重用）或取不到就改走全量。代价：新接上的有线网卡最多 30 次采样后才计入，这期间不算它的流量。

## D-020 2026-12-01 各项的采样间隔和显示位置（第 2 期）
- 菜单栏（总在）：CPU 使用率 2 s，CPU 温度 4 s。
- 桌面窗口可见时另加：内存 2 s、网速 2 s、卷容量 60 s、电池 30 s。桌面窗口被完全遮挡时这些停采（只为它服务）。
- 面板打开时全部：CPU 1 s、网速 1 s、GPU 2 s、磁盘读写 2 s、功耗 5 s、温度 4 s（多读 GPU/SSD/电池）。
- 定时器周期仍是最短间隔：面板关闭（无论桌面窗口是否可见）2 s，打开 1 s。
- 温度间隔取 4 s（提示词 3–5 s），面板开关都一样，便于和 2 s 周期对齐。
- 某项从“不采”变成“要采”时清掉旧值、重建基线，界面先显示“—”，不显示过期数据。

## D-021 2026-12-01 桌面窗口
- 层级：`CGWindowLevelForKey(kCGDesktopIconWindowLevelKey) - 1`（CoreGraphics 函数在 ui 模块里手写声明，没加 objc2-core-graphics）。
- 无边框 NSWindow，透明背景，自绘半透明 `windowBackgroundColor`（α 0.55）圆角矩形，无阴影、无毛玻璃、无动画。
- collectionBehavior：CanJoinAllSpaces | Stationary | IgnoresCycle；不进“窗口”菜单；默认 ignoresMouseEvents。
  无边框窗口不能成为 key，应用是 Accessory，所以不抢焦点、不出现在 Cmd-Tab。
- “编辑桌面窗口位置”：升到 NSNormalWindowLevel，接收鼠标，mouseDown 里 performWindowDragWithEvent 拖动（acceptsFirstMouse 为真，
  应用不激活也能拖）；关闭时钉回桌面层，拉回屏幕可见区内，位置存 NSUserDefaults（`DesktopWindowX/Y`，域为 mac-monitor）。
  第 3 期的设置持久化沿用同一个域。
- 默认位置：主屏可见区右上角，边距 20。显示器插拔/分辨率变化（NSApplicationDidChangeScreenParametersNotification）和唤醒后，
  窗口不完整在任何屏幕可见区内时，移到重叠最多的屏幕（没有重叠就主屏）并限制在可见区内（geometry.rs，有单元测试）。
- 遮挡：NSWindowDidChangeOcclusionStateNotification；不可见时 set_model 只存不画，引擎也停止发送桌面模型。

## D-022 2026-12-01 温度来源和显示
- 电池温度用 SMC `TB0T`（提示词写 IOHID 电池传感器；第 0 期实测两者读数相同，都走 SMC 少一个系统句柄，用户已确认第 0 期结论）。
- SMC 打不开时 60 秒后再试；CPU 键全部无效时改读 IOHID `PMU tdie*`（最多 8 个服务），界面标“SoC”，面板注明“IOHID 备用来源”。
- 无效读数沿用上一个有效值，连续 3 次无效才显示“—”（HOLD_MAX = 2）。GPU 占位值同样处理，不计失败（D-006）。
- 菜单栏文字 “CPU 12%  48°”：百分比和温度各用 U+2007 左补齐到 4 个字符，固定宽度按 “CPU 100%  100°” 算一次。

## D-023 2026-12-01 电池和磁盘读写的口径
- 电池功率 = `Voltage` × `InstantAmperage`（注册表，mV × mA），充电为正、放电为负；没有 InstantAmperage 时用 Amperage。
  健康度 = `BatteryData.AppleRawMaxCapacity / BatteryData.DesignCapacity`。剩余/充满时间用 IOPS 的 Time to Empty / Time to Full Charge，-1（估算中）和 65535 不显示。
- 磁盘读写：全部 IOBlockStorageDriver 的 `Statistics` 里 `Bytes (Read)/(Write)` 之和（含外接盘、磁盘映像）。驱动列表每 30 次采样重新查找；
  驱动数量变化时重建基线。

## D-024 2026-12-01 MACMON_TRACE
设了环境变量 `MACMON_TRACE` 时，日志里记录桌面窗口每次重绘和可见性变化（不限速），用来验证“被遮挡时不重绘”。默认关闭。

## D-025 2026-12-01 菜单栏和面板的刷新间隔放宽（为达到 CPU 预算）
实测（锁屏状态下用测量开关 `--ui-desktop-visible` / `--ui-all`，见 D-027）：
- 面板关闭 + 桌面窗口可见，2 秒周期：0.557%（只按行局部重绘后 0.520%），超 0.5% 预算。主线程的 Core Animation 提交占大头，采集队列很少。
  改为面板关闭时周期 3 秒：CPU 使用率、CPU 温度、桌面窗口的内存和网速都是 3 秒 → 0.358%。
  菜单栏最快每 3 秒更新一次（提示词要求“最快每 2 秒”，3 秒更保守）；温度 3 秒在提示词 3–5 秒范围内。
  CPU 3 秒超出提示词“1–2 秒”，但这是调度派发方明确给出的优化选项（“菜单栏间隔放到 3 秒”）。
- 面板打开 + 桌面窗口，CPU/网速 1 秒：1.74–2.01%，贴着 2% 预算。改为 CPU、网速 2 秒（提示词范围 1–2 秒）→ 0.70%。
- 局部重绘：桌面窗口只重绘内容变了的行；面板只重绘内容变了的分区（view.rs 的 desktop_dirty_rows / panel_dirty_sections，有单元测试）。

## D-026 2026-12-01 窗口后备缓冲限制为 8 位色深
面板打开时 footprint 常驻 25 MB、峰值 34–38 MB。按类别看是 CoreAnimation 在 6.7 MB 和 13 MB 之间来回：
面板的后备缓冲默认是 16 位浮点（本机屏幕），每块约 6.7 MB，重绘时两块交替。
给面板和桌面窗口都设 `setDepthLimit(NSWindowDepthTwentyfourBitRGB)`，每块缓冲减半，常驻降到 22 MB。
代价：这两个窗口不再用扩展色域/高精度颜色绘制，对文字和纯色条形图没有可见差别。
另试过“每个分区一个子视图（各自图层）”：常驻反而多 2 MB、峰值 31.5 MB，已撤回。
volume 读取只在第一次多约 2 MB（Foundation 初始化），之后每次几乎不涨，不是峰值来源。
剩下的峰值来自面板和桌面窗口同时重绘时 Core Animation 重新弄脏缓冲：最坏情况（面板打开 + 桌面窗口强制可见）峰值 29.3–30.5 MB，
常驻 22–23 MB。桌面字体改成与面板相同的字号字重（11、13 常规），CoreText 只缓存一套。

## D-027 2026-12-01 锁屏状态下的测量方式
第 2 期测量时这台机器处于锁屏（loginwindow 遮罩盖满屏幕）。
- 启动时补查锁屏状态（`CGSessionCopyCurrentDictionary` 的 `CGSSessionScreenIsLocked`），已锁就暂停：实测 20 秒 CPU 时间 0。
- 桌面窗口在锁屏时 occlusionState 不含 Visible，正确地停采、停画（60 秒内只有启动时画的一次）。
- 为了测出“正常使用”时的开销，测量开关 `--ui-open-panel`、`--ui-desktop-visible`、`--ui-all` 不做启动时的锁屏检查，
  `--ui-desktop-visible` 还把桌面窗口当作一直可见（照常采集和重绘），得到最坏情况。
  锁屏时 WindowServer 和 MenuBarAgent 的负担可能比解锁时低，所以 MenuBarAgent 的增量要在解锁状态下复测（列入检查清单）。

## D-028 2026-12-01 第 3 期开工时调度派发方（代用户）定下的决定
1. 面板打开时的内存峰值（29.3–30.5 MB）必须在加进程列表之前解决，不放宽预算；目标最坏情况峰值 ≤ 28 MB。
   先用 footprint/vmmap/heap 找根因；另外：面板打开时桌面窗口暂停更新；进程列表只留前 5 行、复用缓冲，ps 输出用完即释放。
2. 刷新间隔选项为 3 秒（默认）、5 秒、10 秒，不提供 1 秒；只作用于面板关闭时的菜单栏和桌面窗口，面板打开保持 2 秒。
   偏离原方案“1、2、5 秒”，理由是资源预算（D-025：2 秒时面板关闭 CPU 已超 0.5%）。
3. 合盖睡眠测试按用户要求跳过，验收项“睡眠唤醒后正常”标“跳过（用户要求）”。显示器关闭后恢复的路径可以用
   `pmset displaysleepnow` 或锁屏通知验证，前提是不弹授权框、不让系统睡眠。30 分钟稳定性测试照常做。
4. 第 2 期锁屏时测的项：解锁了就复测，还锁着就标“未验证（锁屏）”。第 3 期开工时仍锁屏。
5. 登录启动：先试 SMAppService.mainApp，不行改 LaunchAgent。可以直接安装到 ~/Applications。
   验证“登录后自动出现”不注销、不重启，用 SMAppService 状态或 launchctl 查询代替，并说明口径。
6. 阻塞的事跳过并标未验证；不绕过系统授权框；界面截图由派发方做。
7. 最后写 README.md，不 push；测完结束启动的进程，但把 ~/Applications/MacMonitor.app 启动并保持运行，报告里写 PID。

## D-029 2026-12-01 面板打开时的内存峰值：根因和处理
测量（footprint 类别、heap、vmmap、0.1–0.2 秒间隔的 footprint 跟踪）：
- heap 的活对象：面板关 7.0 MB → 开 7.9 MB，只多 0.9 MB；增长主要在 CoreAnimation（面板后备缓冲）和 Malloc Small 脏页。
- 峰值是 Core Animation 在重绘时把可回收（reclaimable）的缓冲重新弄脏：面板和桌面窗口同时重绘时两块一起脏。
- 卷容量读取只在第一次多约 2 MB（Foundation 初始化），之后每次几乎不涨；ps 不涨；vmmap 本身也不推高峰值。
- `malloc_zone_pressure_relief` 每次归还 0 KB（脏页是部分在用的页），无效，已撤回。
处理：
1. 面板打开时桌面窗口暂停更新（面板关上后整体重发一次）。峰值 30.5 → 28.1 MB。
2. 面板绘制每次只建一次 4 种文字样式，所有字符串共用；测量布局的几遍不碰 AppKit 对象。→ 27.5 MB。
3. 加进程列表后面板变高（659 pt），峰值回到约 31 MB；把面板改紧凑（宽 300→280，行距、曲线、核柱变矮，584 pt），
   每块缓冲从约 3.2 MB 降到 2.6 MB。
结果（最坏情况：面板打开 + 桌面窗口强制可见 + 进程列表）：多数测量峰值 27.5–28.5 MB，常驻 22–25 MB；
一次 34.3 MB 的离群值（当时系统负载较高、CPU 也偏高到 1.03%），之后两次复测都是 28 MB，没能复现。
预算 30 MB 达到，“≤ 28 MB 留余量”的目标只是贴线达到。

## D-030 2026-12-01 进程前 5
`/bin/ps -A -c -r -o pid=,pcpu=,rss=,comm=`，按 CPU 排序取前 5（跳过 ps 自己），显示名字、%CPU（ps 的衰减平均）、常驻内存。
只在面板打开时每 5 秒（实际 6 秒，周期 2 秒对齐）。ps 异步：这一轮启动、下一轮取结果，采集队列每次只花约 0.3 ms；
ps 自己约 20–30 ms CPU，算在 ps 进程上，不在本进程。读输出用一个复用的缓冲，超过 64 KB 就收缩；面板关闭时结束还没取结果的 ps 并清掉结果。

## D-031 2026-12-01 阈值变色
菜单栏文字颜色：CPU 最高温度 ≥ 85 °C、内存压力“警告”、热状态 Serious → 橙色；≥ 95 °C、压力“严重”、热状态 Critical → 红色；取最严重的。
不发通知。为此内存采集在面板关闭时也按刷新间隔进行（约 40 µs 一次）。阈值目前写死，没有做成设置项。

## D-032 2026-12-01 登录时启动和打包
- `scripts/bundle.sh`：MacMonitor.app（Bundle ID `local.macmonitor`，LSUIElement），ad-hoc 签名，装到 ~/Applications。
- SMAppService.mainApp 在 ad-hoc 签名下登记成功，状态 Enabled；重新构建（CDHash 变化）后状态仍是 Enabled。所以没有用到 LaunchAgent 备用方案
  （代码保留：登记失败或不在 .app 里运行时写 ~/Library/LaunchAgents/local.macmonitor.plist，RunAtLoad，无 KeepAlive）。
- “登录后自动出现”没有注销验证（按派发方要求不注销、不重启），口径是 SMAppService.status == Enabled。
  `sfltool dumpbtm` 运行后卡住（推测在等授权），已结束，标“未验证（阻塞）”。
- 验证用命令 `mac-monitor --login-item status|on|off`，走与菜单项同一套代码。
- 设置域：.app 是 `local.macmonitor`；直接运行 target/release/mac-monitor 是 `mac-monitor`，两者不共享（开发时的桌面窗口位置不会带到 .app）。

## D-033 2026-12-01 设置菜单
右键菜单栏项或点面板“选项…”：菜单栏显示（CPU 使用率 / CPU 温度，至少留一项）、显示桌面窗口、编辑桌面窗口位置、
刷新间隔（面板关闭时）3/5/10 秒、登录时启动、退出。改动立即生效并写入 NSUserDefaults；菜单栏宽度按当前显示项重算。

## D-034 2026-12-01 内存峰值 84 MB 的根因：NonactivatingPanel（推翻 D-026/D-029 的部分结论）
现象：稳定性测试中 08:30:20 显示器点亮（用户解锁）后，峰值 84 MB；装好的 .app 在屏幕亮着时打开面板，峰值 88 MB、常驻 33 MB。
定位（屏幕解锁、显示器亮着，逐项排除）：
- 每次面板重绘（哪怕只是一个分区）后约 50 ms，footprint 涨 55 MB，持续约 1.2 秒，类别是
  “Owned physical footprint (unmapped) (graphics)”（49 MB，本进程名下的 GPU 内存）；同时有 IOSurface、IOAccelerator (graphics)。
- 不是 ps、卷容量、GPU 统计读取、进程列表、“选项”按钮、阴影、不透明与否、色深限制、窗口层级、位置、局部重绘、子视图拆分、
  defer、collectionBehavior（各自关掉都还在 80–88 MB）。第 1 期的构建在屏幕亮着时也一样到 82 MB。
- **去掉 NSWindowStyleMask::NonactivatingPanel 后，峰值 23–29 MB，GPU 那 49 MB 不再出现。**
- 之前第 1–3 期的面板内存测量都是在显示器关闭/锁屏时做的，那时窗口走 CPU 绘制路径，看不到这个问题；第 1 期的 30 MB、
  第 2 期的 29.3–30.5 MB、第 3 期上午的 27.5–28.5 MB 都不代表屏幕亮着时的真实情况。
处理：面板窗口只用 Borderless（仍是 NSPanel、仍不能成为 key window）。代价：点面板（例如“选项…”按钮）时本应用可能被激活，
前台应用失去激活状态；面板由用户点击菜单栏项打开，可以接受。桌面窗口本来就是普通 NSWindow，不受影响，“不抢焦点”不变。
修复后（屏幕亮着，面板打开 60 秒，单视图面板）：峰值 27.1 / 23.4 MB，常驻 21–22 MB；分区子视图版本峰值 29.0 MB，所以保留单视图。
锁屏/解锁循环 3 次：每次之后 footprint 都是 18 MB、峰值 20.2 MB，不随循环增长。

## D-035 2026-12-01 界面改版第一段：设计规范和 `--render-preview`
- 用户要求重新设计（“过时、太密”），编排方放宽原方案的“不用动画/毛玻璃”为受控动效：只用 Core Animation、只在可见时运行、
  菜单栏不动、桌面窗口无循环动画、减少动态效果时全关；毛玻璃只可用在面板且要实测达标。资源预算不变。
- 规范：`docs/design/spec.md`；调研：`docs/design/research.md`；预览：`docs/design/preview/*.png`。
- 新增纯逻辑模块 `src/insight.rs`（智能摘要规则，本地、无模型）和 `src/dash.rs`（新版显示模型 + 预览用典型快照），都有单元测试。
- `src/ui/theme.rs`（色板、字体、尺寸）、`src/ui/dash_draw.rs`（静态绘制）、`src/ui/preview.rs`（屏幕外渲染）。
  `--render-preview <dir>`：不建窗口，`cacheDisplayInRect:toBitmapImageRep:` 画到 2x 位图再存 PNG，不需要屏幕录制权限。
- objc2-app-kit 多开特性 NSGradient、NSShadow、NSBitmapImageRep、NSImageRep、NSAffineTransform；objc2-foundation 多开 NSData、NSAffineTransform。没加新 crate。
- 第一段不改实时界面（app.rs、panel.rs、desktop.rs 未动），等用户审核规范后第二段再接入。

## D-036 2026-12-01 界面改版第二段：实现、动效取舍、实测
用户审核通过规范（第 9 节取舍全部同意），另改 4 处：网络卡曲线挪到右侧垂直居中（56×32，带面积和柔光）；
桌面窗口 4 列等宽、下载用紧凑单位（`1.2M/s`，`format::rate_compact`）、宽度 236→248；桌面窗口常驻 1 pt 渐变细描边（α0.35，静态）；
核心数运行时读取（有单元测试 `core_groups_from_runtime_kinds`）。
实现：
- 显示模型换成 `dash::DashModel` / `DeskModel`（engine 直接生成），旧的 PanelModel/DesktopModel 删除；view.rs 只留告警、名称、菜单栏文字、进程行。
- Core Animation 不引入 objc2-quartz-core：`src/ui/ca.rs` 按类名 + msg_send 调 CALayer/CAShapeLayer/CAGradientLayer/CABasicAnimation/CATransition/CATransaction。
- 会动的图形都在无后备缓冲的图层里（`src/ui/live.rs`）：曲线（形状层遮罩的渐变层）、环形弧（锥形渐变 + 环形遮罩，strokeEnd）、细条填充（渐变层 frame）。
  静态绘制（dash_draw，live = true）只画轨道和文字。锥形渐变的接缝放在 12 点钟逆时针 10° 处，避开弧线起点圆头。
- 面板和桌面视图显式 layer-backed 后，后备图层默认变成 16 位浮点（sample 里看到 ARGB16F 合成）；给后备图层设 contentsFormat = RGBA8，延续 D-026。
- 菜单栏：`CPU 12% · 48°`，“CPU”小一号次要色，数字 SF Mono medium，“·”三级色；只显示温度时是 `48°`。补齐改用普通空格（等宽字体里同宽）。
- “选项…”按钮去掉，设置菜单从进程条右端“⋯”弹出；点卡片展开/收起（手风琴），面板关闭时恢复折叠；悬停高亮。
- 智能摘要太长时从后往前去掉片段（片段已按严重程度排序）。
- 开发工具：`MACMON_SNAPSHOT=<png>`（面板打开后用 CALayer renderInContext: 存图层树，不需要屏幕录制权限）、`MACMON_APPEARANCE`、
  `MACMON_NO_FADE`、`MACMON_NO_BREATHE`。
动效取舍（锁屏测量，见 spec 5.1）：A3 面板交叉淡化去掉（峰值 30.1 MB 超预算，常驻 +3.5 MB）；A8 展开淡化同理去掉；
A4/A5 改为图层动画承担数值过渡；A1、A6、A7、A9、B1 保留。毛玻璃没有用（条件无法在亮屏下验证，纯色方案峰值已贴近 30 MB）。
测量条件：第二段全程屏幕锁着、显示器关着（pmset：09:41:20 显示器关），按 D-027 用 `--ui-desktop-visible` / `--ui-all` 测最坏情况；
D-034 那类只在亮屏解锁时出现的图形内存问题、A7 的 WindowServer 增量、减少动态效果、点击/悬停交互都没法验证，标“未验证（锁屏）”。

## D-037 2026-12-01 改版方向调整：先做 HTML 概念稿
用户看了第一轮（青紫）预览，评价“太普通，没有设计感、科技感、AI 感”，只认可模块划分；另要求界面跟随 macOS 系统透明度。
派发方决定：青紫/霓虹视觉作废；先用 HTML 做 3 个风格截然不同、可交互、带动效的概念稿（`docs/design/concepts/index.html`），
用户选定后再改原生实现，并用 `--render-preview` 对照 HTML 验收。期间收到过“Claude 风格 A/B 变体原生预览”“中英双语”“墨与陶（UI Moments）”三条要求，
最后一条指令把原生预览停下，这些要求并入概念稿：Claude 色板（象牙/暖炭灰/陶土橙）、星芒、衬线体对话式摘要、中英双语、墨色结构 + 陶土橙数据、
UI Moments 的动效语汇（里程表、刻度盘、点阵、潮汐、纸张展开、骨架屏、按压反馈；MIT，只借思路和派发方转述的按压参数）。
毛玻璃（NSVisualEffectView）现在面板和桌面窗口都允许，但要在亮屏解锁时测内存、CPU 和 WindowServer 增量，超标如实报告。
第二段已提交的原生实现（4b0bb13）保留不动；“墨与陶”原生预览没有开始写代码。

## D-038 2026-12-01 三套风格的原生实现（仪器 / 场 / 来信）
用户选择：三个概念全部保留、可自由切换，默认「仪器」。派发方拍板的架构：共用 DashModel/DeskModel/insight/i18n，每套风格一个渲染器
（`src/ui/theme/{instrument,field,correspondence}.rs`，trait `PanelRenderer` / `DeskRenderer`），切换只换渲染器和图层树。
- 宿主视图（panel.rs、desktop.rs）持有模型和渲染器；静态内容由渲染器在 drawRect 里画（RGBA8 后备缓冲，局部重绘），
  会动的东西放进宿主建的 overlay 图层树；换风格/外观时整棵 overlay 移除再建（Retained 释放即释放图层）。
- 面板和桌面窗口的内容视图是 NSVisualEffectView（Popover、behindWindow、active），上面一层很淡的纸色；系统“降低透明度”自动生效。
  `MACMON_NO_VIBRANCY=1` 可换成不模糊的 inactive 材质做对照。
- 设置菜单（右键菜单栏项或面板“⋯”）加“风格 / Style”“语言 / Language”“外观”三个子菜单，NSUserDefaults 键 Style / Language / Appearance，
  改了立即生效：换风格时面板、桌面窗口（尺寸随风格变，左上角不动）、菜单栏文字和宽度一起换；换语言时重建菜单、引擎清空上次模型整体重发。
- **中文衬线**：New York 没有中文字形，系统默认回退到苹方（无衬线），中英混排不协调。在衬线字体描述符上加 `NSFontCascadeListAttribute`
  = [Songti SC]（STSongti-SC-Regular / Bold），中英都是衬线。预览图 *-zh.png 对照后采用。代价：宋体的全角标点占满一个字宽。
- **摘要文字**：CATextLayer 不给中文换行（整句一行被截断），改为用 AppKit 把富文本排版画进一张位图，作为图层内容（流式出现的遮罩照常工作）。
- **里程表数字**：每位一个条带，内容是 0–9 竖排的字形遮罩（灰度 + alpha，按字体和字号缓存，与颜色无关；条带本身是纯色图层），
  颜色变化不用重画字形；滚动用 CASpringAnimation。缓存不清理（图层直接引用这些图像），三套风格合计十几张小遮罩。
- **回弹曲线**：UI Moments（https://github.com/guanmo-ai/ui-moments，MIT 许可）的按压参数是按下 45 ms 透明度到 0.78、松开 cubic-bezier(.2,.9,.34,1.16)。
  objc2 的 msg_send 不方便调用无名参数的 `functionWithControlPoints::::`，原生用 CASpringAnimation（stiffness 320、damping 24、mass 1）近似：约 0.3 秒、轻微过冲。
  按压时长 45 ms 直接采用。只借用了动效名称和这组参数，没有复制它的代码。
- **场的点阵**：在视图自己的后备缓冲里每次数据更新整片重画（按颜色/大小分 4 桶，每桶一次 fill）；“风”是一条对角线 CAGradientLayer 带，
  中心从区域左上平移到右下（600 ms），模型位置停在区域外，不常驻。
- **菜单栏**：三种排版（仪器 `✻ 010% | 48°`、场 `✻ ⣤ 10%  48°`、来信 `✻ 10% · 48°`），纯文字、固定宽度、不做动画；
  ✻ 和盲文点字直接指定字体（Zapf Dingbats、Apple Braille），省掉每次重绘时的字体回退查找。
- 没实现的 HTML 稿动效：纸张展开、潮汐前沿、骨架屏扫光、点阵逐点放大（理由见 spec 第 9 节）。
- 测量用：`MACMON_STYLE_CYCLE=N`（每 2 秒换一次风格，不保存）。

## D-039 2026-12-01 三套风格的实测与取舍
全程锁屏、显示器关（09:41 起），按 D-027 用测量模式；亮屏解锁时的数值未验证。详见 progress.md。
- 面板关闭（桌面窗口强制可见）CPU 在 0.47–0.56% 之间，测量噪声约 ±0.1 个百分点（同一配置关掉动画反而测到 0.615%）；
  改版前同口径 0.44–0.50%。三套都贴着 0.5% 预算，「场」略高（桌面窗口每次更新整片重画点阵）。做过的优化：菜单栏字形直接指定字体。
- 面板打开峰值 29.9–31.9 MB（预算 30），常驻 22.6–23.6 MB。峰值机制同 D-029：每次重绘 CoreAnimation 的第二块后备缓冲（约 3.3 MB）被重新弄脏。
  比改版前（27.9–29.1）高约 2 MB：面板变宽变高（340 pt）+ 字形遮罩和摘要位图（CG Image 约 1.1–1.3 MB）。毛玻璃对峰值没有可测影响（锁屏下）。
  做过的优化：字形改为与颜色无关的灰度遮罩（避免每种颜色一份）。仍超标，如实报告。
- 来回切换风格 30 次：结束后 footprint 回到 27.9 MB（切换中 33 MB），leaks 0；切换过程中峰值 40 MB（新旧图层树短暂并存）。

## D-040 2026-12-01 数据区材质：同材质的第二层玻璃；材质方案测量
用户反馈数据区的白/黑实色底“像一块不透明的板子贴在玻璃上”。改法（HTML 稿和原生同步）：
- 数据区不再用实色：半透明色调（浅色白 α0.42、深色黑 α0.26）+ 上亮下暗的 1 px 渐变内描边 + 上沿 4 pt 极淡内阴影（`theme::glass`）；
  “场”的读数底是从中心渐隐到 0 的径向柔光（`theme::soft_glow`，渐隐在半径约 2/3 处结束，避免出现方框边）；“仪器”的格线是发丝线 + 一条极淡高光；
  “来信”只给摘要区和明细加一层；圆角同心（外 16、离边 10、内 6）；系统“降低透明度”时外层和数据区都不透明，只留明度差和描边。
- 浅色模式次要文字加深到 #5C5B55、三级 #8E8B84：正文对比度在最暗/最亮壁纸下都 ≥ 8.8:1，次要文字在数据区里 ≥ 4.5:1（外层最暗壁纸处 3.6:1）。
- 文字用系统语义色（labelColor 等）获得 vibrancy：没有做。自绘视图要获得 vibrancy 需要 allowsVibrancy，它会把整块内容（包括陶土橙）一起做活力混合，
  违背“陶土橙保持固定颜色”；拆成两层视图的代价大，暂不做，颜色仍用暖色 token。
- 颗粒噪点（可选）没做：面板峰值已超预算。
- 材质方案 A/B/C/D 和 E 都已实现，可用 `--bench-material` / `scripts/bench_material.sh` 测（docs/design/material-bench.md）。
  全程锁屏，WindowServer/GPU 数据不可用；暂定面板和桌面窗口都用 A（唯一不增加合成工作的方案），亮屏后按测量结果再定。
- D（桌面窗口静态预模糊）：首版峰值 207 MB；改为 ImageIO 缩略图 + Core Image 软件渲染后，用户当前的 6K HEIC 壁纸（无内嵌缩略图）
  仍被整张解码，峰值 118 MB，超预算，不选。HEIF 解码器不理会 kCGImageSourceSubsampleFactor。子进程解码要写临时文件，留给用户决定。
- 测量时发现材质测量和 Core Image 测试期间试过一次 `osascript … System Events`（查壁纸），它卡在权限确认上，已立即结束，没有再用。

## D-041 2026-12-01 材质方案定为 A
用户确认现在无法保持亮屏解锁，跳过亮屏材质测量。面板和桌面窗口三套风格默认都用方案 A（数据区半透明色调 + 渐变描边，零额外模糊）；
B、C、D 保留为可切换选项（NSUserDefaults 键 Material 或环境变量 MACMON_MATERIAL）；E（只重绘变化区域）保持默认开启。
理由：A 是唯一不增加合成工作的方案，而面板打开峰值已超预算；B/C 的 WindowServer/GPU 代价没有亮屏数据；D 在用户当前 HEIC 壁纸下解码峰值 118 MB。
亮屏复测命令保留在 material-bench.md 第 5 节。
- 补充（D-039）：又试了一轮低风险优化——面板后备图层 drawsAsynchronously：峰值 29.2 / 31.2 MB，对照 30.0 / 30.7 MB，差别在噪声内，未采用。
  摘要位图约 0.2–0.3 MB，按需释放收益太小。面板打开峰值超 30 MB 如实记录，不降标准；根因（每次重绘时第二块后备缓冲被弄脏）需要把所有每秒变化的文字移到图层，改动大，未做。

## D-042 2026-12-01 点菜单栏项面板不出现；设置菜单标题单语
- 现象：左键点菜单栏项，日志显示 `panel open`、`isVisible = true`，但 CGWindowList 里面板窗口不在屏幕上。
- 根因：面板是 NSPanel，默认 `hidesOnDeactivate = YES`。D-034 去掉 NonactivatingPanel 后，本程序（accessory，从不激活）一直处于非活动状态，窗口服务器不显示面板。之前的测量都用 `--ui-open-panel`，没有走真实点击，所以没发现。
- 修正：`setHidesOnDeactivate(false)`。用户在实机上确认点击后面板出现。
- 设置菜单的“风格 / Style”“语言 / Language”改成只用当前界面语言；语言子菜单的选项也按当前语言写（英文：Simplified Chinese / English；中文：简体中文 / 英文）。
- `MACMON_TRACE=1` 时记录菜单栏项点击、面板打开位置和关闭原因。

## D-043 2026-12-01 可选模块、桌面窗口排版引擎、透明度滑块
用户反馈（派发方转述）：两个窗口要能调透明度；桌面窗口要能换排版；菜单栏数据要能增删，并且每个数字要能看出属于哪个模块。
- 模块固定 8 个、固定顺序（`modules.rs`：CPU、内存、温度、GPU、网速、电池、功耗、磁盘），设置里存位集合（MenuModules、WidgetModules）。
  0.1 的 MenuShowCPU/MenuShowTemp 在没有新键时迁移。菜单栏可以全不选（只剩 ✻），桌面窗口至少一个。
- 采集跟着显示走：`scheduler::interval` 看菜单栏和（可见的）桌面窗口选了哪些模块；GPU、功耗、网速按刷新间隔，电池 30 秒、卷 60 秒。
  默认组合和 0.1 采的一样（桌面窗口不再采用不到的卷容量）。
- 桌面窗口：`theme/widget.rs` 一个渲染器 + 纯函数 `plan(排版, 模块, 风格尺寸)`，4 种排版（卡片/横条/竖列/网格）× 3 风格，
  风格只决定“主读数/小格/行”怎么画。卡片默认尺寸和 0.1 一样（仪器 284×122、场 290×134、来信 290×128）。
  只有卡片的主读数有动画部件（里程表、指针、风）；其他排版纯静态，只重画变了的格子。换排版/模块时左上角不动、拉回屏幕内，已保存的位置跟着更新。
- 透明度：滑块 0–100，只作用于底色（外层色调、数据区色调、场的柔光），不用 window.alphaValue。
  外层：0→0、50→0.1 的色调、100→0.96；数据区：0–50 线性淡出到 0，50 以上保持（外层变实后数据区明度差不变）。
  菜单里是 NSSlider 视图，拖动实时生效，停 0.4 秒后保存；“降低透明度”时禁用。

## D-044 2026-12-01 面板打开时 NET 和进程是“—”
现象：用户截图里面板的 NET 是“—”加一个灰框（骨架），PROC 只有“—”。
原因：不是数据源缺失。桌面窗口不可见时网速不采；面板一打开，网速第一次只建基线，要等 2 秒；进程列表是异步 ps，第一轮只启动，5 秒后才取结果。
修正：采集项刚建基线时（`run_job` 返回“只建了基线”），调度器把它标成下一次触发就到期，运行时把定时器的下一次触发提前到 0.8 秒后（之后恢复正常周期）。
同一项连续两次只建基线就不再补采，避免某项永远没值时高频唤醒。实测面板打开 1.5 秒时 NET、PROC 都已有值。

## D-045 2026-12-01 菜单栏：画成图、三种样式、几何居中的分隔
- 竖线“|”不居中：原来是文字 “ | ”，字形本身的左右留白不对称，又夹在宽度不同的两段之间。改为自绘：
  组宽取整、组间距取偶数，分隔物中心落在整点上，左右空隙严格相等（单元测试 `dividers_are_centered_between_groups`），
  竖线宽 1 物理像素、高度为菜单栏一半、垂直居中；`--render-preview` 生成菜单栏预览时按像素检查竖线所在列和两侧空白、上下留白相等。
- 三种样式：上下叠放（默认，等宽大写小标签 + 等宽数字，单位小一号，标签列和数值列互相居中，两行整体按大写字高垂直居中）、
  图标（自绘单色图标，和 ✻ 同一套线条）、极简（单字母前缀，中间的点也是自绘、在两组正中）。
- 实现：NSImage 的绘制回调（`imageWithSize:flipped:drawingHandler:`），系统按菜单栏当前外观（深/浅）调用，换壁纸或外观不用我们重画；
  只在数值变化时（最快 2 秒）换图；宽度按“最宽值”固定，只在模块或样式改变时变；组按实际宽度排、整行在固定宽度里居中。
  阈值色只给数值：CPU 和温度跟温度/热状态，内存跟内存压力，电池放电 <20%/<10%。
- 实测（亮屏、未锁屏、接电源，60 秒，面板关、桌面窗口开）：默认（CPU + 温度，叠放）mac-monitor 0.443%、唤醒 1.08/s、footprint 19 MB（峰值 20）；
  MenuBarAgent 0.157%，同期无本程序时 0.245% / 0.153%：差值在噪声内，没有可测的增加。
  8 个模块全开：叠放 0.727%、图标 0.735%，footprint 22–23 MB（峰值 25–27），MenuBarAgent 0.140–0.153%。全开超出 0.5% 预算，如实记录；
  多出来的主要是 GPU、功耗、网速、电池、卷的采集，菜单栏重画本身每 3 秒一次。

## D-046 2026-12-01 桌面窗口里程表“00⁵ 下面挂一道横”
没能在本机复现。代码检查：每一位数字是一条 0–9 的字形条带，滚动用回弹动画（时长截到 0.45 秒），动画结束后显示模型位置。
推测：桌面窗口在桌面层级，动画进行中窗口被遮挡、显示器睡眠或换桌面空间时，窗口服务器停在动画中途的一帧（半个“5”+ 下一位“6/7”的顶边）。
修正（防御性）：滚动放在带完成回调的事务里，结束时清掉动画并把每一位重新钉到模型位置（再提交一次）；不动画的同步（重新可见、换外观）先清掉所有残留动画。
需要用户在实机上看是否还出现。

## D-047 2026-12-01 明细名称与数值重叠、依据行截断
- 明细原来固定两列，每列半宽；名称加数值超出半列时互相压住（用户实机截图：磁盘的 “Macintosh HD” 和 “134 GB / 494 GB”）。改为先量：每行“名称 + 10pt + 数值”都放得下才用两列，否则一行一项；布局高度和绘制共用 `detail_two_col`/`detail_lines`。
- 摘要依据原来单行画，长了被裁掉；改为按宽度换行（`basis_h`/`draw_basis`），面板高度随之变化。
- 仪器风格明细文字离玻璃边只有约 3pt，改为玻璃内 12pt（与另两套一致）。
- 预览新增 `*-panel-dark-*-disk-basis.png`（展开磁盘并显示依据），之前的预览只展开内存、不显示依据，所以没发现。
