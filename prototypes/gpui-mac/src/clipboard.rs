//! Lends the clipboard to a paste and puts the old contents back. All of it must run on the main thread.
//! Contents stay in memory: only counts, kinds and timings leave this file.
use objc2::{AnyThread, DefinedClass, define_class, msg_send, rc::Retained, runtime::ProtocolObject};
use objc2_app_kit::{NSPasteboard, NSPasteboardContentsOptions, NSPasteboardItem, NSPasteboardItemDataProvider, NSPasteboardTypeString, NSPasteboardWriting};
use objc2_foundation::{NSArray, NSData, NSObject, NSObjectProtocol, NSString};
use std::{cell::RefCell, time::{Duration, Instant}};

/// Clipboard managers that follow the nspasteboard.org convention skip contents with these marks.
const TEMPORARY: [&str; 2] = ["org.nspasteboard.TransientType", "org.nspasteboard.ConcealedType"];

/// What the owner had copied, as far as the formats tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    FormattedText,
    Image,
    File,
    PlainText,
    Empty,
    Other,
}

/// Every item on the clipboard in every format.
pub struct Snapshot {
    items: Vec<Vec<(Retained<NSString>, Option<Retained<NSData>>)>>,
    /// How long reading took. A person needs longer than a moment to answer a question from macOS.
    pub took: Duration,
}

impl Snapshot {
    pub fn take(board: &NSPasteboard) -> Self {
        let started = Instant::now();
        let items = board.pasteboardItems().map_or(Vec::new(), |items| {
            items.iter().map(|item| item.types().iter().map(|kind| (kind.clone(), item.dataForType(&kind))).collect()).collect()
        });
        Self { items, took: started.elapsed() }
    }

    pub fn items(&self) -> usize {
        self.items.len()
    }

    pub fn formats(&self) -> usize {
        self.items.iter().map(Vec::len).sum()
    }

    /// Formats that macOS listed but would not hand over.
    pub fn unreadable(&self) -> usize {
        self.items.iter().flatten().filter(|(_, data)| data.is_none()).count()
    }

    pub fn kind(&self) -> Kind {
        let kinds: Vec<String> = self.items.iter().flatten().map(|(kind, _)| kind.to_string()).collect();
        let any = |wanted: &[&str]| kinds.iter().any(|kind| wanted.contains(&kind.as_str()));
        let text = any(&["public.utf8-plain-text", "public.utf16-plain-text"]);
        match () {
            _ if kinds.is_empty() => Kind::Empty,
            _ if any(&["public.file-url"]) => Kind::File,
            _ if !text && any(&["public.png", "public.tiff", "public.jpeg", "public.heic"]) => Kind::Image,
            _ if any(&["public.rtf", "public.html", "com.apple.flat-rtfd", "com.apple.webarchive"]) => Kind::FormattedText,
            _ if text => Kind::PlainText,
            _ => Kind::Other,
        }
    }

    fn write(&self, board: &NSPasteboard) -> bool {
        let copies: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = self
            .items
            .iter()
            .map(|formats| {
                let copy = NSPasteboardItem::new();
                for (kind, data) in formats {
                    if let Some(data) = data {
                        copy.setData_forType(data, kind);
                    }
                }
                ProtocolObject::from_retained(copy)
            })
            .collect();
        copies.is_empty() || board.writeObjects(&NSArray::from_retained_slice(&copies))
    }
}

/// The same items with the same formats and the same bytes.
impl PartialEq for Snapshot {
    fn eq(&self, other: &Self) -> bool {
        let same = |(a, b): (&(Retained<NSString>, Option<Retained<NSData>>), &(Retained<NSString>, Option<Retained<NSData>>))| {
            a.0.isEqualToString(&b.0)
                && match (&a.1, &b.1) {
                    (Some(a), Some(b)) => a.isEqualToData(b),
                    (a, b) => a.is_none() && b.is_none(),
                }
        };
        self.items.len() == other.items.len()
            && self.items.iter().zip(&other.items).all(|(a, b)| a.len() == b.len() && a.iter().zip(b).all(same))
    }
}

struct Promised {
    text: String,
    reads: RefCell<Vec<Instant>>,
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
            self.ivars().reads.borrow_mut().push(Instant::now());
            item.setString_forType(&NSString::from_str(&self.ivars().text), kind);
        }
    }
);

/// How the old clipboard came back.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Returned {
    pub kind: Kind,
    pub items: usize,
    pub formats: usize,
    pub unreadable: usize,
    pub same: bool,
    /// Somebody copied something new meanwhile, so the old contents stayed away.
    pub newer_copy: bool,
    pub read_ms: u64,
}

/// Text on loan to the clipboard. macOS asks for it only when some app reads it.
pub struct Loan {
    board: Retained<NSPasteboard>,
    old: Snapshot,
    count: isize,
    promise: Retained<Promise>,
}

impl Loan {
    pub fn new(board: Retained<NSPasteboard>, text: &str) -> Option<Self> {
        let old = Snapshot::take(&board);
        let promise = Promise::alloc().set_ivars(Promised { text: text.into(), reads: RefCell::default() });
        let promise: Retained<Promise> = unsafe { msg_send![super(promise), init] };
        let item = NSPasteboardItem::new();
        item.setDataProvider_forTypes(ProtocolObject::from_ref(&*promise), &NSArray::from_slice(&[unsafe { NSPasteboardTypeString }]));
        for mark in TEMPORARY {
            item.setString_forType(&NSString::from_str(""), &NSString::from_str(mark));
        }
        board.prepareForNewContentsWithOptions(NSPasteboardContentsOptions::CurrentHostOnly);
        let offered = board.writeObjects(&NSArray::from_retained_slice(&[ProtocolObject::from_retained(item)]));
        let loan = Self { count: board.changeCount(), board, old, promise };
        if !offered {
            loan.give_back();
            return None;
        }
        Some(loan)
    }

    /// When the text was first read, counted from `since`.
    pub fn first_read(&self, since: Instant) -> Option<Duration> {
        self.promise.ivars().reads.borrow().first().map(|read| read.saturating_duration_since(since))
    }

    /// Puts the old contents back, unless somebody copied something new.
    pub fn give_back(self) -> Returned {
        let newer_copy = self.board.changeCount() != self.count;
        let same = !newer_copy && {
            self.board.prepareForNewContentsWithOptions(NSPasteboardContentsOptions::CurrentHostOnly);
            self.old.write(&self.board) && Snapshot::take(&self.board) == self.old
        };
        Returned {
            kind: self.old.kind(),
            items: self.old.items(),
            formats: self.old.formats(),
            unreadable: self.old.unreadable(),
            same,
            newer_copy,
            read_ms: self.old.took.as_millis() as u64,
        }
    }
}
