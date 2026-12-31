//! Proves writing, checking, reading and the clipboard's return in windows of our own.
//!
//! Somebody works on this Mac meanwhile, so nothing here may take the focus or a key press:
//! - macOS counts the test as a program without a face, which can't come to the front.
//! - It handles no events. With them, AppKit brought it to the front by itself right after it launched, now and then,
//!   though its windows only opened at the back.
//! - Its windows are never shown, and they refuse to become the active one.
//! - It looks every 50 milliseconds which app is in front, and ends at once if it is this one.
//!
//! Clipboards are private, and no key is pressed. AppKit needs the main thread, so this has a `main` of its own. macOS
//! answers questions about our own process on the asking thread, so those parts stay on the main thread. The parts run
//! side by side, each in its own process. Name some to run only those: `-- engine-1 rest`.
//!
//! The last part crosses into another process, which needs the owner's permission. Without it, that part is skipped.
use dispatch2::{MainThreadBound, run_on_main};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained, runtime::ProtocolObject,
};
use objc2_app_kit::*;
use objc2_core_foundation::{CFBoolean, CFRunLoop, CFString, CFType, kCFRunLoopDefaultMode};
use objc2_core_graphics::CGSessionCopyCurrentDictionary;
use objc2_foundation::{
    NSArray, NSAttributedString, NSData, NSNotFound, NSObject, NSObjectProtocol, NSPoint, NSRange, NSRect, NSSize,
    NSString, ns_string,
};
use std::{
    cell::{Cell, RefCell},
    ffi::{CString, c_char, c_void},
    hash::{DefaultHasher, Hash, Hasher},
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use steno_mac::{
    App, Destination, FieldWatch, Hands, Insertion, Keys, Permit, Press, Refusal, Role, Shortcut, Shortcuts, WebCursor,
    permissions::{self, Control, Permissions},
};

#[path = "windows/tab.rs"]
mod tab;

/// It may go once, and is taken back while the app refuses it.
struct Once(AtomicBool);

impl Permit for Once {
    fn is_wanted(&self) -> bool {
        !self.0.load(Ordering::Relaxed)
    }

    fn waits(&self) -> bool {
        self.is_wanted()
    }

    fn goes(&self) -> bool {
        !self.0.swap(true, Ordering::Relaxed)
    }
}

/// Fields refuse a text that comes straight.
static IS_REFUSED: AtomicBool = AtomicBool::new(false);

/// The owner pressed Escape.
struct Stopped;

impl Permit for Stopped {
    fn is_wanted(&self) -> bool {
        false
    }

    fn waits(&self) -> bool {
        true
    }

    fn goes(&self) -> bool {
        false
    }
}

/// Three lines without a line break at the end, so that a terminal would never run the last one.
const SAMPLE: &str =
    "Dit is een test van Steno, geschreven in één keer.\nThis line is English, with a naïve café in it.\nTot morgen 👩‍💻";

/// How a field answers a text that is written straight into it.
#[derive(Clone, Copy, PartialEq)]
enum Manner {
    Takes,
    /// Stands in a web page, so Steno has to paste.
    InWebPage,
    /// Says yes and does nothing, as web editors do.
    Ignores,
    /// Takes the text without its spaces.
    DropsSpaces,
    /// Writes nothing, and moves the cursor as if it did.
    MovesOnly,
    /// Says that its cursor has no height.
    HidesCursor,
    /// Keeps its font to itself, as web editors do.
    HidesFont,
}

define_class!(
    // SAFETY: the overridden methods keep to AppKit's rules, and the class adds no `drop`.
    #[unsafe(super(NSTextView))]
    #[thread_kind = MainThreadOnly]
    #[name = "StenoTestField"]
    #[ivars = Cell<Option<Manner>>]
    struct Field;

    unsafe impl NSObjectProtocol for Field {}

    impl Field {
        /// No key belongs here, so the first one ends the test. It isn't looked at.
        #[unsafe(method(keyDown:))]
        fn key_down(&self, _: &NSEvent) {
            give_up();
        }

        #[unsafe(method(setAccessibilitySelectedText:))]
        fn write(&self, text: Option<&NSString>) {
            WRITES.fetch_add(1, Ordering::Relaxed);
            let text = text.map(|text| text.to_string()).unwrap_or_default();
            let text = match self.manner() {
                Manner::Ignores => return,
                Manner::MovesOnly => {
                    let end = NSTextInputClient::selectedRange(&**self).location + text.encode_utf16().count();
                    return self.setSelectedRange(NSRange::new(end, 0));
                }
                Manner::DropsSpaces => text.replace(' ', ""),
                _ => text,
            };
            // SAFETY: the same method with the same kind of argument.
            unsafe { msg_send![super(self), setAccessibilitySelectedText: &*NSString::from_str(&text)] }
        }

        #[unsafe(method(accessibilityFrameForRange:))]
        fn place(&self, range: NSRange) -> NSRect {
            // SAFETY: as above.
            let place: NSRect = unsafe { msg_send![super(self), accessibilityFrameForRange: range] };
            let is_hidden = self.manner() == Manner::HidesCursor && range.length == 0;
            if is_hidden { NSRect::new(place.origin, NSSize::new(0., 0.)) } else { place }
        }

        #[unsafe(method_id(accessibilityAttributedStringForRange:))]
        fn styled(&self, range: NSRange) -> Option<Retained<NSAttributedString>> {
            // SAFETY: as above.
            let text: Option<Retained<NSAttributedString>> =
                unsafe { msg_send![super(self), accessibilityAttributedStringForRange: range] };
            let bare = |text: Retained<NSAttributedString>| NSAttributedString::from_nsstring(&text.string());
            if self.manner() == Manner::HidesFont { text.map(bare) } else { text }
        }

        #[unsafe(method(accessibilitySelectedTextRange))]
        fn selected(&self) -> NSRange {
            WHEN_ASKED.with_borrow(|happens| {
                if let Some(happens) = happens {
                    happens();
                }
            });
            // SAFETY: as above.
            unsafe { msg_send![super(self), accessibilitySelectedTextRange] }
        }
    }
);

impl Field {
    fn new(uses_new_engine: bool, mtm: MainThreadMarker) -> Retained<Self> {
        let frame = NSRect::new(NSPoint::new(0., 0.), SIZE);
        // SAFETY: AppKit's own way to make a text view, with either of its two text engines.
        unsafe {
            if uses_new_engine {
                let field = Self::alloc(mtm).set_ivars(Cell::default());
                return msg_send![super(field), initWithFrame: frame];
            }
            let (storage, layout) = (NSTextStorage::new(), NSLayoutManager::new());
            storage.addLayoutManager(&layout);
            let container = NSTextContainer::initWithSize(<NSTextContainer as objc2::AnyThread>::alloc(), SIZE);
            layout.addTextContainer(&container);
            // A text view doesn't keep its storage alive in this setup, and this process is short.
            std::mem::forget(storage);
            let field = Self::alloc(mtm).set_ivars(Cell::default());
            msg_send![super(field), initWithFrame: frame, textContainer: &*container]
        }
    }

    fn manner(&self) -> Manner {
        self.ivars().get().unwrap_or(Manner::Takes)
    }

    fn start(&self, manner: Manner, content: &str, at: usize, length: usize) {
        self.ivars().set(Some(manner));
        // SAFETY: the field sits in the window's content view, which `window` made.
        let page = unsafe { self.superview() }.expect("a field in a window");
        page.setAccessibilityElement(manner == Manner::InWebPage);
        page.setAccessibilityRole(Some(ns_string!("AXWebArea")));
        self.setString(&NSString::from_str(content));
        self.setSelectedRange(NSRange::new(at, length));
        focus_on(self);
        pump(Duration::from_millis(40));
    }

    fn content(&self) -> String {
        self.string().to_string()
    }
}

const SIZE: NSSize = NSSize::new(620., 300.);
/// Texts that arrived straight, in any field of this process.
static WRITES: AtomicUsize = AtomicUsize::new(0);

fn main_thread() -> MainThreadMarker {
    MainThreadMarker::new().expect("main thread")
}

fn start_app() {
    let app = NSApplication::sharedApplication(main_thread());
    // Before anything else, so that the launch can't bring it to the front.
    app.setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
    assert_eq!(app.activationPolicy(), NSApplicationActivationPolicy::Prohibited);
    std::thread::spawn(|| {
        loop {
            if front_process() == Some(std::process::id() as i32) {
                give_up();
            }
            std::thread::sleep(LOOK);
        }
    });
    // Accessibility only answers after this.
    app.finishLaunching();
}

/// Ends this process at once, before it can take any more of what the owner types.
fn give_up() -> ! {
    println!("FAIL the test came to the front, so it stopped");
    std::process::exit(1)
}

const LOOK: Duration = Duration::from_millis(50);

/// Asks macOS itself, because AppKit's answer can be old.
fn front_process() -> Option<i32> {
    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn GetFrontProcess(process: *mut [u32; 2]) -> i16;
        fn GetProcessPID(process: *const [u32; 2], pid: *mut i32) -> i32;
    }
    let (mut process, mut pid) = ([0; 2], 0);
    // SAFETY: both pointers are to values on our stack, of the sizes that these functions fill.
    let is_known = unsafe { GetFrontProcess(&mut process) == 0 && GetProcessPID(&process, &mut pid) == 0 };
    is_known.then_some(pid)
}

/// Lets macOS deliver questions, notices and clipboard requests for a while, but no events such as keys. Off the main
/// thread it only waits.
fn pump(time: Duration) {
    if MainThreadMarker::new().is_none() {
        return std::thread::sleep(time);
    }
    let end = Instant::now() + time;
    while Instant::now() < end {
        // SAFETY: a constant of Core Foundation.
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.001, false);
    }
}

/// Runs a question elsewhere while AppKit goes on here.
fn elsewhere<T: Send + 'static>(ask: impl FnOnce() -> T + Send + 'static) -> T {
    let answer = std::thread::spawn(ask);
    while !answer.is_finished() {
        pump(Duration::from_millis(2));
    }
    answer.join().expect("no panic in the question")
}

define_class!(
    // SAFETY: the overridden methods keep to AppKit's rules, and the class adds no `drop`.
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    #[name = "StenoTestWindow"]
    struct HiddenWindow;

    impl HiddenWindow {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            false
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main(&self) -> bool {
            false
        }
    }
);

/// A window that is never shown. Its fields answer accessibility all the same.
fn window(content: &NSView) -> Retained<HiddenWindow> {
    let mtm = main_thread();
    let frame = NSRect::new(NSPoint::new(200., 260.), SIZE);
    let (style, backing) = (NSWindowStyleMask::Borderless, NSBackingStoreType::Buffered);
    let window = HiddenWindow::alloc(mtm).set_ivars(());
    // SAFETY: the usual way to make a window. We keep it ourselves, so AppKit may not release it when it closes.
    let window: Retained<HiddenWindow> = unsafe {
        let window: Retained<HiddenWindow> =
            msg_send![super(window), initWithContentRect: frame, styleMask: style, backing: backing, defer: false];
        window.setReleasedWhenClosed(false);
        window
    };
    window.setAlphaValue(0.);
    window.setIgnoresMouseEvents(true);
    let page = NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::new(0., 0.), SIZE));
    content.setFrame(page.frame());
    page.addSubview(content);
    window.setContentView(Some(&page));
    pump(Duration::from_millis(50));
    window
}

/// Tells accessibility that this has the focus, though it has none and takes none.
fn focus_on(view: &NSView) {
    let app = NSApplication::sharedApplication(main_thread());
    // SAFETY: a button leaves the answers to a part of itself, and AppKit says which one.
    unsafe {
        let element = NSAccessibilityUnignoredDescendant(view).expect("a view that answers");
        app.setAccessibilityApplicationFocusedUIElement(Some(&element));
    }
}

fn own_app() -> App {
    App { pid: std::process::id() as i32, id: "cx.mia.steno.test".into() }
}

/// What the insertion under test finds and does. Hands may go to any thread, so this lives apart from them.
struct Scene {
    front: Option<App>,
    board: Retained<NSPasteboard>,
    /// Runs when Steno takes the clipboard, which is the last moment before it checks again and pastes.
    at_the_last_moment: Box<dyn Fn()>,
    paste: Box<dyn Fn(&NSPasteboard) -> bool>,
}

thread_local! {
    static SCENE: RefCell<Option<Scene>> = const { RefCell::new(None) };
    /// Whether another app came to the front.
    static FRONT_CHANGED: Cell<bool> = const { Cell::new(false) };
    /// Whether the app in front hides the keyboard, as password fields do.
    static HIDES_KEYS: Cell<bool> = const { Cell::new(false) };
    /// Something that happens in the middle of a check, right when a field is asked for its selection.
    static WHEN_ASKED: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}
static PASTES: AtomicUsize = AtomicUsize::new(0);

fn hands() -> Hands {
    Hands {
        front_app: Box::new(|| {
            run_on_main(|_| {
                let other = App { pid: 1, id: "com.example.other".into() };
                if FRONT_CHANGED.get() { Some(other) } else { SCENE.with_borrow(|scene| scene.as_ref()?.front.clone()) }
            })
        }),
        hides_keys: Box::new(|_| run_on_main(|_| HIDES_KEYS.get())),
        board: Box::new(|_| {
            SCENE.with_borrow(|scene| {
                let scene = scene.as_ref().expect("a scene");
                (scene.at_the_last_moment)();
                scene.board.clone()
            })
        }),
        keys_are_free: Box::new(|| true),
        paste: Box::new(|_| {
            PASTES.fetch_add(1, Ordering::Relaxed);
            SCENE.with_borrow(|scene| {
                let scene = scene.as_ref().expect("a scene");
                (scene.paste)(&scene.board)
            })
        }),
        is_refused: || IS_REFUSED.load(Ordering::Relaxed),
        wait: pump,
    }
}

fn set_scene(paste: impl Fn(&NSPasteboard) -> bool + 'static) -> Retained<NSPasteboard> {
    // macOS has names of its own for this, but it gives the same one to two processes now and then.
    static NUMBER: AtomicUsize = AtomicUsize::new(0);
    let name = format!("cx.mia.steno.test.{}.{}", std::process::id(), NUMBER.fetch_add(1, Ordering::Relaxed));
    let board = NSPasteboard::pasteboardWithName(&NSString::from_str(&name));
    let scene = Scene {
        front: Some(own_app()),
        board: board.clone(),
        at_the_last_moment: Box::new(|| ()),
        paste: Box::new(paste),
    };
    SCENE.set(Some(scene));
    PASTES.store(0, Ordering::Relaxed);
    WRITES.store(0, Ordering::Relaxed);
    board
}

fn change_scene(change: impl FnOnce(&mut Scene)) {
    SCENE.with_borrow_mut(|scene| change(scene.as_mut().expect("a scene")));
}

fn counts() -> (usize, usize) {
    (WRITES.load(Ordering::Relaxed), PASTES.load(Ordering::Relaxed))
}

fn pastes_into(field: &Retained<Field>) -> impl Fn(&NSPasteboard) -> bool + 'static {
    let field = field.clone();
    move |board| field.readSelectionFromPasteboard(board)
}

type Item<'a> = Vec<(&'a str, &'a [u8])>;

fn fill(board: &NSPasteboard, items: &[Item]) {
    let items = items.iter().map(|formats| {
        let item = NSPasteboardItem::new();
        for (kind, bytes) in formats {
            item.setData_forType(&NSData::with_bytes(bytes), &NSString::from_str(kind));
        }
        ProtocolObject::from_retained(item)
    });
    board.clearContents();
    let is_filled = items.len() == 0 || board.writeObjects(&NSArray::from_retained_slice(&items.collect::<Vec<_>>()));
    assert!(is_filled, "test clipboard");
}

/// Every copied format with its size and a hash, as a reader in another process sees it.
fn describe(name: &str) -> String {
    /// macOS adds this one itself when it sees plain text.
    const DERIVED: &str = "public.utf16-external-plain-text";
    let board = NSPasteboard::pasteboardWithName(&NSString::from_str(name));
    let mut lines = Vec::new();
    for (index, item) in board.pasteboardItems().iter().flat_map(|items| items.iter()).enumerate() {
        for kind in item.types().iter().filter(|kind| kind.to_string() != DERIVED) {
            let bytes = item.dataForType(&kind).map(|data| data.to_vec()).unwrap_or_default();
            let mut hash = DefaultHasher::new();
            bytes.hash(&mut hash);
            lines.push(format!("{index} {kind} {} {:x}", bytes.len(), hash.finish()));
        }
    }
    lines.join("\n")
}

fn is_locked() -> bool {
    let session = CGSessionCopyCurrentDictionary().expect("somebody is logged in");
    // SAFETY: the dictionary has texts as keys, and its values are Core Foundation's.
    let session = unsafe { session.cast_unchecked::<CFString, CFType>() };
    let is_locked = session.get(&CFString::from_static_str("CGSSessionScreenIsLocked"));
    is_locked.and_then(|value| value.downcast::<CFBoolean>().ok()).is_some_and(|value| value.as_bool())
}

fn this_program() -> Command {
    Command::new(std::env::current_exe().expect("own path"))
}

fn from_outside(board: &NSPasteboard) -> String {
    let name = board.name().to_string();
    // macOS may ask us to turn one format into another meanwhile, so our own event loop has to go on.
    let output = elsewhere(move || this_program().args(["describe", &name]).output().expect("second process"));
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn check(name: &str, is_right: bool, seen: impl std::fmt::Debug) {
    println!("{} {name}: {seen:?}", if is_right { "PASS" } else { "FAIL" });
}

fn fixed() -> Destination {
    Destination::with_hands(hands()).expect("a destination")
}

/// Everything about one of Apple's two text engines.
fn engine(uses_new_engine: bool) {
    start_app();
    let field = Field::new(uses_new_engine, main_thread());
    field.setVerticallyResizable(false);
    field.setFont(Some(&NSFont::systemFontOfSize(18.)));
    let _window = window(&field);
    let is_new = field.textLayoutManager().is_some();
    check("the wanted text engine is used", is_new == uses_new_engine, is_new);
    writing(&field);
    pasting(&field);
    refusing(&field);
    positions(&field);
}

fn writing(field: &Retained<Field>) {
    // The start, the selection, the text, and what has to be in the field afterwards.
    let cases = [
        ("the text lands at the cursor", "één twee", (3, 0), SAMPLE, format!("één{SAMPLE} twee")),
        ("a selection is replaced", "één WEG twee", (4, 3), SAMPLE, format!("één {SAMPLE} twee")),
        ("a second copy is noticed too", SAMPLE, (0, 0), SAMPLE, format!("{SAMPLE}{SAMPLE}")),
        ("the same text over itself is noticed", "één twee drie", (4, 4), "twee", "één twee drie".into()),
        ("the same text in an otherwise empty field is noticed", "twee", (0, 4), "twee", "twee".into()),
        ("text after an emoji lands", "👩‍💻", (5, 0), "👩‍💻", "👩‍💻👩‍💻".into()),
    ];
    for (name, content, (at, length), text, wanted) in cases {
        for (manner, way) in [(Manner::Takes, (1, 0)), (Manner::InWebPage, (0, 1))] {
            let board = set_scene(pastes_into(field));
            field.start(manner, content, at, length);
            let result = fixed().insert(text);
            let is_right = result == Insertion::Confirmed && field.content() == wanted && counts() == way;
            let seen = (result, counts(), field.content() == wanted);
            check(&format!("{name}, {}", if way.0 == 1 { "written" } else { "pasted" }), is_right, seen);
            board.clearContents();
        }
    }

    set_scene(pastes_into(field));
    field.start(Manner::Ignores, "één twee", 3, 0);
    let result = fixed().insert(SAMPLE);
    let is_right = result == Insertion::Uncertain && field.content() == "één twee" && counts() == (1, 0);
    check("a field that says yes and does nothing gets no second write", is_right, (result, counts()));

    set_scene(pastes_into(field));
    field.start(Manner::Takes, "vast", 0, 0);
    field.setEditable(false);
    let destination = Destination::with_hands(hands());
    let result = destination.map(|destination| destination.insert(SAMPLE));
    field.setEditable(true);
    let is_right = result != Ok(Insertion::Confirmed) && field.content() == "vast" && counts().0 + counts().1 <= 1;
    check("a locked field stays as it is", is_right, (result, counts()));
}

fn pasting(field: &Retained<Field>) {
    let picture: Vec<u8> = (0..200_000u32).map(|n| (n * 31 % 251) as u8).collect();
    let copied: [(&str, Vec<Item>); 4] = [
        (
            "formatted text",
            vec![vec![
                ("public.rtf", br"{\rtf1 \b vet}"),
                ("public.html", b"<b>vet</b>"),
                ("public.utf8-plain-text", b"vet"),
            ]],
        ),
        ("an image", vec![vec![("public.png", &picture), ("public.tiff", &picture)]]),
        (
            "two files",
            vec![
                vec![("public.file-url", b"file:///tmp/a.txt"), ("public.utf8-plain-text", b"a.txt")],
                vec![("public.file-url", b"file:///tmp/b.txt")],
            ],
        ),
        ("an empty clipboard", vec![]),
    ];
    for (name, items) in copied {
        let board = set_scene(pastes_into(field));
        fill(&board, &items);
        let before = from_outside(&board);
        field.start(Manner::InWebPage, "één twee", 3, 0);
        let result = fixed().insert(SAMPLE);
        let is_back = from_outside(&board) == before && before.is_empty() == items.is_empty();
        let is_right = result == Insertion::Confirmed && field.content() == format!("één{SAMPLE} twee") && is_back;
        check(&format!("a paste over {name} gives it back"), is_right, (result, is_back));
        board.clearContents();
    }
}

/// Everything that may change between the start and the write, while it writes and while it pastes.
fn refusing(field: &Retained<Field>) {
    let other = Field::new(true, main_thread());
    other.setString(ns_string!("één twee"));
    let _window = window(&other);
    let password = NSSecureTextField::new(main_thread());
    let _password_window = window(&password);
    let button = NSButton::new(main_thread());
    let _button_window = window(&button);

    /// Prepares a change of the field, or of the focus to one of the other three views.
    type Change = fn(&Retained<Field>, [Retained<NSView>; 3]) -> Box<dyn Fn()>;
    let changes: [(&str, Refusal, Change); 6] = [
        ("another app", Refusal::AppChanged, |_, _| Box::new(|| FRONT_CHANGED.set(true))),
        ("another field with the same text", Refusal::FieldChanged, |_, [other, ..]| {
            Box::new(move || focus_on(&other))
        }),
        ("a password field", Refusal::Password, |_, [_, password, _]| Box::new(move || focus_on(&password))),
        ("a button", Refusal::NoField, |_, [.., button]| Box::new(move || focus_on(&button))),
        ("a moved cursor", Refusal::SelectionChanged, |field, _| {
            let field = field.clone();
            Box::new(move || field.setSelectedRange(NSRange::new(1, 0)))
        }),
        ("a selection from the same place", Refusal::SelectionChanged, |field, _| {
            let field = field.clone();
            Box::new(move || field.setSelectedRange(NSRange::new(3, 2)))
        }),
    ];
    for (name, wanted, change) in changes {
        for (when, manner) in [
            ("before writing", Manner::Takes),
            ("before pasting", Manner::InWebPage),
            ("while pasting", Manner::InWebPage),
        ] {
            let board = set_scene(pastes_into(field));
            fill(&board, &[vec![("public.utf8-plain-text", b"oud")]]);
            let before = from_outside(&board);
            field.start(manner, "één twee", 3, 0);
            FRONT_CHANGED.set(false);
            let views: [Retained<NSView>; 3] = [
                Retained::into_super(Retained::into_super(Retained::into_super(other.clone()))),
                Retained::into_super(Retained::into_super(Retained::into_super(password.clone()))),
                Retained::into_super(Retained::into_super(button.clone())),
            ];
            let change = change(field, views);
            let destination = fixed();
            if when == "while pasting" {
                change_scene(|scene| scene.at_the_last_moment = change);
            } else {
                change();
            }
            let result = destination.insert(SAMPLE);
            let is_same = field.content() == "één twee"
                && other.string().to_string() == "één twee"
                && password.stringValue().to_string().is_empty();
            let is_back = from_outside(&board) == before;
            let is_right = result == Insertion::Refused(wanted) && is_same && counts() == (0, 0) && is_back;
            check(&format!("{name} {when} is refused"), is_right, (result, counts(), is_back));
            board.clearContents();
        }
    }
    FRONT_CHANGED.set(false);
    for (when, manner) in [("writing", Manner::Takes), ("pasting", Manner::InWebPage)] {
        let board = set_scene(pastes_into(field));
        fill(&board, &[vec![("public.utf8-plain-text", b"oud")]]);
        let before = from_outside(&board);
        field.start(manner, "één twee", 3, 0);
        let count = board.changeCount();
        let result = fixed().insert_if(SAMPLE, &Stopped);
        let is_same = field.content() == "één twee" && counts() == (0, 0) && from_outside(&board) == before;
        // Not even a clipboard manager got it.
        let is_same = is_same && board.changeCount() == count;
        let is_right = result == Insertion::Refused(Refusal::Stopped) && is_same;
        check(&format!("the owner can stop it until right before {when}"), is_right, (result, counts()));
        board.clearContents();
    }

    // Two dictations right after each other: the second was fixed at the same cursor, before the first landed.
    for (name, change, wanted) in [
        ("the next one follows a text of ours", None, "één, dan twee"),
        ("not when the cursor moved again", Some(NSRange::new(1, 0)), "één, dan twee"),
        ("not when something else is selected", Some(NSRange::new(0, 3)), "één, dan twee"),
    ] {
        set_scene(pastes_into(field));
        field.start(Manner::InWebPage, "één twee", 3, 0);
        let (first, mut next) = (fixed(), fixed());
        let trace = first.trace(", dan").expect("it can be read");
        let is_early = next.follow(&trace);
        let result = first.insert(", dan");
        change.into_iter().for_each(|range| field.setSelectedRange(range));
        let follows = next.follow(&trace);
        let is_right = !is_early && result == Insertion::Confirmed && follows == change.is_none();
        let later = next.insert("!");
        let (content, expected) = (field.content(), if follows { "één, dan! twee" } else { wanted });
        check(name, is_right && content == expected && (later == Insertion::Confirmed) == follows, (follows, later));
    }

    // The same places as a start.
    set_scene(pastes_into(field));
    for (name, view, wanted) in [
        ("a password field is no destination", &**password as &NSView, Refusal::Password),
        ("a button is no destination", &**button as &NSView, Refusal::NoField),
    ] {
        focus_on(view);
        let result = Destination::with_hands(hands()).err();
        check(name, result == Some(wanted), result);
    }
    change_scene(|scene| scene.front = None);
    let result = Destination::with_hands(hands()).err();
    check("Steno itself is no destination", result == Some(Refusal::NoApp), result);
}

/// Compares the cursor that Steno finds with the line it is really on.
fn positions(field: &Retained<Field>) {
    let main_height = NSScreen::screens(main_thread()).firstObject().map_or(0., |screen| screen.frame().size.height);
    // The text, the cursor and its line. Without a line there is nothing to measure from, so no answer is right.
    let cases = [
        ("woord woord", 11, Some(0.)),
        ("a\nb\nwoord", 9, Some(2.)),
        ("a\nwoord woord\nc", 7, Some(1.)),
        ("woord\nwoord", 5, Some(0.)),
        ("woord\nwoord", 6, Some(1.)),
        ("woord\n", 6, Some(1.)),
        ("woord\n\nwoord", 6, Some(1.)),
        ("woord", 0, Some(0.)),
        ("", 0, None),
    ];
    set_scene(|_| false);
    for (content, at, line) in cases {
        field.start(Manner::Takes, content, at, 0);
        // SAFETY: the second argument may be null.
        let first = unsafe { field.firstRectForCharacterRange_actualRange(NSRange::new(0, 0), std::ptr::null_mut()) };
        let top = main_height - first.origin.y - first.size.height;
        let around = fixed().around().expect("a readable field");
        let off = around.caret.map(|caret| (caret.y - top) / first.size.height);
        let is_right = match (off, line) {
            (Some(off), Some(line)) => (off - line).abs() < 0.1,
            (off, line) => off.is_none() && line.is_none(),
        };
        let (before, after) = content.split_at(at);
        let is_text = around.before == before && around.after == after && around.role == Role::TextArea;
        check(&format!("the cursor in {content:?} at {at}"), is_right && is_text, (line, off));
    }
}

/// What has nothing to do with a text engine.
fn rest() {
    start_app();
    let mtm = main_thread();
    let field = Field::new(true, mtm);
    let window = window(&field);

    // Somebody copies something new while the text is on loan.
    let into = field.clone();
    let board = set_scene(move |board| {
        let is_read = into.readSelectionFromPasteboard(board);
        let copied = this_program().args(["copy", &board.name().to_string()]).status();
        is_read && copied.is_ok_and(|status| status.success())
    });
    fill(&board, &[vec![("public.utf8-plain-text", b"oud")]]);
    field.start(Manner::InWebPage, "één twee", 3, 0);
    let result = fixed().insert(SAMPLE);
    // SAFETY: a constant of AppKit.
    let kept = board.stringForType(unsafe { NSPasteboardTypeString }).map(|text| text.to_string());
    check("a newer copy stays on the clipboard", kept.as_deref() == Some("nieuw"), result);
    board.clearContents();

    // Long texts are read around the cursor only, and never with half an emoji.
    set_scene(|_| false);
    let long = "👩‍💻".repeat(3_000);
    field.start(Manner::Takes, &long, 7_500, 0);
    let around = fixed().around().expect("a readable field");
    let is_whole = !around.before.contains('\u{FFFD}') && !around.after.contains('\u{FFFD}');
    let sizes = (around.before.encode_utf16().count(), around.after.encode_utf16().count());
    check(
        "a long text is read around the cursor",
        is_whole && sizes.0 > 3_990 && sizes.0 <= 5_000 && sizes.1 <= 1_000,
        sizes,
    );
    field.start(Manner::Takes, "één twee", 4, 4);
    let around = fixed().around().expect("a readable field");
    let is_right =
        around.selected == "twee" && around.before == "één " && around.after.is_empty() && around.caret.is_none();
    check("a selection is reported and has no cursor", is_right, &around);

    // Letters that are still being put together, the way an input method does it.
    field.start(Manner::Takes, "één ", 4, 0);
    let compose = |text: &NSString| {
        let length = text.length();
        let anywhere = NSRange::new(usize::MAX >> 1, 0);
        // SAFETY: the text is a string, and AppKit takes this range as "at the cursor".
        unsafe { field.setMarkedText_selectedRange_replacementRange(text, NSRange::new(length, 0), anywhere) };
        pump(Duration::from_millis(40));
        let around = fixed().around().expect("a readable field");
        (around.is_composing, around.before)
    };
    let seen = [compose(ns_string!("に")), compose(ns_string!("にほ"))];
    NSTextInputClient::unmarkText(&**field);
    let after = fixed().around().expect("a readable field").is_composing;
    let is_right = seen == [(Some(true), "één に".into()), (Some(true), "één にほ".into())] && after != Some(true);
    check("letters that are being put together are reported", is_right, (seen.map(|(composing, _)| composing), after));

    // The keys, looked at the way an app sees them, without sending them.
    let events = steno_mac::paste_events(mtm).map(|events| events.map(|event| NSEvent::eventWithCGEvent(&event)));
    let press = events.as_ref().and_then(|events| events[1].as_ref());
    let letters = press.and_then(|event| event.charactersIgnoringModifiers()).map(|text| text.to_string());
    let flags = press.map_or(NSEventModifierFlags(0), |event| event.modifierFlags());
    let is_command = flags.contains(NSEventModifierFlags::Command) && !flags.contains(NSEventModifierFlags::Option);
    check("the paste keys read as Command+V on this layout", letters.as_deref() == Some("v") && is_command, letters);

    // Where Q is on an American keyboard, and three more. Nothing changes which layout is in use.
    let printed = |layout: &str| {
        let layout = format!("com.apple.keylayout.{layout}");
        [12, 18, 41, 27].map(|key| steno_mac::printed(key, Some(&layout), mtm).unwrap_or_default()).join(" ")
    };
    let names = ["US", "French", "German", "Dvorak"].map(printed);
    let is_right = names == ["Q 1 ; -", "A & M )", "Q 1 Ö ß", "' 1 S ["];
    check("a key has the name that is printed on it", is_right, names);
    let names = [Some("Right ⌘"), Some("⌥Space")];
    let known = ["right-meta", "alt+Space"].map(|key| key.parse::<steno_mac::HoldKey>().ok().map(|key| key.name()));
    check("a key to hold has a name on the layout in use", known.each_ref().map(Option::as_deref) == names, known);

    // Notices about our own field.
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    window.makeFirstResponder(Some(&field));
    let watch = FieldWatch::with_front_app(
        || Some(own_app()),
        |_| true,
        move || {
            counted.fetch_add(1, Ordering::Relaxed);
        },
    );
    pump(Duration::from_millis(500));
    let before = calls.load(Ordering::Relaxed);
    for _ in 0..10 {
        // SAFETY: AppKit takes this range as "at the cursor".
        unsafe { field.insertText_replacementRange(ns_string!("a"), NSRange::new(usize::MAX >> 1, 0)) };
        pump(Duration::from_millis(60));
    }
    let heard = calls.load(Ordering::Relaxed) - before;
    check("every one of ten changes is noticed", heard >= 10, heard);
    drop(watch);

    shortcuts(mtm);
    unknown_places(&field);
    half_landed(&field);
    careful_pastes(&field);
    paste_timing(&field);

    // It shows nothing and asks nobody.
    let now = Permissions::now();
    let is_right = (now.control == Control::Everywhere) <= permissions::may_control("com.apple.TextEdit");
    check("the permissions can be read", is_right, now);
}

define_class!(
    /// Hands over a clipboard format, but somebody copies something new at that very moment.
    // SAFETY: NSObject has no rules for subclasses, and AppKit calls this on the main thread only.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "StenoTestCopier"]
    struct Copier;

    unsafe impl NSObjectProtocol for Copier {}

    unsafe impl NSPasteboardItemDataProvider for Copier {
        #[unsafe(method(pasteboard:item:provideDataForType:))]
        fn provide(&self, board: Option<&NSPasteboard>, item: &NSPasteboardItem, kind: &NSString) {
            item.setData_forType(&NSData::with_bytes(b"oud"), kind);
            copy_elsewhere(board.expect("a clipboard"));
        }
    }
);

/// Copies the word "nieuw" from another process, as the owner would.
fn copy_elsewhere(board: &NSPasteboard) {
    let status = this_program().args(["copy", &board.name().to_string()]).status();
    assert!(status.is_ok_and(|status| status.success()), "a copy from elsewhere");
}

fn plain(board: &NSPasteboard) -> Option<String> {
    // SAFETY: a constant of AppKit.
    board.stringForType(unsafe { NSPasteboardTypeString }).map(|text| text.to_string())
}

/// Fields that can't be told apart or don't answer. Nothing may go to them.
fn unknown_places(field: &Retained<Field>) {
    let mtm = main_thread();
    let refused = |name: &str| {
        let result = Destination::with_hands(hands()).err();
        check(name, result == Some(Refusal::NoField), result);
    };
    set_scene(pastes_into(field));
    field.start(Manner::InWebPage, "één twee", 3, 0);
    // SAFETY: the field sits in the page that `window` made.
    focus_on(&unsafe { field.superview() }.expect("a page"));
    refused("a whole web page is no destination");
    // SAFETY: AppKit takes nothing as "nobody has the focus".
    unsafe { NSApplication::sharedApplication(mtm).setAccessibilityApplicationFocusedUIElement(None) };
    refused("an app that names no field is no destination");
    field.start(Manner::Takes, "één twee", 3, 0);
    HIDES_KEYS.set(true);
    let result = Destination::with_hands(hands()).err();
    HIDES_KEYS.set(false);
    check("an app that hides the keyboard is no destination", result == Some(Refusal::Password), result);
    let nameless = NSView::new(mtm);
    let _window = window(&nameless);
    nameless.setAccessibilityElement(true);
    // SAFETY: a constant of AppKit.
    nameless.setAccessibilityRole(Some(unsafe { NSAccessibilityTextAreaRole }));
    focus_on(&nameless);
    refused("a field that doesn't tell its selection is no destination");
}

/// Somebody copies, or something changes, at the worst moments of a paste.
fn careful_pastes(field: &Retained<Field>) {
    let old = || vec![vec![("public.utf8-plain-text", &b"oud"[..])]];
    // Runs once, in the check that comes after the text went onto the clipboard.
    let when_lent = |board: &Retained<NSPasteboard>, happens: fn(&NSPasteboard)| {
        let (board, filled, is_done) = (board.clone(), board.changeCount(), Cell::new(false));
        WHEN_ASKED.set(Some(Box::new(move || {
            if board.changeCount() != filled && !is_done.replace(true) {
                happens(&board);
            }
        })));
    };

    type Change = fn(&NSPasteboard);
    let changes: [(&str, Refusal, Change); 2] = [
        ("another app", Refusal::AppChanged, |_| FRONT_CHANGED.set(true)),
        ("a hidden keyboard", Refusal::Password, |_| HIDES_KEYS.set(true)),
    ];
    for (name, wanted, change) in changes {
        let board = set_scene(pastes_into(field));
        fill(&board, &old());
        field.start(Manner::InWebPage, "één twee", 3, 0);
        let destination = fixed();
        when_lent(&board, change);
        let result = destination.insert(SAMPLE);
        WHEN_ASKED.set(None);
        FRONT_CHANGED.set(false);
        HIDES_KEYS.set(false);
        let is_right = result == Insertion::Refused(wanted) && counts() == (0, 0);
        let is_back = plain(&board).as_deref() == Some("oud");
        check(
            &format!("{name} in the middle of the last check gets no paste"),
            is_right && is_back,
            (result, counts()),
        );
    }

    // Whoever holds the text of a field gets nothing more of it once that is a password.
    set_scene(pastes_into(field));
    field.start(Manner::Takes, "één twee", 3, 0);
    let destination = fixed();
    HIDES_KEYS.set(true);
    let result = destination.around().map(drop);
    HIDES_KEYS.set(false);
    check("a field that turns into a password gives no text", result == Err(Refusal::Password), result);

    for (way, manner) in [("written", Manner::Takes), ("pasted", Manner::InWebPage)] {
        set_scene(pastes_into(field));
        field.start(manner, "één twee", 3, 0);
        let mut destination = fixed();
        destination.only_beside(&destination.around().expect("a readable field"));
        field.start(manner, "eén twee", 3, 0);
        let result = destination.insert(SAMPLE);
        let is_right = result == Insertion::Refused(Refusal::TextChanged) && counts() == (0, 0);
        check(&format!("beside another text nothing is {way}"), is_right && field.content() == "eén twee", result);
    }

    set_scene(pastes_into(field));
    field.start(Manner::Takes, "één twee", 3, 0);
    let mut destination = fixed();
    destination.only_beside(&destination.around().expect("a readable field"));
    field.start(Manner::Takes, "één", 3, 0);
    let result = destination.insert(SAMPLE);
    let is_right = result == Insertion::Refused(Refusal::TextChanged) && field.content() == "één";
    check("a text that lost its end is another one", is_right, result);

    IS_REFUSED.store(true, Ordering::Relaxed);
    set_scene(pastes_into(field));
    field.start(Manner::Takes, "één twee", 3, 0);
    let result = fixed().insert_if(SAMPLE, &Once(AtomicBool::new(false)));
    let is_right = result == Insertion::Refused(Refusal::Stopped) && field.content() == "één twee";
    check("a text that is taken back while the app refuses it isn't pasted", is_right, (result, counts()));
    set_scene(pastes_into(field));
    field.start(Manner::Takes, "één twee", 3, 0);
    let result = fixed().insert(SAMPLE);
    IS_REFUSED.store(false, Ordering::Relaxed);
    let is_right = result == Insertion::Confirmed && field.content() == format!("één{SAMPLE} twee");
    check("a text that the app refuses is pasted", is_right && counts() == (0, 1), (result, counts()));

    let types_on = field.clone();
    set_scene(move |board| {
        let is_pasted = types_on.readSelectionFromPasteboard(board);
        // SAFETY: a text is what it asks for.
        unsafe { types_on.insertText_replacementRange(ns_string!("!?"), NSRange::new(NSNotFound as usize, 0)) };
        is_pasted
    });
    field.start(Manner::InWebPage, "één twee", 3, 0);
    let result = fixed().insert(SAMPLE);
    let is_right = result == Insertion::Confirmed && field.content() == format!("één{SAMPLE}!? twee");
    check("a text is seen when the owner types on at once", is_right, result);

    let board = set_scene(pastes_into(field));
    fill(&board, &old());
    field.start(Manner::InWebPage, "één twee", 3, 0);
    let destination = fixed();
    when_lent(&board, copy_elsewhere);
    let result = destination.insert(SAMPLE);
    WHEN_ASKED.set(None);
    let is_right = result == Insertion::Refused(Refusal::NoClipboard) && counts() == (0, 0);
    check(
        "a copy right before the paste is kept and not pasted",
        is_right && plain(&board).as_deref() == Some("nieuw"),
        (result, counts()),
    );

    let board = set_scene(pastes_into(field));
    let copier: Retained<Copier> = {
        let copier = Copier::alloc(main_thread()).set_ivars(());
        // SAFETY: the plain `init` of NSObject.
        unsafe { msg_send![super(copier), init] }
    };
    let item = NSPasteboardItem::new();
    // SAFETY: a constant of AppKit.
    let kinds = NSArray::from_slice(&[unsafe { NSPasteboardTypeString }]);
    // One part is ready, and the copy comes with the other.
    item.setData_forType(&NSData::with_bytes(b"<b>oud</b>"), ns_string!("public.html"));
    item.setDataProvider_forTypes(ProtocolObject::from_ref(&*copier), &kinds);
    board.clearContents();
    assert!(board.writeObjects(&NSArray::from_retained_slice(&[ProtocolObject::from_retained(item)])));
    field.start(Manner::InWebPage, "één twee", 3, 0);
    let result = fixed().insert(SAMPLE);
    check("a copy while the old clipboard is read is kept", plain(&board).as_deref() == Some("nieuw"), result);

    let board = set_scene(pastes_into(field));
    let kinds = ["public.utf8-plain-text", "com.example.unreadable"].map(NSString::from_str);
    // SAFETY: without an owner, a format without data stays without.
    unsafe { board.declareTypes_owner(&NSArray::from_retained_slice(&kinds), None) };
    board.setData_forType(Some(&NSData::with_bytes(b"oud")), &kinds[0]);
    let count = board.changeCount();
    field.start(Manner::InWebPage, "één twee", 3, 0);
    let result = fixed().insert(SAMPLE);
    let is_right = result == Insertion::Refused(Refusal::NoClipboard) && board.changeCount() == count;
    check("a clipboard that can't be read whole stays untouched", is_right && counts() == (0, 0), (result, counts()));

    let board = set_scene(pastes_into(field));
    fill(&board, &old());
    let count = board.changeCount();
    field.start(Manner::InWebPage, "één twee", 3, 0);
    let destination = fixed();
    field.setSelectedRange(NSRange::new(1, 0));
    let result = destination.insert(SAMPLE);
    let is_right = result == Insertion::Refused(Refusal::SelectionChanged) && board.changeCount() == count;
    check("without a destination the text never reaches the clipboard", is_right, result);

    // Something reads the clipboard at once, and the app itself takes its time.
    let into = MainThreadBound::new(field.clone(), main_thread());
    let into = Arc::new(into);
    let board = set_scene(move |board| {
        let name = board.name().to_string();
        let into = into.clone();
        std::thread::spawn(move || {
            this_program().args(["describe", &name]).stdout(Stdio::null()).status().expect("a reader");
            std::thread::sleep(Duration::from_millis(1_800));
            run_on_main(|mtm| {
                into.get(mtm).readSelectionFromPasteboard(&NSPasteboard::pasteboardWithName(&NSString::from_str(&name)))
            });
        });
        true
    });
    fill(&board, &old());
    field.start(Manner::InWebPage, "één twee", 3, 0);
    let result = fixed().insert(SAMPLE);
    pump(Duration::from_millis(1_500));
    let is_right = result == Insertion::Confirmed && field.content() == format!("één{SAMPLE} twee");
    check(
        "a slow app gets the text though something else read it first",
        is_right && plain(&board).as_deref() == Some("oud"),
        result,
    );
}

/// Writes that look right at first sight.
fn half_landed(field: &Retained<Field>) {
    let cases = [
        ("a text that lost its spaces", Manner::DropsSpaces, "één ", (4, 0), "a b"),
        ("a cursor that moved over the same text", Manner::MovesOnly, "één twee", (4, 0), "twee"),
        ("a cursor that moved over a repeated text", Manner::MovesOnly, "ja ja ja ja ja ja", (3, 0), "ja "),
    ];
    for (name, manner, content, (at, length), text) in cases {
        set_scene(pastes_into(field));
        field.start(manner, content, at, length);
        let result = fixed().insert(text);
        check(
            &format!("{name} is uncertain"),
            result == Insertion::Uncertain && counts() == (1, 0),
            (result, counts()),
        );
    }
}

/// Without a sign of the text in the field, whoever read the clipboard proves nothing.
fn paste_timing(field: &Retained<Field>) {
    let board = set_scene(|board| {
        let name = board.name().to_string();
        this_program().args(["describe", &name]).stdout(Stdio::null()).spawn().is_ok()
    });
    fill(&board, &[vec![("public.rtf", br"{\rtf1 \b vet}")]]);
    let before = from_outside(&board);
    field.start(Manner::InWebPage, "één twee", 3, 0);
    let started = Instant::now();
    let result = fixed().insert(SAMPLE);
    let time = started.elapsed().as_secs_f64();
    let is_back = from_outside(&board) == before;
    let is_right = result == Insertion::Uncertain && counts() == (0, 1) && is_back && (5.0..6.5).contains(&time);
    check("a paste that never shows up ends as uncertain", is_right, (result, time, is_back));
}

#[repr(C)]
struct HotKeyId {
    signature: u32,
    id: u32,
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn CreateEvent(_: *const c_void, class: u32, kind: u32, time: f64, flags: u32, out: *mut *mut c_void) -> i32;
    fn SetEventParameter(event: *mut c_void, name: u32, kind: u32, size: usize, data: *const c_void) -> i32;
    fn SendEventToEventTarget(event: *mut c_void, target: *mut c_void) -> i32;
    fn GetApplicationEventTarget() -> *mut c_void;
    fn ReleaseEvent(event: *mut c_void);
}

/// Hands our own process the event that macOS makes for a shortcut. No key is pressed, and no other app sees it.
fn report_key(id: u32, press: Press) {
    let code = |name: &[u8; 4]| u32::from_be_bytes(*name);
    let kind = if press == Press::Down { 5 } else { 6 };
    let key = HotKeyId { signature: code(b"sten"), id };
    let mut event = std::ptr::null_mut();
    // SAFETY: the parameter is this structure, and the event is released after its last use.
    unsafe {
        assert_eq!(CreateEvent(std::ptr::null(), code(b"keyb"), kind, 0., 0, &mut event), 0);
        SetEventParameter(event, code(b"----"), code(b"hkid"), size_of::<HotKeyId>(), (&raw const key).cast());
        SendEventToEventTarget(event, GetApplicationEventTarget());
        ReleaseEvent(event);
    }
}

fn shortcuts(mtm: MainThreadMarker) {
    // Nobody presses this one.
    const KEYS: &str = "control+alt+shift+meta+F19";
    let presses = Arc::new(Mutex::new(Vec::new()));
    let seen = presses.clone();
    let note = move |shortcut, press| seen.lock().unwrap().push((shortcut, press, Instant::now()));
    let shortcuts = Shortcuts::new(note, mtm);
    let shortcut: Shortcut = KEYS.parse().expect("a shortcut");
    // The number of F19, and the four modifiers as Carbon has them.
    let id = 80 | 0x1b00;
    let is_on = shortcuts.turn_on(shortcut);
    check("a shortcut turns on without a permission", is_on.is_ok(), is_on);
    check("a shortcut survives being written down", shortcut.to_string().parse() == Ok(shortcut), shortcut);
    let is_refused = "alt+niets".parse::<Shortcut>();
    check("a shortcut that doesn't exist is refused", is_refused.is_err(), is_refused);

    report_key(id, Press::Down);
    pump(Duration::from_secs(1));
    report_key(id, Press::Up);
    let got = std::mem::take(&mut *presses.lock().unwrap());
    let is_right = matches!(got[..], [(a, Press::Down, from), (b, Press::Up, to)]
        if a == shortcut && b == shortcut && (950..1_200).contains(&(to - from).as_millis()));
    check("a hold of a second gives one press and one release", is_right, got.len());

    report_key(id, Press::Down);
    shortcuts.turn_off(shortcut);
    report_key(id, Press::Up);
    let got: Vec<_> = presses.lock().unwrap().iter().map(|(_, press, _)| *press).collect();
    check("turning a held shortcut off releases it", got == [Press::Down, Press::Up], got);

    // As a suggestion does it: on and off all the time, and a press that was on its way when it went off.
    presses.lock().unwrap().clear();
    let (shortcuts, times) = (Rc::new(shortcuts), 50);
    let started = Instant::now();
    for _ in 0..times {
        Keys::turn_on(&shortcuts, shortcut);
        Keys::turn_off(&shortcuts, shortcut);
    }
    println!("turning a shortcut on and off takes {:?}", started.elapsed() / times);
    report_key(id, Press::Down);
    let late: Vec<_> = presses.lock().unwrap().iter().map(|(_, press, _)| *press).collect();
    check("a press that comes too late is still heard, once", late == [Press::Down], late);
    presses.lock().unwrap().clear();
    Keys::turn_on(&shortcuts, shortcut);
    report_key(id, Press::Down);
    let heard = presses.lock().unwrap().len();
    Keys::turn_off(&shortcuts, shortcut);
    check("a press in time is heard once too", heard == 1, heard);
}

/// A window in a process of its own, which does what the lines on its input say.
fn window_process() {
    start_app();
    let field = Field::new(true, main_thread());
    let window = window(&field);
    window.makeFirstResponder(Some(&field));
    let (send, orders) = mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lines() {
            if send.send(line.expect("a line")).is_err() {
                return;
            }
        }
    });
    let say = |line: &str| {
        println!("{line}");
        std::io::stdout().flush().expect("the test listens");
    };
    say("ready");
    loop {
        pump(Duration::from_millis(5));
        let order = match orders.try_recv() {
            Ok(order) => order,
            Err(mpsc::TryRecvError::Empty) => continue,
            Err(mpsc::TryRecvError::Disconnected) => return,
        };
        match order.split_once(' ').unwrap_or((&order, "")) {
            ("takes", content) => field.start(Manner::Takes, content, 3, 0),
            ("end", content) => field.start(Manner::Takes, content, content.encode_utf16().count(), 0),
            ("web", content) => field.start(Manner::InWebPage, content, 3, 0),
            ("compose", text) => {
                let (text, anywhere) = (NSString::from_str(text), NSRange::new(usize::MAX >> 1, 0));
                // SAFETY: as in `rest`.
                unsafe { field.setMarkedText_selectedRange_replacementRange(&text, NSRange::new(1, 0), anywhere) };
            }
            ("select", _) => field.setSelectedRange(NSRange::new(0, 3)),
            ("freeze", _) => {
                say("done");
                // Longer than all questions of one check together.
                std::thread::sleep(Duration::from_secs(4));
                continue;
            }
            ("type", text) => {
                // SAFETY: as in `rest`.
                unsafe {
                    field.insertText_replacementRange(&NSString::from_str(text), NSRange::new(usize::MAX >> 1, 0))
                }
            }
            ("paste", name) => {
                field.readSelectionFromPasteboard(&NSPasteboard::pasteboardWithName(&NSString::from_str(name)));
            }
            _ => panic!("unknown order"),
        }
        say("done");
    }
}

/// The other process, seen from here.
struct Other(Mutex<(Child, BufReader<std::process::ChildStdout>)>);

impl Other {
    fn start() -> (Arc<Self>, App) {
        let mut child =
            this_program().arg("window").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("a window");
        let pid = child.id() as i32;
        let answers = BufReader::new(child.stdout.take().expect("piped"));
        let other = Self(Mutex::new((child, answers)));
        other.answer();
        (Arc::new(other), App { pid, id: "cx.mia.steno.test.window".into() })
    }

    fn answer(&self) {
        let mut line = String::new();
        self.0.lock().unwrap().1.read_line(&mut line).expect("an answer");
        assert!(!line.is_empty(), "the window is gone");
    }

    fn order(&self, line: &str) {
        writeln!(self.0.lock().unwrap().0.stdin.as_ref().expect("piped"), "{line}").expect("the window listens");
    }

    fn tell(&self, line: &str) {
        self.order(line);
        self.answer();
    }
}

impl Drop for Other {
    fn drop(&mut self) {
        let child = &mut self.0.lock().unwrap().0;
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// The text of every page of a file, as PDFKit reads it.
fn pages(path: &std::path::Path) -> Vec<String> {
    #[link(name = "PDFKit", kind = "framework")]
    unsafe extern "C" {}
    let url = objc2_foundation::NSURL::fileURLWithPath(&NSString::from_str(path.to_str().expect("a path")));
    let kind = objc2::runtime::AnyClass::get(c"PDFDocument").expect("PDFKit");
    // SAFETY: Apple documents these methods with these arguments and answers.
    unsafe {
        let new: objc2::rc::Allocated<objc2::runtime::AnyObject> = msg_send![kind, alloc];
        let file: Option<Retained<objc2::runtime::AnyObject>> = msg_send![new, initWithURL: &*url];
        let Some(file) = file else { return Vec::new() };
        let count: usize = msg_send![&*file, pageCount];
        let text = |index: usize| {
            let page: Retained<objc2::runtime::AnyObject> = msg_send![&*file, pageAtIndex: index];
            let text: Option<Retained<NSString>> = msg_send![&*page, string];
            text.map(|text| text.to_string()).unwrap_or_default()
        };
        (0..count).map(text).collect()
    }
}

fn pdf() {
    start_app();
    let path = std::env::temp_dir().join(format!("steno-test-{}.pdf", std::process::id()));
    let list = |count: usize| -> String {
        (1..=count).map(|number| format!("<li>Bed {number} is für die Tulpen 🌷</li>")).collect()
    };
    let html = format!("<h1>The garden</h1><p><b>Hi</b> Sam,</p><ul>{}</ul>", list(120));
    let file = steno_mac::pdf::make(&html, main_thread()).unwrap_or_default();
    std::fs::write(&path, &file).expect("a place for the test");
    let text = pages(&path);
    check("a document becomes a file of several pages", text.len() > 1, text.len());
    let fonts: Vec<_> = String::from_utf8_lossy(&file)
        .split("/BaseFont /")
        .skip(1)
        .filter_map(|rest| Some(rest.split_whitespace().next()?.to_owned()))
        .collect();
    let is_ours = fonts.iter().any(|font| font.contains("SFNS")) && fonts.iter().all(|font| !font.contains("Times"));
    check("in the font of the window", is_ours, fonts);
    let is_paper =
        ["595 842", "612 792"].iter().any(|size| String::from_utf8_lossy(&file).contains(&format!("[0 0 {size}]")));
    check("on A4 or Letter", is_paper, file.len());
    let (first, last) = (text.first().cloned().unwrap_or_default(), text.last().cloned().unwrap_or_default());
    check(
        "with the first words on the first page",
        first.contains("The garden") && first.contains("Hi Sam"),
        first.len(),
    );
    check("and the last ones on the last", last.contains("Bed 120 is für die Tulpen"), last.len());
    let long = steno_mac::pdf::make(&list(20_000), main_thread());
    check("one that would take seconds is refused", long.is_none(), long.is_some());
    if std::env::var_os("STENO_KEEP_PDF").is_none() {
        let _ = std::fs::remove_file(&path);
    } else {
        println!("kept {}", path.display());
    }
}

/// Everything again across two processes, the way Steno meets real apps, with Steno's part off the main thread.
fn crossing() {
    start_app();
    let (other, app) = Other::start();
    without_permission(&app);
    if Permissions::now().control != Control::Everywhere {
        println!("SKIP crossing into another process, because this terminal may not control other apps");
        return;
    }
    let place = {
        let other = other.clone();
        move || {
            let (pasting, front) = (other.clone(), app.clone());
            set_scene(move |board| {
                pasting.order(&format!("paste {}", board.name()));
                true
            });
            change_scene(|scene| scene.front = Some(front));
        }
    };
    place();
    let insert = |text: &'static str| {
        elsewhere(move || {
            let (place, started) = (fixed(), Instant::now());
            let result = place.insert(text);
            println!("writing took {:?}", started.elapsed());
            let around = fixed().around().expect("a readable field");
            (result, around.before, around.after)
        })
    };
    for (manner, name) in [("takes", "written"), ("web", "pasted")] {
        place();
        other.tell(&format!("{manner} één twee"));
        let (result, before, after) = insert(SAMPLE);
        if manner == "web" {
            other.answer();
        }
        let is_right = result == Insertion::Confirmed && before == format!("één{SAMPLE}") && after == " twee";
        check(&format!("the text lands in another process, {name}"), is_right, result);
    }

    place();
    other.tell("takes één twee");
    let orders = other.clone();
    let (result, content) = elsewhere(move || {
        let destination = fixed();
        orders.tell("select");
        let result = destination.insert(SAMPLE);
        let around = fixed().around().expect("a readable field");
        (result, around.before + &around.after)
    });
    let is_right = result == Insertion::Refused(Refusal::SelectionChanged) && content == " twee";
    check("a changed selection in another process is refused", is_right, result);

    // An app that hangs answers no question.
    place();
    other.tell("web één twee");
    let orders = other.clone();
    let (later, start, content) = elsewhere(move || {
        let destination = fixed();
        orders.tell("freeze");
        let later = destination.insert(SAMPLE);
        let start = Destination::with_hands(hands()).err();
        // It answers again once it is awake.
        orders.tell("select");
        let around = fixed().around().expect("a readable field");
        (later, start, around.selected + &around.after)
    });
    let is_right = later == Insertion::Refused(Refusal::NoField) && content == "één twee" && counts() == (0, 0);
    check("an app that hangs gets no paste", is_right, (later, counts()));
    check("an app that hangs is no destination", start == Some(Refusal::NoField), start);

    // From a change in the other app to its new text here.
    other.tell("takes één twee");
    let (send, texts) = mpsc::channel();
    let front = App { pid: other.0.lock().unwrap().0.id() as i32, id: String::new() };
    let watch = FieldWatch::with_front_app(
        move || Some(front.clone()),
        |_| true,
        move || {
            let text = Destination::with_hands(hands())
                .and_then(|place| place.around())
                .ok()
                .map(|around| (around.before, around.is_composing));
            let _ = send.send((text, Instant::now()));
        },
    );
    pump(Duration::from_millis(500));
    let texts = Arc::new(Mutex::new(texts));
    // How long it takes until this is read here, after the other process did what the order says.
    let delay = |order: &str, wanted: (&'static str, bool)| {
        let (texts, ordered) = (texts.clone(), Instant::now());
        other.tell(order);
        elsewhere(move || {
            let (texts, end) = (texts.lock().unwrap(), Instant::now() + Duration::from_secs(3));
            while let Ok((seen, when)) = texts.recv_timeout(end.saturating_duration_since(Instant::now())) {
                if seen.is_some_and(|(text, composing)| text == wanted.0 && composing.unwrap_or(false) == wanted.1) {
                    return Some(when - ordered);
                }
            }
            None
        })
    };
    let typed = delay("type abc", ("éénabc", false));
    check("typing in another process is noticed and read", typed.is_some(), typed);
    let moved = delay("select", ("", false));
    check("a moved cursor in another process is noticed", moved.is_some(), moved);
    other.tell("takes één twee");
    let composed = delay("compose に", ("éénに", true));
    check("letters being put together in another process are noticed", composed.is_some(), composed);
    drop(watch);
    cost(&other);
}

/// What it takes from the processor to follow a field, with nobody typing and with ten letters a second.
fn cost(other: &Arc<Other>) {
    const LONG: Duration = Duration::from_secs(4);
    fn thread_time() -> Duration {
        let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        // SAFETY: a place for the answer, on our own stack.
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
        Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
    }
    let pid = other.0.lock().unwrap().0.id() as i32;
    let front = App { pid, id: String::new() };
    let (used, reads) = (Arc::new(Mutex::new(Duration::ZERO)), Arc::new(AtomicUsize::new(0)));
    let (noted, counted) = (used.clone(), reads.clone());
    // The watch asks for the app in front ten times a second, on its own thread.
    let watch = FieldWatch::with_front_app(
        move || {
            *noted.lock().unwrap() = thread_time();
            front_process().map(|_| front.clone())
        },
        |_| true,
        move || {
            let _ = Destination::with_hands(hands()).and_then(|place| place.around()).ok();
            counted.fetch_add(1, Ordering::Relaxed);
        },
    );
    pump(Duration::from_millis(500));
    let share = |work: &dyn Fn()| {
        let (before, count, started) = (*used.lock().unwrap(), reads.load(Ordering::Relaxed), Instant::now());
        while started.elapsed() < LONG {
            work();
            pump(Duration::from_millis(100));
        }
        pump(Duration::from_millis(150));
        let spent = (*used.lock().unwrap() - before).as_secs_f64() / started.elapsed().as_secs_f64();
        (spent * 100., reads.load(Ordering::Relaxed) - count)
    };
    let (idle, idle_reads) = share(&|| ());
    let (typing, typing_reads) = share(&|| other.tell("type a"));
    watch.set_shown(true);
    let (shown, shown_reads) = share(&|| ());
    let is_right = idle < 0.5 && idle_reads == 0 && typing < 5.;
    let seen = format!(
        "{idle:.2}% with nothing going on, {typing:.2}% for {typing_reads} reads in 4 s of typing, {shown:.2}% for \
         {shown_reads} reads while a suggestion stands still"
    );
    check("following a field costs next to nothing", is_right, seen);
}

/// Steno's part of `browser.mjs`, which says on standard input what to do in the browser with this process number. A
/// paste is done by the browser itself, because the keys and the owner's clipboard are off limits.
fn browser(pid: i32) {
    start_app();
    set_scene(|_| {
        println!("paste");
        true
    });
    let app = App { pid, id: "org.chromium.Chromium".into() };
    change_scene(|scene| scene.front = Some(app.clone()));
    let (send, orders) = mpsc::channel();
    std::thread::spawn(move || std::io::stdin().lines().map_while(Result::ok).try_for_each(|line| send.send(line)));
    let mut destination = None;
    let (mut cursor, mut watch, reads) = (None, None, Arc::new(Mutex::new(Vec::new())));
    loop {
        pump(Duration::from_millis(5));
        let order = match orders.try_recv() {
            Ok(order) => order,
            Err(mpsc::TryRecvError::Empty) => continue,
            Err(mpsc::TryRecvError::Disconnected) => return,
        };
        let answer = match order.split_once(' ').unwrap_or((&order, "")) {
            ("fix", _) => {
                let (found, time) = elsewhere(|| {
                    let started = Instant::now();
                    let found = Destination::with_hands(hands()).map(|place| {
                        let around = place.around();
                        (place, around)
                    });
                    (found, started.elapsed().as_millis())
                });
                let (place, seen) = match found {
                    Ok((place, around)) => {
                        let seen = around.map(|around| {
                            let sides = (around.before.len(), around.selected.len(), around.after.len());
                            format!("{:?} {} {} {} {}", around.role, around.is_web_page, sides.0, sides.1, sides.2)
                        });
                        (Some(place), seen.unwrap_or_else(|_| "unreadable".into()))
                    }
                    Err(refusal) => (None, format!("{refusal:?}")),
                };
                destination = place;
                format!("{time} {seen}")
            }
            // As Tab does it: everything that the page tells about its cursor.
            ("cursor", state) => {
                // The old one first, or else it switches off what the new one just switched on.
                drop(cursor.take());
                cursor = (state == "on").then(|| WebCursor::of(&app));
                format!("{}", cursor.is_some())
            }
            ("where", _) => elsewhere(|| {
                let around = Destination::with_hands(hands()).and_then(|place| place.around()).ok();
                let place = around.and_then(|around| Some((around.caret?, around.writing?)));
                place.map_or("null".into(), |(caret, writing)| {
                    let (size, room, is_left) = (writing.size, writing.room, writing.is_right_to_left);
                    format!("[{}, {}, {}, {size}, {room}, {is_left}]", caret.x, caret.y, caret.height)
                })
            }),
            // Every read after a notice: when it was done, how long it took, and how much text stood before the cursor.
            ("watch", _) => {
                let (front, reads) = (app.clone(), reads.clone());
                watch = Some(FieldWatch::with_front_app(
                    move || Some(front.clone()),
                    |_| true,
                    move || {
                        let started = Instant::now();
                        let around = Destination::with_hands(hands()).and_then(|place| place.around()).ok();
                        let now = SystemTime::now().duration_since(UNIX_EPOCH).expect("after 1970").as_secs_f64() * 1e3;
                        let length = around.map_or(0, |around| around.before.len());
                        let took = started.elapsed().as_secs_f64() * 1e3;
                        reads.lock().unwrap().push(format!("[{now}, {took}, {length}]"));
                    },
                ));
                pump(Duration::from_millis(500));
                "true".into()
            }
            ("reads", _) => format!("[{}]", std::mem::take(&mut *reads.lock().unwrap()).join(", ")),
            ("rest", _) => format!("{}", watch.take().is_none()),
            ("insert", text) => {
                let (place, text) = (destination.take().expect("a destination"), text.replace("\\n", "\n"));
                format!("{:?}", elsewhere(move || place.insert(&text)))
            }
            order => panic!("unknown order {order:?}"),
        };
        println!("{answer}");
    }
}

type Disclaim = unsafe extern "C" fn(*mut libc::posix_spawnattr_t, i32) -> i32;

/// Asks from a process that answers for itself, so that this terminal's permission doesn't count for it.
fn without_permission(app: &App) {
    // SAFETY: the function is looked up by name, and its type is that of WebKit's and Chromium's declarations. All
    // pointers are to values that live until the calls end.
    let code = unsafe {
        let disclaim = libc::dlsym(libc::RTLD_DEFAULT, c"responsibility_spawnattrs_setdisclaim".as_ptr());
        assert!(!disclaim.is_null(), "macOS can start a process with its own permissions");
        let disclaim = std::mem::transmute::<*mut c_void, Disclaim>(disclaim);
        let program = std::env::current_exe().expect("own path").into_os_string().into_encoded_bytes();
        let arguments = [CString::new(program).unwrap(), c"asks".into(), CString::new(app.pid.to_string()).unwrap()];
        let mut list: Vec<*mut c_char> = arguments.iter().map(|text| text.as_ptr().cast_mut()).collect();
        list.push(std::ptr::null_mut());
        let (mut attributes, mut pid, mut status) = (std::mem::zeroed(), 0, 0);
        libc::posix_spawnattr_init(&mut attributes);
        disclaim(&mut attributes, 1);
        let environment = *libc::_NSGetEnviron();
        let error = libc::posix_spawn(&mut pid, list[0], std::ptr::null(), &attributes, list.as_ptr(), environment);
        assert_eq!(error, 0, "a second process");
        libc::waitpid(pid, &mut status, 0);
        libc::WEXITSTATUS(status)
    };
    check("without the permission the destination is refused", code == 7, code);
}

/// Its own exit code says that macOS said no.
fn ask_without_permission(pid: i32) -> ! {
    start_app();
    set_scene(|_| false);
    change_scene(|scene| scene.front = Some(App { pid, id: String::new() }));
    let is_refused = Destination::with_hands(hands()).err() == Some(Refusal::NoPermission);
    std::process::exit(if is_refused { 7 } else { 1 })
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let word = |index: usize| arguments.get(index).map(String::as_str).unwrap_or_default();
    match word(0) {
        "describe" => return println!("{}", describe(word(1))),
        "copy" => {
            let board = NSPasteboard::pasteboardWithName(&NSString::from_str(word(1)));
            return fill(&board, &[vec![("public.utf8-plain-text", b"nieuw")]]);
        }
        "window" => return window_process(),
        "speed" => return tab::speed(word(1)),
        "reads" => return tab::reads(),
        "capture" => return tab::capture(word(1)),
        "browser" => return browser(word(1).parse().expect("a process")),
        "asks" => ask_without_permission(word(1).parse().expect("a process")),
        "part" => match word(1) {
            "engine-1" => return engine(false),
            "engine-2" => return engine(true),
            "rest" => return rest(),
            "crossing" => return crossing(),
            "tab" => return tab::tab(),
            "pdf" => return pdf(),
            part => panic!("no part is called {part}"),
        },
        _ => {}
    }
    if is_locked() {
        // Nobody can type then, so macOS says that no field has the cursor.
        eprintln!("The screen is locked, and these checks need it open. Unlock this Mac and run them again.");
        std::process::exit(1);
    }
    let wanted = |part: &&str| arguments.is_empty() || arguments.iter().any(|argument| argument == part);
    let parts: Vec<_> = ["engine-1", "engine-2", "rest", "crossing", "tab", "pdf"].into_iter().filter(wanted).collect();
    let start = |part| (part, this_program().args(["part", part]).stdout(Stdio::piped()).spawn().expect("a part"));
    let started: Vec<_> = parts.into_iter().map(start).collect();
    let (mut passed, mut is_right) = (0, true);
    for (part, child) in started {
        let output = child.wait_with_output().expect("its output");
        let lines = String::from_utf8_lossy(&output.stdout);
        print!("\n{part}\n{lines}");
        passed += lines.lines().filter(|line| line.starts_with("PASS")).count();
        is_right &= output.status.success() && !lines.lines().any(|line| line.starts_with("FAIL"));
    }
    println!("\n{passed} checks passed{}", if is_right { "" } else { ", and some failed" });
    std::process::exit(!is_right as i32);
}
