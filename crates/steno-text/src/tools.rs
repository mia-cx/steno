use std::{
    env,
    ffi::OsString,
    os::unix::{ffi::OsStringExt, fs::PermissionsExt},
    path::PathBuf,
    process::Stdio,
    time::Duration,
};

use tokio::{process::Command, time::timeout};

/// Shell start-up files can be slow, but not this slow.
const SHELL: Duration = Duration::from_secs(10);
const MARK: &str = "--path--";

/// Where the owner's command line tools are.
#[derive(Debug, Clone)]
pub struct Tools {
    pub(crate) path: OsString,
}

impl Tools {
    /// Looks in the folders of `path`, written like the `PATH` variable.
    pub fn new(path: impl Into<OsString>) -> Self {
        Self { path: path.into() }
    }

    /// Asks the owner's login shell for its command path, because an app that was opened from the Dock doesn't have it.
    /// Falls back to the path of this process. Takes as long as the shell needs to start, so ask once and keep it.
    pub async fn read() -> Self {
        let default = if cfg!(target_os = "macos") { "/bin/zsh" } else { "/bin/sh" };
        let shell = env::var_os("SHELL").unwrap_or(default.into());
        // Interactive too, because many people set their path in a file that only an interactive shell reads. Such a
        // shell can print a greeting, hence the marks.
        let print = format!("echo {MARK}; printenv PATH; echo {MARK}");
        let mut command = Command::new(shell);
        command.args(["-l", "-i", "-c", &print]).stdin(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
        let output = timeout(SHELL, command.output()).await.ok().and_then(Result::ok);
        let path = output.and_then(|output| between_marks(&output.stdout));
        Self::new(path.or_else(|| env::var_os("PATH")).unwrap_or_default())
    }

    pub(crate) fn find(&self, tool: &str) -> Option<PathBuf> {
        env::split_paths(&self.path)
            .map(|folder| folder.join(tool))
            .find(|file| file.metadata().is_ok_and(|about| about.is_file() && about.permissions().mode() & 0o111 != 0))
    }
}

fn between_marks(output: &[u8]) -> Option<OsString> {
    let mut lines = output.split(|byte| *byte == b'\n').skip_while(|line| *line != MARK.as_bytes()).skip(1);
    lines.next().filter(|path| !path.is_empty() && *path != MARK.as_bytes()).map(|path| OsString::from_vec(path.into()))
}
