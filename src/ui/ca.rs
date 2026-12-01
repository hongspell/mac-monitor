//! Core Animation 的最小封装：图层、形状层、渐变层、基本动画、淡化过渡、事务。
//! 没有引入 objc2-quartz-core（依赖规则：不加新 crate），直接按类名 + msg_send 调用。
//! 所有动画都交给系统渲染服务合成；这里只在“开始”时提交一次事务，不逐帧回调（spec 第 5 节）。

use std::ffi::CStr;

use objc2::encode::{Encode, Encoding, RefEncode};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::msg_send;
use objc2_app_kit::{NSBezierPath, NSColor};
use objc2_foundation::{NSNumber, NSPoint, NSRect, NSSize, NSString};

/// CGPathRef / CGColorRef 的不透明结构（只为让 msg_send 的类型编码正确）。
#[repr(C)]
pub struct CGPath {
    _p: [u8; 0],
}
// SAFETY: 编码与 CoreGraphics 的 `struct CGPath` 一致。
unsafe impl RefEncode for CGPath {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGPath", &[]));
}
#[repr(C)]
pub struct CGColor {
    _p: [u8; 0],
}
// SAFETY: 编码与 CoreGraphics 的 `struct CGColor` 一致。
unsafe impl RefEncode for CGColor {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGColor", &[]));
}

/// CA 的 float 属性（opacity、shadowOpacity、repeatCount）是 32 位。
#[derive(Clone, Copy)]
#[repr(transparent)]
struct F32(f32);
// SAFETY: 透明包装 f32。
unsafe impl Encode for F32 {
    const ENCODING: Encoding = Encoding::Float;
}

pub type Layer = Retained<AnyObject>;

fn class(name: &CStr) -> Option<&'static AnyClass> {
    AnyClass::get(name)
}

/// 新建图层（`[Class layer]`），contentsScale 设成 `scale`（矢量内容按 Retina 栅格化）。
pub fn new(name: &CStr, scale: f64) -> Option<Layer> {
    let cls = class(name)?;
    // SAFETY: CALayer 及子类的 +layer 返回自动释放的新实例。
    let l: Option<Retained<AnyObject>> = unsafe { msg_send![cls, layer] };
    let l = l?;
    // SAFETY: setContentsScale: 是 CALayer 的属性。
    unsafe {
        let _: () = msg_send![&l, setContentsScale: scale];
    }
    Some(l)
}

pub fn shape(scale: f64) -> Option<Layer> {
    new(c"CAShapeLayer", scale)
}
pub fn gradient(scale: f64) -> Option<Layer> {
    new(c"CAGradientLayer", scale)
}
pub fn plain(scale: f64) -> Option<Layer> {
    new(c"CALayer", scale)
}

fn cg(c: &NSColor) -> *const CGColor {
    // SAFETY: NSColor.CGColor 返回由颜色对象持有的 CGColorRef，调用期间有效。
    unsafe { msg_send![c, CGColor] }
}

// SAFETY（本模块下面所有 msg_send）：选择子都是 CALayer / CAShapeLayer / CAGradientLayer / CAAnimation 的公开属性或方法，
// 参数类型与头文件一致；图层只在主线程使用。

/// 后备缓冲用 8 位 RGBA（默认在本机屏幕是 16 位浮点，缓冲大一倍，合成也更慢；D-026）。
pub fn set_rgba8(l: &AnyObject) {
    unsafe { msg_send![l, setContentsFormat: &*NSString::from_str("RGBA8")] }
}
pub fn add(parent: &AnyObject, child: &AnyObject) {
    unsafe { msg_send![parent, addSublayer: child] }
}
pub fn set_frame(l: &AnyObject, r: NSRect) {
    unsafe { msg_send![l, setFrame: r] }
}
pub fn set_hidden(l: &AnyObject, h: bool) {
    unsafe { msg_send![l, setHidden: h] }
}
pub fn set_opacity(l: &AnyObject, o: f32) {
    unsafe { msg_send![l, setOpacity: F32(o)] }
}
pub fn set_corner_radius(l: &AnyObject, r: f64) {
    unsafe { msg_send![l, setCornerRadius: r] }
}
pub fn set_masks_to_bounds(l: &AnyObject, b: bool) {
    unsafe { msg_send![l, setMasksToBounds: b] }
}
pub fn set_background(l: &AnyObject, c: &NSColor) {
    unsafe { msg_send![l, setBackgroundColor: cg(c)] }
}
pub fn set_mask(l: &AnyObject, mask: &AnyObject) {
    unsafe { msg_send![l, setMask: mask] }
}
/// 形状层的路径（NSBezierPath.CGPath，macOS 14+）。
pub fn set_path(l: &AnyObject, p: &NSBezierPath) {
    unsafe {
        let path: *const CGPath = msg_send![p, CGPath];
        let _: () = msg_send![l, setPath: path];
    }
}
pub fn set_stroke(l: &AnyObject, c: Option<&NSColor>, width: f64) {
    unsafe {
        let p: *const CGColor = c.map_or(std::ptr::null(), cg);
        let _: () = msg_send![l, setStrokeColor: p];
        let _: () = msg_send![l, setLineWidth: width];
        let _: () = msg_send![l, setLineCap: &*NSString::from_str("round")];
        let _: () = msg_send![l, setLineJoin: &*NSString::from_str("round")];
    }
}
pub fn set_fill(l: &AnyObject, c: Option<&NSColor>) {
    unsafe {
        let p: *const CGColor = c.map_or(std::ptr::null(), cg);
        let _: () = msg_send![l, setFillColor: p];
    }
}
pub fn set_stroke_end(l: &AnyObject, v: f64) {
    unsafe { msg_send![l, setStrokeEnd: v] }
}
/// 锥形渐变：绕中心一圈。接缝放在 12 点钟逆时针 10° 处，避开从 12 点钟开始的弧线起点圆头。
pub fn set_conic(l: &AnyObject, colors: &[&NSColor]) {
    let a = 10f64.to_radians();
    set_gradient(l, colors, (0.5, 0.5), (0.5 - 0.5 * a.sin(), 0.5 - 0.5 * a.cos()), false);
    unsafe {
        let _: () = msg_send![l, setType: &*NSString::from_str("conic")];
    }
}
/// 柔光：图层阴影（偏移 0）。
pub fn set_glow(l: &AnyObject, c: &NSColor, radius: f64, opacity: f32) {
    unsafe {
        let _: () = msg_send![l, setShadowColor: cg(c)];
        let _: () = msg_send![l, setShadowRadius: radius];
        let _: () = msg_send![l, setShadowOpacity: F32(opacity)];
        let _: () = msg_send![l, setShadowOffset: NSSize::new(0.0, 0.0)];
    }
}

/// 渐变层：颜色、起止点（单位坐标），`radial` 为径向渐变。
pub fn set_gradient(l: &AnyObject, colors: &[&NSColor], start: (f64, f64), end: (f64, f64), radial: bool) {
    unsafe {
        let ptrs: Vec<*const AnyObject> = colors.iter().map(|c| cg(c).cast::<AnyObject>()).collect();
        let Some(arr_cls) = class(c"NSArray") else { return };
        let arr: Option<Retained<AnyObject>> =
            msg_send![arr_cls, arrayWithObjects: ptrs.as_ptr(), count: ptrs.len()];
        if let Some(arr) = arr {
            let _: () = msg_send![l, setColors: &*arr];
        }
        let _: () = msg_send![l, setStartPoint: NSPoint::new(start.0, start.1)];
        let _: () = msg_send![l, setEndPoint: NSPoint::new(end.0, end.1)];
        if radial {
            let _: () = msg_send![l, setType: &*NSString::from_str("radial")];
        }
    }
}

pub fn remove_all_animations(l: &AnyObject) {
    unsafe { msg_send![l, removeAllAnimations] }
}

fn timing(name: &str) -> Option<Retained<AnyObject>> {
    let cls = class(c"CAMediaTimingFunction")?;
    unsafe { msg_send![cls, functionWithName: &*NSString::from_str(name)] }
}

/// 基本动画：`key` 从 `from` 到 `to`。`repeat` 为真时无限往返（呼吸）。
pub fn animate(l: &AnyObject, key: &str, from: f64, to: f64, secs: f64, ease: &str, repeat: bool) {
    let Some(cls) = class(c"CABasicAnimation") else { return };
    unsafe {
        let a: Option<Retained<AnyObject>> = msg_send![cls, animationWithKeyPath: &*NSString::from_str(key)];
        let Some(a) = a else { return };
        let _: () = msg_send![&a, setFromValue: &*NSNumber::new_f64(from)];
        let _: () = msg_send![&a, setToValue: &*NSNumber::new_f64(to)];
        let _: () = msg_send![&a, setDuration: secs];
        if let Some(t) = timing(ease) {
            let _: () = msg_send![&a, setTimingFunction: &*t];
        }
        if repeat {
            let _: () = msg_send![&a, setAutoreverses: true];
            let _: () = msg_send![&a, setRepeatCount: F32(f32::INFINITY)];
        }
        let _: () = msg_send![l, addAnimation: &*a, forKey: &*NSString::from_str(key)];
    }
}

/// 内容淡化过渡：在下一次内容改变时，新旧内容交叉淡化 `secs` 秒。
pub fn fade(l: &AnyObject, secs: f64) {
    let Some(cls) = class(c"CATransition") else { return };
    unsafe {
        let t: Option<Retained<AnyObject>> = msg_send![cls, animation];
        let Some(t) = t else { return };
        let _: () = msg_send![&t, setType: &*NSString::from_str("fade")];
        let _: () = msg_send![&t, setDuration: secs];
        if let Some(f) = timing("easeInEaseOut") {
            let _: () = msg_send![&t, setTimingFunction: &*f];
        }
        let _: () = msg_send![l, addAnimation: &*t, forKey: &*NSString::from_str("fade")];
    }
}

/// 在指定时长的事务里执行 f（属性改动按这个时长做隐式动画）。
pub fn with_duration(secs: f64, f: impl FnOnce()) {
    let Some(cls) = class(c"CATransaction") else {
        f();
        return;
    };
    unsafe {
        let _: () = msg_send![cls, begin];
        let _: () = msg_send![cls, setAnimationDuration: secs];
        if let Some(t) = timing("easeOut") {
            let _: () = msg_send![cls, setAnimationTimingFunction: &*t];
        }
    }
    f();
    unsafe {
        let _: () = msg_send![cls, commit];
    }
}

/// 在关闭隐式动画的事务里执行 f（路径、位置等直接跳到新值）。
pub fn no_actions(f: impl FnOnce()) {
    let Some(cls) = class(c"CATransaction") else {
        f();
        return;
    };
    unsafe {
        let _: () = msg_send![cls, begin];
        let _: () = msg_send![cls, setDisableActions: true];
    }
    f();
    unsafe {
        let _: () = msg_send![cls, commit];
    }
}
