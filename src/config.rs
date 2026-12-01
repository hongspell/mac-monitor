//! 设置（NSUserDefaults）：菜单栏显示项、桌面窗口开关、刷新间隔、桌面窗口位置。
//! 打包成 .app 后域是 Bundle ID（local.macmonitor）；直接运行可执行文件时域是 mac-monitor。

use objc2_foundation::{NSString, NSUserDefaults};

use crate::format::MenuItems;
use crate::scheduler::{REFRESH_DEFAULT, sanitize_refresh};

const K_MENU_CPU: &str = "MenuShowCPU";
const K_MENU_TEMP: &str = "MenuShowTemp";
const K_DESKTOP: &str = "DesktopEnabled";
const K_REFRESH: &str = "RefreshSeconds";
const K_DESKTOP_X: &str = "DesktopWindowX";
const K_DESKTOP_Y: &str = "DesktopWindowY";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub menu: MenuItems,
    pub desktop: bool,
    pub refresh: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { menu: MenuItems::default(), desktop: true, refresh: REFRESH_DEFAULT }
    }
}

impl Settings {
    /// 菜单栏至少显示一项；刷新间隔只取 3、5、10。
    pub fn sanitized(mut self) -> Settings {
        if !self.menu.cpu && !self.menu.temp {
            self.menu = MenuItems::default();
        }
        self.refresh = sanitize_refresh(i64::from(self.refresh));
        self
    }
}

fn has(d: &NSUserDefaults, k: &str) -> bool {
    d.objectForKey(&NSString::from_str(k)).is_some()
}

fn get_bool(d: &NSUserDefaults, k: &str, default: bool) -> bool {
    if has(d, k) { d.boolForKey(&NSString::from_str(k)) } else { default }
}

pub fn load_from(d: &NSUserDefaults) -> Settings {
    let def = Settings::default();
    let refresh = if has(d, K_REFRESH) {
        sanitize_refresh(d.integerForKey(&NSString::from_str(K_REFRESH)) as i64)
    } else {
        def.refresh
    };
    Settings {
        menu: MenuItems { cpu: get_bool(d, K_MENU_CPU, def.menu.cpu), temp: get_bool(d, K_MENU_TEMP, def.menu.temp) },
        desktop: get_bool(d, K_DESKTOP, def.desktop),
        refresh,
    }
    .sanitized()
}

pub fn save_to(d: &NSUserDefaults, s: &Settings) {
    d.setBool_forKey(s.menu.cpu, &NSString::from_str(K_MENU_CPU));
    d.setBool_forKey(s.menu.temp, &NSString::from_str(K_MENU_TEMP));
    d.setBool_forKey(s.desktop, &NSString::from_str(K_DESKTOP));
    d.setInteger_forKey(isize::from(s.refresh), &NSString::from_str(K_REFRESH));
}

pub fn load() -> Settings {
    load_from(&NSUserDefaults::standardUserDefaults())
}

pub fn save(s: &Settings) {
    save_to(&NSUserDefaults::standardUserDefaults(), s);
}

pub fn desktop_origin() -> Option<(f64, f64)> {
    let d = NSUserDefaults::standardUserDefaults();
    if !has(&d, K_DESKTOP_X) || !has(&d, K_DESKTOP_Y) {
        return None;
    }
    let (x, y) = (d.doubleForKey(&NSString::from_str(K_DESKTOP_X)), d.doubleForKey(&NSString::from_str(K_DESKTOP_Y)));
    (x.is_finite() && y.is_finite()).then_some((x, y))
}

pub fn save_desktop_origin(x: f64, y: f64) {
    let d = NSUserDefaults::standardUserDefaults();
    d.setDouble_forKey(x, &NSString::from_str(K_DESKTOP_X));
    d.setDouble_forKey(y, &NSString::from_str(K_DESKTOP_Y));
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::AnyThread;

    #[test]
    fn sanitize_keeps_one_menu_item_and_valid_refresh() {
        let s = Settings { menu: MenuItems { cpu: false, temp: false }, desktop: false, refresh: 1 }.sanitized();
        assert_eq!(s.menu, MenuItems::default());
        assert_eq!(s.refresh, 3);
        assert!(!s.desktop);
        let ok = Settings { menu: MenuItems { cpu: false, temp: true }, desktop: true, refresh: 10 };
        assert_eq!(ok.sanitized(), ok);
    }

    #[test]
    #[ignore = "写真实的 NSUserDefaults（独立的测试域，结束时删掉）"]
    fn roundtrip_in_suite() {
        let name = NSString::from_str("mac-monitor.selftest");
        let Some(d) = NSUserDefaults::initWithSuiteName(NSUserDefaults::alloc(), Some(&name)) else {
            panic!("建不了测试域");
        };
        d.removePersistentDomainForName(&name);
        assert_eq!(load_from(&d), Settings::default(), "空域给默认值");
        let s = Settings { menu: MenuItems { cpu: true, temp: false }, desktop: false, refresh: 10 };
        save_to(&d, &s);
        assert_eq!(load_from(&d), s);
        d.setInteger_forKey(7, &NSString::from_str(K_REFRESH));
        assert_eq!(load_from(&d).refresh, 3, "非法值回默认");
        d.removePersistentDomainForName(&name);
    }
}
