//! What a [`Draft`](crate::Draft) and a [`Whiteboard`](crate::Whiteboard) share.

use std::{cmp::Reverse, collections::HashSet};

use crate::{
    Call, Notes,
    call::{NUMBER, Part, Reader},
    words::words,
};

/// An Artifact takes at most one part in this many of the text in a request, and so do the Notes.
pub(crate) const SHARE: usize = 3;

/// The Notes and the next part of the transcript, for a request with this many other bytes in it. `None` when all of it is
/// read.
pub(crate) fn next(call: &Call, notes: &Notes, reader: &Reader, used: usize) -> Option<(String, Part)> {
    let notes = notes.show(call.space() / SHARE);
    let part = reader.next(call, call.space().saturating_sub(used + notes.len()))?;
    Some((notes, part))
}

/// Asks for changes to what is there.
pub(crate) fn changes(what: &str, asked: &str, shown: &str, notes: &str, part: &str, language: &str) -> String {
    format!(
        "The {what} is: {asked}\n\n{shown}\nNotes:\n{notes}\nTranscript:\n{part}\nReturn the changes, in {language}."
    )
}

/// Which of these texts fit in this many bytes, in order. Those that share the most words with what was said go first, and
/// blank ones stay out.
pub(crate) fn about(texts: &[&str], said: &str, space: usize) -> Vec<usize> {
    let said: HashSet<_> = words(said).into_iter().collect();
    let mut places: Vec<_> = (0..texts.len()).filter(|at| !texts[*at].trim().is_empty()).collect();
    places.sort_by_cached_key(|at| {
        let words: HashSet<_> = words(texts[*at]).into_iter().collect();
        Reverse(words.intersection(&said).count())
    });
    let mut size = 0;
    places.retain(|at| {
        let more = texts[*at].len() + NUMBER;
        let fits = size + more <= space;
        size += if fits { more } else { 0 };
        fits
    });
    places.sort_unstable();
    places
}
