//! 展示层：全部在主线程。只读引擎发来的 UiUpdate，不直接碰采集器。

mod app;
mod ca;
mod desktop;
mod material;
mod panel;
pub mod preview;
pub mod theme;

pub use app::{bench, post_update, run};

use objc2::MainThreadOnly;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial,
    NSVisualEffectState, NSVisualEffectView,
};
use objc2_foundation::{MainThreadMarker, NSRect};

/// E：测量用，MACMON_FULL_REDRAW=1 时每次更新整体重绘（对照“只重绘变化的小区域”）。
fn full_redraw() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("MACMON_FULL_REDRAW").is_ok_and(|v| v == "1"))
}

/// 在视图的后备图层上建一个覆盖层（与视图同为左上原点），会动的图层都放在它里面。
fn flipped_overlay(root: &ca::Layer, bounds: NSRect, scale: f64) -> Option<ca::Layer> {
    let o = ca::plain(scale)?;
    // SAFETY: contentsAreFlipped 是 CALayer 的公开接口。
    let flipped: bool = unsafe { objc2::msg_send![&**root, contentsAreFlipped] };
    ca::set_geometry_flipped(&o, !flipped);
    ca::no_actions(|| ca::set_frame(&o, bounds));
    ca::add(root, &o);
    Some(o)
}

/// 窗口的内容视图：一个带圆角裁剪的容器，里面最底下是毛玻璃，上面放衬底和渲染视图。
/// 毛玻璃单独一层，才能只调它的透明度而不影响上面的文字和图形（D-051）。
fn backdrop(
    mtm: MainThreadMarker,
    frame: NSRect,
    radius: f64,
) -> (Retained<NSView>, Retained<NSVisualEffectView>) {
    let c = NSView::initWithFrame(NSView::alloc(mtm), frame);
    c.setWantsLayer(true);
    // SAFETY: 层支持的视图，layer 属性返回它的后备图层。
    let layer: Option<ca::Layer> = unsafe { objc2::msg_send![&*c, layer] };
    if let Some(l) = layer {
        ca::set_corner_radius(&l, radius);
        ca::set_masks_to_bounds(&l, true);
    }
    let e = vibrant(mtm, frame, radius);
    c.addSubview(&e);
    (c, e)
}

/// 按透明度滑块设毛玻璃的强度；“降低透明度”时保持不透明。
fn set_backdrop_strength(e: &NSVisualEffectView, slider: u8) {
    let a = if theme::reduce_transparency() {
        1.0
    } else {
        theme::material_alpha(slider)
    };
    e.setAlphaValue(a);
}

/// 毛玻璃底（NSVisualEffectView）：跟随系统透明度设置，“降低透明度”时系统自动换成不透明。
fn vibrant(mtm: MainThreadMarker, frame: NSRect, radius: f64) -> Retained<NSVisualEffectView> {
    let v = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), frame);
    if std::env::var("MACMON_NO_VIBRANCY").is_ok_and(|v| v == "1") {
        // 测量对照：不透明、不模糊（相当于纯色底）。
        v.setMaterial(NSVisualEffectMaterial::WindowBackground);
        v.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
        v.setState(NSVisualEffectState::Inactive);
    } else {
        v.setMaterial(NSVisualEffectMaterial::Popover);
        v.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
        v.setState(NSVisualEffectState::Active);
    }
    v.setWantsLayer(true);
    // SAFETY: 层支持的视图，layer 属性返回它的后备图层。
    let layer: Option<ca::Layer> = unsafe { objc2::msg_send![&*v, layer] };
    if let Some(l) = layer {
        ca::set_corner_radius(&l, radius);
        ca::set_masks_to_bounds(&l, true);
    }
    v.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    let _: &NSView = &v;
    v
}
