//! A command line tool that exchanges lines of JSON.

use std::{ffi::OsStr, path::Path, process::Stdio, time::Duration};

use rustix::process::{Pid, Signal, kill_process_group};
use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout, Command},
    time::timeout,
};

use crate::{Error, SILENCE, Tools};

/// How long a tool gets to clean up after itself.
const GOODBYE: Duration = Duration::from_secs(3);

pub struct Process {
    child: Child,
    input: Option<ChildStdin>,
    output: Lines<BufReader<ChildStdout>>,
}

impl Process {
    pub fn start(program: &Path, args: &[&OsStr], folder: &Path, tools: &Tools) -> Result<Self, Error> {
        let mut child = Command::new(program)
            .args(args)
            .current_dir(folder)
            .env("PATH", &tools.path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // Can repeat the prompt, so nobody gets to see it.
            .stderr(Stdio::null())
            // A group of its own, so that whatever the tool starts can be ended with it.
            .process_group(0)
            .spawn()?;
        let input = child.stdin.take();
        let output = BufReader::new(child.stdout.take().ok_or(Error::BrokenOff)?).lines();
        Ok(Self { child, input, output })
    }

    /// A tool that has already ended can't hear this. What it said before that is still there to receive, and tells why.
    pub async fn send(&mut self, message: Value) {
        if let Some(input) = &mut self.input {
            let _ = input.write_all(format!("{message}\n").as_bytes()).await;
        }
    }

    /// The next message. `patient` waits for as long as it takes, for when the tool itself waits for the owner.
    pub async fn receive(&mut self, patient: bool) -> Result<Value, Error> {
        loop {
            let line = self.output.next_line();
            let line = if patient { line.await } else { timeout(SILENCE, line).await.map_err(|_| Error::Silent)? };
            let line = line.map_err(|_| Error::BrokenOff)?.ok_or(Error::BrokenOff)?;
            // Tools also print warnings that aren't JSON.
            if let Ok(message) = serde_json::from_str(&line) {
                return Ok(message);
            }
        }
    }

    /// Lets the tool end by itself, after a last message, and then ends whatever is left of it.
    pub async fn close(mut self, last: Option<Value>) {
        // One limit for all of it: a tool that no longer reads would hold up the last message for ever.
        let goodbye = async {
            if let Some(last) = last {
                self.send(last).await;
            }
            self.input = None;
            while let Ok(Some(_)) = self.output.next_line().await {}
        };
        let _ = timeout(GOODBYE, goodbye).await;
        self.kill();
        let _ = self.child.wait().await;
    }

    /// Only before the child is waited for: until then nothing else can get its number.
    fn kill(&self) {
        if let Some(group) = self.child.id().and_then(|id| Pid::from_raw(id.cast_signed())) {
            let _ = kill_process_group(group, Signal::KILL);
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.kill();
    }
}
