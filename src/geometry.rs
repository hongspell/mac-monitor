//! 桌面窗口的位置计算（纯函数）：默认位置、显示器插拔或分辨率变化后拉回屏幕内。

/// AppKit 屏幕坐标（原点在主屏左下角，y 向上）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// 离屏幕可见区边缘的默认距离。
pub const MARGIN: f64 = 20.0;

impl Rect {
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    fn contains(&self, o: &Rect) -> bool {
        o.x >= self.x
            && o.y >= self.y
            && o.x + o.w <= self.x + self.w
            && o.y + o.h <= self.y + self.h
    }

    /// 点是否在矩形内（左、下边含，右、上边不含）。
    pub fn contains_point(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    fn overlap(&self, o: &Rect) -> f64 {
        let w = (self.x + self.w).min(o.x + o.w) - self.x.max(o.x);
        let h = (self.y + self.h).min(o.y + o.h) - self.y.max(o.y);
        if w > 0.0 && h > 0.0 { w * h } else { 0.0 }
    }
}

/// 默认位置：主屏可见区右上角。
pub fn default_origin(main_visible: Rect, w: f64, h: f64) -> (f64, f64) {
    (
        main_visible.x + main_visible.w - w - MARGIN,
        main_visible.y + main_visible.h - h - MARGIN,
    )
}

/// 窗口完整落在某块屏幕的可见区内就不动；否则放进重叠最多的屏幕（都不重叠时用第一块，即主屏），
/// 并把原点限制在该屏可见区内。没有屏幕信息时原样返回。
pub fn keep_on_screen(win: Rect, screens: &[Rect]) -> (f64, f64) {
    if screens.iter().any(|s| s.contains(&win)) {
        return (win.x, win.y);
    }
    let best = screens
        .iter()
        .max_by(|a, b| a.overlap(&win).total_cmp(&b.overlap(&win)))
        .filter(|s| s.overlap(&win) > 0.0)
        .or(screens.first());
    let Some(s) = best else { return (win.x, win.y) };
    let clamp = |v: f64, lo: f64, hi: f64| if hi < lo { lo } else { v.clamp(lo, hi) };
    (
        clamp(win.x, s.x, s.x + s.w - win.w),
        clamp(win.y, s.y, s.y + s.h - win.h),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn point_picks_the_right_screen_when_stacked() {
        // 外接屏摆在内屏正上方：两块屏的 x 范围重叠，只有 y 能区分。
        let internal = Rect::new(0.0, 0.0, 1470.0, 956.0);
        let above = Rect::new(-225.0, 956.0, 1920.0, 1080.0);
        let item_on_external = (700.0, 956.0 + 1080.0 - 12.0);
        let hit: Vec<bool> = [internal, above]
            .iter()
            .map(|s| s.contains_point(item_on_external.0, item_on_external.1))
            .collect();
        assert_eq!(hit, [false, true]);
        assert!(internal.contains_point(700.0, 944.0));
        assert!(!internal.contains_point(1470.0, 10.0), "右边不含");
    }

    const MAIN: Rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 1470.0,
        h: 919.0,
    };
    const EXT: Rect = Rect {
        x: 1470.0,
        y: -200.0,
        w: 2560.0,
        h: 1415.0,
    };

    #[test]
    fn default_is_top_right() {
        assert_eq!(default_origin(MAIN, 250.0, 128.0), (1200.0, 771.0));
    }

    #[test]
    fn inside_stays_put() {
        let w = Rect::new(100.0, 100.0, 250.0, 128.0);
        assert_eq!(keep_on_screen(w, &[MAIN, EXT]), (100.0, 100.0));
        let on_ext = Rect::new(3000.0, 500.0, 250.0, 128.0);
        assert_eq!(keep_on_screen(on_ext, &[MAIN, EXT]), (3000.0, 500.0));
    }

    #[test]
    fn unplugged_display_moves_to_main() {
        // 外接屏拔掉后，原来在外接屏上的窗口回到主屏内。
        let w = Rect::new(3000.0, 500.0, 250.0, 128.0);
        assert_eq!(keep_on_screen(w, &[MAIN]), (1220.0, 500.0));
        let below = Rect::new(-500.0, -400.0, 250.0, 128.0);
        assert_eq!(keep_on_screen(below, &[MAIN]), (0.0, 0.0));
    }

    #[test]
    fn straddling_goes_to_larger_overlap() {
        let w = Rect::new(1400.0, 300.0, 250.0, 128.0);
        assert_eq!(keep_on_screen(w, &[MAIN, EXT]), (1470.0, 300.0));
    }

    #[test]
    fn no_screens_or_tiny_screen() {
        let w = Rect::new(5.0, 5.0, 250.0, 128.0);
        assert_eq!(keep_on_screen(w, &[]), (5.0, 5.0));
        let tiny = Rect::new(0.0, 0.0, 100.0, 100.0);
        assert_eq!(
            keep_on_screen(Rect::new(50.0, 50.0, 250.0, 128.0), &[tiny]),
            (0.0, 0.0)
        );
    }
}
