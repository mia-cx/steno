use std::path::PathBuf;

use crate::{Error, Reply, Tools, claude::Claude, codex::Codex};

/// What a [`Harness`] tells the tool when it refuses something.
pub(crate) const REFUSAL: &str = "Not allowed. Read only in the project folder, and write only in the drafts folder.";

/// The owner's own Claude Code or Codex, with the sign-in and model settings it already has.
///
/// It reads the project folder and writes in the drafts folder. Steno refuses everything else it asks for, without
/// asking the owner. The tool itself guards the folders: Codex with the system's sandbox, Claude Code by checking its
/// own file tools, while it gets no tool that runs commands.
#[derive(Debug, Clone)]
pub struct Harness {
    tool: Tool,
    program: PathBuf,
    tools: Tools,
}

#[derive(Debug, Clone, Copy)]
enum Tool {
    Claude,
    Codex,
}

/// One message to a [`Harness`].
pub struct Task {
    pub prompt: String,
    /// The folder it reads. The prompt has to name it by its real place, because a tool can start in the other one. Continuing a conversation needs
    /// the same two again.
    pub project: PathBuf,
    /// The only folder it writes in. Neither folder may be inside the other, because then the project is writable too.
    /// That is [`Error::NestedFolders`], and the tool doesn't start.
    pub drafts: PathBuf,
    /// The tool's own default when empty.
    pub model: Option<String>,
    /// The conversation to continue, from [`Event::Started`](crate::Event::Started).
    pub conversation: Option<String>,
}

impl Harness {
    pub fn claude(tools: &Tools) -> Result<Self, Error> {
        Self::new(Tool::Claude, tools, "claude", "Claude Code")
    }

    pub fn codex(tools: &Tools) -> Result<Self, Error> {
        Self::new(Tool::Codex, tools, "codex", "Codex")
    }

    fn new(tool: Tool, tools: &Tools, program: &str, name: &'static str) -> Result<Self, Error> {
        let program = tools.find(program).ok_or(Error::NotInstalled(name))?;
        Ok(Self { tool, program, tools: tools.clone() })
    }

    /// Sends one message. The tool runs only while the reply does.
    pub fn ask(&self, mut task: Task) -> Reply {
        let Self { tool, program, tools } = self.clone();
        Reply::start(async move |mut link, mut stop| {
            let result = async {
                // The tools compare real paths, and `/tmp` isn't one on a Mac.
                task.project = task.project.canonicalize()?;
                task.drafts = task.drafts.canonicalize()?;
                if task.drafts.starts_with(&task.project) || task.project.starts_with(&task.drafts) {
                    return Err(Error::NestedFolders);
                }
                match tool {
                    Tool::Claude => {
                        let mut claude = Claude::start(&program, &tools, &task)?;
                        let result = stop.or(claude.run(task, &mut link)).await;
                        claude.close().await;
                        result
                    }
                    Tool::Codex => {
                        let mut codex = Codex::start(&program, &tools, &task)?;
                        let result = stop.or(codex.run(task, &mut link)).await;
                        codex.close().await;
                        result
                    }
                }
            };
            let result = result.await;
            (link, result)
        })
    }
}
