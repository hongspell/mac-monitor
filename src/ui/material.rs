//! 数据区的材质方案（docs/design/material-bench.md）：宿主视图下面的一层“衬底”视图。
//! - A：什么也不放（数据区的色调、内阴影、渐变描边都在内容视图的 drawRect 里画）。
//! - B：每个数据区一个设了 compositingFilter（softLight 混合）的色调图层，“更密的玻璃”，不额外模糊。
//! - C：每个数据区嵌一层 withinWindow 的 NSVisualEffectView（磨砂叠磨砂）。
//! - D（只用于桌面窗口）：读壁纸、按窗口位置裁剪、Core Image 模糊一次，作为静态背景；外层毛玻璃改成不模糊。
//!   动态壁纸（一个文件里多张图）或读不到时回退 A。不需要屏幕录制权限（只读壁纸文件）。

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{MainThreadOnly, msg_send};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSScreen, NSView, NSVisualEffectBlendingMode,
    NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWorkspace,
};
use objc2_foundation::{MainThreadMarker, NSNumber, NSPoint, NSRect, NSSize, NSString};

use super::ca::{self, Layer};
use super::theme::{Material, Palette};

#[link(name = "CoreImage", kind = "framework")]
unsafe extern "C" {
    static kCIContextUseSoftwareRenderer: *const std::ffi::c_void;
}
#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    fn CGImageSourceCreateWithURL(
        url: *const std::ffi::c_void,
        options: *const std::ffi::c_void,
    ) -> *const std::ffi::c_void;
    fn CGImageSourceGetCount(src: *const std::ffi::c_void) -> usize;
    fn CGImageSourceCreateThumbnailAtIndex(
        src: *const std::ffi::c_void,
        index: usize,
        options: *const std::ffi::c_void,
    ) -> *const std::ffi::c_void;
    fn CGImageSourceCreateImageAtIndex(
        src: *const std::ffi::c_void,
        index: usize,
        options: *const std::ffi::c_void,
    ) -> *const std::ffi::c_void;
}
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGImageGetWidth(image: *const std::ffi::c_void) -> usize;
    static kCGImageSourceCreateThumbnailFromImageIfAbsent: *const std::ffi::c_void;
    static kCGImageSourceThumbnailMaxPixelSize: *const std::ffi::c_void;
    static kCGImageSourceSubsampleFactor: *const std::ffi::c_void;
}

/// 壁纸按这个最长边解码（模糊以后看不出分辨率）。注意：没有内嵌缩略图的 HEIF 仍会被整张解码（6K 壁纸峰值约 118 MB，D-040）。
const WALL_MAX_PX: f64 = 1024.0;
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: *const std::ffi::c_void);
}

/// 上次同步的签名：数据区矩形、方案、是否不透明、是否深色。
type Sig = (Vec<(i64, i64, i64, i64)>, Material, bool, bool);

enum Item {
    Layer(Layer),
    Effect(Retained<NSVisualEffectView>),
}

/// 衬底视图：放在外层毛玻璃里、内容视图下面，大小跟外层一致。
pub struct Underlay {
    view: Retained<NSView>,
    items: Vec<Item>,
    sig: Option<Sig>,
    /// D 方案的静态背景（CGImage，+1 引用，换图时释放）。
    wall: Option<*const std::ffi::c_void>,
}

impl Underlay {
    pub fn new(mtm: MainThreadMarker, outer: &NSView, content: &NSView) -> Underlay {
        let view = NSView::initWithFrame(NSView::alloc(mtm), outer.bounds());
        view.setWantsLayer(true);
        view.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        outer.addSubview_positioned_relativeTo(
            &view,
            objc2_app_kit::NSWindowOrderingMode::Below,
            Some(content),
        );
        Underlay {
            view,
            items: vec![],
            sig: None,
            wall: None,
        }
    }

    fn layer(&self) -> Option<Layer> {
        // SAFETY: 层支持的视图，layer 属性返回它的后备图层。
        unsafe { msg_send![&*self.view, layer] }
    }

    /// 按数据区矩形（内容视图的翻转坐标）放 B 的混合图层或 C 的嵌套毛玻璃；A/D/不透明时清空。
    pub fn sync(
        &mut self,
        rects: &[(NSRect, f64)],
        mat: Material,
        p: &Palette,
        opaque: bool,
        height: f64,
    ) {
        let key: Vec<(i64, i64, i64, i64)> = rects
            .iter()
            .map(|(r, _)| {
                (
                    r.origin.x as i64,
                    r.origin.y as i64,
                    r.size.width as i64,
                    r.size.height as i64,
                )
            })
            .collect();
        let sig = (key, mat, opaque, p.dark);
        if self.sig.as_ref() == Some(&sig) {
            return;
        }
        self.sig = Some(sig);
        for it in self.items.drain(..) {
            match it {
                Item::Layer(l) => ca::remove(&l),
                Item::Effect(e) => e.removeFromSuperview(),
            }
        }
        if opaque {
            return;
        }
        let mtm = self.view.mtm();
        for (r, radius) in rects {
            // 衬底视图不翻转：y 从下往上。
            let fr = NSRect::new(
                NSPoint::new(r.origin.x, height - r.origin.y - r.size.height),
                r.size,
            );
            match mat {
                Material::B => {
                    let Some(root) = self.layer() else { return };
                    let Some(l) = ca::plain(2.0) else { return };
                    let tint = if p.dark {
                        super::theme::Tok(0x000000, 0.45)
                    } else {
                        super::theme::Tok(0xFFFFFF, 0.62)
                    };
                    ca::no_actions(|| {
                        ca::set_frame(&l, fr);
                        ca::set_corner_radius(&l, *radius);
                        ca::set_background(&l, &tint.color());
                        // SAFETY: compositingFilter 接受 Core Image 混合滤镜名。
                        unsafe {
                            let _: () = msg_send![&*l, setCompositingFilter: &*NSString::from_str("softLightBlendMode")];
                        }
                    });
                    ca::add(&root, &l);
                    self.items.push(Item::Layer(l));
                }
                Material::C => {
                    let e = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), fr);
                    e.setMaterial(NSVisualEffectMaterial::Menu);
                    e.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
                    e.setState(NSVisualEffectState::Active);
                    e.setWantsLayer(true);
                    // SAFETY: 层支持的视图，layer 属性返回它的后备图层。
                    let el: Option<Layer> = unsafe { msg_send![&*e, layer] };
                    if let Some(el) = el {
                        ca::set_corner_radius(&el, *radius);
                        ca::set_masks_to_bounds(&el, true);
                    }
                    self.view.addSubview(&e);
                    self.items.push(Item::Effect(e));
                }
                Material::A | Material::D => {}
            }
        }
    }

    /// D 方案：把窗口下面那块壁纸模糊一次作为背景。返回是否成功（失败时调用方回退 A）。
    pub fn set_wallpaper(&mut self, window_frame: NSRect, screen: &NSScreen) -> bool {
        let img = blurred_wallpaper(window_frame, screen);
        let Some(root) = self.layer() else {
            return false;
        };
        if let Some(old) = self.wall.take() {
            // SAFETY: old 是 createCGImage:fromRect: 返回的 +1 引用，只释放一次。
            unsafe { CFRelease(old) };
        }
        match img {
            Some(cg) => {
                ca::no_actions(|| ca::set_contents(&root, cg));
                self.wall = Some(cg);
                true
            }
            None => {
                ca::no_actions(|| ca::set_contents(&root, std::ptr::null()));
                false
            }
        }
    }

    pub fn clear_wallpaper(&mut self) {
        if let Some(root) = self.layer() {
            ca::no_actions(|| ca::set_contents(&root, std::ptr::null()));
        }
        if let Some(old) = self.wall.take() {
            // SAFETY: 同上。
            unsafe { CFRelease(old) };
        }
    }
}

impl Drop for Underlay {
    fn drop(&mut self) {
        self.clear_wallpaper();
        self.view.removeFromSuperview();
    }
}

/// 外层毛玻璃按方案设状态：D 时不模糊（背景是静态图）。
pub fn outer_state(e: &NSVisualEffectView, mat: Material, wallpaper_ok: bool) {
    if mat == Material::D && wallpaper_ok {
        e.setState(NSVisualEffectState::Inactive);
    } else {
        e.setState(NSVisualEffectState::Active);
    }
}

/// 读壁纸、裁出窗口下面那块（壁纸按“填满屏幕”缩放）、高斯模糊 + 提高饱和度，返回 +1 的 CGImage。
fn blurred_wallpaper(window_frame: NSRect, screen: &NSScreen) -> Option<*const std::ffi::c_void> {
    let ws = NSWorkspace::sharedWorkspace();
    let url = ws.desktopImageURLForScreen(screen)?;
    let ext = url
        .pathExtension()
        .map(|e| e.to_string().to_ascii_lowercase())
        .unwrap_or_default();
    if ext == "madesktop" {
        return None; // 动态（航拍）壁纸
    }
    // SAFETY: Core Image / ImageIO 的公开接口；所有对象在本函数内使用（自动释放池里），CGImage 以 +1 返回给调用方。
    objc2::rc::autoreleasepool(|_| unsafe {
        let src = CGImageSourceCreateWithURL(
            (&*url as *const objc2_foundation::NSURL).cast(),
            std::ptr::null(),
        );
        if src.is_null() {
            return None;
        }
        if CGImageSourceGetCount(src) != 1 {
            CFRelease(src);
            return None; // 动态壁纸（一个 heic 里多张图）：回退 A
        }
        // 只解码一张最长边 1024 px 的缩略图
        let dict_cls = AnyClass::get(c"NSDictionary")?;
        // 解码时就按 8 倍下采样（JPEG/HEIF 支持），不在内存里展开整张大图。
        let keys: [*const std::ffi::c_void; 3] = [
            kCGImageSourceCreateThumbnailFromImageIfAbsent,
            kCGImageSourceThumbnailMaxPixelSize,
            kCGImageSourceSubsampleFactor,
        ];
        let yes = NSNumber::new_bool(true);
        let max = NSNumber::new_f64(WALL_MAX_PX);
        let sub = NSNumber::new_i32(8);
        let vals: [*const AnyObject; 3] = [
            (&*yes as *const NSNumber).cast(),
            (&*max as *const NSNumber).cast(),
            (&*sub as *const NSNumber).cast(),
        ];
        let opts: Option<Retained<AnyObject>> = msg_send![dict_cls, dictionaryWithObjects: vals.as_ptr(), forKeys: keys.as_ptr().cast::<*const AnyObject>(), count: 3usize];
        let opts = opts?;
        // 先试按 8 倍下采样直接解码（HEIF/JPEG 的解码器在解码时就缩小，不展开整张大图）；不行再用缩略图接口。
        let sk: [*const std::ffi::c_void; 1] = [kCGImageSourceSubsampleFactor];
        let sv: [*const AnyObject; 1] = [(&*sub as *const NSNumber).cast()];
        let sopts: Option<Retained<AnyObject>> = msg_send![dict_cls, dictionaryWithObjects: sv.as_ptr(), forKeys: sk.as_ptr().cast::<*const AnyObject>(), count: 1usize];
        let sopts = sopts?;
        let mut thumb =
            CGImageSourceCreateImageAtIndex(src, 0, (&*sopts as *const AnyObject).cast());
        // HEIF 不理会下采样（得到的还是整张大图，之后 Core Image 会把它整张解码），这时改用缩略图接口。
        if !thumb.is_null() && (CGImageGetWidth(thumb) as f64) > WALL_MAX_PX * 2.0 {
            CFRelease(thumb);
            thumb = std::ptr::null();
        }
        if thumb.is_null() {
            thumb =
                CGImageSourceCreateThumbnailAtIndex(src, 0, (&*opts as *const AnyObject).cast());
        }
        CFRelease(src);
        if thumb.is_null() {
            return None;
        }
        let ci_cls = AnyClass::get(c"CIImage")?;
        let ctx_cls = AnyClass::get(c"CIContext")?;
        let image: Option<Retained<AnyObject>> =
            msg_send![ci_cls, imageWithCGImage: thumb.cast::<AnyObject>()];
        let image = image?;
        let ext_r: NSRect = msg_send![&*image, extent];
        crate::log::trace(&format!(
            "wallpaper .{ext} thumb {}x{}",
            ext_r.size.width, ext_r.size.height
        ));
        let sf = screen.frame();
        let (iw, ih) = (ext_r.size.width, ext_r.size.height);
        if iw < 1.0 || ih < 1.0 {
            CFRelease(thumb);
            return None;
        }
        // 填满屏幕：缩放 k，居中裁掉多余部分（单位：点 → 缩略图像素）。
        let k = (sf.size.width / iw).max(sf.size.height / ih);
        let (offx, offy) = (
            (sf.size.width - iw * k) / 2.0,
            (sf.size.height - ih * k) / 2.0,
        );
        let wx = window_frame.origin.x - sf.origin.x;
        let wy = window_frame.origin.y - sf.origin.y;
        let crop = NSRect::new(
            NSPoint::new((wx - offx) / k, (wy - offy) / k),
            NSSize::new(window_frame.size.width / k, window_frame.size.height / k),
        );
        let clamped: Retained<AnyObject> = msg_send![&*image, imageByClampingToExtent];
        let sigma = 24.0 / k; // 屏幕上约 24 pt 的模糊
        let blurred: Retained<AnyObject> =
            msg_send![&*clamped, imageByApplyingGaussianBlurWithSigma: sigma];
        let params = objc2_foundation::NSDictionary::from_retained_objects(
            &[&*NSString::from_str("inputSaturation")],
            &[NSNumber::new_f64(1.6)],
        );
        let sat: Retained<AnyObject> = msg_send![&*blurred, imageByApplyingFilter: &*NSString::from_str("CIColorControls"), withInputParameters: &*params];
        // 软件渲染：图很小，不为它建 GPU 上下文。
        let ckeys: [*const std::ffi::c_void; 1] = [kCIContextUseSoftwareRenderer];
        let cvals: [*const AnyObject; 1] = [(&*yes as *const NSNumber).cast()];
        let copts: Option<Retained<AnyObject>> = msg_send![dict_cls, dictionaryWithObjects: cvals.as_ptr(), forKeys: ckeys.as_ptr().cast::<*const AnyObject>(), count: 1usize];
        let copts = copts?;
        let ctx: Option<Retained<AnyObject>> = msg_send![ctx_cls, contextWithOptions: &*copts];
        let ctx = ctx?;
        let cg: *const super::ca::CGImage = msg_send![&*ctx, createCGImage: &*sat, fromRect: crop];
        let cg: *const std::ffi::c_void = cg.cast();
        CFRelease(thumb);
        if cg.is_null() { None } else { Some(cg) }
    })
}
