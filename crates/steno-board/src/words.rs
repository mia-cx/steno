//! How much room a text takes. The widths of the letters are in here, so a line ends at the same word in every program.

/// A font of the file, and its size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Font {
    pub family: u64,
    pub size: f64,
}

/// Helvetica in the file. Every computer has it or one with the same widths.
pub const HELVETICA_ID: u64 = 2;
/// From one line to the next, as a part of the font's size. Excalidraw has the same for Helvetica.
pub const LINE: f64 = 1.15;

// How wide the letters from the space to `~` are, in thousandths of the font's size. Those of Excalidraw's own fonts are measured.
#[rustfmt::skip]
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556,
    556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833,
    722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556,
    556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334,
    260, 334, 584,
];
#[rustfmt::skip]
const EXCALIFONT: [u16; 95] = [
    400, 314, 371, 783, 721, 928, 718, 218, 441, 402, 525, 550, 257, 411, 274, 561, 664, 427, 700, 608, 585, 618, 640,
    558, 636, 629, 264, 298, 550, 550, 550, 466, 829, 676, 761, 629, 780, 707, 661, 780, 573, 545, 569, 613, 543, 766,
    632, 767, 698, 768, 736, 622, 857, 730, 592, 786, 628, 564, 832, 472, 589, 497, 510, 670, 600, 576, 555, 504, 605,
    537, 497, 555, 567, 244, 328, 533, 225, 663, 526, 600, 537, 539, 412, 543, 553, 548, 525, 693, 591, 530, 572, 504,
    299, 544, 669,
];
#[rustfmt::skip]
const NUNITO: [u16; 95] = [
    261, 233, 405, 600, 600, 933, 701, 226, 326, 326, 451, 600, 233, 427, 233, 290, 600, 600, 600, 600, 600, 600, 600,
    600, 600, 600, 233, 233, 600, 600, 600, 447, 947, 733, 679, 675, 747, 586, 551, 729, 764, 262, 331, 634, 548, 858,
    741, 771, 637, 771, 673, 618, 607, 731, 694, 1104, 655, 601, 593, 324, 290, 324, 600, 500, 361, 533, 587, 465, 587,
    534, 340, 590, 572, 237, 241, 508, 301, 861, 572, 560, 587, 587, 365, 483, 358, 565, 518, 844, 530, 517, 466, 361,
    270, 361, 600,
];
#[rustfmt::skip]
const VIRGIL: [u16; 95] = [
    500, 296, 328, 797, 803, 939, 719, 266, 415, 338, 516, 625, 257, 411, 274, 500, 688, 271, 712, 681, 640, 618, 640,
    538, 765, 609, 242, 258, 605, 617, 485, 466, 805, 656, 727, 644, 780, 674, 574, 789, 551, 545, 634, 613, 599, 766,
    644, 726, 661, 705, 678, 608, 804, 714, 517, 746, 598, 516, 797, 491, 500, 500, 544, 826, 437, 667, 508, 502, 569,
    547, 486, 501, 494, 219, 328, 487, 263, 633, 467, 554, 493, 546, 430, 543, 565, 568, 523, 609, 562, 469, 572, 573,
    168, 496, 841,
];

impl Font {
    /// The width of one line.
    pub fn width(self, text: &str) -> f64 {
        text.chars().map(|char| f64::from(self.letter(char))).sum::<f64>() * self.size / 1000.
    }

    fn letter(self, char: char) -> u16 {
        let table = match (char, self.family) {
            // Chinese, Japanese and Korean ones are square.
            ('\u{1100}'..='\u{11ff}' | '\u{2e80}'.., _) => return 1000,
            (_, 3) => return 586,
            (_, 8) => return 550,
            (_, 1) => &VIRGIL,
            (_, 5) => &EXCALIFONT,
            (_, 6) => &NUNITO,
            _ => &HELVETICA,
        };
        // Letters with an accent are about as wide as an `e`.
        let at = if (' '..='~').contains(&char) { char } else { 'e' };
        table[at as usize - ' ' as usize]
    }

    /// The width and height of a text with its own lines, each this many times as high as the font.
    pub fn size_of(self, text: &str, line: f64) -> [f64; 2] {
        let widest = text.split('\n').map(|line| self.width(line)).fold(0., f64::max);
        [widest, text.split('\n').count() as f64 * self.size * line]
    }

    /// Breaks a text into lines of at most this width, after a word where that is possible.
    pub fn wrap(self, text: &str, most: f64) -> String {
        let mut lines = Vec::new();
        for paragraph in text.split('\n') {
            let (mut line, mut used) = (String::new(), 0.);
            for word in paragraph.split_inclusive(' ') {
                if !line.is_empty() && used + self.width(word.trim_end()) > most {
                    lines.push(std::mem::take(&mut line));
                    used = 0.;
                }
                for char in word.chars() {
                    let width = f64::from(self.letter(char)) * self.size / 1000.;
                    if char != ' ' && !line.is_empty() && used + width > most {
                        lines.push(std::mem::take(&mut line));
                        used = 0.;
                    }
                    line.push(char);
                    used += width;
                }
            }
            lines.push(line);
        }
        lines.iter().map(|line| line.trim_end()).collect::<Vec<_>>().join("\n")
    }
}

/// The words of a text, to compare it with another.
pub fn words(text: &str) -> Vec<String> {
    let words = text.split(|char: char| !char.is_alphanumeric()).filter(|word| !word.is_empty());
    words.map(str::to_lowercase).collect()
}

pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
