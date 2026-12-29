//! Joins what two speech models hear, words from one and voices from the other, into turns.

use std::collections::VecDeque;

pub use crate::voices::MOST_VOICES;
use crate::{
    SAMPLE_RATE,
    transcript::{Activity, SourceId, SpeakerId, Token, Turn, TurnChange, TurnId, Update},
    voices::{NotHeardYet, Person, Voices},
};

const SECOND: u64 = SAMPLE_RATE as u64;
/// A word ends where the next one starts, also after a silence, so a longer one says nothing about who spoke.
const LONGEST_WORD: u64 = SECOND * 6 / 10;
/// How far around a word to look for a voice when nobody seems to speak during it, and in which steps.
const SEARCH: u64 = SECOND * 3 / 2;
const SEARCH_STEP: usize = SAMPLE_RATE as usize / 4;
/// Time between saying a word and the moment that the words model gives for it.
const LATENESS: u64 = SECOND * 15 / 100;
/// The words model gives a word at most this long after it heard it. Older voices can be forgotten.
const LONGEST_DELAY: u64 = SECOND * 5;

/// Makes the Raw Transcript of one Source while it goes on. Both models hear the same audio, each at its own pace. A word
/// waits until the voices around it are known, so the pieces in which everything arrives don't change the turns.
///
/// Every method returns what changed, for [`Transcript::apply`](crate::transcript::Transcript::apply).
#[derive(Debug)]
pub struct Turns {
    source: SourceId,
    is_one_person: bool,
    /// Words that aren't in a turn yet.
    waiting: VecDeque<Word>,
    /// Whether the last waiting word can still get more tokens.
    is_open: bool,
    /// Until when the words model has heard the recording.
    words_heard: u64,
    voices: Voices,
    /// Everybody who said something. Their place in this list is their Speaker number.
    speakers: Vec<Person>,
    /// The turn that can still grow, and whose it is.
    turn: Option<(TurnId, Person)>,
    turn_count: u32,
}

#[derive(Debug)]
struct Word {
    text: String,
    start: u64,
    end: u64,
    /// Known early for the last word before a long silence, so that the voices during the silence can be forgotten.
    person: Option<Person>,
}

impl Turns {
    /// For a Source with several people. It needs [`hear_voices`](Self::hear_voices) too.
    pub fn new(source: SourceId) -> Self {
        Self {
            source,
            is_one_person: false,
            waiting: VecDeque::new(),
            is_open: false,
            words_heard: 0,
            voices: Voices::default(),
            speakers: Vec::new(),
            turn: None,
            turn_count: 0,
        }
    }

    /// For a Source with one person. It gives them every word, without a voices model.
    pub fn one_person(source: SourceId) -> Self {
        Self { is_one_person: true, ..Self::new(source) }
    }

    /// Adds what the words model heard, also when that is nothing. `until` is the moment until which it has listened.
    pub fn hear_words(&mut self, tokens: &[Token], until: u64) -> Update {
        for Token { text, start, end } in tokens {
            let text = text.replace('▁', " ");
            match self.waiting.back_mut() {
                Some(word) if self.is_open && !text.starts_with(' ') => {
                    word.text += &text;
                    // A full stop can come long after its word, and says nothing about when the word ended.
                    if *start < word.end + LONGEST_WORD {
                        word.end = *end;
                    }
                }
                _ => {
                    self.waiting.push_back(Word {
                        text: text.trim().to_owned(),
                        start: *start,
                        end: *end,
                        person: None,
                    });
                    self.is_open = true;
                }
            }
        }
        self.words_heard = until;
        self.settle(false)
    }

    /// Adds what the voices model heard, also when that is nobody. `until` is the moment before which it will not add any
    /// more. While somebody talks and the model gives that only afterwards, it is the moment they began.
    pub fn hear_voices(&mut self, activity: &[Activity], until: u64) -> Update {
        self.voices.hear(activity, until);
        self.settle(false)
    }

    /// Call this after the words model gave its last words and started afresh. What comes next is then a new word.
    pub fn restart_words(&mut self) -> Update {
        self.is_open = false;
        self.settle(false)
    }

    /// Call this when the voices model started afresh, and give it the audio from the moment `from` once more. It numbers
    /// people differently now, so each voice becomes the Speaker who talked at the same moments before, or a new one when
    /// there is nobody like that. Only people who talk in the audio that both runs heard can be matched, and only the last
    /// minute of that counts. Words wait until the new run has caught up.
    pub fn restart_voices(&mut self, from: u64) {
        self.voices.restart(from);
    }

    /// Finishes the last turn, when both models have heard everything.
    pub fn finish(mut self) -> Update {
        self.is_open = false;
        let mut update = self.settle(true);
        update.changes.extend(self.turn.map(|(id, _)| TurnChange::Finished(id)));
        update
    }

    /// Moves the words whose Speaker is known into turns, and forgets the voices that no word needs any more.
    fn settle(&mut self, is_final: bool) -> Update {
        let mut changes = Vec::new();
        while let Some(word) = self.waiting.front() {
            let is_open = self.is_open && self.waiting.len() == 1;
            if is_open && self.words_heard < word.end + LONGEST_WORD + LONGEST_DELAY {
                break;
            }
            let person = match word.person {
                Some(person) => person,
                None => match self.person_of(word, is_final) {
                    Ok(person) => person,
                    Err(NotHeardYet) => break,
                },
            };
            if is_open {
                self.waiting[0].person = Some(person);
                break;
            }
            if let Some(word) = self.waiting.pop_front() {
                self.add(word, person, &mut changes);
            }
        }

        let next_word = self.words_heard.saturating_sub(LONGEST_DELAY);
        let undecided = self.waiting.front().filter(|word| word.person.is_none());
        let oldest = undecided.map_or(next_word, |word| word.start.min(next_word));
        self.voices.forget_before(oldest.saturating_sub(LATENESS + SEARCH));

        let pending: Vec<&str> = self.waiting.iter().map(|w| w.text.as_str()).filter(|text| !text.is_empty()).collect();
        Update { changes, pending: pending.join(" ") }
    }

    fn add(&mut self, word: Word, person: Person, changes: &mut Vec<TurnChange>) {
        let Word { text, start, end, .. } = word;
        if text.is_empty() {
            return;
        }
        match self.turn {
            Some((id, last)) if last == person => {
                changes.push(TurnChange::Grew { id, end, text: format!(" {text}") });
                return;
            }
            Some((id, _)) => changes.push(TurnChange::Finished(id)),
            None => {}
        }
        let number = self.speakers.iter().position(|known| *known == person).unwrap_or_else(|| {
            self.speakers.push(person);
            self.speakers.len() - 1
        });
        let speaker = SpeakerId { source: self.source, number: number as u32 };
        let id = TurnId { source: self.source, number: self.turn_count };
        changes.push(TurnChange::Started(Turn { id, speaker, start, end, text }));
        self.turn = Some((id, person));
        self.turn_count += 1;
    }

    /// Who talks most during a word, or else the nearest voice around it, or else whoever spoke last.
    fn person_of(&self, word: &Word, is_final: bool) -> Result<Person, NotHeardYet> {
        if !self.is_one_person {
            let end = word.end.min(word.start + LONGEST_WORD);
            for margin in (0..=SEARCH).step_by(SEARCH_STEP) {
                let start = word.start.saturating_sub(LATENESS + margin);
                let end = (end + margin).saturating_sub(LATENESS);
                if let Some(person) = self.voices.loudest(start, end, is_final)? {
                    return Ok(person);
                }
            }
        }
        Ok(self.turn.map_or(0, |(_, person)| person))
    }
}
