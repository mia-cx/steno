/// Why something didn't work.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Textile can't be reached")]
    Unreachable,
    #[error("Textile can't answer right now (status {0})")]
    Unavailable(u16),
    #[error("Textile needs a new sign-in")]
    SignIn,
    #[error("the sign-in was cancelled")]
    Cancelled,
    #[error("this Discord account can't use Textile yet")]
    NotAllowed,
    #[error("Discord doesn't accept the bot's token")]
    BotToken,
    /// Textile's own words.
    #[error("{message}")]
    Refused {
        /// What Discord answered, when it was Discord that refused.
        status: Option<u16>,
        message: String,
    },
    /// The bot is not allowed to listen there. Textile's own words.
    #[error("{0}")]
    NotListening(String),
    #[error("the bot is not in a voice channel of that server")]
    NotInChannel,
    #[error("this Textile can't say when each sound was made")]
    OldTextile,
    #[error("another Steno took over")]
    Replaced,
    #[error("Textile's address has to start with https")]
    Insecure,
    #[error("Textile's answer is not in the expected form")]
    Garbled,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl Error {
    /// Whether the same thing can work a moment later.
    pub(crate) fn passes(&self) -> bool {
        matches!(self, Self::Unreachable | Self::Unavailable(_) | Self::Refused { .. } | Self::Garbled)
    }
}

impl From<reqwest::Error> for Error {
    fn from(error: reqwest::Error) -> Self {
        if error.is_decode() { Self::Garbled } else { Self::Unreachable }
    }
}
