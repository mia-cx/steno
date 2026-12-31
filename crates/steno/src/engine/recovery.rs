//! Makes text from dictations that were recorded before the app died. It goes to Home and nowhere else.
use super::{Engine, count_words, entry_of, saved};
use crate::{engine::World, models::Job, state::Switch};
use std::{sync::Arc, time::Duration};
use steno_core::talk::{Cutter, Draft, Event, Id};
use steno_mac::microphone::{Chunk, Loudness};
use steno_store::{Audio, DictationId, Error, Listener};

/// Far above the numbers of new dictations.
pub const FIRST: Id = 1 << 62;

pub struct Recovery {
    id: Id,
    dictation: DictationId,
    sound: Listener,
    /// How far the sound was read, in the recording.
    read_until: u64,
    /// The sound that isn't text yet, and where it starts without the gaps.
    kept: Vec<f32>,
    kept_from: u64,
    cutter: Cutter,
    /// Raises a microphone that was too quiet, as during the dictation.
    loudness: Loudness,
    draft: Draft,
    is_waiting: bool,
    /// Whether all of the sound could be read.
    is_whole: bool,
}

impl Recovery {
    /// The next piece of sound.
    fn next(&mut self) -> Option<Vec<f32>> {
        let mut found = None;
        for piece in self.sound.pieces_from(self.read_until) {
            // A damaged second doesn't hide the ones after it.
            let Ok(piece) = piece else {
                self.is_whole = false;
                continue;
            };
            self.read_until = piece.start + piece.samples.len() as u64;
            let samples = self.loudness.raise(&Chunk { at: piece.start, samples: piece.samples }).samples;
            found = self.cutter.hear(&samples);
            self.kept.extend(samples);
            if found.is_some() {
                break;
            }
        }
        let piece = found.or_else(|| self.cutter.finish())?;
        let samples = self.kept.drain(..(piece.end - self.kept_from) as usize).collect();
        self.kept_from = piece.end;
        Some(samples)
    }
}

impl<W: World> Engine<W> {
    /// Goes on with the next step, unless somebody dictates now.
    pub(super) fn recover(&mut self, now: Duration) {
        while !self.talk.is_busy() && self.has_speech && self.is_on() {
            let Some(recovery) = &mut self.recovery else {
                let is_whole = |id| self.late_sounds.iter().all(|(late, _)| late != id);
                let next = self.unfinished.iter().position(is_whole);
                let Some(dictation) = next.and_then(|next| self.unfinished.remove(next)) else { return };
                self.start_recovery(dictation);
                continue;
            };
            if recovery.is_waiting {
                return;
            }
            if let Some(piece) = recovery.draft.next_piece() {
                recovery.is_waiting = true;
                let (piece, id) = (piece.to_owned(), recovery.id);
                let language = self.world.language(&piece);
                return self.world.clean(id, recovery.draft.prompt(language.as_deref()));
            }
            if let Some(samples) = recovery.next() {
                recovery.is_waiting = true;
                let (id, terms) = (recovery.id, saved::terms(&self.state));
                let model = self.speech_model(Job::TalkSpeech);
                self.world.transcribe(id, 0, &model, terms, &samples);
                // So the model leaves memory again when all of them are done.
                return self.tell(Event::TurnedOn, now);
            }
            let Some(recovery) = self.recovery.take() else { return };
            self.recovered(&recovery);
        }
    }

    fn start_recovery(&mut self, dictation: DictationId) {
        let Some(store) = &self.store else { return };
        match store.listen(Audio::Dictation(dictation)) {
            Ok(Some(sound)) if sound.end() > 0 => {
                let cleans = self.state.is_on(Switch::CleanUp);
                self.recovery = Some(Recovery {
                    id: FIRST + dictation.0 as u64,
                    dictation,
                    sound,
                    read_until: 0,
                    kept: Vec::new(),
                    kept_from: 0,
                    cutter: Cutter::default(),
                    loudness: Loudness::default(),
                    draft: Draft::new(saved::word_lists(&self.state), cleans),
                    is_waiting: false,
                    is_whole: true,
                });
            }
            // Its sound was cleared, so the text is what it is.
            Ok(None) if self.incomplete.contains_key(&dictation.0) => self.set_incomplete(dictation, None),
            // It died before anything was recorded.
            Ok(_) => self.delete(vec![dictation]),
            Err(error) => self.folders.log.write(&format!("the sound of an earlier dictation can't be read: {error}")),
        }
    }

    /// Keeps the text, and the sound as well: that is the only copy, and another start may hear more in it.
    ///
    /// Another try only adds. The model can hear fewer words this time, so a text that is there gives way only to one from
    /// all of the sound with at least as many words. A longer one from a part of the sound goes beside it.
    fn recovered(&mut self, recovery: &Recovery) {
        let (raw, cleaned) = (recovery.draft.raw(), recovery.draft.text());
        let Some(store) = &self.store else { return };
        let old = match store.dictation(recovery.dictation) {
            Ok(old) => old,
            // The owner deleted it meanwhile.
            Err(Error::NotFound) => return,
            Err(error) => return self.store_failed(&error),
        };
        let incomplete = self.incomplete.get(&recovery.dictation.0).copied();
        let is_open = old.raw.is_empty() || incomplete.is_some();
        if !is_open || raw.trim().is_empty() {
            return;
        }
        // Only what was heard counts, because a text replacement can stand for a whole address.
        let (heard, known) = (count_words(raw), count_words(&old.raw).max(incomplete.unwrap_or(0)));
        let is_better = old.raw.is_empty() || recovery.is_whole && heard >= known;
        // Once all of the sound was heard, another try would hear the same.
        let incomplete = (!recovery.is_whole).then_some(heard.max(known));
        if !is_better && heard <= known {
            return self.set_incomplete(recovery.dictation, incomplete);
        }
        let raw = if is_better { raw } else { &old.raw };
        let saved = store.save_dictation(recovery.dictation, raw, &cleaned);
        match saved.and_then(|()| store.dictation(recovery.dictation)) {
            Ok(dictation) => {
                self.set_incomplete(recovery.dictation, incomplete);
                let entry = entry_of(dictation);
                Arc::make_mut(&mut self.state.history).retain(|other| other.id != entry.id);
                self.add_entry(entry);
            }
            Err(error) => self.store_failed(&error),
        }
    }

    /// Whether this text was for a recovery.
    pub(super) fn recovery_heard(&mut self, id: Id, text: Option<&str>) -> bool {
        let Some(recovery) = self.recovery.as_mut().filter(|recovery| recovery.id == id) else { return id >= FIRST };
        match text {
            Some(text) => {
                recovery.draft.add(text);
                recovery.is_waiting = false;
            }
            // The next start tries again.
            None => self.recovery = None,
        }
        true
    }

    pub(super) fn recovery_cleaned(&mut self, ask: u64, answer: Option<&str>) -> bool {
        let Some(recovery) = self.recovery.as_mut().filter(|recovery| recovery.id == ask) else { return ask >= FIRST };
        recovery.draft.answer(answer);
        recovery.is_waiting = false;
        true
    }
}
