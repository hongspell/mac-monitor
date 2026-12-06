//! 设置（NSUserDefaults）：菜单栏显示项和样式、桌面窗口开关/排版/模块/位置、刷新间隔、透明度。
//! 打包成 .app 后域是 Bundle ID（local.macmonitor）；直接运行可执行文件时域是 mac-monitor。

use objc2_foundation::{NSString, NSUserDefaults};

use crate::modules::Mods;
use crate::scheduler::{REFRESH_DEFAULT, sanitize_refresh};

// 0.1 的两个开关，只在没有 MenuModules 时读（迁移）。
const K_MENU_CPU: &str = "MenuShowCPU";
const K_MENU_TEMP: &str = "MenuShowTemp";
const K_MENU_MODS: &str = "MenuModules";
const K_MENU_STYLE: &str = "MenuBarStyle";
const K_MENU_STAR: &str = "MenuBarMark";
const K_SUMMARY: &str = "PanelSummary";
const K_DESKTOP: &str = "DesktopEnabled";
const K_DESK_LAYOUT: &str = "WidgetLayout";
const K_DESK_MODS: &str = "WidgetModules";
const K_PANEL_OPACITY: &str = "PanelOpacity";
const K_DESK_OPACITY: &str = "WidgetOpacity";
const K_REFRESH: &str = "RefreshSeconds";
const K_TEMP_WARN: &str = "TempWarnC";
const K_STYLE: &str = "Style";
const K_LANG: &str = "Language";
const K_APPEARANCE: &str = "Appearance";
const K_DESKTOP_X: &str = "DesktopWindowX";
const K_DESKTOP_Y: &str = "DesktopWindowY";

/// 透明度滑块的默认值：和 0.1 的观感一样（毛玻璃满强度 + 原来的色调，见 theme::OPACITY_KNEE）。
pub const OPACITY_DEFAULT: u8 = crate::ui::theme::OPACITY_KNEE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// 菜单栏显示的模块；可以全不选（只剩 ✻）。
    pub menu: Mods,
    /// 菜单栏样式：0 上下叠放、1 图标、2 极简（ui::theme::menubar::MenuStyle）。
    pub menu_style: u8,
    /// 菜单栏最左边的 ✻ 平时画不画（默认不画；全不选或有告警时照样出现）。
    pub menu_star: bool,
    /// 面板顶上的文字摘要画不画（默认不画；“来信”风格不受影响）。
    pub summary: bool,
    pub desktop: bool,
    /// 桌面窗口排版：0 卡片、1 横条、2 竖列、3 网格（ui::theme::widget::Layout）。
    pub desk_layout: u8,
    /// 桌面窗口显示的模块，至少一个。
    pub desk_mods: Mods,
    /// 背景透明度滑块 0–100（只作用于底色，文字和图形不变）。
    pub panel_opacity: u8,
    pub desk_opacity: u8,
    pub refresh: u8,
    /// CPU 温度告警线，°C：75、85（默认）、95；危急线比它高 10（store::Limits）。
    pub temp_warn: u8,
    /// 界面风格：0 仪器、1 场、2 来信（ui::theme::Style）。
    pub style: u8,
    /// 语言：0 跟随系统、1 简体中文、2 English（i18n::LangPref）。
    pub lang: u8,
    /// 外观：0 跟随系统、1 浅色、2 深色。
    pub appearance: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            menu: Mods::menu_default(),
            menu_style: 0,
            menu_star: false,
            summary: false,
            desktop: true,
            desk_layout: 0,
            desk_mods: Mods::desk_default(),
            panel_opacity: OPACITY_DEFAULT,
            desk_opacity: OPACITY_DEFAULT,
            refresh: REFRESH_DEFAULT,
            temp_warn: crate::store::TEMP_WARN_DEFAULT,
            style: 0,
            lang: 0,
            appearance: 0,
        }
    }
}

impl Settings {
    /// 桌面窗口至少一个模块；刷新间隔只取 3、5、10；其他越界值回默认。
    pub fn sanitized(mut self) -> Settings {
        self.menu = self.menu.sanitized();
        self.desk_mods = self.desk_mods.sanitized();
        if self.desk_mods.is_empty() {
            self.desk_mods = Mods::desk_default();
        }
        self.refresh = sanitize_refresh(i64::from(self.refresh));
        self.temp_warn = crate::store::sanitize_temp_warn(i64::from(self.temp_warn));
        for v in [
            &mut self.style,
            &mut self.lang,
            &mut self.appearance,
            &mut self.menu_style,
        ] {
            if *v > 2 {
                *v = 0;
            }
        }
        if self.desk_layout > 3 {
            self.desk_layout = 0;
        }
        self.panel_opacity = self.panel_opacity.min(100);
        self.desk_opacity = self.desk_opacity.min(100);
        self
    }
}

fn key(k: &str) -> objc2::rc::Retained<NSString> {
    NSString::from_str(k)
}

fn has(d: &NSUserDefaults, k: &str) -> bool {
    d.objectForKey(&key(k)).is_some()
}

fn get_bool(d: &NSUserDefaults, k: &str, default: bool) -> bool {
    if has(d, k) {
        d.boolForKey(&key(k))
    } else {
        default
    }
}

fn get_int(d: &NSUserDefaults, k: &str, max: isize, default: u8) -> u8 {
    if has(d, k) {
        u8::try_from(d.integerForKey(&key(k)).clamp(0, max)).unwrap_or(default)
    } else {
        default
    }
}

fn get_mods(d: &NSUserDefaults, k: &str) -> Option<Mods> {
    has(d, k).then(|| Mods(u16::try_from(d.integerForKey(&key(k)).clamp(0, 0xFFFF)).unwrap_or(0)))
}

pub fn load_from(d: &NSUserDefaults) -> Settings {
    let def = Settings::default();
    let refresh = if has(d, K_REFRESH) {
        sanitize_refresh(d.integerForKey(&key(K_REFRESH)) as i64)
    } else {
        def.refresh
    };
    let menu = get_mods(d, K_MENU_MODS).unwrap_or_else(|| {
        // 0.1 的设置：两个开关（当时至少开一个）。
        let (c, t) = (
            get_bool(d, K_MENU_CPU, true),
            get_bool(d, K_MENU_TEMP, true),
        );
        let mut m = Mods::NONE;
        if c || !t {
            m = m.toggled(crate::modules::Module::Cpu);
        }
        if t || !c {
            m = m.toggled(crate::modules::Module::Temp);
        }
        m
    });
    Settings {
        menu,
        menu_style: get_int(d, K_MENU_STYLE, 2, 0),
        menu_star: get_bool(d, K_MENU_STAR, def.menu_star),
        summary: get_bool(d, K_SUMMARY, def.summary),
        desktop: get_bool(d, K_DESKTOP, def.desktop),
        desk_layout: get_int(d, K_DESK_LAYOUT, 3, 0),
        desk_mods: get_mods(d, K_DESK_MODS).unwrap_or(def.desk_mods),
        panel_opacity: get_int(d, K_PANEL_OPACITY, 100, OPACITY_DEFAULT),
        desk_opacity: get_int(d, K_DESK_OPACITY, 100, OPACITY_DEFAULT),
        refresh,
        temp_warn: get_int(d, K_TEMP_WARN, 120, crate::store::TEMP_WARN_DEFAULT),
        style: get_int(d, K_STYLE, 2, 0),
        lang: get_int(d, K_LANG, 2, 0),
        appearance: get_int(d, K_APPEARANCE, 2, 0),
    }
    .sanitized()
}

pub fn save_to(d: &NSUserDefaults, s: &Settings) {
    let int = |k: &str, v: isize| d.setInteger_forKey(v, &key(k));
    int(K_MENU_MODS, s.menu.0 as isize);
    int(K_MENU_STYLE, isize::from(s.menu_style));
    d.setBool_forKey(s.menu_star, &key(K_MENU_STAR));
    d.setBool_forKey(s.summary, &key(K_SUMMARY));
    d.setBool_forKey(s.desktop, &key(K_DESKTOP));
    int(K_DESK_LAYOUT, isize::from(s.desk_layout));
    int(K_DESK_MODS, s.desk_mods.0 as isize);
    int(K_PANEL_OPACITY, isize::from(s.panel_opacity));
    int(K_DESK_OPACITY, isize::from(s.desk_opacity));
    int(K_REFRESH, isize::from(s.refresh));
    int(K_TEMP_WARN, isize::from(s.temp_warn));
    int(K_STYLE, isize::from(s.style));
    int(K_LANG, isize::from(s.lang));
    int(K_APPEARANCE, isize::from(s.appearance));
}

pub fn load() -> Settings {
    load_from(&NSUserDefaults::standardUserDefaults())
}

pub fn save(s: &Settings) {
    save_to(&NSUserDefaults::standardUserDefaults(), s);
}

/// 开发/测量用的隐藏设置：数据区材质方案（A/B/C/D），没有菜单项。
pub fn material() -> Option<String> {
    let d = NSUserDefaults::standardUserDefaults();
    d.stringForKey(&key("Material")).map(|s| s.to_string())
}

pub fn desktop_origin() -> Option<(f64, f64)> {
    let d = NSUserDefaults::standardUserDefaults();
    if !has(&d, K_DESKTOP_X) || !has(&d, K_DESKTOP_Y) {
        return None;
    }
    let (x, y) = (
        d.doubleForKey(&key(K_DESKTOP_X)),
        d.doubleForKey(&key(K_DESKTOP_Y)),
    );
    (x.is_finite() && y.is_finite()).then_some((x, y))
}

pub fn save_desktop_origin(x: f64, y: f64) {
    let d = NSUserDefaults::standardUserDefaults();
    d.setDouble_forKey(x, &key(K_DESKTOP_X));
    d.setDouble_forKey(y, &key(K_DESKTOP_Y));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::Module;
    use objc2::AnyThread;

    #[test]
    fn sanitize_fixes_out_of_range_values() {
        let s = Settings {
            menu: Mods(0xFFFF),
            menu_style: 7,
            menu_star: true,
            summary: true,
            desktop: false,
            desk_layout: 9,
            desk_mods: Mods::NONE,
            panel_opacity: 250,
            desk_opacity: 0,
            refresh: 1,
            temp_warn: 60,
            style: 9,
            lang: 1,
            appearance: 2,
        }
        .sanitized();
        assert_eq!((s.style, s.lang, s.appearance), (0, 1, 2));
        assert_eq!((s.menu_style, s.desk_layout), (0, 0));
        assert_eq!(s.menu.len(), 8);
        assert_eq!(s.desk_mods, Mods::desk_default(), "桌面窗口至少一个模块");
        assert_eq!((s.panel_opacity, s.desk_opacity), (100, 0));
        assert_eq!(s.refresh, 3);
        assert_eq!(s.temp_warn, 85, "不在可选值里的回默认");
        let ok = Settings {
            menu: Mods::NONE,
            ..Settings::default()
        };
        assert_eq!(ok.sanitized(), ok, "菜单栏可以全不选");
    }

    #[test]
    #[ignore = "写真实的 NSUserDefaults（独立的测试域，结束时删掉）"]
    fn roundtrip_in_suite() {
        let name = NSString::from_str("mac-monitor.selftest");
        let Some(d) = NSUserDefaults::initWithSuiteName(NSUserDefaults::alloc(), Some(&name))
        else {
            panic!("建不了测试域");
        };
        d.removePersistentDomainForName(&name);
        assert_eq!(load_from(&d), Settings::default(), "空域给默认值");
        // 0.1 的设置迁移：只开了温度。
        d.setBool_forKey(false, &key(K_MENU_CPU));
        assert_eq!(load_from(&d).menu, Mods::of(&[Module::Temp]));
        let s = Settings {
            menu: Mods::of(&[Module::Gpu, Module::Net]),
            menu_style: 1,
            menu_star: true,
            summary: true,
            desktop: false,
            desk_layout: 3,
            desk_mods: Mods::of(&[Module::Disk]),
            panel_opacity: 10,
            desk_opacity: 90,
            refresh: 10,
            temp_warn: 95,
            style: 1,
            lang: 1,
            appearance: 2,
        };
        save_to(&d, &s);
        assert_eq!(load_from(&d), s);
        d.setInteger_forKey(7, &key(K_REFRESH));
        assert_eq!(load_from(&d).refresh, 3, "非法值回默认");
        d.removePersistentDomainForName(&name);
    }
}
