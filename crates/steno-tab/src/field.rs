//! The text field that has the cursor: its text, where it is, and whether Tab stays out of it.

use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;

/// The text of a field, cut at the selection. `selected` is empty when there is only a cursor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Field {
    pub before: String,
    pub selected: String,
    pub after: String,
}

impl Field {
    /// From a text and a selection in UTF-16 units, the way macOS and Windows count. `None` when the selection doesn't
    /// fit the text, because then neither can be trusted.
    pub fn from_utf16(text: &str, start: usize, length: usize) -> Option<Self> {
        let index = |units: usize| {
            let mut seen = 0;
            for (index, character) in text.char_indices() {
                if seen >= units {
                    return (seen == units).then_some(index);
                }
                seen += character.len_utf16();
            }
            (seen == units).then_some(text.len())
        };
        let (start, end) = (index(start)?, index(start.checked_add(length)?)?);
        Some(Self { before: text[..start].into(), selected: text[start..end].into(), after: text[end..].into() })
    }

    pub fn text(&self) -> String {
        [self.before.as_str(), &self.selected, &self.after].concat()
    }

    /// Puts text at the cursor and returns the selection it replaced.
    pub(crate) fn insert(&mut self, text: &str) -> String {
        self.before.push_str(text);
        std::mem::take(&mut self.selected)
    }

    /// Deletes the selection, or else one whole character before or after the cursor, such as a family emoji. Returns
    /// what went away, which is nothing at the edge of the field.
    pub(crate) fn delete(&mut self, backward: bool) -> String {
        if !self.selected.is_empty() {
            return std::mem::take(&mut self.selected);
        }
        if backward {
            let start = self.before.grapheme_indices(true).next_back().map_or(0, |(start, _)| start);
            self.before.split_off(start)
        } else {
            let end = self.after.graphemes(true).next().map_or(0, str::len);
            self.after.drain(..end).collect()
        }
    }
}

impl Field {
    /// What happened at the cursor to get from this field to `new`, as the field right before that, the text that went
    /// away and the text that came in. `None` when only the cursor moved, or when the text changed somewhere else.
    pub(crate) fn difference(&self, new: &Self) -> Option<(Self, String, String)> {
        let text = self.text();
        if text == new.text() {
            return None;
        }
        // Typing leaves the cursor behind the new text, so everything after the cursor was there already.
        let old = text.strip_suffix(new.after.as_str())?;
        // A selection was replaced as a whole, also when the new text starts with the same letters.
        let replaced = !self.selected.is_empty() && !new.before.starts_with(old);
        let kept = common_start(if replaced { &self.before } else { old }, &new.before);
        let (deleted, inserted) = (&old[kept..], &new.before[kept..]);
        if deleted.is_empty() && inserted.is_empty() {
            return None;
        }
        let backspace = inserted.is_empty() && new.before.len() < self.before.len();
        let (before, selected) = if backspace { (old, "") } else { (&old[..kept], deleted) };
        let from = Self { before: before.into(), selected: selected.into(), after: new.after.clone() };
        Some((from, deleted.into(), inserted.into()))
    }
}

/// How many bytes two texts have in common at the start.
fn common_start(left: &str, right: &str) -> usize {
    left.chars().zip(right.chars()).take_while(|(left, right)| left == right).map(|(left, _)| left.len_utf8()).sum()
}

/// Where somebody is writing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    /// What the system calls the app, such as `com.apple.Safari`.
    pub app: Option<String>,
    /// What people call the app, such as "Safari".
    pub app_name: Option<String>,
    pub website: Option<String>,
    pub kind: Kind,
    /// Whether nothing from here may stay, as in a private browser window. So nothing that is stored comes from such a place.
    #[serde(skip)]
    pub is_private: bool,
}

/// What somebody writes in a field.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Comment,
    Reply,
    Message,
    Search,
    Email,
    Post,
    Document,
    Code,
    #[default]
    Text,
}

impl Kind {
    pub(crate) const ALL: [Self; 9] = [
        Self::Comment,
        Self::Reply,
        Self::Message,
        Self::Search,
        Self::Email,
        Self::Post,
        Self::Document,
        Self::Code,
        Self::Text,
    ];

    /// The kind as it reads after "I am writing".
    pub(crate) fn phrase(self) -> &'static str {
        match self {
            Self::Comment => "a comment",
            Self::Reply => "a reply",
            Self::Message => "a message",
            Self::Search => "a search query",
            Self::Email => "an email",
            Self::Post => "a post",
            Self::Document => "a document",
            Self::Code => "code",
            Self::Text => "some text",
        }
    }

    /// Whether Return usually sends what was written, instead of starting a new line.
    pub(crate) fn sends_on_return(self) -> bool {
        !matches!(self, Self::Document | Self::Code | Self::Text)
    }
}

/// What the system says a field is. Each platform's crate translates its own names to these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    TextArea,
    TextField,
    SearchField,
    ComboBox,
    /// Editable text inside a web page, or a whole page that can be edited.
    Editable,
    /// A password field, or anything else the system marks as protected.
    Secret,
    /// Anything that isn't for writing, such as a button.
    Other,
}

/// What kind of field this is, or `None` when Tab has to stay out of it.
///
/// `hints` are its title, description and placeholder. They say more than the role: "Add a comment" makes any field a
/// comment. `web` says that a web page draws the field. Those are mostly chats, and rarely say so.
pub fn field_kind(role: Role, web: bool, hints: &[&str]) -> Option<Kind> {
    const HINTS: [(&[&str], Kind); 8] = [
        (&["comment"], Kind::Comment),
        (&["reply", "respond"], Kind::Reply),
        (&["message", "chat"], Kind::Message),
        (&["search", "find"], Kind::Search),
        (&["e-mail", "email"], Kind::Email),
        (&["post", "publish"], Kind::Post),
        (&["document", "editor"], Kind::Document),
        (&["code"], Kind::Code),
    ];
    if matches!(role, Role::Secret | Role::Other) {
        return None;
    }
    let hints = hints.join(" ").to_lowercase();
    let hinted = HINTS.iter().find(|(words, _)| words.iter().any(|word| hints.contains(word)));
    Some(match (hinted, role) {
        (Some((_, kind)), _) => *kind,
        (None, Role::SearchField) => Kind::Search,
        (None, Role::TextArea | Role::Editable) if web => Kind::Message,
        (None, Role::TextArea) => Kind::Document,
        _ => Kind::Text,
    })
}
