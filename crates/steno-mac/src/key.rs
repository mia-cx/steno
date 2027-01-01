//! What somebody can hold or press: a modifier key alone, keys together, or an extra mouse button. How it is named, how it
//! is saved and which numbers macOS has for it are all in here.
use crate::{Error, keys};
use objc2::MainThreadMarker;
use objc2_core_graphics::CGEventFlags;
use std::{fmt, str::FromStr, time::Duration};

/// A key to hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HoldKey {
    Alone(Modifier),
    Keys(Shortcut),
    Button(Button),
}

/// One modifier key, by the number that macOS has for it. Left and right are two keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Modifier(u16);

/// A key with the modifiers that are down with it, written as `alt+space`, `control+shift+KeyD` or `escape`. The name of the
/// key says where it is, and not what it types.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Shortcut {
    pub(crate) key: u16,
    pub(crate) held: CGEventFlags,
}

/// A mouse button by the number of macOS, which starts at 0, with the modifiers that are down with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Button {
    number: u8,
    held: CGEventFlags,
}

struct Kind {
    /// In what is saved.
    name: &'static str,
    symbol: &'static str,
    flag: CGEventFlags,
    /// What Carbon calls it.
    carbon: u32,
    /// The number of the left and the right key, and the flag for each of them in Apple's `IOLLEvent.h`.
    sides: [(u16, u64); 2],
}

/// In the order in which macOS writes them.
const KINDS: [Kind; 5] = [
    kind("fn", "🌐", CGEventFlags::MaskSecondaryFn, 1 << 17, [(63, 0), (63, 0)]),
    kind("control", "⌃", CGEventFlags::MaskControl, 1 << 12, [(59, 0x1), (62, 0x2000)]),
    kind("alt", "⌥", CGEventFlags::MaskAlternate, 1 << 11, [(58, 0x20), (61, 0x40)]),
    kind("shift", "⇧", CGEventFlags::MaskShift, 1 << 9, [(56, 0x2), (60, 0x4)]),
    kind("meta", "⌘", CGEventFlags::MaskCommand, 1 << 8, [(55, 0x8), (54, 0x10)]),
];

const fn kind(
    name: &'static str,
    symbol: &'static str,
    flag: CGEventFlags,
    carbon: u32,
    sides: [(u16, u64); 2],
) -> Kind {
    Kind { name, symbol, flag, carbon, sides }
}

/// Runs of keys, each from its first number on, with the names of the W3C. From Apple's `Events.h`.
const KEYS: [(u16, &str); 15] = [
    (0, "KeyA KeyS KeyD KeyF KeyH KeyG KeyZ KeyX KeyC KeyV IntlBackslash KeyB KeyQ KeyW KeyE KeyR KeyY KeyT Digit1"),
    (19, "Digit2 Digit3 Digit4 Digit6 Digit5 Equal Digit9 Digit7 Minus Digit8 Digit0 BracketRight KeyO KeyU"),
    (33, "BracketLeft KeyI KeyP Enter KeyL KeyJ Quote KeyK Semicolon Backslash Comma Slash KeyN KeyM Period Tab"),
    (49, "Space Backquote Backspace"),
    (53, "Escape"),
    (64, "F17 NumpadDecimal"),
    (67, "NumpadMultiply"),
    (69, "NumpadAdd"),
    (71, "NumLock"),
    (75, "NumpadDivide NumpadEnter"),
    (78, "NumpadSubtract F18 F19 NumpadEqual Numpad0 Numpad1 Numpad2 Numpad3 Numpad4 Numpad5 Numpad6 Numpad7 F20"),
    (91, "Numpad8 Numpad9 IntlYen IntlRo NumpadComma F5 F6 F7 F3 F8 F9 Lang2 F11 Lang1 F13 F16 F14"),
    (109, "F10"),
    (111, "F12"),
    (113, "F15 Help Home PageUp Delete F4 End F2 PageDown F1 ArrowLeft ArrowRight ArrowDown ArrowUp"),
];

fn all_keys() -> impl Iterator<Item = (u16, &'static str)> {
    KEYS.into_iter().flat_map(|(first, names)| (first..).zip(names.split(' ')))
}

fn name_of(key: u16) -> Option<&'static str> {
    all_keys().find(|(number, _)| *number == key).map(|(_, name)| name)
}

/// F1 to F20, and Help.
fn types_nothing(name: &str) -> bool {
    name == "Help" || name.strip_prefix('F').is_some_and(|number| number.parse::<u8>().is_ok())
}

/// Only what is a modifier.
pub(crate) fn modifiers(flags: CGEventFlags) -> CGEventFlags {
    KINDS.iter().filter(|kind| flags.contains(kind.flag)).fold(CGEventFlags(0), |all, kind| all | kind.flag)
}

fn symbols(held: CGEventFlags) -> String {
    KINDS.iter().filter(|kind| held.contains(kind.flag)).map(|kind| kind.symbol).collect()
}

fn write_modifiers(held: CGEventFlags, f: &mut fmt::Formatter) -> fmt::Result {
    KINDS.iter().filter(|kind| held.contains(kind.flag)).try_for_each(|kind| write!(f, "{}+", kind.name))
}

/// The modifiers in a text, and what comes behind them.
fn read_modifiers(text: &str) -> Option<(CGEventFlags, &str)> {
    let (held, last) = text.rsplit_once('+').unwrap_or(("", text));
    let find = |name: &str| KINDS.iter().find(|kind| kind.name.eq_ignore_ascii_case(name)).map(|kind| kind.flag);
    let names = held.split('+').filter(|name| !name.is_empty());
    Some((names.map(find).try_fold(CGEventFlags(0), |all, flag| Some(all | flag?))?, last))
}

impl Modifier {
    pub(crate) const GLOBE: Self = Self(63);

    pub(crate) fn of(key: u16) -> Option<Self> {
        KINDS.iter().any(|kind| kind.sides.iter().any(|side| side.0 == key)).then_some(Self(key))
    }

    fn kind(self) -> (&'static Kind, usize) {
        let find = |kind: &'static Kind| Some((kind, kind.sides.iter().position(|side| side.0 == self.0)?));
        KINDS.iter().find_map(find).expect("`of` knows it")
    }

    /// Whether this key is down, as far as these flags tell. They always tell whether one of both sides is.
    pub(crate) fn is_down(self, flags: CGEventFlags) -> bool {
        let (kind, side) = self.kind();
        let has = |side: usize| flags.0 & kind.sides[side].1 != 0;
        // Some keyboards don't say which side it is.
        flags.contains(kind.flag) && (has(side) || !has(1 - side))
    }

    /// Whether no other modifier is down.
    pub(crate) fn is_alone(self, flags: CGEventFlags) -> bool {
        let (kind, side) = self.kind();
        modifiers(flags) == kind.flag && flags.0 & kind.sides[1 - side].1 == 0
    }

    fn name(self) -> String {
        let (kind, side) = self.kind();
        if self == Self::GLOBE {
            return kind.symbol.into();
        }
        format!("{} {}", ["Left", "Right"][side], kind.symbol)
    }
}

impl Shortcut {
    pub const ESCAPE: Self = Self { key: 53, held: CGEventFlags(0) };

    /// `None` for a key that no keyboard layout gives a name.
    pub(crate) fn new(key: u16, flags: CGEventFlags) -> Option<Self> {
        let name = name_of(key)?;
        let held = modifiers(flags);
        // These say by themselves that Fn is down.
        let is_function = types_nothing(name)
            || name.starts_with("Arrow")
            || ["Home", "End", "PageUp", "PageDown", "Delete"].contains(&name);
        Some(Self { key, held: if is_function { held & !CGEventFlags::MaskSecondaryFn } else { held } })
    }

    /// What Steno sends to insert a text.
    pub(crate) fn paste() -> Self {
        Self { key: MainThreadMarker::new().map_or(keys::USUAL_V, keys::v_key), held: CGEventFlags::MaskCommand }
    }

    /// Whether it types something or moves the cursor, so that nobody could do that any more. Shift alone changes nothing
    /// about that.
    pub(crate) fn needs_modifier(self) -> bool {
        (self.held & !CGEventFlags::MaskShift).0 == 0 && !name_of(self.key).is_some_and(types_nothing)
    }

    /// Presses it for the app in front. Steno must not have it at that moment, or it gets its own key.
    pub(crate) fn type_it(self) {
        keys::type_key(self.key, self.held);
    }

    /// The modifiers and the key in one number, which Carbon also gives back.
    pub(crate) fn carbon(self) -> u32 {
        let held = KINDS.iter().filter(|kind| self.held.contains(kind.flag));
        held.fold(u32::from(self.key), |all, kind| all | kind.carbon)
    }

    pub(crate) fn from_carbon(number: u32) -> Option<Self> {
        let held = KINDS.iter().filter(|kind| number & kind.carbon != 0);
        Self::new((number & 0xff) as u16, held.fold(CGEventFlags(0), |all, kind| all | kind.flag))
    }

    /// As it is printed on the keyboard that is in use.
    pub fn name(self) -> String {
        symbols(self.held) + &label(self.key)
    }
}

/// What is printed on this key.
fn label(key: u16) -> String {
    let name = name_of(key).unwrap_or_default();
    let (is_keypad, name) = name.strip_prefix("Numpad").map_or((false, name), |name| (true, name));
    let usual = match name {
        "Enter" => "Return",
        "Backspace" => "Delete",
        "Delete" => "Forward Delete",
        "PageUp" => "Page Up",
        "PageDown" => "Page Down",
        "NumLock" => "Clear",
        "ArrowLeft" => "←",
        "ArrowRight" => "→",
        "ArrowDown" => "↓",
        "ArrowUp" => "↑",
        "Lang1" => "かな",
        "Lang2" => "英数",
        "IntlYen" => "¥",
        "IntlRo" => "_",
        "IntlBackslash" => "§",
        "Equal" => "=",
        "Minus" | "Subtract" => "-",
        "BracketLeft" => "[",
        "BracketRight" => "]",
        "Quote" => "'",
        "Semicolon" => ";",
        "Backslash" => "\\",
        "Slash" | "Divide" => "/",
        "Comma" => ",",
        "Period" | "Decimal" => ".",
        "Backquote" => "`",
        "Multiply" => "*",
        "Add" => "+",
        name => name.trim_start_matches("Key").trim_start_matches("Digit"),
    };
    if is_keypad {
        return format!("Keypad {}", if name == "Enter" { name } else { usual });
    }
    // Only these depend on the layout.
    let is_letter = usual.chars().count() == 1 && !name.starts_with("Arrow");
    // macOS answers only on the main thread, and only a test asks elsewhere.
    let printed = MainThreadMarker::new().filter(|_| is_letter).and_then(|mtm| keys::printed(key, None, mtm));
    printed.unwrap_or_else(|| usual.into())
}

impl Button {
    /// The left and the right button are never in here.
    pub(crate) fn new(number: u8, flags: CGEventFlags) -> Option<Self> {
        (number >= 2).then(|| Self { number, held: modifiers(flags) })
    }

    pub(crate) fn has_number(self, number: u8) -> bool {
        self.number == number
    }

    fn name(self) -> String {
        let name = if self.number == 2 { "Middle Mouse Button" } else { "Mouse Button" };
        // Mice and their makers count from 1.
        let number = if self.number == 2 { String::new() } else { format!(" {}", self.number + 1) };
        format!("{}{name}{number}", symbols(self.held))
    }
}

impl HoldKey {
    pub const GLOBE: Self = Self::Alone(Modifier::GLOBE);
    /// A modifier alone can turn out to be [`Combined`](crate::HoldPress::Combined) until this long after its press, plus the
    /// moment that it takes to notice.
    pub const RIGHT_AFTER: Duration = Duration::from_secs(1);

    /// As it is printed on the keyboard that is in use.
    pub fn name(self) -> String {
        match self {
            Self::Alone(modifier) => modifier.name(),
            Self::Keys(shortcut) => shortcut.name(),
            Self::Button(button) => button.name(),
        }
    }

    pub fn has_globe(self) -> bool {
        match self {
            Self::Alone(modifier) => modifier == Modifier::GLOBE,
            Self::Keys(Shortcut { held, .. }) | Self::Button(Button { held, .. }) => {
                held.contains(CGEventFlags::MaskSecondaryFn)
            }
        }
    }
}

impl Default for HoldKey {
    fn default() -> Self {
        Self::GLOBE
    }
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write_modifiers(self.held, f)?;
        f.write_str(name_of(self.key).unwrap_or_default())
    }
}

impl FromStr for Shortcut {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        let find = |(held, last): (CGEventFlags, &str)| {
            let (key, _) = all_keys().find(|(_, name)| name.eq_ignore_ascii_case(last))?;
            Self::new(key, held)
        };
        read_modifiers(text).and_then(find).ok_or_else(|| Error::BadShortcut(text.into()))
    }
}

/// This is what is saved, so it never changes.
impl fmt::Display for HoldKey {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Alone(Modifier::GLOBE) => f.write_str("Globe"),
            Self::Alone(modifier) => {
                let (kind, side) = modifier.kind();
                write!(f, "{}-{}", ["left", "right"][side], kind.name)
            }
            Self::Keys(shortcut) => shortcut.fmt(f),
            Self::Button(button) => {
                write_modifiers(button.held, f)?;
                write!(f, "mouse-{}", button.number)
            }
        }
    }
}

impl FromStr for HoldKey {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        let modifiers = KINDS.iter().flat_map(|kind| kind.sides).map(|(key, _)| Self::Alone(Modifier(key)));
        if let Some(alone) = modifiers.into_iter().find(|key| key.to_string() == text) {
            return Ok(alone);
        }
        let button = |(held, last): (CGEventFlags, &str)| {
            Button::new(last.strip_prefix("mouse-")?.parse().ok()?, held).map(Self::Button)
        };
        // The first versions had only this one beside 🌐, with a name of its own.
        let text = if text == "OptionSpace" { "alt+Space" } else { text };
        read_modifiers(text).and_then(button).map_or_else(|| text.parse().map(Self::Keys), Ok)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(text: &str) -> HoldKey {
        text.parse().unwrap()
    }

    #[test]
    fn a_key_has_the_number_that_macos_gives_it() {
        // The first and the last of each run, as in Apple's `Events.h`.
        let known = [
            ("KeyA", 0),
            ("KeyE", 14),
            ("KeyR", 15),
            ("Digit1", 18),
            ("Digit2", 19),
            ("Minus", 27),
            ("Digit8", 28),
            ("KeyU", 32),
            ("BracketLeft", 33),
            ("KeyK", 40),
            ("Semicolon", 41),
            ("Tab", 48),
            ("Backquote", 50),
            ("Backspace", 51),
            ("Escape", 53),
            ("F17", 64),
            ("NumLock", 71),
            ("NumpadEnter", 76),
            ("NumpadSubtract", 78),
            ("Numpad5", 87),
            ("Numpad6", 88),
            ("F20", 90),
            ("F9", 101),
            ("F11", 103),
            ("F14", 107),
            ("F10", 109),
            ("F12", 111),
            ("F15", 113),
            ("Help", 114),
            ("Delete", 117),
            ("End", 119),
            ("ArrowRight", 124),
            ("ArrowUp", 126),
        ];
        for (name, number) in known {
            assert_eq!(name.parse::<Shortcut>().unwrap().key, number, "{name}");
        }
    }

    #[test]
    fn every_kind_has_a_name_and_comes_back_as_it_was_saved() {
        // The second one is what an older version saved, or what is saved now. It may never change.
        let known = [
            ("🌐", "Globe"),
            ("Right ⌘", "right-meta"),
            ("Left ⇧", "left-shift"),
            ("⌥Space", "alt+Space"),
            ("⌃⇧D", "control+shift+KeyD"),
            ("🌐E", "fn+KeyE"),
            ("⌘1", "meta+Digit1"),
            ("⌥Keypad 5", "alt+Numpad5"),
            ("⌃←", "control+ArrowLeft"),
            ("F13", "F13"),
            ("Mouse Button 4", "mouse-3"),
            ("⌥⌘Middle Mouse Button", "alt+meta+mouse-2"),
        ];
        for (name, saved) in known {
            assert_eq!((key(saved).name().as_str(), key(saved).to_string().as_str()), (name, saved));
        }
        assert_eq!(key("OptionSpace"), key("alt+Space"));
        for (number, name) in all_keys() {
            assert_eq!(key(name), HoldKey::Keys(Shortcut { key: number, held: CGEventFlags(0) }), "{name}");
            assert!(!label(number).is_empty(), "{name}");
        }
        for (key, _) in KINDS.iter().flat_map(|kind| kind.sides) {
            let alone = HoldKey::Alone(Modifier(key));
            assert_eq!(alone.to_string().parse(), Ok(alone));
        }
        for wrong in ["", "mouse-0", "mouse-1", "meta", "hyper+KeyD", "KeyD+meta", "Dance"] {
            assert!(wrong.parse::<HoldKey>().is_err(), "{wrong}");
        }
    }

    #[test]
    fn only_a_key_that_types_nothing_can_do_without_a_modifier() {
        let needs = |key: &str| key.parse::<Shortcut>().unwrap().needs_modifier();
        for key in ["F1", "F20", "shift+F5", "Help", "alt+Space", "fn+KeyE", "control+shift+ArrowUp", "meta+Escape"] {
            assert!(!needs(key), "{key}");
        }
        for key in ["KeyF", "shift+KeyA", "Space", "Tab", "ArrowLeft", "shift+End", "Delete", "Numpad1", "Lang1"] {
            assert!(needs(key), "{key}");
        }
    }

    #[test]
    fn carbon_gives_back_the_same_shortcut() {
        for text in ["alt+Space", "Escape", "fn+control+alt+shift+meta+KeyA", "F5"] {
            let shortcut: Shortcut = text.parse().unwrap();
            assert_eq!(Shortcut::from_carbon(shortcut.carbon()), Some(shortcut), "{text}");
        }
        // As macOS writes ⌘Tab, 🌐Q and ⌃↑ in its own list, where an arrow has Fn too.
        for (number, text) in [(0x100 | 48, "meta+Tab"), (0x20000 | 12, "fn+KeyQ"), (0x21000 | 126, "control+ArrowUp")]
        {
            assert_eq!(Shortcut::from_carbon(number).unwrap().to_string(), text);
        }
    }
}
