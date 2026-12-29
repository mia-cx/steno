/// What people in the channel have to know. Fill it from the settings that Steno really uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// Whose Steno it is, as people in the channel know them.
    pub owner: String,
    /// For how many days the sound stays, or `None` for ever.
    pub sound_days: Option<u32>,
    /// For how many days the transcript and the Notes stay, or `None` for ever.
    pub text_days: Option<u32>,
    /// The service that gets the transcript to make Notes, as people know it, such as "Anthropic". `None` when everything
    /// stays on the owner's computer.
    pub cloud: Option<String>,
}

impl Notice {
    /// The message in the channel. Textile posts one of its own when the bot starts to listen, and that has the button.
    pub fn text(&self) -> String {
        // Sound goes with its text at the latest.
        let sound = match (self.sound_days, self.text_days) {
            (Some(sound), Some(text)) => Some(sound.min(text)),
            (sound, text) => sound.or(text),
        };
        let cloud =
            self.cloud.as_ref().map(|service| format!("- The transcript is sent to {service} to make notes.\n"));
        format!(
            "**Steno is recording this voice channel for {}.** It writes down who says what.\n\
            - The sound {}.\n\
            - The transcript, with its notes, {}.\n\
            {}\
            To stay out, press **Opt out here** under this bot's other message. From then on Steno doesn't hear you. What you said \
            before that stays, unless you ask {} to delete it.",
            self.owner,
            kept(sound),
            kept(self.text_days),
            cloud.unwrap_or_default(),
            self.owner,
        )
    }
}

fn kept(days: Option<u32>) -> String {
    match days {
        None => "is kept until it is deleted by hand".into(),
        Some(0) => "is deleted right after the call".into(),
        Some(1) => "is deleted 1 day after the call".into(),
        Some(days) => format!("is deleted {days} days after the call"),
    }
}
