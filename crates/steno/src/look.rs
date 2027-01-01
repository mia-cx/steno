//! The colours, sizes and pieces of StenoTab's settings window, measured from its SwiftUI views.
use crate::state::{Action, Steno};
use gpui_kit::{
    component::{
        Sizable,
        button::Button,
        input::{Input, InputState},
        live_region::LiveRegion,
        menu::{DropdownMenu, PopupMenuItem},
        switch::Switch as Toggle,
        theme::{Theme, ThemeColor, ThemeSet},
    },
    *,
};
use objc2::{AnyThread, rc::Retained};
use objc2_app_kit::*;
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

pub const SIDEBAR_WIDTH: f32 = 205.;
/// Where the pages start, below the window's own buttons.
pub const TOP: f32 = 42.;
pub const BODY: f32 = 13.;
pub const CAPTION: f32 = 11.;

/// The colours of `theme.json`, by what they are for. They are Apple's, with the grey, blue and green darkened in light
/// mode until text in them is readable.
#[derive(Clone, Copy)]
pub struct Look {
    pub window: Hsla,
    pub sidebar: Hsla,
    pub label: Hsla,
    pub secondary: Hsla,
    pub divider: Hsla,
    /// Behind buttons and words.
    pub button: Hsla,
    /// The selected page while another app is in front.
    pub selected: Hsla,
    /// Behind white text.
    pub accent: Hsla,
    /// Blue on the window itself.
    pub accent_ink: Hsla,
    pub green: Hsla,
}

impl Look {
    pub fn of(cx: &App) -> Self {
        Self::from(&Theme::global(cx).colors)
    }

    /// The dark colours, also in light mode.
    pub fn dark(cx: &App) -> Self {
        let mut theme = Theme::global(cx).clone();
        theme.apply_config(&theme.dark_theme.clone());
        Self::from(&theme.colors)
    }

    fn from(colors: &ThemeColor) -> Self {
        Self {
            window: colors.background,
            sidebar: colors.sidebar,
            label: colors.foreground,
            secondary: colors.muted_foreground,
            divider: colors.border,
            button: colors.button,
            selected: colors.button_active,
            accent: colors.primary,
            accent_ink: colors.link,
            green: colors.success,
        }
    }

    pub fn headline(&self, text: impl Into<SharedString>) -> Div {
        div().font_weight(FontWeight::BOLD).child(text.into())
    }

    pub fn caption(&self, text: impl Into<SharedString>) -> Div {
        div().text_size(px(CAPTION)).line_height(px(15.)).text_color(self.secondary).child(text.into())
    }

    /// A title above rows with a line between them.
    pub fn section(&self, title: impl Into<SharedString>, rows: impl IntoIterator<Item = AnyElement>) -> Div {
        let title = title.into();
        let line = |index| (index > 0).then(|| div().h(px(1.)).bg(self.divider));
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .id(title.clone())
                    .role(Role::Heading)
                    .aria_label(title.clone())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(self.secondary)
                    .child(title),
            )
            .child(div().flex().flex_col().px(px(12.)).children(
                rows.into_iter().enumerate().map(|(index, row)| {
                    div().flex().flex_col().children(line(index)).child(div().py(px(9.)).child(row))
                }),
            ))
    }

    /// A title with an optional second line, and controls on the right.
    pub fn row(
        &self,
        title: impl Into<SharedString>,
        detail: impl Into<SharedString>,
        controls: impl IntoIterator<Item = AnyElement>,
    ) -> Div {
        let detail = detail.into();
        let detail = (!detail.is_empty()).then(|| self.caption(detail).into_any_element());
        self.row_with(title, detail, controls)
    }

    /// The same with a second line that is more than text.
    pub fn row_with(
        &self,
        title: impl Into<SharedString>,
        detail: Option<AnyElement>,
        controls: impl IntoIterator<Item = AnyElement>,
    ) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .min_h(px(24.))
            .child(div().flex().flex_col().flex_1().min_w_0().gap(px(2.)).child(self.headline(title)).children(detail))
            .children(controls)
    }
}

/// Says what was deleted, and brings it back. It floats over a window that is `relative`, so nothing moves.
pub fn undo(look: Look, what: String, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Div {
    div().absolute().bottom(px(20.)).left_0().right_0().flex().justify_center().child(
        div()
            .flex()
            .items_center()
            .gap(px(14.))
            .pl(px(16.))
            .pr(px(8.))
            .py(px(8.))
            .rounded(px(14.))
            .bg(look.sidebar)
            .border_1()
            .border_color(look.divider)
            .shadow_lg()
            .child(LiveRegion::new("deleted", what))
            .child(push("undo", "Undo").on_click(on_click)),
    )
}

/// Gives GPUI Kit's own controls the same colours, in the mode that macOS is in.
pub fn apply(cx: &mut App) {
    let set: ThemeSet = serde_json::from_str(include_str!("../theme.json")).expect("a theme");
    let [light, dark] = <[_; 2]>::try_from(set.themes).expect("a light and a dark theme").map(Rc::new);
    Theme::update(cx, |theme| (theme.light_theme, theme.dark_theme) = (light, dark));
    Theme::sync_system_appearance(None, cx);
}

/// A text field as high as the buttons beside it.
pub fn field(state: &Entity<InputState>, name: impl Into<SharedString>) -> Input {
    Input::new(state).small().min_h(px(24.)).text_size(px(BODY)).aria_label(name)
}

/// A button in the size of StenoTab's.
pub fn push(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id).small().h(px(24.)).px(px(12.)).text_size(px(BODY)).label(label)
}

/// A switch that sends an action. `name` is what VoiceOver says.
pub fn toggle(
    name: impl Into<SharedString>,
    on: bool,
    steno: &Steno,
    action: impl Fn(bool) -> Action + 'static,
) -> AnyElement {
    let (name, steno) = (name.into(), steno.clone());
    Toggle::new(name.clone())
        .small()
        .accessibility_label(name)
        .checked(on)
        .on_change(move |on, _, cx| steno.send(action(*on), cx))
        .into_any_element()
}

/// A button that shows the current choice and opens the others.
pub fn choice(
    name: &'static str,
    now: impl Into<SharedString>,
    steno: &Steno,
    options: Vec<(String, Action)>,
) -> AnyElement {
    let (now, steno) = (now.into(), steno.clone());
    push(name, now.clone())
        .accessibility_label(format!("{name}: {now}"))
        .dropdown_caret(true)
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            options.iter().fold(menu, |menu, (label, action)| {
                let (steno, action) = (steno.clone(), action.clone());
                let item = PopupMenuItem::new(label.clone()).checked(*label == *now);
                menu.item(item.on_click(move |_, _, cx| steno.send(action.clone(), cx)))
            })
        })
        .into_any_element()
}

/// Pictures that were drawn before, by name, size and tint.
type Drawn = HashMap<(String, [u8; 4]), Arc<Image>>;

thread_local! {
    static DRAWN: RefCell<Drawn> = RefCell::default();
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
        image.imageWithSymbolConfiguration(&NSImageSymbolConfiguration::configurationWithPointSize_weight(
            side.into(),
            unsafe { NSFontWeightRegular },
        ))
    })
}

pub fn app_icon(path: &str, side: f32) -> Div {
    cached(path, None, side, || Some(NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(path))))
}
