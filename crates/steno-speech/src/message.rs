//! What the app and the helper say to each other, over the helper's stdin and stdout. Only [`Client`](crate::Client),
//! [`serve`](crate::serve) and a simulated helper need this.
//!
//! Each side first sends its [`VERSION`] as 4 bytes. Then come messages, each with its length in front.

use std::{
    io::{self, Read, Write},
    path::PathBuf,
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use steno_core::transcript::{SourceId, Token};

use crate::{Heard, Settings};

/// Goes up with every change to the messages.
pub const VERSION: u32 = 2;

/// Every attempt at a stream or a recording has its own number, the `run`. After a crash the same job gets a new one, and
/// answers to an older one don't count.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ToHelper {
    Load(PathBuf),
    Unload(PathBuf),
    /// The audio starts at `from` and the words at `words_from`, see [`Listener::start`](crate::Listener::start).
    Start {
        run: u64,
        source: SourceId,
        settings: Settings,
        from: u64,
        words_from: u64,
    },
    /// A whole recording of this many samples. They follow as `Audio`, and `Finish` starts the work.
    Transcribe {
        run: u64,
        model: PathBuf,
        language: Option<String>,
        terms: Vec<String>,
        length: u64,
    },
    Audio {
        run: u64,
        first: u64,
        samples: Vec<f32>,
    },
    StartAfresh(u64),
    Finish(u64),
    Cancel(u64),
}

#[derive(Debug, Serialize, Deserialize)]
pub enum FromHelper {
    Loading(PathBuf),
    Loaded(PathBuf),
    LoadFailed {
        model: PathBuf,
        reason: String,
    },
    Heard {
        run: u64,
        heard: Heard,
    },
    Finished(u64),
    /// How much of a whole recording has arrived.
    Received {
        run: u64,
        until: u64,
    },
    Transcribed {
        run: u64,
        tokens: Vec<Token>,
    },
    Failed {
        run: u64,
        reason: String,
    },
}

pub fn write(out: &mut impl Write, message: &impl Serialize) -> io::Result<()> {
    let bytes = postcard::to_stdvec(message).map_err(io::Error::other)?;
    let length = u32::try_from(bytes.len()).map_err(io::Error::other)?;
    out.write_all(&length.to_le_bytes())?;
    out.write_all(&bytes)?;
    out.flush()
}

pub fn read<T: DeserializeOwned>(from: &mut impl Read) -> io::Result<T> {
    let length = read_number(from)?;
    let mut bytes = Vec::new();
    // Grows with what arrives, so a damaged length can't ask for all memory.
    from.take(length.into()).read_to_end(&mut bytes)?;
    if bytes.len() < length as usize {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    postcard::from_bytes(&bytes).map_err(io::Error::other)
}

pub fn read_number(from: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0; 4];
    from.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}
