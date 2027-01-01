//! The text a model gets to continue.

use serde::{Deserialize, Serialize};

use crate::field::{Kind, Place};
use crate::history::Passage;
use crate::text::{head, tail};

/// The instruction beside the prompt, for models that chat. A base model only gets the prompt.
pub const SYSTEM: &str = "Continue the user's current text at the cursor. Match their voice. \
                          Produce only text that should be inserted.";

const OPENING: &str = "I am typing the text at the end of this document on my computer.";
const PLACE: &str = "Some additional context that may or may not be relevant to my writing:";
const STARTER_EXAMPLES: &str = "Some examples of my writing:";
const RECENT: &str = "I have recently written text like:";
const ABOUT_ME: &str = "I describe myself like this:";
const PERSPECTIVE: &str = "I am not an assistant and won't explain more than what the conversation requires.";
const SCREEN: &str = "Some text that is visible on the screen around where I am typing:";
const CLIPBOARD: &str = "I have this saved to my clipboard:";
const BOUNDARY: &str = "From this point forward I will only write real text.";
const WRITING: &str = "My writing:";
const BEFORE: &str = "My text so far, up to the part I am currently typing:";
const AFTER: &str = "What comes right after the part I am currently typing:";
const CURRENT: &str = "The part of my writing I am currently typing:";

/// Every line of ours that a model may repeat instead of continuing the text.
pub(crate) const OWN_LINES: [&str; 15] = [
    OPENING,
    PLACE,
    STARTER_EXAMPLES,
    RECENT,
    ABOUT_ME,
    PERSPECTIVE,
    SCREEN,
    CLIPBOARD,
    BOUNDARY,
    WRITING,
    BEFORE,
    AFTER,
    CURRENT,
    "Text:",
    "Insertion:",
];

/// Stands before everything somebody really wrote, so that a base model can tell it from the lines around it.
pub(crate) const MARK: char = '§';

/// What the model sees as the owner's writing until there is some.
const STARTERS: [&str; 11] = [
    "yo what's up with you?",
    "hey, are you around later?",
    "yeah that makes sense to me",
    "what do you think about this?",
    "let's take another look tomorrow",
    "Thanks, I'll review this and get back to you.",
    "I think the issue is in the request handling.",
    "this looks really useful",
    "can you send me the link when you get a chance?",
    "I'm not sure why it's doing that.",
    "no worries, that works for me",
];

/// So many examples are always there. More of them save more keys, but the model reads them all when the cursor comes to
/// another field, and that has to be done before the owner has typed a word. So more only come when all of them together
/// are no longer than this (`docs/research/training-on-the-mac.md`).
const LEAST_EXAMPLES: usize = 5;
const EXAMPLES_LENGTH: usize = 1_000;

/// What the owner lets Tab tell the model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PromptSettings {
    /// The app, the website and the kind of field.
    pub place: bool,
    pub screen: bool,
    pub clipboard: bool,
    pub recent: bool,
    /// How the owner describes themself. Empty leaves it out.
    pub about_me: String,
}

impl Default for PromptSettings {
    fn default() -> Self {
        Self { place: true, screen: false, clipboard: false, recent: true, about_me: String::new() }
    }
}

/// What the app knows around the text. Leave empty what it doesn't have.
#[derive(Debug, Clone, Default)]
pub struct Context<'a> {
    pub place: Place,
    /// From [`around`](crate::around).
    pub screen: &'a str,
    pub clipboard: &'a str,
    /// From [`recent`](crate::recent).
    pub recent: Vec<&'a Passage>,
}

/// Builds the prompt around the text before and after the cursor.
///
/// It is written in the first person and ends on the owner's own text, so that simply predicting the next word gives
/// the suggestion. That is all a base model can do, and chat models do well on the same prompt.
pub fn prompt(settings: &PromptSettings, context: &Context, before: &str, after: &str) -> String {
    let (before, after) = (from_a_sentence(before, 1_500), head(after, 300));
    let section = |allowed: bool, heading: &str, text: &str| {
        (allowed && !text.trim().is_empty()).then(|| format!("{heading}\n\n{}", text.trim()))
    };
    let starters = STARTERS.map(|text| format!("{MARK}{text}")).join("\n\n");
    let writing = if after.is_empty() {
        format!("{WRITING}\n{MARK}{before}")
    } else {
        let current = tail(before, 500);
        format!("{BEFORE}\n{MARK}{before}\n\n{AFTER}\n{after}\n\n{CURRENT}\n{MARK}{current}")
    };
    let parts = [
        Some(OPENING.into()),
        section(settings.place, PLACE, &place_sentence(&context.place)),
        section(settings.recent && context.recent.is_empty(), STARTER_EXAMPLES, &starters),
        section(settings.recent, RECENT, &examples(&context.recent)),
        section(true, ABOUT_ME, head(&settings.about_me, 2_000)),
        Some(PERSPECTIVE.into()),
        section(settings.screen, SCREEN, context.screen),
        section(settings.clipboard, CLIPBOARD, head(context.clipboard, 2_000)),
        Some(BOUNDARY.into()),
        Some(writing),
    ];
    parts.into_iter().flatten().collect::<Vec<String>>().join("\n\n")
}

/// The end of a text, up to this many characters. It begins at the longest sentence of its first half, which stays the
/// same for some hundred letters while somebody types on. A model only reads again what comes after the first difference.
fn from_a_sentence(text: &str, most: usize) -> &str {
    let end = tail(text, most);
    if end.len() == text.len() {
        return text;
    }
    let is_end = |(at, mark): &(usize, &str)| *mark == "\n" || end[at + 1..].starts_with(char::is_whitespace);
    let ends: Vec<_> = end.match_indices(['\n', '.', '!', '?']).filter(is_end).map(|(at, _)| at + 1).collect();
    let sentences = ends.windows(2).take_while(|sentence| sentence[0] * 2 < end.len());
    let longest = sentences.max_by_key(|sentence| sentence[1] - sentence[0]);
    longest.map_or(end, |sentence| end[sentence[0]..].trim_start())
}

/// Such as "I am writing a comment on youtube.com in Safari."
fn place_sentence(place: &Place) -> String {
    let website = place.website.as_ref().map(|website| format!(" on {website}")).unwrap_or_default();
    let app = place.app_name.as_ref().map(|app| format!(" in {app}")).unwrap_or_default();
    format!("{}{website}{app}.", activity(place.kind))
}

pub(crate) fn activity(kind: Kind) -> String {
    format!("I am writing {}", kind.phrase())
}

/// Each example keeps the end of what stood before it and the start of what was written, so that one long document
/// doesn't push out the others.
fn examples(passages: &[&Passage]) -> String {
    let example = |passage: &&Passage| {
        let (before, text) = (tail(&passage.before, 300), head(&passage.text, 300));
        format!("Text:\n{MARK}{before}\nInsertion:\n{MARK}{text}")
    };
    let mut length = 0;
    let fits = |(index, example): &(usize, String)| {
        length += example.chars().count();
        *index < LEAST_EXAMPLES || length <= EXAMPLES_LENGTH
    };
    let examples = passages.iter().map(example).enumerate().take_while(fits);
    examples.map(|(_, example)| example).collect::<Vec<_>>().join("\n\n")
}
