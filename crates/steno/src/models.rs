//! The supported models, and which of them fit this Mac.
//!
//! `models.jsonl` holds one model per line, cut from the research on `research/small-models`
//! (`docs/research/small-models/models.json`). Its first line says how much memory each Mac has free for models.
//! Models that first need an adapter for a job are left out of that job.
//!
//! A model that Steno can run has `files`, the best one first, in the same order as the memory in its jobs. Each has its
//! address at one fixed version. `scripts/model-files` looks up its size and checksum. A row without files shows, and can't
//! be used yet. What a speech model has to be able to do for a job is in `steno_speech`, and only those that were tried are here.
use serde::{Deserialize, Serialize};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::{Path, PathBuf},
    sync::LazyLock,
};
use steno_speech::ModelFile;

/// One kind of model work in a Mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Job {
    TalkSpeech,
    TalkCleanup,
    CallLive,
    CallSecondPass,
    CallVoices,
    CallNotes,
    Tab,
}

#[derive(Deserialize)]
// The addresses stay where they are in the table.
#[serde(bound(deserialize = "'de: 'static"))]
pub struct Model {
    pub name: String,
    /// `None` for the model that is part of macOS.
    pub url: Option<String>,
    /// How many languages its makers name. 0 when they don't say.
    pub languages: usize,
    pub supported: bool,
    english: Option<f32>,
    live: Option<f32>,
    voices: Option<f32>,
    multilingual: Option<f32>,
    /// Memory in GB to learn the owner's style, for models that can.
    training: Option<f32>,
    jobs: BTreeMap<Job, Fit>,
    #[serde(default)]
    files: Vec<ModelFile>,
}

#[derive(Deserialize)]
struct Fit {
    /// Memory in GB, best file first.
    gb: Vec<f32>,
    mark: Option<String>,
    /// It can't write word by word, so the text of a Call comes a few seconds later.
    #[serde(default)]
    after_pauses: bool,
}

#[derive(Deserialize)]
struct Mac {
    ram: u64,
    free: f32,
    training: f32,
}

#[derive(Deserialize)]
struct Macs {
    macs: Vec<Mac>,
}

static CATALOG: LazyLock<(Vec<Mac>, Vec<Model>)> = LazyLock::new(|| {
    let table: &'static str = include_str!("../models.jsonl");
    let (first, rest) = table.split_once('\n').expect("a line about Macs");
    let macs: Macs = serde_json::from_str(first).expect("the line about Macs");
    (macs.macs, rest.lines().map(|line| serde_json::from_str(line).expect("a model")).collect())
});

/// The model that is part of macOS, so it needs no download.
pub const BUILT_IN: &str = "Apple On-Device";

/// A file of a model, to download, use and delete.
#[derive(Clone, Copy)]
pub struct Package {
    model: &'static Model,
    file: &'static ModelFile,
}

impl Package {
    /// Every file that Steno can use, whether it fits this Mac or not.
    pub fn all() -> impl Iterator<Item = Self> {
        CATALOG.1.iter().flat_map(|model| model.files.iter().map(move |file| Self { model, file }))
    }

    /// The best file of this model for a job on a Mac with this much memory.
    pub fn of(job: Job, model: &str, memory: u64) -> Option<Self> {
        rows(job, memory).into_iter().find(|row| row.model.name == model)?.package
    }

    pub fn model(self) -> &'static str {
        &self.model.name
    }

    pub fn bytes(self) -> u64 {
        self.files().map(|file| file.bytes).sum()
    }

    /// How much there is to download, and how much room it takes.
    pub fn size(self) -> String {
        size(self.bytes())
    }

    /// Everything that it needs. A model for speech doesn't say when somebody stops talking, so another small one does.
    pub fn files(self) -> impl Iterator<Item = &'static ModelFile> {
        let hears = self.model.jobs.keys().any(|job| job.is_speech());
        std::iter::once(self.file).chain(hears.then_some(&ModelFile::VOICE))
    }

    pub fn path(self, folder: &Path) -> PathBuf {
        folder.join(self.file.name())
    }

    pub fn is_in(self, folder: &Path) -> bool {
        self.files().all(|file| folder.join(file.name()).exists())
    }
}

impl PartialEq for Package {
    fn eq(&self, other: &Self) -> bool {
        self.file.url == other.file.url
    }
}

impl Eq for Package {}

impl PartialOrd for Package {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Package {
    fn cmp(&self, other: &Self) -> Ordering {
        self.file.url.cmp(other.file.url)
    }
}

impl fmt::Debug for Package {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.file.name())
    }
}

pub fn size(bytes: u64) -> String {
    if bytes > 1_000_000_000 { format!("{:.1} GB", bytes as f64 / 1e9) } else { format!("{} MB", bytes / 1_000_000) }
}

/// The file that a job uses, or would need first. The model that the owner chose does the job once it is there. Until then
/// another one goes on that is there, so a choice never stops anything, also not one that this version doesn't know.
pub fn in_use(job: Job, chosen: Option<&String>, there: &BTreeSet<Package>, memory: u64) -> Option<Package> {
    if chosen.is_some_and(|chosen| chosen == BUILT_IN) {
        return None;
    }
    // What fits this Mac comes first. Somebody can have another one from an earlier version.
    let all: Vec<_> = rows(job, memory).into_iter().filter_map(|row| row.package).collect();
    let is_chosen = |package: &&Package| chosen.is_some_and(|chosen| package.model() == chosen);
    let mut there = all.iter().filter(|package| there.contains(package));
    let found = there.clone().find(is_chosen).or_else(|| there.next());
    found.or_else(|| all.iter().find(is_chosen)).or(all.first()).copied()
}

/// One model as the page shows it for a job on this Mac.
pub struct Row {
    pub model: &'static Model,
    /// Errors in percent, or the language score. See `Job::score_name`.
    pub score: Option<f32>,
    pub gb: f32,
    pub fits: bool,
    pub learns: bool,
    pub after_pauses: bool,
    pub recommended: bool,
    /// `None` when Steno can't run it yet, and for the model that is part of macOS.
    pub package: Option<Package>,
}

impl Job {
    pub const ALL: [Self; 7] = [
        Self::TalkSpeech,
        Self::TalkCleanup,
        Self::CallLive,
        Self::CallSecondPass,
        Self::CallVoices,
        Self::CallNotes,
        Self::Tab,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::TalkSpeech => "Speech",
            Self::TalkCleanup => "Clean-Up",
            Self::CallLive => "Live Text",
            Self::CallSecondPass => "Final Text",
            Self::CallVoices => "Speakers",
            Self::CallNotes => "Notes",
            Self::Tab => "Suggestions",
        }
    }

    /// What its model is for, to somebody who has to get one.
    pub fn purpose(self) -> &'static str {
        match self {
            Self::TalkSpeech | Self::CallLive | Self::CallSecondPass => "Speech",
            Self::TalkCleanup => "Clean-up of what you dictate",
            Self::CallVoices => "Tells people in a call apart",
            Self::CallNotes => "Notes of a call",
            Self::Tab => "Suggestions of Tab",
        }
    }

    fn is_speech(self) -> bool {
        matches!(self, Self::TalkSpeech | Self::CallLive | Self::CallSecondPass)
    }

    pub fn score_name(self) -> &'static str {
        match self {
            Self::TalkSpeech | Self::CallSecondPass | Self::CallLive => "English Errors",
            Self::CallVoices => "Speaker Errors",
            Self::TalkCleanup | Self::CallNotes | Self::Tab => "Language Score",
        }
    }

    pub fn counts_errors(self) -> bool {
        !matches!(self, Self::TalkCleanup | Self::CallNotes | Self::Tab)
    }
}

impl Model {
    fn score(&self, job: Job) -> Option<f32> {
        match job {
            Job::TalkSpeech | Job::CallSecondPass => self.english,
            Job::CallLive => self.live,
            Job::CallVoices => self.voices,
            Job::TalkCleanup | Job::CallNotes | Job::Tab => self.multilingual,
        }
    }
}

/// Every model that can do a job: the recommended ones first, then by score, and what doesn't fit last.
pub fn rows(job: Job, memory: u64) -> Vec<Row> {
    let macs = &CATALOG.0;
    rows_on(job, macs.iter().rev().find(|mac| mac.ram <= memory).unwrap_or(&macs[0]))
}

fn rows_on(job: Job, mac: &Mac) -> Vec<Row> {
    let models = &CATALOG.1;
    let mut rows: Vec<(&Option<String>, Row)> = models
        .iter()
        .filter_map(|model| {
            let fit = model.jobs.get(&job)?;
            let best = fit.gb.iter().position(|gb| *gb <= mac.free);
            // The last one takes the least.
            let file = best.unwrap_or(fit.gb.len() - 1);
            let row = Row {
                model,
                score: model.score(job),
                gb: fit.gb[file],
                // Only Apple's model cleans up what somebody dictates, and nothing hears a Call a second time yet.
                package: (!matches!(job, Job::TalkCleanup | Job::CallSecondPass))
                    .then(|| model.files.get(file).map(|file| Package { model, file }))
                    .flatten(),
                fits: best.is_some(),
                learns: job == Job::Tab && model.training.is_some_and(|gb| gb <= mac.training),
                after_pauses: fit.after_pauses,
                recommended: false,
            };
            Some((&fit.mark, row))
        })
        .collect();
    let usable = |row: &Row| row.fits && row.model.supported;
    let rank = |mark: &Option<String>| match mark.as_deref() {
        Some("Default") => 0,
        Some("Runner-up") => 1,
        // For when those take too much, which happens on no Mac that Steno runs on.
        Some("Limited machines") => 2,
        _ => 3,
    };
    rows.sort_by(|(mark_a, a), (mark_b, b)| {
        let by_score = match (a.score, b.score) {
            (Some(a), Some(b)) if job.counts_errors() => a.total_cmp(&b),
            (Some(a), Some(b)) => b.total_cmp(&a),
            (a, b) => b.is_some().cmp(&a.is_some()),
        };
        (usable(b).cmp(&usable(a)))
            .then(rank(mark_a).cmp(&rank(mark_b)))
            .then(by_score)
            .then_with(|| a.model.name.cmp(&b.model.name))
    });
    let mut rows: Vec<Row> = rows.into_iter().map(|(_, row)| row).collect();
    if let Some(first) = rows.first_mut().filter(|row| usable(row)) {
        first.recommended = true;
    }
    rows
}

/// The model for each job that suits this Mac, the way games choose their video quality.
pub fn pick(memory: u64) -> BTreeMap<Job, String> {
    let best = |job| rows(job, memory).into_iter().find(|row| row.recommended).map(|row| (job, row.model.name.clone()));
    Job::ALL.into_iter().filter_map(best).collect()
}

/// Whether every word of a search is in the name.
pub fn matches(name: &str, search: &str) -> bool {
    let name = name.to_lowercase();
    search.to_lowercase().split_whitespace().all(|word| name.contains(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_8_gb_mac_gets_the_defaults() {
        let chosen = pick(8);
        assert_eq!(chosen[&Job::TalkSpeech], "Nemotron Labs Unified 0.6B");
        assert_eq!(chosen[&Job::TalkCleanup], "Apple On-Device");
        assert_eq!(chosen[&Job::CallLive], "Nemotron Labs Unified 0.6B");
        assert_eq!(chosen[&Job::CallVoices], "Nemotron 3 Diarization");
        assert_eq!(chosen[&Job::Tab], "Qwen3 1.7B Base");
        assert_eq!(chosen.len(), Job::ALL.len());
    }

    #[test]
    fn a_machine_that_is_too_small_for_the_default_gets_the_small_one() {
        let first = |job, free| rows_on(job, &Mac { ram: 0, free, training: 0. }).remove(0).model.name.as_str();
        for (job, enough, too_little) in [(Job::TalkSpeech, 0.8, 0.6), (Job::CallLive, 1.5, 1.2)] {
            assert_eq!(first(job, enough), "Nemotron Labs Unified 0.6B");
            assert_eq!(first(job, too_little), "Cohere Transcribe 2.0 Nano");
        }
    }

    #[test]
    fn what_does_not_fit_comes_last() {
        for job in Job::ALL {
            let usable: Vec<bool> = rows(job, 8).iter().map(|row| row.fits && row.model.supported).collect();
            assert!(usable.is_sorted_by(|a, b| a >= b), "{job:?}");
        }
        let big =
            |memory| rows(Job::Tab, memory).into_iter().find(|row| row.model.name == "Gemma 4 31B Base").unwrap().fits;
        assert!(!big(8) && !big(16) && big(32));
    }

    #[test]
    fn learning_needs_more_memory_than_running() {
        let learns = |memory| rows(Job::Tab, memory).into_iter().filter(|row| row.learns).count();
        assert!(learns(8) > 0 && learns(8) < learns(16));
    }

    #[test]
    fn every_file_of_the_table_has_one_version_a_size_and_a_checksum() {
        let mut names = BTreeSet::new();
        for package in Package::all() {
            let ModelFile { url, bytes, sha256 } = *package.file;
            let version = url.split_once("/resolve/").and_then(|(_, rest)| rest.split_once('/')).expect(url).0;
            assert!(url.starts_with("https://huggingface.co/") && url.ends_with(".gguf"), "{url}");
            assert!(version.len() == 40 && sha256.len() == 64 && bytes > 0, "{url}");
            assert!(version.chars().chain(sha256.chars()).all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
            assert!(names.insert(package.file.name()), "two files are called {}", package.file.name());
        }
        for model in &CATALOG.1 {
            assert!(model.jobs.values().all(|fit| fit.gb.is_sorted_by(|a, b| a >= b) && !fit.gb.is_empty()));
            assert!(model.jobs.values().all(|fit| model.files.len() <= fit.gb.len()), "{}", model.name);
        }
    }

    /// The files that a version before this table had. Whoever has them doesn't download them again.
    #[test]
    fn the_files_of_an_earlier_version_still_count() {
        for (job, model, file) in [
            (Job::TalkSpeech, "Nemotron Labs Unified 0.6B", ModelFile::WORDS.name()),
            (Job::CallLive, "Nemotron Labs Unified 0.6B", ModelFile::WORDS.name()),
            (Job::CallVoices, "Nemotron 3 Diarization", ModelFile::SPEAKERS.name()),
            (Job::CallNotes, "Ministral 3 3B 2512", "Ministral-3-3B-Instruct-2512-Q4_K_M.gguf"),
            (Job::Tab, "Qwen3 1.7B Base", "Qwen3-1.7B-Base.Q4_K_M.gguf"),
        ] {
            let package = Package::of(job, model, 16).expect(model);
            assert_eq!(package.file.name(), file);
            assert_eq!(in_use(job, None, &[package].into(), 16), Some(package));
        }
        let speech = Package::of(Job::TalkSpeech, "Nemotron Labs Unified 0.6B", 16).unwrap();
        assert_eq!(speech.files().collect::<Vec<_>>(), [&ModelFile::WORDS, &ModelFile::VOICE]);
        assert!(Package::of(Job::CallVoices, "Nemotron 3 Diarization", 8).unwrap().files().eq([&ModelFile::SPEAKERS]));
    }

    #[test]
    fn a_job_uses_what_is_there_until_the_choice_is() {
        let packages: Vec<_> = rows(Job::Tab, 16).into_iter().filter_map(|row| row.package).collect();
        let [first, .., last] = packages[..] else { panic!("Tab has a choice") };
        let name = |package: Package| package.model().to_owned();
        let used = |chosen: Option<String>, there: &[Package]| {
            in_use(Job::Tab, chosen.as_ref(), &there.iter().copied().collect(), 16).unwrap()
        };
        assert_eq!(used(None, &[]), first);
        assert_eq!(used(Some(name(last)), &[]), last, "this one comes first then");
        assert_eq!(used(Some(name(last)), &[first]), first);
        assert_eq!(used(Some(name(last)), &[first, last]), last);
        assert_eq!(used(Some("A model of another version".into()), &[last]), last);
        assert_eq!(used(Some("A model of another version".into()), &[]), first);
    }
}
