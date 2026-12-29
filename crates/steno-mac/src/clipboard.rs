//! Lends the clipboard to a paste and puts the old contents back. The contents stay in memory. Only the main thread may
//! use the clipboard.
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_app_kit::{NSPasteboard, NSPasteboardContentsOptions, NSPasteboardItem, NSPasteboardTypeString};
use objc2_foundation::{NSArray, NSData, NSString};

/// Clipboard managers that follow nspasteboard.org skip contents with these marks.
const TEMPORARY: [&str; 2] = ["org.nspasteboard.TransientType", "org.nspasteboard.ConcealedType"];

/// Every item in every format.
type Contents = Vec<Vec<(Retained<NSString>, Retained<NSData>)>>;

/// `None` when macOS lists something that it doesn't hand over, because Steno couldn't put that back.
fn read(board: &NSPasteboard) -> Option<Contents> {
    let items = board.pasteboardItems().map(|items| items.to_vec()).unwrap_or_default();
    let formats = |item: &Retained<NSPasteboardItem>| {
        item.types().iter().map(|kind| Some((kind.clone(), item.dataForType(&kind)?))).collect()
    };
    let contents: Contents = items.iter().map(formats).collect::<Option<_>>()?;
    let is_empty = board.types().is_none_or(|kinds| kinds.is_empty());
    (is_empty || !contents.is_empty()).then_some(contents)
}

/// Replaces what is on the clipboard, and gives its new change count. macOS refuses the items only when another program
/// took the clipboard in between. That is a newer copy then, so it stays.
fn write(board: &NSPasteboard, items: Vec<Retained<NSPasteboardItem>>) -> (isize, bool) {
    let count = board.prepareForNewContentsWithOptions(NSPasteboardContentsOptions::CurrentHostOnly);
    let items: Vec<_> = items.into_iter().map(ProtocolObject::from_retained).collect();
    (count, items.is_empty() || board.writeObjects(&NSArray::from_retained_slice(&items)))
}

/// All that was on the clipboard at one moment.
pub struct Snapshot {
    board: Retained<NSPasteboard>,
    contents: Contents,
    count: isize,
}

impl Snapshot {
    /// `None` when a part can't be read. Reading can take a while, and macOS may ask the owner first.
    pub fn take(board: Retained<NSPasteboard>) -> Option<Self> {
        /// Somebody can copy something while this reads. More often than this in a row is no person.
        const TRIES: usize = 3;
        for _ in 0..TRIES {
            let count = board.changeCount();
            let contents = read(&board)?;
            if board.changeCount() == count {
                return Some(Self { board, contents, count });
            }
        }
        None
    }

    /// Puts a text on the clipboard. `None` when somebody copied something since the snapshot, which stays then.
    pub fn lend(self, text: &str) -> Option<Loan> {
        if self.board.changeCount() != self.count {
            return None;
        }
        let item = NSPasteboardItem::new();
        // SAFETY: a constant of AppKit.
        item.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
        for mark in TEMPORARY {
            item.setString_forType(&NSString::from_str(""), &NSString::from_str(mark));
        }
        let (count, is_lent) = write(&self.board, vec![item]);
        is_lent.then_some(Loan { board: self.board, old: self.contents, count })
    }
}

/// Text on loan to the clipboard.
pub struct Loan {
    board: Retained<NSPasteboard>,
    old: Contents,
    count: isize,
}

impl Loan {
    /// Whether nobody copied something else since.
    pub fn is_there(&self) -> bool {
        self.board.changeCount() == self.count
    }

    /// Puts the old contents back, unless somebody copied something new meanwhile.
    pub fn give_back(self) {
        if !self.is_there() {
            return;
        }
        let copy = |formats: &Vec<(Retained<NSString>, Retained<NSData>)>| {
            let item = NSPasteboardItem::new();
            for (kind, data) in formats {
                item.setData_forType(data, kind);
            }
            item
        };
        write(&self.board, self.old.iter().map(copy).collect());
    }
}
