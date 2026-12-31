/// Why there is no answer. The texts are Steno's own: what a server or tool wrote can repeat the prompt, so it is left
/// out.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0} is not installed")]
    NotInstalled(&'static str),
    #[error("nothing answers at that address")]
    Unreachable,
    #[error("the answer broke off")]
    BrokenOff,
    #[error("no answer came in time")]
    Silent,
    #[error("the key or sign-in is missing, wrong or expired")]
    SignIn,
    #[error("the usage limit is reached")]
    Limit,
    #[error("the text is too long for this model")]
    TooLong,
    #[error("the model declined to answer")]
    Declined,
    #[error("the model is not available there")]
    NoModel,
    #[error("this model can't continue plain text")]
    OnlyChat,
    #[error("the server refused with status {0}")]
    Refused(u16),
    #[error("{0} reported a failure")]
    Failed(&'static str),
    #[error("the answer is not in the expected form")]
    Garbled,
    #[error("the llama server stopped while it started")]
    NoStart,
    #[error("the download is not the file it should be")]
    WrongDownload,
    #[error("the project and the drafts folder can't be inside each other")]
    NestedFolders,
    #[error("the agent could do more than Steno allows, so it got nothing")]
    TooFree,
    #[error("stopped")]
    Stopped,
    #[error("T3 Code didn't say that the work ended, so it may still run there")]
    MayStillRun,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl From<reqwest::Error> for Error {
    fn from(error: reqwest::Error) -> Self {
        match error {
            error if error.is_timeout() => Self::Silent,
            error if error.is_connect() => Self::Unreachable,
            error if error.is_decode() => Self::Garbled,
            _ => Self::BrokenOff,
        }
    }
}
