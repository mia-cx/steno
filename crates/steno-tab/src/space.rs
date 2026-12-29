//! Where a suggestion starts after a space in a web page.

/// How much wider or narrower than expected one web field draws a space.
///
/// Web pages say where the cursor is, but often not which font they use, so a suggestion that starts with a space lands
/// a little off. This starts with a guess and learns the real difference once a suggestion was taken. Use one per
/// field, and only for fields drawn by a web page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpaceWidth {
    /// The difference for one space, as a part of the cursor's height, so it survives zooming.
    ratio: f64,
}

impl Default for SpaceWidth {
    fn default() -> Self {
        Self { ratio: 0.125 }
    }
}

impl SpaceWidth {
    /// How far to move a suggestion to the right.
    pub fn shift(&self, suggestion: &str, cursor_height: f64) -> f64 {
        self.ratio * cursor_height * spaces(suggestion)
    }

    /// Learns from a suggestion that was taken: how far the cursor moved, and how wide Steno drew that text itself.
    /// Leaves out what can't be a space, such as a jump to the next line.
    pub fn learn(&mut self, taken: &str, moved: f64, drawn: f64, cursor_height: f64) {
        let ratio = (moved - drawn) / (cursor_height * spaces(taken));
        if (-0.25..=0.35).contains(&ratio) {
            self.ratio = ratio;
        }
    }
}

fn spaces(text: &str) -> f64 {
    text.chars().take_while(|&character| character == ' ').count() as f64
}
