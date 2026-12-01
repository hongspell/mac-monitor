//! 展示层：全部在主线程。只读引擎发来的 UiUpdate，不直接碰采集器。

mod app;
mod ca;
mod desktop;
mod material;
mod panel;
pub mod preview;
mod slider;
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

/// 宿主视图的静态内容（D-052）：两张 IOSurface（8 位 BGRA）轮流当后备图层的内容，用 CoreGraphics 在 CPU 上直接往里画，
/// 每次只重画变了的矩形。
///
/// 为什么不用 drawRect：macOS 27 上图层支持的视图在屏幕上重绘时走 GPU 加速的绘图路径（“CA Whippet”），
/// 每画一次本进程名下多出约 54 MB 图形内存、持续约 1.2 秒（亮屏、面板打开时 footprint 在 31 和 85–99 MB 之间来回跳）。
/// 为什么是 IOSurface 而不是普通位图 + CGImage：后者要存三份（位图、交给图层的快照、Core Animation 传给窗口服务器的拷贝），
/// 常驻多约 9 MB；IOSurface 和窗口服务器共享同一块内存，不拷贝。
/// 为什么两张：正在显示的那张不能边显示边改。没画的那张落后一次更新，所以每次要补上“上一次的矩形”。
pub(crate) struct Backing {
    bufs: [Option<Buf>; 2],
    /// 正在显示的是哪一张。
    front: usize,
    size: (f64, f64, f64),
    full: bool,
    rects: Vec<NSRect>,
    /// 上一次更新画了哪些矩形（None = 整张）。
    last: Option<Vec<NSRect>>,
}

struct Buf {
    surface: Retained<objc2::runtime::AnyObject>,
    ctx: Retained<objc2_app_kit::NSGraphicsContext>,
    cg: *mut std::ffi::c_void,
    /// 这一张还没整张画过。
    fresh: bool,
}

impl Drop for Buf {
    fn drop(&mut self) {
        // SAFETY: cg 是 CGBitmapContextCreate 得到的 +1 引用，只在这里释放一次；ctx 自己另持有一份引用。
        unsafe { CGContextRelease(self.cg) };
    }
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGContextTranslateCTM(c: *mut std::ffi::c_void, tx: f64, ty: f64);
    fn CGContextScaleCTM(c: *mut std::ffi::c_void, sx: f64, sy: f64);
    fn CGContextClearRect(c: *mut std::ffi::c_void, r: NSRect);
    fn CGContextFlush(c: *mut std::ffi::c_void);
    fn CGContextRelease(c: *mut std::ffi::c_void);
    fn CGColorSpaceCreateDeviceRGB() -> *mut std::ffi::c_void;
    fn CGColorSpaceRelease(c: *mut std::ffi::c_void);
    fn CGBitmapContextCreate(
        data: *mut std::ffi::c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: *mut std::ffi::c_void,
        bitmap_info: u32,
    ) -> *mut std::ffi::c_void;
}

#[link(name = "IOSurface", kind = "framework")]
unsafe extern "C" {}

/// kCGImageAlphaPremultipliedFirst | kCGBitmapByteOrder32Little：内存里是 B G R A，和 IOSurface 的 'BGRA' 一致。
const BGRA_PREMULTIPLIED: u32 = 2 | (2 << 12);

impl Buf {
    fn new(w: f64, h: f64, scale: f64) -> Option<Buf> {
        use objc2_foundation::{NSNumber, NSString};
        let (pw, ph) = (
            ((w * scale).ceil() as isize).max(1),
            ((h * scale).ceil() as isize).max(1),
        );
        let keys = [
            NSString::from_str("IOSurfaceWidth"),
            NSString::from_str("IOSurfaceHeight"),
            NSString::from_str("IOSurfaceBytesPerElement"),
            NSString::from_str("IOSurfacePixelFormat"),
        ];
        let vals = [
            NSNumber::new_isize(pw),
            NSNumber::new_isize(ph),
            NSNumber::new_isize(4),
            // 'BGRA'
            NSNumber::new_u32(u32::from_be_bytes(*b"BGRA")),
        ];
        let props = objc2_foundation::NSDictionary::from_retained_objects(
            &[&*keys[0], &*keys[1], &*keys[2], &*keys[3]],
            &vals,
        );
        let cls = objc2::runtime::AnyClass::get(c"IOSurface")?;
        // SAFETY: IOSurface 的公开 ObjC 接口；属性字典的键值类型符合文档。表面由返回的 Retained 持有。
        unsafe {
            let alloc: objc2::rc::Allocated<objc2::runtime::AnyObject> =
                objc2::msg_send![cls, alloc];
            let surface: Option<Retained<objc2::runtime::AnyObject>> =
                objc2::msg_send![alloc, initWithProperties: &*props];
            let surface = surface?;
            let base: *mut std::ffi::c_void = objc2::msg_send![&*surface, baseAddress];
            let row: isize = objc2::msg_send![&*surface, bytesPerRow];
            if base.is_null() || row < pw * 4 {
                return None;
            }
            let space = CGColorSpaceCreateDeviceRGB();
            let cg = CGBitmapContextCreate(
                base,
                pw as usize,
                ph as usize,
                8,
                row as usize,
                space,
                BGRA_PREMULTIPLIED,
            );
            CGColorSpaceRelease(space);
            if cg.is_null() {
                return None;
            }
            // 用户坐标：点为单位、左上原点。
            CGContextScaleCTM(cg, scale, scale);
            CGContextTranslateCTM(cg, 0.0, h);
            CGContextScaleCTM(cg, 1.0, -1.0);
            let gc = objc2::runtime::AnyClass::get(c"NSGraphicsContext");
            let ctx: Option<Retained<objc2_app_kit::NSGraphicsContext>> = match gc {
                Some(gc) => objc2::msg_send![gc, graphicsContextWithCGContext: cg, flipped: true],
                None => None,
            };
            let Some(ctx) = ctx else {
                CGContextRelease(cg);
                return None;
            };
            Some(Buf {
                surface,
                ctx,
                cg,
                fresh: true,
            })
        }
    }
}

impl Backing {
    pub fn new() -> Backing {
        Backing {
            bufs: [None, None],
            front: 0,
            size: (0.0, 0.0, 0.0),
            full: true,
            rects: Vec::new(),
            last: None,
        }
    }

    /// 下一次整张重画。
    pub fn mark_all(&mut self) {
        self.full = true;
        self.rects.clear();
    }

    /// 下一次只重画这些矩形（视图坐标，左上原点）。
    pub fn mark(&mut self, rects: impl IntoIterator<Item = NSRect>) {
        self.rects.extend(rects);
    }

    /// 重画待画的部分（没有标记时整张），把结果设成 `layer` 的内容。`draw` 画全部内容，裁剪由这里设好。
    pub fn render(&mut self, layer: &ca::Layer, w: f64, h: f64, scale: f64, draw: impl FnOnce()) {
        if self.size != (w, h, scale) {
            self.bufs = [None, None];
            self.size = (w, h, scale);
            self.last = None;
        }
        let back = 1 - self.front;
        if self.bufs[back].is_none() {
            self.bufs[back] = Buf::new(w, h, scale);
        }
        // 这次要画的：没有任何标记（系统自己要求重画，例如第一次显示）也整张画。
        let now: Option<Vec<NSRect>> = if self.full || self.rects.is_empty() {
            None
        } else {
            Some(std::mem::take(&mut self.rects))
        };
        self.full = false;
        self.rects.clear();
        let Some(buf) = self.bufs[back].as_mut() else {
            return;
        };
        let all = NSRect::new(
            objc2_foundation::NSPoint::new(0.0, 0.0),
            objc2_foundation::NSSize::new(w, h),
        );
        // 这一张落后一次更新：这次的矩形 + 上一次的矩形；任何一边是整张（或这张还没画过）就整张。
        let rects: Vec<NSRect> = match (&now, &self.last, buf.fresh) {
            (Some(a), Some(b), false) => a
                .iter()
                .chain(b.iter())
                .map(|r| {
                    // 四边各放宽 2 pt（曲线末端的圆点、描边会画出格子一点），再往外取到整像素。
                    // 放宽总是安全的：`draw` 画的是全部内容，多出来的部分只是被重画一遍。
                    const SLOP: f64 = 2.0;
                    let x0 = ((r.origin.x - SLOP) * scale).floor() / scale;
                    let y0 = ((r.origin.y - SLOP) * scale).floor() / scale;
                    let x1 = ((r.origin.x + r.size.width + SLOP) * scale).ceil() / scale;
                    let y1 = ((r.origin.y + r.size.height + SLOP) * scale).ceil() / scale;
                    NSRect::new(
                        objc2_foundation::NSPoint::new(x0, y0),
                        objc2_foundation::NSSize::new(x1 - x0, y1 - y0),
                    )
                })
                .collect(),
            _ => vec![all],
        };
        buf.fresh = false;
        self.last = now;
        // SAFETY: IOSurface 的公开接口；加锁期间基地址有效，画完解锁。CGContext 由 buf 保活。
        unsafe {
            let _: i32 = objc2::msg_send![&*buf.surface, lockWithOptions: 0u32, seed: std::ptr::null_mut::<u32>()];
            objc2_app_kit::NSGraphicsContext::saveGraphicsState_class();
            objc2_app_kit::NSGraphicsContext::setCurrentContext(Some(&buf.ctx));
            let clip = objc2_app_kit::NSBezierPath::bezierPath();
            for r in &rects {
                clip.appendBezierPathWithRect(*r);
            }
            clip.setClip();
            for r in &rects {
                CGContextClearRect(buf.cg, *r);
            }
            draw();
            objc2_app_kit::NSGraphicsContext::restoreGraphicsState_class();
            CGContextFlush(buf.cg);
            let _: i32 = objc2::msg_send![&*buf.surface, unlockWithOptions: 0u32, seed: std::ptr::null_mut::<u32>()];
        }
        ca::no_actions(|| {
            ca::set_contents_scale(layer, scale);
            ca::set_contents(layer, Retained::as_ptr(&buf.surface).cast());
        });
        self.front = back;
    }
}
