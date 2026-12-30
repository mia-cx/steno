//! The supported models, and which of them fit this Mac.
//!
//! `models.jsonl` holds one model per line, cut from the research on `research/small-models`
//! (`docs/research/small-models/models.json`). Its first line says how much memory each Mac has free for models.
//! Models that first need an adapter for a job are left out of that job.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::LazyLock};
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
}

#[derive(Deserialize)]
struct Fit {
    /// Memory in GB, best file first.
    gb: Vec<f32>,
    mark: Option<String>,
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
    let (first, rest) = include_str!("../models.jsonl").split_once('\n').expect("a line about Macs");
    let macs: Macs = serde_json::from_str(first).expect("the line about Macs");
    (macs.macs, rest.lines().map(|line| serde_json::from_str(line).expect("a model")).collect())
});

/// The model that is part of macOS, so it needs no download.
pub const BUILT_IN: &str = "Apple On-Device";

/// A model that this version of Steno can download and use. The table has many more, and those come later.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Package {
    /// What Talk and a Call hear with.
    Speech,
    /// Tells people in a Call apart.
    Speakers,
    /// Makes the Notes of a Call.
    Notes,
    /// Suggests how a text goes on.
    Tab,
}

const MINISTRAL: ModelFile = ModelFile {
    name: "Ministral-3-3B-Instruct-2512-Q4_K_M.gguf",
    url: "https://huggingface.co/mistralai/Ministral-3-3B-Instruct-2512-GGUF/resolve/eb599d408350ea2bb60452cb86be7c7b2fc28227/Ministral-3-3B-Instruct-2512-Q4_K_M.gguf",
    bytes: 2_147_023_008,
    sha256: "9ed150d4367e68df0ac8e1540f6ddc65b42d0ee26378329d1ecbca60f93fc5f8",
};

const QWEN: ModelFile = ModelFile {
    name: "Qwen3-1.7B-Base.Q4_K_M.gguf",
    url: "https://huggingface.co/mradermacher/Qwen3-1.7B-Base-GGUF/resolve/7b0494b4ddf6e7aa1ca2da0b2f398be382dd0ea8/Qwen3-1.7B-Base.Q4_K_M.gguf",
    bytes: 1_107_409_024,
    sha256: "8b5d946a169e62dd49444be8858c8a7f06067573de990b2bc19380d3a260b5fa",
};

impl Package {
    pub const ALL: [Self; 4] = [Self::Speech, Self::Speakers, Self::Notes, Self::Tab];

    pub fn of(model: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|package| package.model() == model)
    }

    pub fn model(self) -> &'static str {
        match self {
            Self::Speech => "Nemotron Labs Unified 0.6B",
            Self::Speakers => "Nemotron 3 Diarization",
            Self::Notes => "Ministral 3 3B 2512",
            Self::Tab => "Qwen3 1.7B Base",
        }
    }

    /// What it is for.
    pub fn purpose(self) -> &'static str {
        match self {
            Self::Speech => "Speech",
            Self::Speakers => "Tells people in a call apart",
            Self::Notes => "Notes of a call",
            Self::Tab => "Suggestions of Tab",
        }
    }

    /// How much there is to download.
    pub fn size(self) -> String {
        let bytes: u64 = self.files().iter().map(|file| file.bytes).sum();
        if bytes > 1_000_000_000 {
            format!("{:.1} GB", bytes as f64 / 1e9)
        } else {
            format!("{} MB", bytes / 1_000_000)
        }
    }

    pub fn files(self) -> &'static [ModelFile] {
        match self {
            Self::Speech => &[ModelFile::WORDS, ModelFile::VOICE],
            Self::Speakers => &[ModelFile::SPEAKERS],
            Self::Notes => &[MINISTRAL],
            Self::Tab => &[QWEN],
        }
    }
}

/// One model as the page shows it for a job on this Mac.
pub struct Row {
    pub model: &'static Model,
    /// Errors in percent, or the language score. See `Job::score_name`.
    pub score: Option<f32>,
    pub gb: f32,
    pub fits: bool,
    pub learns: bool,
    pub recommended: bool,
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
    let (macs, models) = &*CATALOG;
    let mac = macs.iter().rev().find(|mac| mac.ram <= memory).unwrap_or(&macs[0]);
    let mut rows: Vec<(&Option<String>, Row)> = models
        .iter()
        .filter_map(|model| {
            let fit = model.jobs.get(&job)?;
            let best = fit.gb.iter().copied().find(|gb| *gb <= mac.free);
            let row = Row {
                model,
                score: model.score(job),
                gb: best.unwrap_or_else(|| fit.gb.iter().copied().fold(f32::INFINITY, f32::min)),
                fits: best.is_some(),
                learns: job == Job::Tab && model.training.is_some_and(|gb| gb <= mac.training),
                recommended: false,
            };
            Some((&fit.mark, row))
        })
        .collect();
    let usable = |row: &Row| row.fits && row.model.supported;
    let rank = |mark: &Option<String>| match mark.as_deref() {
        Some("Default") => 0,
        Some("Runner-up") => 1,
        // "Limited machines" is for less memory than any Mac has.
        _ => 2,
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
    fn everything_to_download_is_in_the_table() {
        let names: Vec<_> = CATALOG.1.iter().map(|model| model.name.as_str()).collect();
        assert!(names.contains(&BUILT_IN));
        for package in Package::ALL {
            assert!(names.contains(&package.model()));
            assert_eq!(Package::of(package.model()), Some(package));
        }
        assert_eq!(pick(16)[&Job::CallNotes], Package::Notes.model());
        assert_eq!(Package::of("Breeze ASR 25"), None);
    }
}
