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
