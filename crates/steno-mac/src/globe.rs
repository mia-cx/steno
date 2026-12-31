//! What macOS does with 🌐 (Fn) by itself.
use objc2::MainThreadMarker;
use objc2_core_foundation::{CFPreferencesGetAppIntegerValue, CFString};

/// What macOS itself does at a press of 🌐.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobeUse {
    InputSource,
    Emoji,
    /// At two presses.
    Dictation,
}

impl GlobeUse {
    /// What the owner chose in the settings of macOS, and `None` for nothing. Steno only ever reads it.
    pub fn now(_: MainThreadMarker) -> Option<Self> {
        match chosen().or_else(usual)? {
            1 => Some(Self::InputSource),
            2 => Some(Self::Emoji),
            3 => Some(Self::Dictation),
            _ => None,
        }
    }
}

fn chosen() -> Option<isize> {
    let (key, of) = (CFString::from_static_str("AppleFnUsageType"), CFString::from_static_str("com.apple.HIToolbox"));
    let mut is_there = 0;
    // SAFETY: `is_there` lives until the answer is there.
    let chosen = unsafe { CFPreferencesGetAppIntegerValue(&key, &of, &mut is_there) };
    (is_there != 0).then_some(chosen)
}

/// Without a choice it depends on the keyboard layouts and on Dictation. Only macOS knows, and Apple doesn't document the
/// question, so it is looked up by name.
fn usual() -> Option<isize> {
    type Ask = unsafe extern "C" fn() -> i32;
    // SAFETY: the function of Carbon takes nothing and gives a number.
    unsafe {
        let ask = libc::dlsym(libc::RTLD_DEFAULT, c"TISGetFnUsageType".as_ptr());
        std::mem::transmute::<*mut libc::c_void, Option<Ask>>(ask).map(|ask| ask() as isize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_macos_still_tells_what_it_does_with_the_globe_key() {
        assert!(usual().is_some_and(|number| (0..=3).contains(&number)));
    }
}
