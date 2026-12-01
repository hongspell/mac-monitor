//! 设置菜单里的不透明度滑块：自绘、无状态。
//!
//! 为什么不用 NSSlider（D-056）：NSSlider 在按下时进入自己的跟踪循环，要等到鼠标抬起事件才退出。放在菜单项里时，
//! 把旋钮拖到尽头很容易拖出菜单窗口再松手，这次抬起它收不到，于是一直停在“按下”状态（旋钮是放大的玻璃样），
//! 之后怎么点都没反应——用户看到的就是“拖到 0（或 100）之后拖不动”。
//! 这里不保留任何“正在拖”的状态：按下、拖动、抬起各自只做一件事——按鼠标的横坐标算出值。丢一次抬起事件什么都不会卡住。

use std::cell::Cell;

use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSBezierPath, NSColor, NSEvent, NSView};
use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize, NSString};

/// 整个菜单项视图的大小，和轨道左右留的边。
pub const WIDTH: f64 = 240.0;
pub const HEIGHT: f64 = 26.0;
const INSET: f64 = 20.0;
const KNOB: f64 = 16.0;

/// 鼠标横坐标（视图坐标）对应的值，0–100 取整。旋钮中心能到的范围是轨道两端各缩进半个旋钮。
pub fn value_at(x: f64) -> u8 {
    let (x0, x1) = (INSET + KNOB / 2.0, WIDTH - INSET - KNOB / 2.0);
    (((x - x0) / (x1 - x0)).clamp(0.0, 1.0) * 100.0).round() as u8
}

/// 值对应的旋钮中心横坐标。
pub fn knob_x(v: u8) -> f64 {
    let (x0, x1) = (INSET + KNOB / 2.0, WIDTH - INSET - KNOB / 2.0);
    x0 + (x1 - x0) * f64::from(v.min(100)) / 100.0
}

pub struct Ivars {
    value: Cell<u8>,
    enabled: Cell<bool>,
    /// 0 面板、1 桌面窗口。
    which: isize,
}

define_class!(
    // SAFETY: NSView 没有额外的子类化要求；MenuSlider 不实现 Drop。
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "MMMenuSlider"]
    #[ivars = Ivars]
    pub struct MenuSlider;

    impl MenuSlider {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let v = self.ivars().value.get();
            let on = self.ivars().enabled.get();
            let mid = HEIGHT / 2.0;
            let kx = knob_x(v);
            let alpha = if on { 1.0 } else { 0.4 };
            // 轨道：整条淡色，已选的一段用强调色。颜色都取系统的动态色，跟着菜单的深浅外观走。
            let track = NSRect::new(
                NSPoint::new(INSET, mid - 2.0),
                NSSize::new(WIDTH - 2.0 * INSET, 4.0),
            );
            NSColor::labelColor().colorWithAlphaComponent(0.22 * alpha).setFill();
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(track, 2.0, 2.0).fill();
            let filled = NSRect::new(track.origin, NSSize::new((kx - INSET).max(0.0), 4.0));
            NSColor::controlAccentColor().colorWithAlphaComponent(alpha).setFill();
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(filled, 2.0, 2.0).fill();
            // 旋钮：白色圆，外面一圈很淡的描边（浅色菜单上也看得见）。
            let knob = NSRect::new(
                NSPoint::new(kx - KNOB / 2.0, mid - KNOB / 2.0),
                NSSize::new(KNOB, KNOB),
            );
            let circle = NSBezierPath::bezierPathWithOvalInRect(knob);
            NSColor::whiteColor().colorWithAlphaComponent(if on { 1.0 } else { 0.6 }).setFill();
            circle.fill();
            NSColor::blackColor().colorWithAlphaComponent(0.25).setStroke();
            circle.setLineWidth(0.5);
            circle.stroke();
        }

        /// 菜单不在前台应用里时，第一次点击也要直接生效。
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _e: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            self.follow(e);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, e: &NSEvent) {
            self.follow(e);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, e: &NSEvent) {
            self.follow(e);
        }

        // 无障碍：报告成滑块，值是百分比。
        #[unsafe(method(isAccessibilityElement))]
        fn is_accessibility_element(&self) -> bool {
            true
        }

        #[unsafe(method_id(accessibilityRole))]
        fn accessibility_role(&self) -> Option<Retained<NSString>> {
            Some(NSString::from_str("AXSlider"))
        }

        #[unsafe(method_id(accessibilityValue))]
        fn accessibility_value(&self) -> Option<Retained<NSString>> {
            Some(NSString::from_str(&format!("{}%", self.ivars().value.get())))
        }
    }
);

impl MenuSlider {
    pub fn new(mtm: MainThreadMarker, which: isize) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            value: Cell::new(crate::config::OPACITY_DEFAULT),
            enabled: Cell::new(true),
            which,
        });
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(WIDTH, HEIGHT));
        // SAFETY: NSView 的 initWithFrame: 签名正确。
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    pub fn value(&self) -> u8 {
        self.ivars().value.get()
    }

    /// 从设置同步过来的值（不触发回调）。
    pub fn set_value(&self, v: u8) {
        if self.ivars().value.replace(v.min(100)) != v.min(100) {
            self.setNeedsDisplay(true);
        }
    }

    pub fn set_enabled(&self, on: bool) {
        if self.ivars().enabled.replace(on) != on {
            self.setNeedsDisplay(true);
        }
    }

    /// 按事件里鼠标的位置设值；值变了就通知应用（实时生效）。
    fn follow(&self, e: &NSEvent) {
        if !self.ivars().enabled.get() {
            return;
        }
        let p = self.convertPoint_fromView(e.locationInWindow(), None);
        let v = value_at(p.x);
        if self.ivars().value.replace(v) != v {
            self.setNeedsDisplay(true);
            super::app::opacity_slider_changed(self.ivars().which, v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_follows_x_and_clamps_at_both_ends() {
        // 远在轨道外面（拖出菜单再松手）也只是 0 或 100，不会越界。
        assert_eq!(value_at(-500.0), 0);
        assert_eq!(value_at(5000.0), 100);
        assert_eq!(value_at(knob_x(0)), 0);
        assert_eq!(value_at(knob_x(100)), 100);
        // 值 → 位置 → 值 来回一致。
        for v in 0..=100u8 {
            assert_eq!(value_at(knob_x(v)), v);
        }
        // 旋钮整个在视图里。
        assert!(knob_x(0) - KNOB / 2.0 >= INSET - 1e-9);
        assert!(knob_x(100) + KNOB / 2.0 <= WIDTH - INSET + 1e-9);
    }
}
