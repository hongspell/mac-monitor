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
use super::theme::widget::Layout;
use super::theme::{DARK, LIGHT, Palette, Style, Tok, fill, rect};
use crate::dash::{self, CardId};
use crate::i18n::Lang;
use crate::modules::{Mods, Module};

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
    render_view_bg(view, w, h, radius, p, path, false)
}

/// `raw_blur`：透明度对照用，模拟的“毛玻璃”只做模糊感（很淡的一层），让底色的差别看得出来。
fn render_view_bg(
    view: &NSView,
    w: f64,
    h: f64,
    radius: f64,
    p: &Palette,
    path: &std::path::Path,
    raw_blur: bool,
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
    let a = if raw_blur { 0.25 } else { 0.86 };
    let mat = if p.dark {
        Tok(0x24231F, a)
    } else {
        Tok(0xF4F2EC, a)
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
        let cg = super::ca::cg_context_of(&ctx);
        CGContextSaveGState(cg);
        // 位图尺寸已设成点数，上下文本身就是 2x。
        CGContextTranslateCTM(cg, 0.0, th);
        CGContextScaleCTM(cg, 1.0, -1.0);
        CGContextTranslateCTM(cg, MARGIN, MARGIN);
        super::ca::render_in(&layer, cg);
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
        let cg = super::ca::cg_context_of(&ctx);
        CGContextTranslateCTM(cg, 0.0, b.size.height * SCALE);
        CGContextScaleCTM(cg, SCALE, -SCALE);
        super::ca::render_in(&layer, cg);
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
                    // 默认设置：不画文字摘要。
                    v.set_summary(false);
                    let path = dir.join(format!("{}-panel-{pc}-{lc}-plain.png", style.name()));
                    render_view(&v, v.width(), v.height(), 16.0, pal, &path)?;
                    out.push(path);
                    v.set_summary(true);
                    v.set_expanded(Some(CardId::Memory));
                    let path = dir.join(format!("{}-panel-{pc}-{lc}-expanded.png", style.name()));
                    render_view(&v, v.width(), v.height(), 16.0, pal, &path)?;
                    out.push(path);
                    // 展开“磁盘”并显示摘要依据：检查长名称不和数值重叠、依据换行（D-047）
                    v.set_expanded_basis(Some(CardId::Disk), true);
                    let path = dir.join(format!("{}-panel-{pc}-{lc}-disk-basis.png", style.name()));
                    render_view(&v, v.width(), v.height(), 16.0, pal, &path)?;
                    out.push(path);
                    v.set_expanded_basis(None, false);
                    // 压力场景（D-048）：展开 CPU（英文小结要换行）；很长的卷名、网络暂时没值。
                    v.set_expanded(Some(CardId::Cpu));
                    let path = dir.join(format!("{}-panel-{pc}-{lc}-stress-cpu.png", style.name()));
                    render_view(&v, v.width(), v.height(), 16.0, pal, &path)?;
                    out.push(path);
                    let mut hard = snap.clone();
                    hard.network = None;
                    if let Some(vol) = hard.volumes.as_mut().and_then(|v| v.first_mut()) {
                        vol.name = "Backup of Macintosh HD - Data 2026 (external SSD)".into();
                    }
                    let _ = v.set_model(dash::dash(&hard, lang));
                    v.set_expanded(Some(CardId::Disk));
                    let path =
                        dir.join(format!("{}-panel-{pc}-{lc}-stress-disk.png", style.name()));
                    render_view(&v, v.width(), v.height(), 16.0, pal, &path)?;
                    out.push(path);
                    let _ = v.set_model(dash::dash(&snap, lang));
                    v.set_expanded(None);
                }
                // 桌面窗口（默认：卡片 + 默认模块）
                let d = DesktopView::new(mtm, style, Layout::Card, Mods::desk_default());
                d.set_palette(pal);
                d.set_model(dash::desk(&snap, lang, Mods::desk_default()), true);
                let s = d.size();
                let path = dir.join(format!("{}-desktop-{pc}-{lc}.png", style.name()));
                render_view(&d, s.width, s.height, 18.0, pal, &path)?;
                out.push(path);
            }
            // 4 种排版（6 个模块），深浅色各一张。
            let six = Mods::of(&[
                Module::Cpu,
                Module::Mem,
                Module::Temp,
                Module::Gpu,
                Module::Net,
                Module::Bat,
            ]);
            for (pal, pc) in [(&DARK, "dark"), (&LIGHT, "light")] {
                for layout in Layout::ALL {
                    let d = DesktopView::new(mtm, style, layout, six);
                    d.set_palette(pal);
                    d.set_model(dash::desk(&snap, lang, six), true);
                    let s = d.size();
                    let path = dir.join(format!(
                        "{}-widget-{}-{pc}-{lc}.png",
                        style.name(),
                        layout.name()
                    ));
                    render_view(&d, s.width, s.height, 18.0, pal, &path)?;
                    out.push(path);
                }
            }
        }
        // 透明度对照：面板和桌面窗口在 0 / 50（默认）/ 100。
        if langs_from(lang_arg)?.contains(&Lang::En) {
            for bg in [0u8, crate::ui::theme::OPACITY_KNEE, 100] {
                let v = PanelView::new(mtm, style);
                v.set_palette(&DARK);
                v.set_opacity(bg);
                let _ = v.set_model(dash::dash(&snap, Lang::En));
                let path = dir.join(format!("{}-panel-opacity{bg}-dark-en.png", style.name()));
                render_view_bg(&v, v.width(), v.height(), 16.0, &DARK, &path, true)?;
                out.push(path);
                let d = DesktopView::new(mtm, style, Layout::Card, Mods::desk_default());
                d.set_palette(&LIGHT);
                d.set_opacity(bg);
                d.set_model(dash::desk(&snap, Lang::En, Mods::desk_default()), true);
                let s = d.size();
                let path = dir.join(format!("{}-widget-opacity{bg}-light-en.png", style.name()));
                render_view_bg(&d, s.width, s.height, 18.0, &LIGHT, &path, true)?;
                out.push(path);
            }
        }
    }
    // 菜单栏 3 种样式 × 深浅色（两种模块组合），并检查分隔线的像素位置。
    out.extend(menubar_previews(dir, &snap)?);
    let _ = NSPoint::new(0.0, 0.0);
    let _: NSRect = rect(0.0, 0.0, 0.0, 0.0);
    Ok(out)
}

/// 菜单栏样式预览：在假菜单栏底色上画 3 种样式；顺便检查“上下叠放”的分隔线（像素级）：
/// 竖线所在的列有墨、左右相邻的列在竖线范围内没有墨，竖线上下的空白相等（垂直居中）。
fn menubar_previews(
    dir: &std::path::Path,
    snap: &crate::store::Snapshot,
) -> Result<Vec<std::path::PathBuf>, String> {
    use super::theme::menubar::{self, MenuStyle};
    let mut out = vec![];
    let h = 24.0;
    let sets = [
        ("default", Mods::menu_default()),
        (
            "four",
            Mods::of(&[Module::Cpu, Module::Mem, Module::Temp, Module::Net]),
        ),
        ("all", Mods(0xFF)),
        // 默认设置：不画 ✻。
        ("plain", Mods::menu_default()),
    ];
    // 用户常用的六项（默认设置，不画 ✻）：平时接着电源没在充；紧张时磁盘和 CPU 变色、在充电。
    let six = Mods::of(&[
        Module::Cpu,
        Module::Mem,
        Module::Temp,
        Module::Gpu,
        Module::Bat,
        Module::Disk,
    ]);
    let sets = sets.into_iter().chain([("six", six), ("six-tight", six)]);
    let mut plugged = snap.clone();
    if let Some(b) = plugged.battery.as_mut() {
        b.state = crate::sampler::battery::ChargeState::OnAc;
        b.percent = 90.0;
    }
    let mut tight = plugged.clone();
    if let Some(b) = tight.battery.as_mut() {
        b.state = crate::sampler::battery::ChargeState::Charging;
    }
    if let Some(c) = tight.cpu.as_mut() {
        c.total = 97.0;
    }
    if let Some(m) = tight.memory.as_mut() {
        m.used = m.total / 100 * 92;
    }
    if let Some(vol) = tight.volumes.as_mut().and_then(|v| v.first_mut()) {
        vol.used = vol.total / 100 * 96;
        vol.available = vol.total - vol.used;
    }
    for (name, mods) in sets {
        let snap = match name {
            "six" => &plugged,
            "six-tight" => &tight,
            _ => snap,
        };
        let v = crate::view::MenuVals {
            hide_star: matches!(name, "plain" | "six" | "six-tight"),
            ..crate::view::menu_vals(snap, mods)
        };
        for style in MenuStyle::ALL {
            let w = menubar::width(style, mods, menubar::star_shown(&v)).ceil();
            for dark in [true, false] {
                let rep = make_rep(NSSize::new(w * SCALE, h * SCALE)).ok_or("建位图失败")?;
                rep.setSize(NSSize::new(w, h));
                let ctx = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep)
                    .ok_or("建图形上下文失败")?;
                NSGraphicsContext::saveGraphicsState_class();
                NSGraphicsContext::setCurrentContext(Some(&ctx));
                let bg = if dark {
                    Tok(0x2A2A2E, 1.0)
                } else {
                    Tok(0xE8E8EC, 1.0)
                };
                fill(rect(0.0, 0.0, w, h), 0.0, bg);
                // 和菜单栏项同一张图（翻转的绘制回调），这里指定深浅色。
                let img = menubar::image_with(style, &v, w, h, Some(dark));
                img.drawInRect(rect(0.0, 0.0, w, h));
                NSGraphicsContext::restoreGraphicsState_class();
                if style == MenuStyle::Stacked && dark {
                    check_dividers(&rep, &v, w, h, bg)?;
                }
                let path = dir.join(format!(
                    "menubar-{}-{name}-{}.png",
                    style.name(),
                    if dark { "dark" } else { "light" }
                ));
                save_png(&rep, &path)?;
                out.push(path);
            }
        }
    }
    Ok(out)
}

fn check_dividers(
    rep: &NSBitmapImageRep,
    v: &crate::view::MenuVals,
    w: f64,
    h: f64,
    bg: Tok,
) -> Result<(), String> {
    use super::theme::menubar::{self, MenuStyle};
    let xs = menubar::divider_xs(MenuStyle::Stacked, v, w);
    let ink = |px: isize, py: isize| -> bool {
        rep.colorAtX_y(px, py).is_some_and(|c| {
            let c = c.colorUsingColorSpace(&objc2_app_kit::NSColorSpace::sRGBColorSpace());
            c.is_some_and(|c| {
                let r = (c.redComponent() * 255.0).round() as u32;
                let g = (c.greenComponent() * 255.0).round() as u32;
                let b = (c.blueComponent() * 255.0).round() as u32;
                let bgc = bg.0;
                (r, g, b) != ((bgc >> 16) & 0xFF, (bgc >> 8) & 0xFF, bgc & 0xFF)
            })
        })
    };
    let ph = (h * SCALE) as isize;
    for x in xs {
        // 1 物理像素宽的竖线：中心 x（点）落在像素 x*2-1 和 x*2 的交界，画在 x*2-1 列（宽 0.5 点 = 1 像素，左半边）
        // 或两列各半：取墨最多的那一列。
        let c0 = (x * SCALE) as isize;
        let cands = [c0 - 1, c0];
        let col = cands
            .iter()
            .copied()
            .max_by_key(|c| (0..ph).filter(|y| ink(*c, *y)).count())
            .unwrap_or(c0);
        let rows: Vec<isize> = (0..ph).filter(|y| ink(col, *y)).collect();
        let (Some(top), Some(bot)) = (rows.first(), rows.last()) else {
            return Err(format!("x={x}：没画出分隔线"));
        };
        let above = *top;
        let below = ph - 1 - *bot;
        if (above - below).abs() > 1 {
            return Err(format!(
                "x={x}：分隔线没有垂直居中（上 {above} px，下 {below} px）"
            ));
        }
        // 左右相邻两列（各 3 像素内）在竖线范围里没有墨：两侧空隙都在。
        for dx in [-3isize, -2, 2, 3] {
            let c = col + dx;
            if (*top..=*bot).any(|y| ink(c, y)) {
                return Err(format!("x={x}：分隔线旁 {dx} px 有墨，空隙不够"));
            }
        }
    }
    Ok(())
}
