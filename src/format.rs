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

/// 菜单栏文字。第 1 期只有 CPU 使用率；温度在第 2 期加入。
/// 百分比左侧用数字等宽空格（U+2007）补齐到 4 个字符，宽度固定、文字不左右跳。
pub fn menu_title(cpu: Option<f64>) -> String {
    format!("CPU {:\u{2007}>4}", percent(cpu))
}

/// 计算固定宽度时用的最宽文本。
pub const MENU_TITLE_WIDEST: &str = "CPU 100%";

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
        assert_eq!(menu_title(Some(7.2)), "CPU \u{2007}\u{2007}7%");
        assert_eq!(menu_title(Some(42.0)), "CPU \u{2007}42%");
        assert_eq!(menu_title(None), "CPU \u{2007}\u{2007}\u{2007}—");
        assert_eq!(menu_title(Some(100.0)), MENU_TITLE_WIDEST);
    }

    #[test]
    fn fraction_quantized() {
        assert_eq!(fraction(1, 2), 100);
        assert_eq!(fraction(5, 0), 0);
        assert_eq!(fraction(10, 5), 200);
        assert_eq!(load(Some([1.234, 0.5, 0.0])), "1.23  0.50  0.00");
    }
}
