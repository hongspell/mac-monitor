//! `--render-preview <dir> [--theme instrument|field|correspondence|all] [--lang zh|en|all]`：开发用。
//! 在屏幕外把每套风格的面板和桌面窗口（深色、浅色 × 中文、英文）画成 PNG，和 HTML 设计稿对照。
//! 不建窗口、不上屏，不需要屏幕录制权限：先让视图把静态内容画进它的后备图层，再用 CALayer renderInContext:
//! 把整棵图层树（含里程表、刻度、星芒、摘要文字等动画图层的最终状态）画进位图。
//! 毛玻璃只有上屏才有，这里用假壁纸 + 一层半透明纸色模拟；数据是 dash::typical_snapshot()。

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, msg_send};
use objc2_app_kit::{
    NSApplication, NSBitmapImageFileType, NSBitmapImageRep, NSGradient, NSGraphicsContext, NSView,
};
use objc2_foundation::{MainThreadMarker, NSDictionary, NSPoint, NSRect, NSSize, NSString};

use super::desktop::DesktopView;
use super::panel::PanelView;
use super::theme::{DARK, LIGHT, Palette, Style, Tok, fill, rect};
use crate::dash::{self, CardId};
use crate::i18n::Lang;

/// 渲染倍率：2x，与 Retina 屏一致。
const SCALE: f64 = 2.0;
/// 四周的假壁纸宽度。
const MARGIN: f64 = 28.0;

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

unsafe extern "C" {
    fn CGContextScaleCTM(c: *mut std::ffi::c_void, sx: f64, sy: f64);
    fn CGContextTranslateCTM(c: *mut std::ffi::c_void, tx: f64, ty: f64);
    fn CGContextSaveGState(c: *mut std::ffi::c_void);
    fn CGContextRestoreGState(c: *mut std::ffi::c_void);
}

fn save_png(rep: &NSBitmapImageRep, path: &std::path::Path) -> Result<(), String> {
    let props = NSDictionary::new();
    // SAFETY: PNG 类型、空属性字典是合法参数。
    let data =
        unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &props) }
            .ok_or("PNG 编码失败")?;
    if data.writeToFile_atomically(&NSString::from_str(&path.to_string_lossy()), true) {
        Ok(())
    } else {
        Err(format!("写文件失败：{}", path.display()))
    }
}

/// 把视图（静态内容 + 图层树）画进位图里 (x, y) 处（位图坐标，左上原点），返回前先画好背景。
fn render_view(
    view: &NSView,
    w: f64,
    h: f64,
    radius: f64,
    p: &Palette,
    path: &std::path::Path,
) -> Result<(), String> {
    let (tw, th) = (w + 2.0 * MARGIN, h + 2.0 * MARGIN);
    let rep = make_rep(NSSize::new(tw * SCALE, th * SCALE)).ok_or("建位图失败")?;
    rep.setSize(NSSize::new(tw, th));
    let ctx =
        NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep).ok_or("建图形上下文失败")?;
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&ctx));
    // 假壁纸（不是界面的一部分）
    let (a, b) = if p.dark {
        (Tok(0x2B2440, 1.0), Tok(0x1D3047, 1.0))
    } else {
        (Tok(0xE9C9A6, 1.0), Tok(0xB9CBE6, 1.0))
    };
    if let Some(g) =
        NSGradient::initWithStartingColor_endingColor(NSGradient::alloc(), &a.color(), &b.color())
    {
        g.drawInRect_angle(rect(0.0, 0.0, tw, th), 35.0);
    }
    // 模拟毛玻璃：一层纸色（上屏时是 NSVisualEffectView）
    let mat = if p.dark {
        Tok(0x24231F, 0.86)
    } else {
        Tok(0xF4F2EC, 0.86)
    };
    fill(rect(MARGIN, MARGIN, w, h), radius, mat);
    NSGraphicsContext::restoreGraphicsState_class();
    // 图层树：位图上下文原点在左下，视图图层是翻转的，先上下翻。
    // SAFETY: layer / CGContext / display / renderInContext: 都是公开接口；CGContext 在 ctx 存活期间有效。
    unsafe {
        let layer: Option<Retained<AnyObject>> = msg_send![view, layer];
        let layer = layer.ok_or("视图没有图层")?;
        let _: () = msg_send![&*layer, setContentsScale: SCALE];
        let _: () = msg_send![&*layer, setNeedsDisplay];
        let _: () = msg_send![&*layer, displayIfNeeded];
        let cg: *mut std::ffi::c_void = msg_send![&*ctx, CGContext];
        CGContextSaveGState(cg);
        // 位图尺寸已设成点数，上下文本身就是 2x。
        CGContextTranslateCTM(cg, 0.0, th);
        CGContextScaleCTM(cg, 1.0, -1.0);
        CGContextTranslateCTM(cg, MARGIN, MARGIN);
        let _: () = msg_send![&*layer, renderInContext: cg];
        CGContextRestoreGState(cg);
    }
    save_png(&rep, path)
}

/// 开发用：把一个已上屏视图的图层树画进 2x 位图并存 PNG（MACMON_SNAPSHOT）。
pub fn snapshot_layer(view: &NSView, path: &std::path::Path) -> Result<(), String> {
    let b = view.bounds();
    let rep =
        make_rep(NSSize::new(b.size.width * SCALE, b.size.height * SCALE)).ok_or("建位图失败")?;
    let ctx =
        NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep).ok_or("建图形上下文失败")?;
    // SAFETY: 同 render_view。
    unsafe {
        let layer: Option<Retained<AnyObject>> = msg_send![view, layer];
        let layer = layer.ok_or("视图没有图层")?;
        let cg: *mut std::ffi::c_void = msg_send![&*ctx, CGContext];
        CGContextTranslateCTM(cg, 0.0, b.size.height * SCALE);
        CGContextScaleCTM(cg, SCALE, -SCALE);
        let _: () = msg_send![&*layer, renderInContext: cg];
    }
    rep.setSize(b.size);
    save_png(&rep, path)
}

fn styles_from(arg: Option<&str>) -> Result<Vec<Style>, String> {
    match arg {
        None | Some("all") => Ok(Style::ALL.to_vec()),
        Some(s) => Style::parse(s)
            .map(|x| vec![x])
            .ok_or_else(|| format!("未知风格：{s}（instrument | field | correspondence | all）")),
    }
}

fn langs_from(arg: Option<&str>) -> Result<Vec<Lang>, String> {
    match arg {
        None | Some("all") => Ok(vec![Lang::Zh, Lang::En]),
        Some("zh") => Ok(vec![Lang::Zh]),
        Some("en") => Ok(vec![Lang::En]),
        Some(s) => Err(format!("未知语言：{s}（zh | en | all）")),
    }
}

/// 生成预览图，返回写出的文件。
pub fn run(
    dir: &std::path::Path,
    theme_arg: Option<&str>,
    lang_arg: Option<&str>,
) -> Result<Vec<std::path::PathBuf>, String> {
    let mtm = MainThreadMarker::new().ok_or("必须在主线程运行")?;
    let _app = NSApplication::sharedApplication(mtm);
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let snap = dash::typical_snapshot();
    let mut out = Vec::new();
    for style in styles_from(theme_arg)? {
        for lang in langs_from(lang_arg)? {
            let lc = if lang == Lang::Zh { "zh" } else { "en" };
            for (pal, pc) in [(&DARK, "dark"), (&LIGHT, "light")] {
                // 面板（折叠）
                let v = PanelView::new(mtm, style);
                v.set_palette(pal);
                let _ = v.set_model(dash::dash(&snap, lang));
                let path = dir.join(format!("{}-panel-{pc}-{lc}.png", style.name()));
                render_view(&v, v.width(), v.height(), 16.0, pal, &path)?;
                out.push(path);
                // 展开“内存”（只出深色）
                if pc == "dark" {
                    v.set_expanded(Some(CardId::Memory));
                    let path = dir.join(format!("{}-panel-{pc}-{lc}-expanded.png", style.name()));
                    render_view(&v, v.width(), v.height(), 16.0, pal, &path)?;
                    out.push(path);
                }
                // 桌面窗口
                let d = DesktopView::new(mtm, style);
                d.set_palette(pal);
                d.set_model(dash::desk(&snap, lang), true);
                let s = d.size();
                let path = dir.join(format!("{}-desktop-{pc}-{lc}.png", style.name()));
                render_view(&d, s.width, s.height, 18.0, pal, &path)?;
                out.push(path);
            }
        }
    }
    let _ = NSPoint::new(0.0, 0.0);
    let _: NSRect = rect(0.0, 0.0, 0.0, 0.0);
    Ok(out)
}
