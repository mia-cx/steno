use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime},
};

use steno_core::{SAMPLE_RATE, transcript::Update};
use steno_store::{Audio, Recorder, Speakers};

use crate::{
    Result, Steno, Step, Token,
    cleaning::{Cleaned, Cleaning},
    hearing::{Hearing, MIC, Tape},
    lock,
};

/// What one Speaker said until somebody else did. A Memo has one line at most.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Line {
    /// Counts from 0, and stays the same.
    pub number: u32,
    /// Counts from 0 in the order in which people were first heard.
    pub speaker: u32,
    /// `None` when the owner didn't name this Speaker.
    pub name: Option<String>,
    /// In seconds since the recording began.
    pub start: f64,
    /// As the speech model heard it.
    pub raw: String,
    /// Clean as far as it is, and as it was heard after that.
    pub cleaned: String,
}

/// What changed in the text of a recording.
#[derive(Debug, Clone, Default, PartialEq, uniffi::Record)]
pub struct Heard {
    /// These replace the lines with the same numbers, or are new.
    pub lines: Vec<Line>,
    /// Words that can still change, or whose Speaker isn't known yet. It replaces the earlier ones, unless it is `None`.
    pub pending: Option<String>,
}

/// One Memo or Call, from its first sound to its cleaned text.
///
/// The microphone and the models each have a side of their own here, so sound is safe while a model works:
/// - [`append`](Self::append), [`pause`](Self::pause) and [`stop`](Self::stop) are for the microphone.
/// - [`start_hearing`](Self::start_hearing), and then [`next_step`](Self::next_step) with its answers, are for the speech
///   models.
/// - [`next_piece`](Self::next_piece), [`prompt`](Self::prompt) and [`clean`](Self::clean) are for the model that cleans.
#[derive(uniffi::Object)]
pub struct Recording {
    steno: Arc<Steno>,
    audio: Audio,
    memo: Option<String>,
    recorder: Mutex<Option<Recorder>>,
    is_over: AtomicBool,
    work: Mutex<Work>,
}

struct Work {
    hearing: Option<Hearing>,
    is_heard: bool,
    cleaning: Cleaning,
    is_finished: bool,
}

impl Recording {
    pub(crate) fn new(steno: Arc<Steno>, audio: Audio, memo: Option<String>, recorder: Option<Recorder>) -> Arc<Self> {
        let cleaning = Cleaning::new(Default::default(), memo.is_some(), Vec::new());
        let work = Work { hearing: None, is_heard: false, cleaning, is_finished: false };
        let is_over = AtomicBool::new(recorder.is_none());
        Arc::new(Self { steno, audio, memo, recorder: Mutex::new(recorder), is_over, work: Mutex::new(work) })
    }
}

#[uniffi::export]
impl Recording {
    /// `None` for a Call.
    pub fn memo_id(&self) -> Option<String> {
        self.memo.clone()
    }

    /// `None` for a Memo.
    pub fn call_id(&self) -> Option<u32> {
        match self.audio {
            Audio::Call(call, _) => Some(self.steno.number_of(call)),
            Audio::Dictation(_) => None,
        }
    }

    /// Adds sound at 16 kHz. It is written for each full second. After an error, such as a full disk, the sound stays in
    /// memory and the next call tries again.
    pub fn append(&self, samples: Vec<f32>) -> Result<()> {
        match &mut *lock(&self.recorder) {
            Some(recorder) => Ok(recorder.append(&samples)?),
            None => Ok(()),
        }
    }

    /// Leaves a gap of this many seconds, in which the phone didn't let Steno listen.
    pub fn pause(&self, seconds: f64) -> Result<()> {
        if let Some(recorder) = &mut *lock(&self.recorder) {
            recorder.finish()?;
            recorder.skip_to(recorder.saved_until() + (seconds.max(0.0) * f64::from(SAMPLE_RATE)) as u64)?;
        }
        Ok(())
    }

    /// No more sound comes. The models still have to hear the rest.
    pub fn stop(&self) -> Result<()> {
        let finished = lock(&self.recorder).take().map(|mut recorder| recorder.finish());
        self.is_over.store(true, Ordering::Release);
        if let (Some(_), Audio::Call(call, _)) = (&finished, self.audio) {
            lock(&self.steno.store).stop_call(call, SystemTime::now())?;
        }
        Ok(finished.transpose().map(|_| ())?)
    }

    /// Call this before the first step, and again when a speech model failed: everything goes on from what is stored.
    pub fn start_hearing(&self) -> Result<Heard> {
        let mut store = lock(&self.steno.store);
        let mut work = lock(&self.work);
        let lists = store.word_lists()?;
        *work = match self.audio {
            Audio::Dictation(id) => {
                let raw = store.dictation(id)?.raw;
                let is_heard = !raw.is_empty();
                let turn = is_heard.then(|| Cleaned::new(crate::steno::only_turn(raw), None, true));
                let cleaning = Cleaning::new(lists, true, turn.into_iter().collect());
                Work { hearing: (!is_heard).then(Hearing::of_memo), is_heard, cleaning, is_finished: false }
            }
            Audio::Call(id, source) => {
                let mut transcript = store.transcript(id, source)?;
                let resume_from =
                    store.call(id)?.sources.iter().find(|known| known.id == source).map(|s| s.resume_from);
                let resume_from = resume_from.unwrap_or_default();
                if let Some(growing) = transcript.growing.take() {
                    let changes = vec![steno_core::transcript::TurnChange::Finished(growing.id)];
                    store.save_heard(id, source, &Update { changes, resume_from, ..Update::default() })?;
                    transcript.turns.push(growing);
                }
                let mut cleaned = store.cleaned(id)?;
                let hearing = Hearing::of_call(&transcript.turns, resume_from, &self.tape(&store))?;
                let turns = transcript.turns.into_iter().map(|turn| {
                    let cleaned = cleaned.remove(&turn.id);
                    Cleaned::new(turn, cleaned, true)
                });
                let cleaning = Cleaning::new(lists, false, turns.collect());
                Work { hearing: Some(hearing), is_heard: false, cleaning, is_finished: false }
            }
        };
        let everything: Vec<usize> = (0..work.cleaning.turns().count()).collect();
        Ok(Heard { lines: work.lines(everything, &self.names(&store)?), pending: Some(String::new()) })
    }

    pub fn next_step(&self) -> Result<Step> {
        let mut store = lock(&self.steno.store);
        let mut work = lock(&self.work);
        let Some(hearing) = &mut work.hearing else {
            self.finish_if_clean(&mut store, &mut work)?;
            return Ok(Step::Done { heard: Heard::default() });
        };
        let (mut step, update) = hearing.next_step(&self.tape(&store))?;
        if let Step::Done { heard } = &mut step {
            *heard = self.save(&mut store, &mut work, update)?;
            work.cleaning.finish();
            (work.is_heard, work.hearing) = (true, None);
            if let Audio::Dictation(id) = self.audio {
                let (raw, text) = work
                    .cleaning
                    .turns()
                    .next()
                    .map_or_else(Default::default, |turn| (turn.text.clone(), work.cleaning.text(0)));
                store.save_dictation(id, &raw, &text)?;
            }
            self.finish_if_clean(&mut store, &mut work)?;
        }
        Ok(step)
    }

    /// `until` is how many samples the words model has worked through since it started afresh. It gives no more words from
    /// before that.
    pub fn hear_words(&self, tokens: Vec<Token>, until: u64) -> Result<Heard> {
        let mut store = lock(&self.steno.store);
        let mut work = lock(&self.work);
        let updates = match &mut work.hearing {
            Some(hearing) => hearing.hear_words(tokens, until, &self.tape(&store))?,
            None => Vec::new(),
        };
        self.save(&mut store, &mut work, updates)
    }

    /// Eight levels from 0 to 1 for every 10 ms, right after those of the last time.
    pub fn hear_speakers(&self, levels: Vec<f32>) -> Result<Heard> {
        let mut store = lock(&self.steno.store);
        let mut work = lock(&self.work);
        let update = work.hearing.as_mut().and_then(|hearing| hearing.hear_speakers(&levels));
        self.save(&mut store, &mut work, update)
    }

    /// How likely it is that somebody talks, from 0 to 1, for every 4,096 samples of the last step.
    pub fn hear_voice(&self, chances: Vec<f32>) {
        if let Some(hearing) = &mut lock(&self.work).hearing {
            hearing.hear_voice(&chances);
        }
    }

    /// The next piece of text to clean, or nothing when it's better to wait for more words.
    pub fn next_piece(&self) -> Option<String> {
        lock(&self.work).cleaning.next_piece()
    }

    /// Asks a model to clean that piece. `language` is the English name of the piece's language.
    pub fn prompt(&self, language: Option<String>) -> String {
        lock(&self.work).cleaning.prompt(language.as_deref())
    }

    /// Takes the model's answer as far as it is allowed. Without an answer the piece stays as it was heard.
    pub fn clean(&self, answer: Option<String>) -> Result<Heard> {
        let mut store = lock(&self.steno.store);
        let mut work = lock(&self.work);
        let place = work.cleaning.answer(answer.as_deref());
        self.finish_if_clean(&mut store, &mut work)?;
        Ok(Heard { lines: work.lines(place, &self.names(&store)?), pending: None })
    }

    /// Whether everything is heard, clean and saved.
    pub fn is_finished(&self) -> bool {
        lock(&self.work).is_finished
    }
}

impl Recording {
    fn tape<'a>(&self, store: &'a steno_store::Store) -> Tape<'a> {
        Tape { store, audio: self.audio, is_over: self.is_over.load(Ordering::Acquire) }
    }

    fn names(&self, store: &steno_store::Store) -> Result<Speakers> {
        match self.audio {
            Audio::Call(call, _) => Ok(store.speakers(call)?),
            Audio::Dictation(_) => Ok(Speakers::default()),
        }
    }

    /// A Call saves each change, because it can take hours. A Memo is heard again instead.
    fn save(
        &self,
        store: &mut steno_store::Store,
        work: &mut Work,
        updates: impl IntoIterator<Item = Update>,
    ) -> Result<Heard> {
        let mut heard = Heard::default();
        let mut changed = Vec::new();
        for update in updates {
            if let Audio::Call(call, source) = self.audio {
                store.save_heard(call, source, &update)?;
            }
            changed.extend(work.cleaning.apply(&update.changes));
            heard.pending = Some(update.pending);
        }
        self.save_clean(store, work)?;
        changed.sort_unstable();
        changed.dedup();
        heard.lines = work.lines(changed, &self.names(store)?);
        Ok(heard)
    }

    fn save_clean(&self, store: &steno_store::Store, work: &mut Work) -> Result<()> {
        if let Audio::Call(call, _) = self.audio {
            for (turn, text) in work.cleaning.take_clean() {
                store.save_cleaned(call, turn, &text)?;
            }
        }
        Ok(())
    }

    fn finish_if_clean(&self, store: &mut steno_store::Store, work: &mut Work) -> Result<()> {
        self.save_clean(store, work)?;
        if work.is_finished || !work.is_heard || !work.cleaning.is_clean() {
            return Ok(());
        }
        match (self.audio, &self.memo) {
            (Audio::Call(call, _), _) => store.complete_call(call)?,
            (Audio::Dictation(id), memo) => {
                if let Some(turn) = work.cleaning.turns().next() {
                    store.save_dictation(id, &turn.text, &work.cleaning.text(0))?;
                }
                crate::steno::change_memo(store, memo.as_deref().unwrap_or_default(), |memo| memo.is_finished = true)?;
            }
        }
        work.is_finished = true;
        Ok(())
    }

    /// How long a recording is that nobody stopped.
    pub(crate) fn length(store: &steno_store::Store, call: steno_store::CallId) -> Result<Duration> {
        let end = store.listen(Audio::Call(call, MIC))?.map_or(0, |listener| listener.end());
        Ok(Duration::from_secs(end / u64::from(SAMPLE_RATE)))
    }
}

impl Work {
    fn lines(&self, places: impl IntoIterator<Item = usize>, names: &Speakers) -> Vec<Line> {
        let line = |place| {
            let turn = self.cleaning.turn(place);
            Line {
                number: place as u32,
                speaker: turn.speaker.number,
                name: names.name(turn.speaker).map(str::to_owned),
                start: turn.start as f64 / f64::from(SAMPLE_RATE),
                raw: turn.text.clone(),
                cleaned: self.cleaning.text(place),
            }
        };
        places.into_iter().map(line).collect()
    }
}
