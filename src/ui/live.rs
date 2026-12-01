//! 实时界面里“会动的”图形：曲线、环形仪表、细条。都是无后备缓冲的形状层/渐变层，
//! 由系统渲染服务栅格化和合成；应用侧只在数据变化时改路径或 strokeEnd/宽度（一次事务）。
//! 静态绘制（dash_draw，live = true）跳过这些图形，只画轨道和文字。

use objc2_app_kit::{NSBezierPath, NSColor};
use objc2_foundation::NSPoint;

use super::ca::{self, Layer};
use super::dash_draw::{self, rect};
use super::theme::{Palette, Tok};
use objc2_foundation::NSRect;

/// 在视图的后备图层上建一个覆盖层（与视图同为左上原点），会动的图层都放在它里面。
pub fn overlay(root: &Layer, bounds: NSRect, scale: f64) -> Option<Layer> {
    let o = ca::plain(scale)?;
    // SAFETY: contentsAreFlipped / setGeometryFlipped: 是 CALayer 的公开接口。
    unsafe {
        let flipped: bool = objc2::msg_send![&**root, contentsAreFlipped];
        let _: () = objc2::msg_send![&*o, setGeometryFlipped: !flipped];
    }
    ca::set_frame(&o, bounds);
    ca::add(root, &o);
    Some(o)
}

/// 数值过渡时长（spec A4/A5）。
pub const VALUE_SECS: f64 = 0.4;

/// 迷你曲线：渐变描边（形状层遮罩）+ 渐变面积 + 末端亮点；可选柔光。
pub struct Spark {
    pub boxl: Layer,
    line_mask: Layer,
    line: Layer,
    area_mask: Layer,
    area: Layer,
    dot: Layer,
    glow: bool,
}

impl Spark {
    pub fn new(parent: &Layer, scale: f64, glow: bool) -> Option<Spark> {
        let boxl = ca::plain(scale)?;
        ca::add(parent, &boxl);
        let area = ca::gradient(scale)?;
        let area_mask = ca::shape(scale)?;
        ca::set_mask(&area, &area_mask);
        ca::add(&boxl, &area);
        let line = ca::gradient(scale)?;
        let line_mask = ca::shape(scale)?;
        ca::set_mask(&line, &line_mask);
        ca::add(&boxl, &line);
        let dot = ca::plain(scale)?;
        ca::set_corner_radius(&dot, 2.5);
        ca::add(&boxl, &dot);
        Some(Spark { boxl, line_mask, line, area_mask, area, dot, glow })
    }

    pub fn set_colors(&self, p: &Palette) {
        ca::no_actions(|| {
            ca::set_gradient(&self.line, &[&p.cyan.color(), &p.violet.color()], (0.0, 0.5), (1.0, 0.5), false);
            let top = p.cyan.alpha(if p.dark { 0.30 } else { 0.22 });
            ca::set_gradient(&self.area, &[&top.color(), &p.cyan.alpha(0.0).color()], (0.5, 0.0), (0.5, 1.0), false);
            ca::set_stroke(&self.line_mask, Some(&p.text1.color()), 1.6);
            ca::set_fill(&self.line_mask, None);
            ca::set_fill(&self.area_mask, Some(&p.text1.color()));
            ca::set_background(&self.dot, &p.violet.color());
            if self.glow {
                ca::set_glow(&self.boxl, &p.glow.color(), 5.0, 1.0);
            }
        });
    }

    /// 放到 `r`（父层坐标），换成新数据（不做动画）。
    pub fn set(&self, r: NSRect, v: &[f32]) {
        ca::no_actions(|| {
            ca::set_frame(&self.boxl, r);
            let local = rect(0.0, 0.0, r.size.width, r.size.height);
            for l in [&self.line, &self.area, &self.line_mask, &self.area_mask] {
                ca::set_frame(l, local);
            }
            let show = v.len() >= 2;
            ca::set_hidden(&self.boxl, !show);
            if !show {
                return;
            }
            let (w, h) = (r.size.width, r.size.height);
            let pts = dash_draw::spark_points(v, 0.0, 0.0, w, h);
            let line = NSBezierPath::bezierPath();
            line.moveToPoint(pts[0]);
            for i in 0..pts.len() - 1 {
                dash_draw::curve_to(&line, &pts, i);
            }
            ca::set_path(&self.line_mask, &line);
            let area = NSBezierPath::bezierPath();
            area.moveToPoint(NSPoint::new(pts[0].x, h));
            area.lineToPoint(pts[0]);
            for i in 0..pts.len() - 1 {
                dash_draw::curve_to(&area, &pts, i);
            }
            area.lineToPoint(NSPoint::new(pts[pts.len() - 1].x, h));
            area.closePath();
            ca::set_path(&self.area_mask, &area);
            let last = pts[pts.len() - 1];
            ca::set_frame(&self.dot, rect(last.x - 2.5, last.y - 2.5, 5.0, 5.0));
        });
    }

    /// spec A6：曲线“描出来”。
    pub fn draw_on(&self) {
        ca::animate(&self.line_mask, "strokeEnd", 0.0, 1.0, 0.6, "easeOut", false);
        ca::animate(&self.area, "opacity", 0.0, 1.0, 0.6, "easeOut", false);
        ca::animate(&self.dot, "opacity", 0.0, 1.0, 0.6, "easeIn", false);
    }

    pub fn stop(&self) {
        for l in [&self.line_mask, &self.area, &self.dot] {
            ca::remove_all_animations(l);
        }
    }
}

fn level_colors(p: &Palette, level: Option<Tok>) -> (Retained<NSColor>, Retained<NSColor>) {
    match level {
        Some(t) => (t.color(), t.color()),
        None => (p.cyan.color(), p.violet.color()),
    }
}

use objc2::rc::Retained;

/// 环形仪表的弧：锥形渐变层（起点 12 点钟，顺时针青→紫）+ 环形遮罩，strokeEnd = 比例。
/// 轨道由静态绘制画；弧线的柔光是容器层的阴影。
pub struct Ring {
    boxl: Layer,
    grad: Layer,
    mask: Layer,
    frac: std::cell::Cell<f32>,
    level: std::cell::Cell<Option<u32>>,
}

impl Ring {
    pub fn new(parent: &Layer, scale: f64) -> Option<Ring> {
        let boxl = ca::plain(scale)?;
        ca::add(parent, &boxl);
        let grad = ca::gradient(scale)?;
        let mask = ca::shape(scale)?;
        ca::set_mask(&grad, &mask);
        ca::add(&boxl, &grad);
        Some(Ring { boxl, grad, mask, frac: std::cell::Cell::new(-1.0), level: std::cell::Cell::new(None) })
    }

    /// `r` 是仪表外接正方形（父层坐标）。
    pub fn place(&self, r: NSRect, line_w: f64, p: &Palette) {
        ca::no_actions(|| {
            ca::set_frame(&self.boxl, r);
            let local = rect(0.0, 0.0, r.size.width, r.size.height);
            ca::set_frame(&self.grad, local);
            ca::set_frame(&self.mask, local);
            let rad = (r.size.width - line_w) / 2.0;
            let c = NSPoint::new(r.size.width / 2.0, r.size.height / 2.0);
            let path = NSBezierPath::bezierPath();
            // 翻转坐标里角度增加是顺时针；-90° 是 12 点钟。
            path.appendBezierPathWithArcWithCenter_radius_startAngle_endAngle_clockwise(c, rad, -90.0, 270.0, false);
            ca::set_path(&self.mask, &path);
            ca::set_stroke(&self.mask, Some(&p.text1.color()), line_w);
            ca::set_fill(&self.mask, None);
            ca::set_glow(&self.boxl, &p.glow.color(), 5.0, if p.dark { 0.9 } else { 0.6 });
        });
        self.level.set(None);
        self.frac.set(-1.0);
    }

    /// 换值：比例变化用 0.4 秒隐式动画（spec A4）；`animate` 为假时直接跳。
    pub fn set(&self, frac: f32, level: Option<Tok>, p: &Palette, animate: bool) {
        let key = level.map(|t| t.0);
        let first = self.frac.get() < 0.0;
        if self.level.get() != key || first {
            let (a, b) = level_colors(p, level);
            ca::no_actions(|| ca::set_conic(&self.grad, &[&a, &b]));
            self.level.set(key);
        }
        if (self.frac.get() - frac).abs() < 0.001 {
            return;
        }
        self.frac.set(frac);
        let f = f64::from(frac.clamp(0.0, 1.0));
        if animate && !first {
            ca::with_duration(VALUE_SECS, || ca::set_stroke_end(&self.mask, f));
        } else {
            ca::no_actions(|| ca::set_stroke_end(&self.mask, f));
        }
    }

    pub fn recolor(&self, p: &Palette) {
        let lv = self.level.get().map(|c| Tok(c, 1.0));
        let (a, b) = level_colors(p, lv);
        ca::no_actions(|| {
            ca::set_conic(&self.grad, &[&a, &b]);
            ca::set_stroke(&self.mask, Some(&p.text1.color()), super::theme::size::RING_W);
            ca::set_glow(&self.boxl, &p.glow.color(), 5.0, if p.dark { 0.9 } else { 0.6 });
        });
    }
}

/// 细条的填充：横向渐变层，宽度 = 比例（spec A5，宽度隐式动画）。轨道由静态绘制画。
pub struct Bar {
    grad: Layer,
    track: std::cell::Cell<NSRect>,
    frac: std::cell::Cell<f32>,
    level: std::cell::Cell<Option<u32>>,
}

impl Bar {
    pub fn new(parent: &Layer, scale: f64) -> Option<Bar> {
        let grad = ca::gradient(scale)?;
        ca::set_corner_radius(&grad, super::theme::size::BAR_H / 2.0);
        ca::add(parent, &grad);
        Some(Bar {
            grad,
            track: std::cell::Cell::new(NSRect::ZERO),
            frac: std::cell::Cell::new(-1.0),
            level: std::cell::Cell::new(None),
        })
    }

    pub fn place(&self, track: NSRect) {
        self.track.set(track);
        self.frac.set(-1.0);
    }

    fn fill_rect(&self, frac: f32) -> NSRect {
        let t = self.track.get();
        let w = t.size.width * f64::from(frac.clamp(0.0, 1.0));
        let w = if frac > 0.0 { w.max(t.size.height) } else { 0.0 };
        rect(t.origin.x, t.origin.y, w, t.size.height)
    }

    pub fn set(&self, frac: f32, level: Option<Tok>, p: &Palette, animate: bool) {
        let key = level.map(|t| t.0);
        let first = self.frac.get() < 0.0;
        if self.level.get() != key || first {
            let (a, b) = level_colors(p, level);
            ca::no_actions(|| ca::set_gradient(&self.grad, &[&a, &b], (0.0, 0.5), (1.0, 0.5), false));
            self.level.set(key);
        }
        if !first && (self.frac.get() - frac).abs() < 0.001 {
            return;
        }
        self.frac.set(frac);
        let r = self.fill_rect(frac);
        if animate && !first {
            ca::with_duration(VALUE_SECS, || ca::set_frame(&self.grad, r));
        } else {
            ca::no_actions(|| ca::set_frame(&self.grad, r));
        }
    }

    pub fn recolor(&self, p: &Palette) {
        let lv = self.level.get().map(|c| Tok(c, 1.0));
        let (a, b) = level_colors(p, lv);
        ca::no_actions(|| ca::set_gradient(&self.grad, &[&a, &b], (0.0, 0.5), (1.0, 0.5), false));
    }
}
