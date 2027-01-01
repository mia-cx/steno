//! Opens Steno again after it died during a Call, so that the Call goes on.
//!
//! While a Call runs, a second process of the same program waits at the end of a pipe. When the Call ends or the owner
//! quits, it gets a word and goes away. When the pipe just closes, Steno is gone without having said so. Everything that
//! can kill Steno closes the pipe, and nothing has to be cleaned up afterwards.
use std::{
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

/// The first argument of the process that waits.
pub const GUARD: &str = "--guard";
/// Comes after a crash, with how many there were in a row.
pub const AGAIN: &str = "--again";

/// Steno that dies sooner than this after it opened will do so again.
const SOON: Duration = Duration::from_secs(60);
/// After this many crashes in a row, it stays closed. The next start by the owner still goes on with the Call.
const MOST: u32 = 3;

/// Dropping it without [`end`](Self::end) counts as a crash.
pub struct Guard(Child);

impl Guard {
    /// `None` outside a bundle, because then there is no app to open.
    pub fn start(again: u32) -> io::Result<Option<Self>> {
        let program = std::env::current_exe()?;
        let Some(app) = bundle(&program) else { return Ok(None) };
        // `open` never starts a second Steno, and `-g` leaves the focus where it is.
        Self::with(&program, again, &["/usr/bin/open".into(), "-g".into(), app, "--args".into()]).map(Some)
    }

    fn with(program: &Path, again: u32, command: &[PathBuf]) -> io::Result<Self> {
        let mut guard = Command::new(program);
        guard.arg(GUARD).arg(again.to_string()).args(command);
        Ok(Self(guard.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?))
    }

    pub fn end(mut self) {
        let _ = self.0.stdin.take().map(|mut pipe| pipe.write_all(b"."));
        let _ = self.0.wait();
    }
}

/// Opens Steno again once it has quit, because macOS gives some permissions only to a new start.
pub fn open_after_this() -> io::Result<()> {
    // The pipe closes with this process, and never says that all is well.
    Guard::start(0).map(std::mem::forget)
}

fn bundle(program: &Path) -> Option<PathBuf> {
    let app = program.ancestors().nth(3)?;
    app.extension().is_some_and(|extension| extension == "app").then(|| app.to_owned())
}

/// What the second process does. `arguments` come after [`GUARD`].
pub fn watch(arguments: &[String]) {
    let [again, program, rest @ ..] = arguments else { return };
    let Some(again) = crashes(io::stdin(), again.parse().unwrap_or_default()) else { return };
    let _ = Command::new(program).args(rest).arg(AGAIN).arg(again.to_string()).status();
}

/// Waits for the end of the Call or of Steno. Gives the number of crashes in a row when Steno has to open again.
fn crashes(mut pipe: impl Read, again: u32) -> Option<u32> {
    let began = Instant::now();
    let has_died = pipe.read(&mut [0]).is_ok_and(|count| count == 0);
    let again = if began.elapsed() < SOON { again + 1 } else { 1 };
    (has_died && again <= MOST).then_some(again)
}

/// How many crashes were right before this start.
pub fn again(arguments: &[String]) -> u32 {
    let place = arguments.iter().position(|argument| argument == AGAIN);
    place.and_then(|place| arguments.get(place + 1)?.parse().ok()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_crash_opens_steno_again_and_not_for_ever() {
        assert_eq!(crashes(&b"."[..], 0), None);
        assert_eq!(crashes(&b""[..], 0), Some(1));
        assert_eq!(crashes(&b""[..], MOST - 1), Some(MOST));
        assert_eq!(crashes(&b""[..], MOST), None);
    }

    #[test]
    fn only_an_app_can_be_opened_again() {
        let app = |program: &str| bundle(Path::new(program));
        assert_eq!(app("/Applications/Steno.app/Contents/MacOS/steno"), Some("/Applications/Steno.app".into()));
        assert_eq!(app("/target/debug/build/steno"), None);
        assert_eq!(again(&["--again".into(), "2".into()]), 2);
        assert_eq!(again(&[]), 0);
    }
}
