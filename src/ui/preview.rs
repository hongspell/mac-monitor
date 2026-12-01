//! `--render-preview <dir>`：开发用。在屏幕外把新版面板（深色、浅色，外加深色展开态）和桌面窗口画成 PNG。
//! 不建窗口、不上屏，不需要屏幕录制权限：NSView 的 cacheDisplayInRect:toBitmapImageRep: 直接调 drawRect:。
//! 输出的是动效结束后的静止帧，数据是 dash::typical_snapshot()。

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::{AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSBitmapImageFileType, NSBitmapImageRep, NSView};
use objc2_foundation::{MainThreadMarker, NSDictionary, NSPoint, NSRect, NSSize, NSString};

use super::dash_draw;
use super::theme::{self, DARK, LIGHT, Palette, size};
use crate::dash::{self, CardId, DashModel, DeskModel};

#[derive(Clone)]
enum Scene {
    Panel(Box<DashModel>, Option<CardId>),
    Desk(Box<DeskModel>, bool),
}

pub struct Ivars {
    scene: RefCell<Scene>,
    palette: RefCell<&'static Palette>,
}

define_class!(
    // SAFETY: NSView 没有额外的子类化要求；PreviewView 不实现 Drop。
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "MMPreviewView"]
    #[ivars = Ivars]
    struct PreviewView;

    impl PreviewView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let f = theme::fonts();
            let p = *self.ivars().palette.borrow();
            match &*self.ivars().scene.borrow() {
                Scene::Panel(m, e) => dash_draw::draw_panel(m, p, f, *e, false),
                Scene::Desk(m, editing) => {
                    // 预览专用：先画一块假壁纸（不是界面的一部分），再把桌面窗口画在中间。
                    dash_draw::fake_wallpaper(self.bounds(), p.dark);
                    dash_draw::translate(DESK_MARGIN, DESK_MARGIN, || dash_draw::draw_desk(m, p, f, *editing, false));
                }
            }
        }
    }
);

/// 桌面窗口预览四周的假壁纸宽度。
const DESK_MARGIN: f64 = 28.0;

/// 渲染倍率：2x，与 Retina 屏一致。
const SCALE: f64 = 2.0;

fn render(mtm: MainThreadMarker, scene: Scene, p: &'static Palette, w: f64, h: f64, path: &std::path::Path) -> Result<(), String> {
    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w, h));
    let this = PreviewView::alloc(mtm).set_ivars(Ivars { scene: RefCell::new(scene), palette: RefCell::new(p) });
    // SAFETY: NSView 的 initWithFrame: 签名正确。
    let view: Retained<PreviewView> = unsafe { msg_send![super(this), initWithFrame: frame] };
    // 2x 位图：先按像素建，再把逻辑尺寸设成点数。
    let rep = view.bitmapImageRepForCachingDisplayInRect(frame).ok_or("建位图失败")?;
    let big = NSSize::new(w * SCALE, h * SCALE);
    let rep2 = make_rep(big).ok_or("建 2x 位图失败")?;
    rep2.setSize(NSSize::new(w, h));
    let _ = rep;
    view.cacheDisplayInRect_toBitmapImageRep(frame, &rep2);
    let props = NSDictionary::new();
    // SAFETY: PNG 类型、空属性字典是合法参数。
    let data = unsafe { rep2.representationUsingType_properties(NSBitmapImageFileType::PNG, &props) }.ok_or("PNG 编码失败")?;
    let ok = data.writeToFile_atomically(&NSString::from_str(&path.to_string_lossy()), true);
    if ok { Ok(()) } else { Err(format!("写文件失败：{}", path.display())) }
}

fn make_rep(px: NSSize) -> Option<Retained<NSBitmapImageRep>> {
    // SAFETY: 标准的 RGBA 8 位位图初始化，planes 传空指针让 AppKit 自己分配。
    unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            px.width as isize,
            px.height as isize,
            8,
            4,
            true,
            false,
            objc2_app_kit::NSDeviceRGBColorSpace,
            0,
            0,
        )
    }
}

/// 开发用：把一个已上屏视图的图层树（后备缓冲 + 形状/渐变图层）画进 2x 位图并存 PNG（MACMON_SNAPSHOT）。
/// 用的是 CALayer renderInContext:，读的是本进程自己的图层，不需要屏幕录制权限。
pub fn snapshot_layer(view: &NSView, path: &std::path::Path) -> Result<(), String> {
    let b = view.bounds();
    let rep = make_rep(NSSize::new(b.size.width * SCALE, b.size.height * SCALE)).ok_or("建位图失败")?;
    let ctx = objc2_app_kit::NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep).ok_or("建图形上下文失败")?;
    // SAFETY: layer / CGContext / renderInContext: 都是公开接口；CGContext 指针在 ctx 存活期间有效。
    unsafe {
        let layer: Option<Retained<objc2::runtime::AnyObject>> = msg_send![view, layer];
        let layer = layer.ok_or("视图没有图层")?;
        let cg: *mut std::ffi::c_void = msg_send![&*ctx, CGContext];
        unsafe extern "C" {
            fn CGContextScaleCTM(c: *mut std::ffi::c_void, sx: f64, sy: f64);
            fn CGContextTranslateCTM(c: *mut std::ffi::c_void, tx: f64, ty: f64);
        }
        // 位图上下文原点在左下；视图图层是翻转的，先上下翻一次。
        CGContextTranslateCTM(cg, 0.0, b.size.height * SCALE);
        CGContextScaleCTM(cg, SCALE, -SCALE);
        let _: () = msg_send![&*layer, renderInContext: cg];
    }
    rep.setSize(b.size);
    let props = NSDictionary::new();
    // SAFETY: PNG 类型、空属性字典是合法参数。
    let data = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &props) }.ok_or("PNG 编码失败")?;
    if data.writeToFile_atomically(&NSString::from_str(&path.to_string_lossy()), true) {
        Ok(())
    } else {
        Err(format!("写文件失败：{}", path.display()))
    }
}

/// 生成全部预览图，返回写出的文件。
pub fn run(dir: &std::path::Path) -> Result<Vec<std::path::PathBuf>, String> {
    let mtm = MainThreadMarker::new().ok_or("必须在主线程运行")?;
    let _app = NSApplication::sharedApplication(mtm);
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let snap = dash::typical_snapshot();
    let m = dash::dash(&snap);
    let d = dash::desk(&snap);
    const DW: f64 = size::DESK_W + 2.0 * DESK_MARGIN;
    const DH: f64 = size::DESK_H + 2.0 * DESK_MARGIN;
    let jobs: [(&str, Scene, &'static Palette, f64, f64); 6] = [
        ("panel-dark.png", Scene::Panel(Box::new(m.clone()), None), &DARK, size::PANEL_W, dash_draw::panel_height(&m, None)),
        ("panel-light.png", Scene::Panel(Box::new(m.clone()), None), &LIGHT, size::PANEL_W, dash_draw::panel_height(&m, None)),
        (
            "panel-dark-expanded.png",
            Scene::Panel(Box::new(m.clone()), Some(CardId::Memory)),
            &DARK,
            size::PANEL_W,
            dash_draw::panel_height(&m, Some(CardId::Memory)),
        ),
        ("desktop-dark.png", Scene::Desk(Box::new(d.clone()), false), &DARK, DW, DH),
        ("desktop-light.png", Scene::Desk(Box::new(d.clone()), false), &LIGHT, DW, DH),
        ("desktop-editing.png", Scene::Desk(Box::new(d), true), &DARK, DW, DH),
    ];
    let mut out = Vec::new();
    for (name, scene, p, w, h) in jobs {
        let path = dir.join(name);
        render(mtm, scene, p, w, h, &path)?;
        out.push(path);
    }
    Ok(out)
}
