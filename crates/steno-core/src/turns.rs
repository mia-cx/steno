//! Joins what two speech models hear, words from one and voices from the other, into turns.

use std::collections::VecDeque;

pub use crate::voices::MOST_VOICES;
use crate::{
    SAMPLE_RATE,
    transcript::{Activity, Checkpoint, SourceId, SpeakerId, Token, Turn, TurnChange, TurnId, Update},
    voices::{NotHeardYet, Person, Voices},
};

/// Stands for everybody while nobody is told apart.
const ANYBODY: Person = SpeakerId::OPEN;

const SECOND: u64 = SAMPLE_RATE as u64;
/// A word ends where the next one starts, also after a silence, so a longer one says nothing about who spoke.
const LONGEST_WORD: u64 = SECOND * 6 / 10;
/// How far around a word to look for a voice when nobody seems to speak during it, and in which steps.
const SEARCH: u64 = SECOND * 3 / 2;
const SEARCH_STEP: usize = SAMPLE_RATE as usize / 4;
/// Time between saying a word and the moment that the words model gives for it.
const LATENESS: u64 = SECOND * 15 / 100;
/// A silence this long ends a turn.
const SILENCE: u64 = SECOND * 3 / 2;

/// Makes the Raw Transcript of one Source while it goes on. Both models hear the same audio, each at its own pace. A word
/// waits until the voices around it are known, so the pieces in which everything arrives don't change the turns.
///
/// Every method returns what changed, for [`Transcript::apply`](crate::transcript::Transcript::apply).
#[derive(Debug)]
pub struct Turns {
    source: SourceId,
    is_one_person: bool,
    /// No voices model listens, so it stays open who says something.
    is_open_who: bool,
    /// Words that aren't in a turn yet.
    waiting: VecDeque<Word>,
    /// Whether the last waiting word can still get more tokens.
    is_open: bool,
    /// The moment before which no more words come.
    words_heard: u64,
    voices: Voices,
    /// Everybody who said something. Their place in this list is their Speaker number.
    speakers: Vec<Person>,
    /// Whoever said the last word.
    last_person: Person,
    /// When the words model started afresh, as far as that can still be the moment to resume from. Never empty.
    starts: VecDeque<Start>,
    /// How many words went into turns since this was made, and after a resume also those since the checkpoint. Words go
    /// in the order in which they are heard, so this is also the place of the next one.
    words_in_turns: u64,
    /// How many of the next words are in a turn already, because their audio is heard once more.
    repeats: u64,
    /// Where the last word in a turn ends. A repeat isn't later than that.
    last_end: u64,
    /// The turn that can still grow, and when its last word ended.
    turn: Option<(TurnId, u64)>,
    turn_count: u32,
}

#[derive(Debug)]
struct Start {
    moment: u64,
    /// The place of its first word, counted as in `words_in_turns`.
    first_word: u64,
}

#[derive(Debug)]
struct Word {
    text: String,
    start: u64,
    /// At most [`LONGEST_WORD`] after its last token began.
    end: u64,
}

impl Turns {
    /// For a Source with several people. It needs [`hear_voices`](Self::hear_voices) too.
    pub fn new(source: SourceId) -> Self {
        Self {
            source,
            is_one_person: false,
            is_open_who: false,
            waiting: VecDeque::new(),
            is_open: false,
            words_heard: 0,
            voices: Voices::default(),
            speakers: Vec::new(),
            last_person: 0,
            starts: VecDeque::from([Start { moment: 0, first_word: 0 }]),
            words_in_turns: 0,
            repeats: 0,
            last_end: 0,
            turn: None,
            turn_count: 0,
        }
    }

    /// For a Source with one person. It gives them every word, without a voices model.
    pub fn one_person(source: SourceId) -> Self {
        Self { is_one_person: true, ..Self::new(source) }
    }

    /// While this is on, there is no voices model, and the new turns have an [open](SpeakerId::OPEN) Speaker. One name for
    /// several people would be a guess, and it would stay.
    pub fn leave_open(&mut self, is_open: bool) {
        self.is_open_who = is_open && !self.is_one_person;
    }

    /// Goes on with a recording after the app itself stopped. `turns` are the stored ones of this Source, with the Speakers
    /// that the builder gave them, and `resume_from` is from the last [`Update`] that was stored. Turn and Speaker numbers
    /// go on after theirs.
    ///
    /// Give both models the audio from that moment once more. Words that are in a stored turn already are dropped here.
    ///
    /// Somebody is recognised when their voice, in the audio that is heard again, and their stored turns there cover each
    /// other for more than half of the time that either takes. So give the voices model more audio to know everybody: call
    /// [`restart_voices`](Self::restart_voices) with an earlier moment, up to a minute. Whoever isn't recognised, mostly
    /// after a few words only or when they talked through somebody else, becomes a new Speaker.
    pub fn resume(mut self, turns: &[Turn], resume_from: Checkpoint) -> Self {
        // Every stored Speaker is the person with the same number.
        let known = turns.iter().filter(|turn| !turn.speaker.is_open());
        let speaker_count = known.clone().map(|turn| turn.speaker.number + 1).max().unwrap_or(0);
        self.speakers = (0..speaker_count).collect();
        if let Some(last) = turns.iter().max_by_key(|turn| turn.id.number) {
            self.turn_count = last.id.number + 1;
            self.last_person = last.speaker.number;
        }
        let Checkpoint { moment, words } = resume_from;
        let last_end = turns.iter().map(|turn| turn.end).max().unwrap_or(0);
        let talked = known
            .map(|turn| (turn.speaker.number, turn.start.saturating_sub(LATENESS), turn.end.saturating_sub(LATENESS)));
        self.voices = Voices::resume(talked, speaker_count, moment.max(last_end.saturating_sub(LATENESS)));
        self.voices.restart(moment);
        self.words_heard = moment;
        self.starts = VecDeque::from([Start { moment, first_word: 0 }]);
        (self.words_in_turns, self.repeats, self.last_end) = (words, words, last_end);
        self
    }

    /// Adds what the words model heard, also when that is nothing. `until` is the moment before which it will not add any
    /// more words. That is how far it has worked through the audio, which can be less than it was given.
    pub fn hear_words(&mut self, tokens: &[Token], until: u64) -> Update {
        for Token { text, start, end } in tokens {
            let text = text.replace('▁', " ");
            let is_new = text.starts_with(' ');
            let is_sound = text.contains(char::is_alphanumeric);
            let end = *end.min(&(start + LONGEST_WORD));
            match self.waiting.back_mut() {
                Some(word) if self.is_open && !is_new && *start < word.end + SILENCE => {
                    word.text += &text;
                    // A full stop often comes later than its word, and says nothing about when the word ended.
                    if is_sound {
                        word.end = end;
                    }
                }
                // Punctuation after a silence, when the turn that it belongs to has ended already.
                _ if !is_new && !is_sound => {}
                _ => {
                    self.waiting.push_back(Word { text: text.trim().to_owned(), start: *start, end });
                    self.is_open = true;
                }
            }
        }
        self.words_heard = self.words_heard.max(until);
        self.settle(false)
    }

    /// Adds what the voices model heard, also when that is nobody. `until` is the moment before which it will not add any
    /// more. While somebody talks and the model gives that only afterwards, it is the moment they began.
    pub fn hear_voices(&mut self, activity: &[Activity], until: u64) -> Update {
        self.voices.hear(activity, until);
        self.settle(false)
    }

    /// Call this when the words model started afresh and hears the audio from the moment `at` on. What comes next is then a
    /// new word. When the model crashed, that is an earlier moment where it started afresh before. Words that are in a turn
    /// are then dropped when they come again, and the others are forgotten until they do.
    pub fn restart_words(&mut self, at: u64) -> Update {
        self.is_open = false;
        self.words_heard = at;
        if let Some(known) = self.starts.iter().position(|start| start.moment == at) {
            self.starts.truncate(known + 1);
            let first_word = self.starts[known].first_word;
            self.waiting.truncate(first_word.saturating_sub(self.words_in_turns) as usize);
            self.repeats = self.words_in_turns.saturating_sub(first_word);
        } else {
            let first_word = self.words_in_turns - self.repeats + self.waiting.len() as u64;
            self.starts.push_back(Start { moment: at, first_word });
        }
        self.settle(false)
    }

    /// Call this when the voices model started afresh, and give it the audio from the moment `from` once more. It numbers
    /// people differently now, so each voice becomes the Speaker who talked at the same moments before, or a new one when
    /// there is nobody like that. Only people who talk in the audio that both runs heard can be matched, and only the last
    /// minute of that counts. Words wait until the new run has caught up.
    pub fn restart_voices(&mut self, from: u64) {
        self.voices.restart(from);
    }

    /// Finishes the last turn, when both models have heard everything until now. They can start afresh after it.
    pub fn finish(&mut self) -> Update {
        self.is_open = false;
        let mut update = self.settle(true);
        update.changes.extend(self.turn.take().map(|(id, _)| TurnChange::Finished(id)));
        self.repeats = 0;
        update
    }

    /// Finishes the last turn when the models broke off. The words that wait could still change, or get another Speaker, so
    /// they stay out. They come again from the last checkpoint.
    pub fn break_off(self) -> Update {
        let changes = self.turn.iter().map(|(id, _)| TurnChange::Finished(*id)).collect();
        Update { changes, pending: String::new(), resume_from: self.checkpoint() }
    }

    fn checkpoint(&self) -> Checkpoint {
        let Start { moment, first_word } = self.starts[0];
        Checkpoint { moment, words: self.words_in_turns - first_word }
    }

    /// Moves the words whose Speaker is known into turns, and forgets the voices that no word needs any more.
    fn settle(&mut self, is_final: bool) -> Update {
        let mut changes = Vec::new();
        if self.waiting.back().is_some_and(|word| self.words_heard >= word.end + SILENCE) {
            self.is_open = false;
        }
        while let Some(word) = self.waiting.front() {
            let start = word.start;
            let is_open = self.is_open && self.waiting.len() == 1;
            if start >= self.last_end + SILENCE {
                // The sound of the other repeats is gone. A crash can take the last second of it, with words from there.
                self.repeats = 0;
            }
            if !is_open && self.repeats > 0 {
                self.waiting.pop_front();
                self.repeats -= 1;
                continue;
            }
            let person = if is_open { Err(NotHeardYet) } else { self.person_of(word, is_final) };
            self.end_turn_before(start, &mut changes);
            let Ok(person) = person else { break };
            if let Some(word) = self.waiting.pop_front() {
                self.words_in_turns += 1;
                self.add(word, person, &mut changes);
            }
        }
        if self.waiting.is_empty() {
            self.end_turn_before(self.words_heard, &mut changes);
        }

        let oldest = self.waiting.front().map_or(self.words_heard, |word| word.start);
        let needed = oldest.saturating_sub(LATENESS + SEARCH);
        self.voices.forget_before(needed);

        // The voices around a word have to be heard again too, unless there is only one person.
        let needed = if self.is_one_person { oldest } else { needed };
        let is_reached = |next: &Start| next.moment <= needed && next.first_word <= self.words_in_turns;
        while self.starts.get(1).is_some_and(is_reached) {
            self.starts.pop_front();
        }
        let pending = self.waiting.iter().skip(self.repeats as usize).filter(|word| !word.text.is_empty());
        let pending: Vec<&str> = pending.map(|word| word.text.as_str()).collect();
        Update { changes, pending: pending.join(" "), resume_from: self.checkpoint() }
    }

    /// Finishes the turn when the next word can't come before this moment, and that is too long after the last one.
    fn end_turn_before(&mut self, next_word: u64, changes: &mut Vec<TurnChange>) {
        if let Some((id, _)) = self.turn.take_if(|(_, end)| next_word >= *end + SILENCE) {
            changes.push(TurnChange::Finished(id));
        }
    }

    fn add(&mut self, Word { text, start, end }: Word, person: Person, changes: &mut Vec<TurnChange>) {
        if text.is_empty() {
            return;
        }
        self.last_end = end;
        let is_same_person = std::mem::replace(&mut self.last_person, person) == person;
        if let Some((id, last_end)) = &mut self.turn {
            if is_same_person {
                *last_end = end;
                changes.push(TurnChange::Grew { id: *id, end, text: format!(" {text}") });
                return;
            }
            changes.push(TurnChange::Finished(*id));
        }
        let known = self.speakers.iter().position(|known| *known == person);
        let number = known.map(|number| number as u32).unwrap_or_else(|| {
            if person == ANYBODY {
                return SpeakerId::OPEN;
            }
            self.speakers.push(person);
            self.speakers.len() as u32 - 1
        });
        let speaker = SpeakerId { source: self.source, number };
        let id = TurnId { source: self.source, number: self.turn_count };
        changes.push(TurnChange::Started(Turn { id, speaker, start, end, text }));
        self.turn = Some((id, end));
        self.turn_count += 1;
    }

    /// Who talks most during a word, or else the nearest voice around it, or else whoever spoke last.
    fn person_of(&self, word: &Word, is_final: bool) -> Result<Person, NotHeardYet> {
        if self.is_open_who {
            return Ok(ANYBODY);
        }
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
        Ok(self.last_person)
    }
}
