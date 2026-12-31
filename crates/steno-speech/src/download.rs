use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    ops::ControlFlow,
    path::{Path, PathBuf},
};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::{Error, Result};

/// A model file on Hugging Face. The address names one version, so the file behind it never changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct ModelFile {
    pub url: &'static str,
    pub bytes: u64,
    /// In lower case hex.
    pub sha256: &'static str,
}

impl ModelFile {
    /// Live words in 25 European languages.
    pub const WORDS: Self = Self {
        url: "https://huggingface.co/handy-computer/nemotron-labs-unified-asr-0.6b-gguf/resolve/b4e9896606dea32ab54d35ad8751e54864fb1af2/nemotron-labs-unified-asr-0.6b-Q8_0.gguf",
        bytes: 740_361_088,
        sha256: "53af479a0b724cf53a4c60931bac1808f5cee6d3c0fe52bbd29a310ad8fd662c",
    };
    /// Who talks when.
    pub const SPEAKERS: Self = Self {
        url: "https://huggingface.co/handy-computer/Nemotron-3-Diarization-gguf/resolve/dfb4385f5adcd8a108821404b787dbf3835b4590/Nemotron-3-Diarization-Q8_0.gguf",
        bytes: 108_664_384,
        sha256: "8bb6dbb3de10c94f2b413e83e0219f6a7c4a86e3a9be3074e2b46e17b9770028",
    };
    /// Whether anybody talks.
    pub const VOICE: Self = Self {
        url: "https://huggingface.co/handy-computer/silero-vad-v6.2-gguf/resolve/a9b2d61c20ae4ddf3644edb34969e8185a485448/silero-vad-v6.2-F32.gguf",
        bytes: 1_241_056,
        sha256: "0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6",
    };

    /// What it is called in the folder with the models.
    pub fn name(&self) -> &'static str {
        self.url.rsplit('/').next().unwrap_or(self.url)
    }

    /// What there is of a download that isn't complete, in this folder.
    pub fn part(&self, folder: &Path) -> PathBuf {
        folder.join(format!("{}.part", self.name()))
    }
}

/// Gets a model file into `folder` and returns where it is, at once when it is there already.
///
/// `progress` hears how many bytes there are so far, and can stop it there. What a stopped download got stays beside it
/// as `.part`, and the next try goes on from there. The file gets its own name only when it is complete and its hash is right.
pub fn download(file: &ModelFile, folder: &Path, mut progress: impl FnMut(u64) -> ControlFlow<()>) -> Result<PathBuf> {
    let path = folder.join(file.name());
    if path.exists() {
        return Ok(path);
    }
    fs::create_dir_all(folder)?;
    let part = file.part(folder);
    let mut hash = Sha256::new();
    let mut have = match File::open(&part) {
        Ok(mut earlier) => io::copy(&mut earlier, &mut HashWriter(&mut hash))?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
        Err(error) => return Err(error.into()),
    };
    if have < file.bytes {
        let mut response = ureq::get(file.url).header("Range", format!("bytes={have}-")).call()?;
        let goes_on = response.status() == 206;
        if !goes_on {
            (have, hash) = (0, Sha256::new());
        }
        let mut out = OpenOptions::new().create(true).write(true).append(goes_on).truncate(!goes_on).open(&part)?;
        let mut body = response.body_mut().as_reader();
        let mut buffer = vec![0; 1 << 16];
        loop {
            if progress(have).is_break() {
                return Err(Error::Stopped);
            }
            let count = body.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            out.write_all(&buffer[..count])?;
            hash.update(&buffer[..count]);
            have += count as u64;
        }
        out.sync_all()?;
        if have < file.bytes {
            return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
        }
    }
    let found: String = hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    if found != file.sha256 {
        fs::remove_file(&part)?;
        return Err(Error::Damaged(file.name()));
    }
    fs::rename(&part, &path)?;
    Ok(path)
}

struct HashWriter<'a>(&'a mut Sha256);

impl Write for HashWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
