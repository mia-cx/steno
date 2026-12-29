//! Lends the clipboard to a paste and puts the old contents back. The contents stay in memory.
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, define_class, msg_send,
    rc::Retained,
    runtime::{NSObjectProtocol, ProtocolObject},
};
use objc2_app_kit::{
    NSPasteboard, NSPasteboardContentsOptions, NSPasteboardItem, NSPasteboardItemDataProvider, NSPasteboardTypeString,
    NSPasteboardWriting,
};
use objc2_foundation::{NSArray, NSData, NSObject, NSString};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

/// Clipboard managers that follow nspasteboard.org skip contents with these marks.
const TEMPORARY: [&str; 2] = ["org.nspasteboard.TransientType", "org.nspasteboard.ConcealedType"];

/// Every item in every format that macOS would hand over.
type Contents = Vec<Vec<(Retained<NSString>, Retained<NSData>)>>;

/// `None` when there is something on the clipboard that Steno may not read, because it couldn't put that back.
fn read(board: &NSPasteboard) -> Option<Contents> {
    let items = board.pasteboardItems().map(|items| items.to_vec()).unwrap_or_default();
    let formats = |item: &NSPasteboardItem| {
        let kinds = item.types();
        kinds.iter().filter_map(|kind| Some((kind.clone(), item.dataForType(&kind)?))).collect::<Vec<_>>()
    };
    let contents: Contents = items.iter().map(|item| formats(item)).collect();
    let is_empty = board.types().is_none_or(|kinds| kinds.is_empty());
    (is_empty || contents.iter().any(|formats| !formats.is_empty())).then_some(contents)
}

type Writing = Retained<ProtocolObject<dyn NSPasteboardWriting>>;

/// Replaces what is on the clipboard. macOS refuses about one in a thousand writes for no reason, and then takes the
/// same one a moment later. Giving up at once would lose what the owner copied.
fn write(board: &NSPasteboard, items: impl Fn() -> Vec<Writing>) -> bool {
    const TRIES: usize = 10;
    const PAUSE: Duration = Duration::from_millis(10);
    (0..TRIES).any(|tried| {
        if tried > 0 {
            std::thread::sleep(PAUSE);
        }
        board.prepareForNewContentsWithOptions(NSPasteboardContentsOptions::CurrentHostOnly);
        let items = items();
        items.is_empty() || board.writeObjects(&NSArray::from_retained_slice(&items))
    })
}

fn copy(formats: &Vec<(Retained<NSString>, Retained<NSData>)>) -> Writing {
    let item = NSPasteboardItem::new();
    for (kind, data) in formats {
        item.setData_forType(data, kind);
    }
    ProtocolObject::from_retained(item)
}

struct Promised {
    text: String,
    read: Cell<Option<Instant>>,
}

define_class!(
    // SAFETY: NSObject has no rules for subclasses, and AppKit calls this on the main thread only.
    #[unsafe(super(NSObject))]
    #[name = "StenoPromise"]
    #[ivars = Promised]
    struct Promise;

    unsafe impl NSObjectProtocol for Promise {}

    unsafe impl NSPasteboardItemDataProvider for Promise {
        #[unsafe(method(pasteboard:item:provideDataForType:))]
        fn provide(&self, _: Option<&NSPasteboard>, item: &NSPasteboardItem, kind: &NSString) {
            self.ivars().read.set(self.ivars().read.get().or(Some(Instant::now())));
            item.setString_forType(&NSString::from_str(&self.ivars().text), kind);
        }
    }
);

/// Text on loan to the clipboard. macOS asks for it only when some app reads it.
pub struct Loan {
    board: Retained<NSPasteboard>,
    old: Contents,
    count: isize,
    promise: Retained<Promise>,
}

impl Loan {
    /// `None` when the old contents could not be put back later, or macOS doesn't take the text.
    pub fn new(board: Retained<NSPasteboard>, text: &str, _: MainThreadMarker) -> Option<Self> {
        let old = read(&board)?;
        let promise = Promise::alloc().set_ivars(Promised { text: text.into(), read: Cell::default() });
        // SAFETY: the plain `init` of NSObject.
        let promise: Retained<Promise> = unsafe { msg_send![super(promise), init] };
        // SAFETY: a constant of AppKit.
        let kinds = NSArray::from_slice(&[unsafe { NSPasteboardTypeString }]);
        let is_offered = write(&board, || {
            let item = NSPasteboardItem::new();
            item.setDataProvider_forTypes(ProtocolObject::from_ref(&*promise), &kinds);
            for mark in TEMPORARY {
                item.setString_forType(&NSString::from_str(""), &NSString::from_str(mark));
            }
            vec![ProtocolObject::from_retained(item)]
        });
        let loan = Self { count: board.changeCount(), board, old, promise };
        if !is_offered {
            loan.give_back();
            return None;
        }
        Some(loan)
    }

    /// When some app first read the text.
    pub fn read_at(&self) -> Option<Instant> {
        self.promise.ivars().read.get()
    }

    /// Puts the old contents back, unless somebody copied something new meanwhile.
    pub fn give_back(self) {
        if self.board.changeCount() == self.count {
            write(&self.board, || self.old.iter().map(copy).collect());
        }
    }
}
