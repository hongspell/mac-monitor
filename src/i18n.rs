//! 界面文字：简体中文和英文两张静态表（不用 .lproj/.strings）。以后加语言：在 `keys!` 里每行多一列，加一个 `Lang` 变体。
//! JSON 输出（--probe、--dump-once、--selftest）不翻译。

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    Zh,
    #[default]
    En,
}

/// 用户的语言设置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LangPref {
    #[default]
    System,
    Zh,
    En,
}

impl LangPref {
    pub fn from_u8(v: u8) -> LangPref {
        match v {
            1 => LangPref::Zh,
            2 => LangPref::En,
            _ => LangPref::System,
        }
    }
    #[cfg(test)]
    pub fn to_u8(self) -> u8 {
        match self {
            LangPref::System => 0,
            LangPref::Zh => 1,
            LangPref::En => 2,
        }
    }
    /// 跟随系统时用系统首选语言的第一项。
    pub fn resolve(self, system_first: Option<&str>) -> Lang {
        match self {
            LangPref::Zh => Lang::Zh,
            LangPref::En => Lang::En,
            LangPref::System => system_first.map_or(Lang::En, lang_from_tag),
        }
    }
}

/// `zh` 开头（zh-Hans、zh-Hant、zh-CN……）用中文，其余一律英文。
pub fn lang_from_tag(tag: &str) -> Lang {
    if tag.to_ascii_lowercase().starts_with("zh") {
        Lang::Zh
    } else {
        Lang::En
    }
}

/// `NSLocale.preferredLanguages` 的第一项。
pub fn system_language() -> Option<String> {
    let langs = objc2_foundation::NSLocale::preferredLanguages();
    langs.iter().next().map(|s| s.to_string())
}

macro_rules! keys {
    ($($k:ident => $zh:expr, $en:expr;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Key { $($k),* }
        #[cfg(test)]
        pub const ALL: &[Key] = &[$(Key::$k),*];
        const fn zh(k: Key) -> &'static str { match k { $(Key::$k => $zh),* } }
        const fn en(k: Key) -> &'static str { match k { $(Key::$k => $en),* } }
    };
}

keys! {
    Cpu => "CPU", "CPU";
    Memory => "内存", "Memory";
    Temp => "温度", "Temp";
    Network => "网络", "Network";
    Storage => "存储", "Storage";
    Battery => "电池", "Battery";
    Gpu => "GPU", "GPU";
    Processes => "进程", "Processes";
    PCores => "性能核", "P-cores";
    ECores => "能效核", "E-cores";
    UsedFmt => "已用 {}", "{} used";
    FreeOfFmt => "可用 {} / {}", "{} free / {}";
    Peak => "峰值", "Peak";
    PeakFmt => "峰值 {}", "peak {}";
    ChartSpan => "曲线", "Chart";
    LastFmt => "最近 {}", "last {}";
    SecsShortFmt => "{} 秒", "{} s";
    MinsShortFmt => "{} 分钟", "{} min";
    LeftFmt => "剩余 {}", "{} left";
    ChargingFullFmt => "充电中 · {} 充满", "Charging · full in {}";
    Charging => "充电中", "Charging";
    OnAc => "已接电源", "On power";
    OnBattery => "使用电池", "On battery";
    SystemPowerFmt => "整机 {}", "System {}";
    Total => "总量", "Total";
    App => "App", "App";
    Wired => "联动", "Wired";
    Compressed => "被压缩", "Compressed";
    Cached => "已缓存", "Cached";
    Swap => "交换", "Swap";
    Pressure => "压力", "Pressure";
    Available => "可用", "Available";
    Unused => "未使用", "Unused";
    CpuAvg => "CPU 平均", "CPU avg";
    Interface => "接口", "Interface";
    Read => "读取", "Read";
    Write => "写入", "Write";
    Health => "健康", "Health";
    Cycles => "循环", "Cycles";
    Power => "功率", "Power";
    Voltage => "电压", "Voltage";
    User => "用户", "User";
    System => "系统", "System";
    Load => "负载", "Load";
    Down => "下载", "Down";
    Up => "上传", "Up";
    ThNominal => "正常", "Nominal";
    ThFair => "偏高", "Fair";
    ThSerious => "严重（降频）", "Serious";
    ThCritical => "危急", "Critical";
    PrNormal => "正常", "Normal";
    PrWarning => "警告", "Warning";
    PrCritical => "严重", "Critical";
    HeadCalm => "一切平稳", "All calm";
    HeadBusy => "有点忙", "A bit busy";
    HeadWarn => "需要留意", "Worth a look";
    HeadCrit => "需要处理", "Needs attention";
    Collecting => "正在收集数据…", "Gathering data…";
    FromMac => "来自你的 Mac", "From your Mac";
    Signature => "— 你的 Mac", "— your Mac";
    PostScript => "附言", "P.S.";
    Basis => "依据", "Basis";
    BusiestFmt => "{} 用得最多：{} CPU，{} 内存。", "{} is busiest: {} CPU, {}.";
    MenuShow => "菜单栏显示", "Menu Bar Shows";
    OpacityDefault => "默认", "Default";
    MenuMark => "✻ 标记", "✻ Mark";
    PanelSummary => "面板文字摘要", "Panel Summary Text";
    MenuCrowded => "项目较多，刘海屏上可能被系统隐藏", "Many items: may be hidden beside the notch";
    ItemTip => "点击看详情，右键打开设置", "Click for details, right-click for settings";
    AppName => "Mac 监视器", "Mac Monitor";
    Charging2 => "充电中", "charging";
    DownWord => "下载", "down";
    UpWord => "上传", "up";
    MenuBarStyle => "菜单栏样式", "Menu Bar Style";
    MenuStacked => "上下叠放", "Stacked";
    MenuGlyph => "图标", "Glyph";
    MenuMinimal => "极简", "Minimal";
    ModCpu => "CPU 使用率", "CPU Usage";
    ModMem => "内存", "Memory";
    ModTemp => "CPU 温度", "CPU Temperature";
    ModGpu => "GPU 使用率", "GPU Usage";
    ModNet => "网速（下载/上传）", "Network (Down/Up)";
    ModBat => "电池", "Battery";
    ModPower => "整机功耗", "System Power";
    ModDisk => "磁盘已用", "Disk Used";
    WidgetLayout => "桌面窗口排版", "Widget Layout";
    LayoutCard => "卡片", "Card";
    LayoutStrip => "横条", "Strip";
    LayoutColumn => "竖列", "Column";
    LayoutGrid => "网格", "Grid";
    WidgetShows => "桌面窗口显示", "Widget Shows";
    PanelOpacity => "面板不透明度", "Panel Opacity";
    WidgetOpacity => "桌面窗口不透明度", "Widget Opacity";
    GpuSubFmt => "GPU {}", "GPU {}";
    ShowDesktop => "显示桌面窗口", "Show Desktop Widget";
    EditDesktop => "编辑桌面窗口位置", "Edit Widget Position";
    Refresh => "刷新间隔（面板关闭时）", "Refresh Interval (Panel Closed)";
    TempWarn => "温度告警线", "Temperature Alert";
    SecondsFmt => "{} 秒", "{} s";
    LaunchAtLogin => "登录时启动", "Launch at Login";
    LaunchPending => "登录时启动（待在系统设置里允许）", "Launch at Login (Allow in System Settings)";
    Style => "风格", "Style";
    StyleInstrument => "仪器", "Instrument";
    StyleField => "场", "Field";
    StyleLetter => "来信", "Correspondence";
    Language => "语言", "Language";
    LangZh => "简体中文", "Simplified Chinese";
    LangEn => "英文", "English";
    FollowSystem => "跟随系统", "Follow System";
    Appearance => "外观", "Appearance";
    Light => "浅色", "Light";
    Dark => "深色", "Dark";
    Uptime => "已开机", "Uptime";
    UptimeMenuFmt => "已开机 {}", "Uptime {}";
    UptimeDhFmt => "{} 天 {} 小时", "{}d {}h";
    UptimeHmFmt => "{} 小时 {} 分钟", "{}h {}m";
    KeepAwake => "保持亮屏", "Keep Screen On";
    AwakeOff => "关闭", "Off";
    AwakeForever => "直到手动关闭", "Until Turned Off";
    HoursShortFmt => "{} 小时", "{} h";
    CleanScreen => "清洁屏幕（按任意键或点击退出）", "Clean Screen (Any Key or Click to Exit)";
    Tools => "系统工具", "System Tools";
    ToolActivity => "活动监视器", "Activity Monitor";
    ToolDisk => "磁盘工具", "Disk Utility";
    ToolInfo => "系统信息", "System Information";
    ToolBattery => "电池设置…", "Battery Settings…";
    LowPower => "低电量模式", "Low Power Mode";
    LowPowerSetupTitle => "先创建一个快捷指令", "Create a shortcut first";
    LowPowerSetupBody => "切换低电量模式要通过系统的“快捷指令”。只需做一次：\n\n1. 打开“快捷指令”，新建一个快捷指令。\n2. 添加动作“设定低电量模式”，把“打开”改成“切换”。\n3. 把快捷指令命名为：{}\n\n之后再点这个菜单项就会直接切换。", "Low Power Mode is switched through the Shortcuts app. Do this once:\n\n1. Open Shortcuts and create a new shortcut.\n2. Add the action “Set Low Power Mode” and change “Turn” to “Toggle”.\n3. Name the shortcut: {}\n\nAfter that this menu item switches it directly.";
    LowPowerFailTitle => "没能切换低电量模式", "Could not switch Low Power Mode";
    LowPowerFailBody => "快捷指令“{}”运行失败。请在“快捷指令”里打开它，确认里面是“设定低电量模式”动作并能单独运行。", "The shortcut “{}” failed. Open it in Shortcuts and check that it contains “Set Low Power Mode” and runs on its own.";
    OpenShortcuts => "打开快捷指令", "Open Shortcuts";
    Cancel => "取消", "Cancel";
    On => "开", "On";
    Off => "关", "Off";
    ActAwake => "保持亮屏", "Awake";
    ActClean => "清洁屏幕", "Clean";
    ActActivity => "活动监视", "Activity";
    ActDisk => "磁盘工具", "Disks";
    ActInfo => "系统信息", "Sys Info";
    Quit => "退出 mac-monitor", "Quit mac-monitor";
}

pub fn t(lang: Lang, k: Key) -> &'static str {
    match lang {
        Lang::Zh => zh(k),
        Lang::En => en(k),
    }
}

/// 带 `{}` 占位的译文，按顺序替换。
pub fn tf(lang: Lang, k: Key, args: &[&str]) -> String {
    let mut out = String::new();
    let mut rest = t(lang, k);
    for a in args {
        match rest.split_once("{}") {
            Some((head, tail)) => {
                out.push_str(head);
                out.push_str(a);
                rest = tail;
            }
            None => break,
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_translated_in_both() {
        for k in ALL {
            assert!(!t(Lang::Zh, *k).trim().is_empty(), "{k:?} zh");
            assert!(!t(Lang::En, *k).trim().is_empty(), "{k:?} en");
            // 占位数一致，format 两种语言都能用同一组参数。
            assert_eq!(
                t(Lang::Zh, *k).matches("{}").count(),
                t(Lang::En, *k).matches("{}").count(),
                "{k:?}"
            );
        }
    }

    #[test]
    fn system_language_rule() {
        assert_eq!(lang_from_tag("zh-Hans-CN"), Lang::Zh);
        assert_eq!(lang_from_tag("zh-Hant"), Lang::Zh);
        assert_eq!(lang_from_tag("en-US"), Lang::En);
        assert_eq!(lang_from_tag("ja"), Lang::En);
        assert_eq!(LangPref::System.resolve(None), Lang::En);
        assert_eq!(LangPref::System.resolve(Some("zh-CN")), Lang::Zh);
        assert_eq!(LangPref::En.resolve(Some("zh-CN")), Lang::En);
        for v in 0..3 {
            assert_eq!(LangPref::from_u8(v).to_u8(), v);
        }
    }

    #[test]
    fn placeholders() {
        assert_eq!(tf(Lang::Zh, Key::LeftFmt, &["10:02"]), "剩余 10:02");
        assert_eq!(tf(Lang::En, Key::LeftFmt, &["10:02"]), "10:02 left");
        assert_eq!(
            tf(Lang::En, Key::BusiestFmt, &["Xcode", "23.4%", "1.79 GB"]),
            "Xcode is busiest: 23.4% CPU, 1.79 GB."
        );
    }
}
