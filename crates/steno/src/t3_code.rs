//! Hands a text to T3 Code through the link that its docs describe. It opens a new thread there with the text filled in, and
//! nothing starts before the owner sends it.
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSString, NSURL};

const NEW_THREAD: &str = "t3code://new?prompt=";
/// T3 Code refuses a longer text as a whole. It counts like JavaScript, in UTF-16, and before the text is encoded.
const LONGEST: usize = 8_000;

/// Whether an app on this Mac opens such links.
pub fn is_there() -> bool {
    let link = NSURL::URLWithString(&NSString::from_str(NEW_THREAD));
    link.is_some_and(|link| NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&link).is_some())
}

/// `None` when the text is too long for one.
pub fn link(text: &str) -> Option<String> {
    (text.encode_utf16().count() <= LONGEST).then(|| {
        let encoded = text.bytes().map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => char::from(byte).to_string(),
            byte => format!("%{byte:02X}"),
        });
        NEW_THREAD.to_owned() + &encoded.collect::<String>()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_holds_every_letter_up_to_what_t3_code_takes() {
        assert_eq!(link("a+b & c=d\n#é😀").unwrap(), "t3code://new?prompt=a%2Bb%20%26%20c%3Dd%0A%23%C3%A9%F0%9F%98%80");
        for (letter, most) in [("a", 8_000), ("é", 8_000), ("😀", 4_000)] {
            assert!(link(&letter.repeat(most)).is_some() && link(&letter.repeat(most + 1)).is_none(), "{letter}");
        }
    }
}
