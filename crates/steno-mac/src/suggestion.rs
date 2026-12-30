//! Tab's suggestion on the screen, and the keys that take it.
use crate::{
    Press, Shortcut, Shortcuts,
    accept::{self, Accept, Keys, Take},
    field::Around,
    ghost::{self, Drawing},
    keys,
};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained};
use objc2_app_kit::{
    NSAttributedStringNSExtendedStringDrawing, NSBackingStoreType, NSColor, NSPanel, NSScreen, NSStatusWindowLevel,
    NSStringDrawingOptions, NSView, NSWindowAnimationBehavior, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{NSObjectProtocol, NSPoint, NSRect, NSSize};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

define_class!(
    /// Draws one line of grey text.
    // SAFETY: the overridden method keeps to AppKit's rules, and the class adds no `drop`.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "StenoGhost"]
    #[ivars = RefCell<Option<Drawing>>]
    struct Ghost;

    unsafe impl NSObjectProtocol for Ghost {}

    impl Ghost {
        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) {
            if let Some(drawing) = &*self.ivars().borrow() {
                // Without options, the rectangle starts on the line that the letters stand on.
                let place = NSRect::new(drawing.start, drawing.frame.size);
                drawing.text.drawWithRect_options_context(place, NSStringDrawingOptions(0), None);
            }
        }
    }
);

/// Grey text right behind the cursor of another app. It never takes the focus or a click. While it shows, two keys
/// belong to Steno, and at any other time they do what they always do.
///
/// Make one for the whole app. [`FieldWatch`](crate::FieldWatch) says when to read the field again. After each read,
/// call [`show`](Self::show) with what is left of the suggestion, or [`hide`](Self::hide).
pub struct Suggestion {
    panel: Retained<NSPanel>,
    ghost: Retained<Ghost>,
    accept: RefCell<Accept>,
    /// A test never shows it, because somebody works on the same screen.
    is_real: bool,
}

/// A key press that takes the suggestion. If the text can't be written, give it to
/// [`Suggestion::give_back`], and the app gets its key after all.
#[must_use = "a key that isn't used belongs to the app"]
#[derive(Debug, PartialEq, Eq)]
pub struct Taken {
    pub take: Take,
    shortcut: Shortcut,
    app: Option<i32>,
}

impl Suggestion {
    pub const LASTS: Duration = accept::LASTS;

    /// `all` takes the whole suggestion and `word` its next word. Send every press of the two to
    /// [`pressed`](Self::pressed).
    pub fn new(shortcuts: Rc<Shortcuts>, all: Shortcut, word: Shortcut, mtm: MainThreadMarker) -> Self {
        let mut suggestion = Self::with_keys(Box::new(shortcuts), all, word, mtm);
        suggestion.is_real = true;
        suggestion
    }

    /// One that stays off the screen, with keys that a test brings.
    #[doc(hidden)]
    pub fn with_keys(keys: Box<dyn Keys>, all: Shortcut, word: Shortcut, mtm: MainThreadMarker) -> Self {
        let nowhere = NSRect::new(NSPoint::new(0., 0.), NSSize::new(1., 1.));
        let ghost = Ghost::alloc(mtm).set_ivars(RefCell::default());
        // SAFETY: the usual way to make a view.
        let ghost: Retained<Ghost> = unsafe { msg_send![super(ghost), initWithFrame: nowhere] };
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            nowhere,
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        // SAFETY: we keep the panel ourselves, so AppKit may not release it when it closes.
        unsafe { panel.setReleasedWhenClosed(false) };
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(false);
        panel.setIgnoresMouseEvents(true);
        panel.setHidesOnDeactivate(false);
        panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
        panel.setLevel(NSStatusWindowLevel);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        panel.setContentView(Some(&ghost));
        Self { panel, ghost, accept: RefCell::new(Accept::new(keys, all, word)), is_real: false }
    }

    /// Shows this text at the cursor, or moves it there. Says whether it shows: not without a cursor, and not when even
    /// one word doesn't fit before the edge of the field.
    pub fn show(&self, text: &str, around: &Around) -> bool {
        let top = NSScreen::screens(self.panel.mtm()).firstObject().map_or(0., |screen| screen.frame().size.height);
        let place = around.caret.zip(around.writing.as_ref());
        let Some(drawing) = place.and_then(|(caret, writing)| ghost::draw(text, caret, writing, top)) else {
            self.hide();
            return false;
        };
        self.panel.setFrame_display(drawing.frame, false);
        self.ghost.ivars().replace(Some(drawing));
        self.ghost.setNeedsDisplay(true);
        if self.is_real && !self.panel.isVisible() {
            self.panel.orderFrontRegardless();
        }
        self.accept.borrow_mut().show(text, Instant::now());
        true
    }

    pub fn hide(&self) {
        self.panel.orderOut(None);
        self.ghost.ivars().replace(None);
        self.accept.borrow_mut().hide();
    }

    /// Hides it when nobody called [`show`](Self::show) for [`LASTS`](Self::LASTS). Call this so long after each `show`, and
    /// the owner has their keys back also when whoever suggests is stuck.
    pub fn expire(&self) {
        if self.accept.borrow_mut().expire(Instant::now()) {
            self.hide();
        }
    }

    /// What a press of one of the two keys means. `None` when it isn't for the suggestion. Then the app in front got
    /// its key back already, if it was a press.
    pub fn pressed(&self, shortcut: Shortcut, press: Press) -> Option<Taken> {
        // Turning off a key that is down reports its release at once, from inside the call that turned it off. That one
        // is dealt with already.
        let take = self.accept.try_borrow_mut().ok()?.press(shortcut, press, Instant::now())?;
        Some(Taken { take, shortcut, app: keys::front_process() })
    }

    /// Gives a press to the app after all, because the text couldn't be written. When another app came to the front
    /// meanwhile, nobody gets it.
    pub fn give_back(&self, taken: Taken) {
        if keys::front_process() == taken.app {
            self.accept.borrow_mut().give_back(taken.shortcut, Instant::now());
        }
    }

    #[doc(hidden)]
    pub fn panel(&self) -> &NSPanel {
        &self.panel
    }
}

impl Drop for Suggestion {
    fn drop(&mut self) {
        self.hide();
    }
}
