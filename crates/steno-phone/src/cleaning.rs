//! Cleans the turns of one recording piece by piece, also while somebody still talks. The model itself is Swift's.

use steno_core::{
    clean,
    transcript::{Turn, TurnChange, TurnId},
    word_lists::WordLists,
};

use crate::Result;

/// The model also sees the end of this many turns, up to and including the one that it cleans,
const TURNS_OF_CONTEXT: usize = 4;
/// and at most this many words of each. A Memo is one turn, and Apple's model takes 4,096 tokens for everything together.
const WORDS_OF_CONTEXT: usize = 80;

pub struct Cleaning {
    pub lists: WordLists,
    /// Text replacements are for what the owner dictates, not for a conversation.
    is_memo: bool,
    turns: Vec<Cleaned>,
    /// The piece that the model has now: which turn it is from, its text, and where it ends in the raw text.
    asked: Option<(usize, String, usize)>,
}

pub struct Cleaned {
    pub turn: Turn,
    /// How much of the raw text is clean.
    taken: usize,
    text: String,
    is_finished: bool,
    is_saved: bool,
}

impl Cleaned {
    pub fn new(turn: Turn, cleaned: Option<String>, is_finished: bool) -> Self {
        let taken = if cleaned.is_some() { turn.text.len() } else { 0 };
        Self { taken, is_saved: cleaned.is_some(), text: cleaned.unwrap_or_default(), turn, is_finished }
    }

    fn is_clean(&self) -> bool {
        self.is_finished && self.taken == self.turn.text.len()
    }
}

impl Cleaning {
    pub fn new(lists: WordLists, is_memo: bool, turns: Vec<Cleaned>) -> Self {
        Self { lists, is_memo, turns, asked: None }
    }

    pub fn turns(&self) -> impl Iterator<Item = &Turn> {
        self.turns.iter().map(|cleaned| &cleaned.turn)
    }

    /// Takes over what changed, and gives the places of the turns that it changed. A Memo is one long turn, because its
    /// silences only mean that somebody thinks.
    pub fn apply(&mut self, changes: &[TurnChange]) -> Vec<usize> {
        let mut changed = Vec::new();
        for change in changes {
            match change {
                TurnChange::Started(turn) if self.is_memo && !self.turns.is_empty() => {
                    self.grow(0, &format!(" {}", turn.text), turn.end);
                    changed.push(0);
                }
                TurnChange::Started(turn) => {
                    self.turns.push(Cleaned::new(turn.clone(), None, false));
                    changed.push(self.turns.len() - 1);
                }
                TurnChange::Grew { end, text, .. } => {
                    let last = self.turns.len() - 1;
                    self.grow(last, text, *end);
                    changed.push(last);
                }
                TurnChange::Finished(_) if self.is_memo => {}
                TurnChange::Finished(id) => {
                    if let Some(place) = self.turns.iter().rposition(|cleaned| cleaned.turn.id == *id) {
                        self.turns[place].is_finished = true;
                    }
                }
            }
        }
        changed.dedup();
        changed
    }

    fn grow(&mut self, place: usize, text: &str, end: u64) {
        let turn = &mut self.turns[place].turn;
        turn.text += text;
        turn.end = end;
    }

    /// Nothing more comes, so what is left can be cleaned however short it is.
    pub fn finish(&mut self) {
        self.turns.iter_mut().for_each(|turn| turn.is_finished = true);
    }

    pub fn is_clean(&self) -> bool {
        self.turns.iter().all(Cleaned::is_clean)
    }

    /// The next piece for the model, the same one until [`answer`](Self::answer).
    pub fn next_piece(&mut self) -> Option<String> {
        if self.asked.is_none() {
            self.asked = self.turns.iter().enumerate().find_map(|(place, cleaned)| {
                let raw = &cleaned.turn.text[cleaned.taken..];
                let start = raw.len() - raw.trim_start().len();
                let (piece, _) = clean::next_piece(&raw[start..], cleaned.is_finished)?;
                Some((place, self.lists.correct(piece.trim_end()), cleaned.taken + start + piece.len()))
            });
        }
        self.asked.as_ref().map(|(_, piece, _)| piece.clone())
    }

    /// `language` is the English name of the piece's language.
    pub fn prompt(&self, language: Option<&str>) -> String {
        let Some((place, piece, _)) = &self.asked else { return String::new() };
        let first = (place + 1).saturating_sub(TURNS_OF_CONTEXT);
        let context = self.turns[first..=*place].iter().filter(|cleaned| !cleaned.text.is_empty()).map(|cleaned| {
            let words: Vec<&str> = cleaned.text.split(' ').collect();
            let words = &words[words.len().saturating_sub(WORDS_OF_CONTEXT)..];
            format!("Speaker {}: {}", cleaned.turn.speaker.number + 1, words.join(" "))
        });
        clean::prompt(&self.lists, &context.collect::<Vec<_>>().join("\n"), piece, language)
    }

    /// Takes the model's answer as far as it is allowed. Without an answer the piece stays as it was heard, with the
    /// owner's own words in it. Gives the place of its turn.
    pub fn answer(&mut self, answer: Option<&str>) -> Option<usize> {
        let (place, piece, end) = self.asked.take()?;
        let text = answer.map_or(piece.clone(), |answer| clean::check(&self.lists, &piece, answer).text);
        let cleaned = &mut self.turns[place];
        cleaned.text = join(&cleaned.text, &text);
        cleaned.taken = end;
        Some(place)
    }

    /// The text of a turn as it stands: clean as far as it is, and after that as it was heard.
    pub fn text(&self, place: usize) -> String {
        let cleaned = &self.turns[place];
        let text = join(&cleaned.text, &self.lists.correct(cleaned.turn.text[cleaned.taken..].trim()));
        if self.is_memo { self.lists.expand(&text) } else { text }
    }

    pub fn turn(&self, place: usize) -> &Turn {
        &self.turns[place].turn
    }

    /// Saves the turns that became clean since the last time. When one can't be written, because the disk is full for
    /// example, that one and the turns after it come again the next time.
    pub fn save(&mut self, mut write: impl FnMut(TurnId, &str) -> Result<()>) -> Result<()> {
        for place in 0..self.turns.len() {
            if self.turns[place].is_clean() && !self.turns[place].is_saved {
                write(self.turns[place].turn.id, &self.text(place))?;
                self.turns[place].is_saved = true;
            }
        }
        Ok(())
    }
}

fn join(before: &str, after: &str) -> String {
    let parts = [before, after].into_iter().filter(|part| !part.is_empty());
    parts.collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use steno_core::transcript::{SourceId, SpeakerId};

    use super::*;
    use crate::StenoError;

    /// In here because only a full disk makes the store fail, and a Mac has no small one to test with.
    #[test]
    fn what_could_not_be_written_comes_again() {
        let source = SourceId(0);
        let turn = |number| Turn {
            id: TurnId { source, number },
            speaker: SpeakerId { source, number },
            start: 0,
            end: 1,
            text: format!("turn {number}"),
        };
        let turns = (0..3).map(|number| Cleaned::new(turn(number), None, true)).collect();
        let mut cleaning = Cleaning::new(WordLists::default(), false, turns);
        while cleaning.next_piece().is_some() {
            cleaning.answer(None);
        }

        let mut written = Vec::new();
        let full = cleaning.save(|id, _| {
            if id.number > 0 {
                return Err(StenoError::DiskFull);
            }
            written.push(id.number);
            Ok(())
        });
        assert!(matches!(full, Err(StenoError::DiskFull)));
        // The first is safe already, so it doesn't come twice.
        for _ in 0..2 {
            let saved = cleaning.save(|id, _| {
                written.push(id.number);
                Ok(())
            });
            saved.unwrap();
        }
        assert_eq!(written, [0, 1, 2]);
    }
}
