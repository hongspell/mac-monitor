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

/// 紧凑网速：数字和单位分开，单位用一个字母（“1.2”“M/s”）；≥ 10 取整，最多 3 位数字。
pub fn rate_compact(v: Option<f64>) -> (String, &'static str) {
    let Some(mut x) = v.filter(|x| x.is_finite()).map(|x| x.max(0.0)) else {
        return (DASH.into(), "");
    };
    let units = ["B/s", "K/s", "M/s", "G/s"];
    let mut i = 0;
    // 进位后取整/保留一位，避免出现“1000K/s”这样的 4 位数。
    while i + 1 < units.len() && x >= 999.5 {
        x /= 1000.0;
        i += 1;
    }
    let n = if i > 0 && x < 9.95 {
        format!("{x:.1}")
    } else {
        format!("{}", x.round() as i64)
    };
    (n, units[i])
}

/// 负载，保留两位小数。
pub fn load(v: Option<[f64; 3]>) -> String {
    match v {
        Some([a, b, c]) => format!("{a:.2}  {b:.2}  {c:.2}"),
        None => DASH.into(),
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
        MenuItems {
            cpu: true,
            temp: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_rates() {
        assert_eq!(rate_compact(Some(1_240_000.0)), ("1.2".to_string(), "M/s"));
        assert_eq!(rate_compact(Some(86_000.0)), ("86".to_string(), "K/s"));
        assert_eq!(rate_compact(Some(999_700.0)), ("1.0".to_string(), "M/s"));
        assert_eq!(rate_compact(Some(512.0)), ("512".to_string(), "B/s"));
        assert_eq!(rate_compact(Some(12_400_000.0)), ("12".to_string(), "M/s"));
        assert_eq!(rate_compact(None), (DASH.to_string(), ""));
    }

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
    fn temps_watts_minutes() {
        assert_eq!(temp(Some(71.7)), "72 °C");
        assert_eq!(temp(Some(f64::NAN)), DASH);
        assert_eq!(watts(Some(0.857)), "0.9 W");
        assert_eq!(watts(Some(-4.475)), "-4.5 W");
        assert_eq!(watts(None), DASH);
        assert_eq!(hm(125), "2:05");
        assert_eq!(hm(0), "0:00");
    }
}
