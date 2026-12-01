//! 数值格式化（纯函数）。缺值统一显示“—”。

pub const DASH: &str = "—";

/// 整数百分比，0–100 截断。
pub fn percent(v: Option<f64>) -> String {
    match v {
        Some(x) if x.is_finite() => format!("{}%", x.clamp(0.0, 100.0).round() as i64),
        _ => DASH.into(),
    }
}

fn scaled(v: f64, base: f64, units: &[&str]) -> String {
    let mut x = v.max(0.0);
    let mut i = 0;
    while x >= base * 0.9995 && i + 1 < units.len() {
        x /= base;
        i += 1;
    }
    // 三位有效数字左右：<10 保留 1 位小数（GB 以上保留 2 位），否则取整。
    if i == 0 {
        format!("{} {}", x.round() as i64, units[i])
    } else if x < 10.0 {
        let d = if i >= 3 { 2 } else { 1 };
        format!("{:.*} {}", d, x, units[i])
    } else if x < 100.0 {
        format!("{:.1} {}", x, units[i])
    } else {
        format!("{} {}", x.round() as i64, units[i])
    }
}

/// 内存用二进制单位（与活动监视器一致，显示为 GB）。
pub fn mem_bytes(v: u64) -> String {
    scaled(v as f64, 1024.0, &["B", "KB", "MB", "GB", "TB"])
}

/// 磁盘容量用十进制单位（与访达一致）。
pub fn disk_bytes(v: u64) -> String {
    scaled(v as f64, 1000.0, &["B", "KB", "MB", "GB", "TB"])
}

/// 网速，十进制，字节/秒。
pub fn rate(v: Option<f64>) -> String {
    match v {
        Some(x) if x.is_finite() => format!("{}/s", scaled(x, 1000.0, &["B", "KB", "MB", "GB"])),
        _ => DASH.into(),
    }
}

/// 负载，保留两位小数。
pub fn load(v: Option<[f64; 3]>) -> String {
    match v {
        Some([a, b, c]) => format!("{a:.2}  {b:.2}  {c:.2}"),
        None => DASH.into(),
    }
}

/// 菜单栏的温度：整数度，“48°”；缺值“—”。
pub fn temp_short(v: Option<f64>) -> String {
    match v {
        Some(x) if x.is_finite() => format!("{}°", x.round() as i64),
        _ => DASH.into(),
    }
}

/// 面板里的温度：“48 °C”。
pub fn temp(v: Option<f64>) -> String {
    match v {
        Some(x) if x.is_finite() => format!("{} °C", x.round() as i64),
        _ => DASH.into(),
    }
}

/// 功率，一位小数：“3.4 W”。
pub fn watts(v: Option<f64>) -> String {
    match v {
        Some(x) if x.is_finite() => format!("{x:.1} W"),
        _ => DASH.into(),
    }
}

/// 分钟数 → “2:05”（小时:分）。
pub fn hm(minutes: i64) -> String {
    format!("{}:{:02}", minutes / 60, minutes % 60)
}

/// 菜单栏显示哪些指标（设置里可选，至少一项）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuItems {
    pub cpu: bool,
    pub temp: bool,
}

impl Default for MenuItems {
    fn default() -> Self {
        MenuItems { cpu: true, temp: true }
    }
}

/// 菜单栏文字：“CPU 12%  48°”。
/// 百分比和温度左侧用数字等宽空格（U+2007）补齐到 4 个字符，宽度固定、文字不左右跳。
/// 两项都关时按都开处理（设置层面也不允许全关）。
pub fn menu_title_with(cpu: Option<f64>, temp: Option<f64>, items: MenuItems) -> String {
    let p = format!("{:\u{2007}>4}", percent(cpu));
    let t = format!("{:\u{2007}>4}", temp_short(temp));
    match (items.cpu, items.temp) {
        (true, false) => format!("CPU {p}"),
        (false, true) => format!("CPU {t}"),
        _ => format!("CPU {p}  {t}"),
    }
}

#[cfg(test)]
pub fn menu_title(cpu: Option<f64>, temp: Option<f64>) -> String {
    menu_title_with(cpu, temp, MenuItems::default())
}

/// 计算固定宽度时用的最宽文本（随显示项变化，设置变了要重算宽度）。
pub fn menu_widest(items: MenuItems) -> String {
    menu_title_with(Some(100.0), Some(100.0), items)
}

#[cfg(test)]
pub const MENU_TITLE_WIDEST: &str = "CPU 100%  100°";

/// 0–1 的比例，量化到 1/200，用于判断条形图是否需要重绘。
pub fn fraction(part: u64, total: u64) -> u16 {
    if total == 0 {
        return 0;
    }
    ((part.min(total) as f64 / total as f64) * 200.0).round() as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_rounds_and_clamps() {
        assert_eq!(percent(Some(12.4)), "12%");
        assert_eq!(percent(Some(12.5)), "13%");
        assert_eq!(percent(Some(-3.0)), "0%");
        assert_eq!(percent(Some(100.4)), "100%");
        assert_eq!(percent(Some(f64::NAN)), DASH);
        assert_eq!(percent(None), DASH);
    }

    #[test]
    fn mem_uses_binary_units() {
        assert_eq!(mem_bytes(0), "0 B");
        assert_eq!(mem_bytes(1023), "1023 B");
        assert_eq!(mem_bytes(1024), "1.0 KB");
        assert_eq!(mem_bytes(16 * 1024 * 1024 * 1024), "16.0 GB");
        assert_eq!(mem_bytes(10_500_000_000), "9.78 GB");
        assert_eq!(mem_bytes(512 * 1024 * 1024), "512 MB");
    }

    #[test]
    fn disk_uses_decimal_units() {
        assert_eq!(disk_bytes(494_384_795_648), "494 GB");
        assert_eq!(disk_bytes(1_000_000_000_000), "1.00 TB");
        assert_eq!(disk_bytes(52_300_000_000), "52.3 GB");
        assert_eq!(disk_bytes(999_600_000), "1.00 GB", "接近进位时进到下一单位");
    }

    #[test]
    fn rate_format() {
        assert_eq!(rate(Some(0.0)), "0 B/s");
        assert_eq!(rate(Some(1234.0)), "1.2 KB/s");
        assert_eq!(rate(Some(56_789.0)), "56.8 KB/s");
        assert_eq!(rate(Some(3_400_000.0)), "3.4 MB/s");
        assert_eq!(rate(None), DASH);
        assert_eq!(rate(Some(f64::INFINITY)), DASH);
    }

    #[test]
    fn menu_title_and_widest() {
        let f = '\u{2007}';
        assert_eq!(menu_title(Some(7.2), Some(48.4)), format!("CPU {f}{f}7%  {f}48°"));
        assert_eq!(menu_title(Some(42.0), None), format!("CPU {f}42%  {f}{f}{f}—"));
        assert_eq!(menu_title(None, None), format!("CPU {f}{f}{f}—  {f}{f}{f}—"));
        assert_eq!(menu_title(Some(100.0), Some(99.6)), MENU_TITLE_WIDEST);
        // 所有可能的文本字符数相同（宽度固定的前提）。
        let n = MENU_TITLE_WIDEST.chars().count();
        for (c, t) in [(Some(0.0), Some(10.0)), (None, Some(120.0)), (Some(55.0), None)] {
            assert_eq!(menu_title(c, t).chars().count(), n);
        }
    }

    #[test]
    fn menu_items_subsets() {
        let f = '\u{2007}';
        let only_cpu = MenuItems { cpu: true, temp: false };
        let only_temp = MenuItems { cpu: false, temp: true };
        assert_eq!(menu_title_with(Some(5.0), Some(48.0), only_cpu), format!("CPU {f}{f}5%"));
        assert_eq!(menu_title_with(Some(5.0), Some(48.0), only_temp), format!("CPU {f}48°"));
        assert_eq!(menu_widest(only_cpu), "CPU 100%");
        assert_eq!(menu_widest(MenuItems { cpu: false, temp: false }), MENU_TITLE_WIDEST);
    }

    #[test]
    fn temps_watts_minutes() {
        assert_eq!(temp_short(Some(47.5)), "48°");
        assert_eq!(temp_short(None), DASH);
        assert_eq!(temp(Some(71.7)), "72 °C");
        assert_eq!(temp(Some(f64::NAN)), DASH);
        assert_eq!(watts(Some(0.857)), "0.9 W");
        assert_eq!(watts(Some(-4.475)), "-4.5 W");
        assert_eq!(watts(None), DASH);
        assert_eq!(hm(125), "2:05");
        assert_eq!(hm(0), "0:00");
    }

    #[test]
    fn fraction_quantized() {
        assert_eq!(fraction(1, 2), 100);
        assert_eq!(fraction(5, 0), 0);
        assert_eq!(fraction(10, 5), 200);
        assert_eq!(load(Some([1.234, 0.5, 0.0])), "1.23  0.50  0.00");
    }
}
