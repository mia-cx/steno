//! The colours, sizes and icons of StenoTab's settings window, measured from its SwiftUI views on macOS 27.3.
use gpui_kit::{component::theme::Theme, *};
use objc2::{AnyThread, rc::Retained};
use objc2_app_kit::*;
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};
use std::{cell::RefCell, collections::HashMap, sync::Arc};

pub const SIDEBAR_WIDTH: f32 = 205.;
pub const SIDEBAR_TOP: f32 = 42.;
pub const SIDEBAR_ROW: f32 = 32.;
pub const BODY: f32 = 13.;
pub const CAPTION: f32 = 10.;

#[derive(Clone, Copy)]
pub struct Look {
    pub window: Hsla,
    pub sidebar: Hsla,
    pub label: Hsla,
    pub secondary: Hsla,
    pub divider: Hsla,
    pub button: Hsla,
    pub button_hover: Hsla,
    /// The selected page while another app is in front.
    pub selected: Hsla,
    /// A switch that is off.
    pub track: Hsla,
    pub accent: Hsla,
    pub green: Hsla,
    pub red: Hsla,
}

impl Look {
    pub fn of(cx: &App) -> Self {
        let color = |light: u32, dark: u32| Hsla::from(rgba(if Theme::global(cx).is_dark() { dark } else { light }));
        Self {
            window: color(0xffffffff, 0x1e1e1eff),
            sidebar: color(0xedededff, 0x252526ff),
            label: color(0x000000d9, 0xffffffd9),
            secondary: color(0x00000080, 0xffffff8c),
            divider: color(0xe6e6e6ff, 0x343434ff),
            button: color(0xecececff, 0x363636ff),
            button_hover: color(0xe0e0e0ff, 0x424242ff),
            selected: color(0xd9d9daff, 0x3a3a3bff),
            track: color(0xd1d1d3ff, 0x4d4d4fff),
            accent: color(0x007affff, 0x007affff),
            green: color(0x34c759ff, 0x30d158ff),
            red: color(0xff383cff, 0xff4245ff),
        }
    }
}

/// Gives GPUI Kit's own controls the same colours, for light or dark mode.
pub fn apply(mode: Option<WindowAppearance>, cx: &mut App) {
    match mode {
        Some(mode) => Theme::change(mode, None, cx),
        None => Theme::sync_system_appearance(None, cx),
    }
    let look = Look::of(cx);
    Theme::update(cx, |theme| {
        theme.font_size = px(BODY);
        theme.radius = px(6.);
        theme.shadow = false;
        theme.colors.background = look.window;
        theme.colors.foreground = look.label;
        theme.colors.ring = look.accent;
        theme.colors.primary = look.accent;
        theme.colors.switch = look.track;
        theme.colors.switch_thumb = white();
        theme.colors.button = look.button;
        theme.colors.button_hover = look.button_hover;
        theme.colors.button_active = look.selected;
        theme.colors.button_foreground = look.label;
        theme.colors.button_primary = look.accent;
        theme.colors.button_primary_hover = look.accent;
        theme.colors.button_primary_active = look.accent;
        theme.colors.button_primary_foreground = white();
    });
}

thread_local! {
    static DRAWN: RefCell<HashMap<(String, [u8; 4]), Arc<Image>>> = RefCell::default();
}

/// Draws at three times the shown size, which is sharp on every screen.
fn draw(image: &NSImage, side: f64, tint: Option<Hsla>) -> Option<Arc<Image>> {
    let pixels = (side * 3.) as isize;
    let bitmap = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(), std::ptr::null_mut(), pixels, pixels, 8, 4, true, false, NSDeviceRGBColorSpace, 0, 0,
        )
    }?;
    let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap)?;
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&context));
    let (size, room) = (image.size(), pixels as f64);
    let scale = (room / size.width).min(room / size.height);
    let drawn = NSSize::new(size.width * scale, size.height * scale);
    let at = NSRect::new(NSPoint::new((room - drawn.width) / 2., (room - drawn.height) / 2.), drawn);
    image.drawInRect_fromRect_operation_fraction(at, NSRect::ZERO, NSCompositingOperation::SourceOver, 1.);
    if let Some(tint) = tint.map(Rgba::from) {
        NSColor::colorWithSRGBRed_green_blue_alpha(tint.r.into(), tint.g.into(), tint.b.into(), tint.a.into()).set();
        NSRectFillUsingOperation(NSRect::new(NSPoint::ZERO, NSSize::new(room, room)), NSCompositingOperation::SourceIn);
    }
    NSGraphicsContext::restoreGraphicsState_class();
    let png = unsafe { bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }?;
    Some(Arc::new(Image::from_bytes(ImageFormat::Png, png.to_vec())))
}

fn cached(name: &str, tint: Option<Hsla>, side: f32, load: impl FnOnce() -> Option<Retained<NSImage>>) -> Div {
    let color = tint.map(Rgba::from).map_or([0; 4], |c| [c.r, c.g, c.b, c.a].map(|part| (part * 255.) as u8));
    let image = DRAWN.with_borrow_mut(|drawn| {
        let key = (format!("{name} {side}"), color);
        if !drawn.contains_key(&key) {
            drawn.insert(key.clone(), draw(&*load()?, side.into(), tint)?);
        }
        drawn.get(&key).cloned()
    });
    div().flex_none().size(px(side)).children(image.map(|image| img(image).size_full()))
}

/// One of Apple's own symbols, by its SF Symbols name.
pub fn symbol(name: &str, side: f32, tint: Hsla) -> Div {
    cached(name, Some(tint), side, || {
        let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)?;
        image.imageWithSymbolConfiguration(&NSImageSymbolConfiguration::configurationWithPointSize_weight(side.into(), unsafe { NSFontWeightRegular }))
    })
}

pub fn app_icon(path: &str, side: f32) -> Div {
    cached(path, None, side, || Some(NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(path))))
}
