//! Apple's own language model, which is part of macOS 26 and later and needs no download by Steno.
//!
//! `steno-core` makes the prompts and checks the answers. This only carries them.
use crate::Error;
use std::ffi::{CStr, CString, c_char, c_void};

/// Whether the model can answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Ready,
    /// This Mac or its macOS can't run it.
    NotOnThisMac,
    /// The owner has Apple Intelligence off.
    TurnedOff,
    /// macOS is still getting it.
    Downloading,
}

type OnAnswer = Box<dyn FnOnce(Result<String, Error>) + Send>;

unsafe extern "C" {
    fn steno_model_state() -> i32;
    fn steno_model_ask(
        instructions: *const c_char,
        prompt: *const c_char,
        context: *mut c_void,
        done: extern "C" fn(*mut c_void, i32, *const c_char),
    ) -> *mut c_void;
    fn steno_model_wake(instructions: *const c_char);
    fn steno_model_stop(answering: *mut c_void);
}

pub fn state() -> State {
    // SAFETY: a question without arguments.
    match unsafe { steno_model_state() } {
        0 => State::Ready,
        2 => State::TurnedOff,
        3 => State::Downloading,
        _ => State::NotOnThisMac,
    }
}

/// Gets the model ready for a question with these instructions, and returns at once. After 5 seconds without work it
/// falls asleep, and then its next answer takes half a second longer. So call this every few seconds while a question is
/// about to come.
pub fn wake(instructions: &str) {
    // SAFETY: Swift copies the text before it returns.
    unsafe { steno_model_wake(text(instructions).as_ptr()) }
}

/// C ends a text at a zero byte, and no real text has one.
fn text(text: &str) -> CString {
    CString::new(text.replace('\0', "")).expect("has no zero bytes")
}

/// An answer that is being made. Dropping it stops the model.
pub struct Answering(*mut c_void);

// SAFETY: it only names a Swift task, and tasks may be stopped from any thread.
unsafe impl Send for Answering {}

impl Drop for Answering {
    fn drop(&mut self) {
        // SAFETY: the handle comes from `steno_model_ask`, and this is the only place that gives it back.
        unsafe { steno_model_stop(self.0) }
    }
}

/// Asks for one answer. The model picks the likeliest words, so that the same prompt gives the same answer. The callback
/// comes exactly once, on another thread, also after a stop.
pub fn ask(
    instructions: &str,
    prompt: &str,
    on_answer: impl FnOnce(Result<String, Error>) + Send + 'static,
) -> Answering {
    let (instructions, prompt) = (text(instructions), text(prompt));
    let context = Box::into_raw(Box::new(Box::new(on_answer) as OnAnswer));
    // SAFETY: Swift copies both texts before it returns, and gives `context` to `done` exactly once.
    Answering(unsafe { steno_model_ask(instructions.as_ptr(), prompt.as_ptr(), context.cast(), done) })
}

extern "C" fn done(context: *mut c_void, code: i32, text: *const c_char) {
    // SAFETY: `context` is the box from `ask`, and this is called once for it. The text lives until we return.
    let (on_answer, text) = unsafe { (Box::from_raw(context.cast::<OnAnswer>()), CStr::from_ptr(text)) };
    on_answer(match code {
        0 => Ok(text.to_string_lossy().into()),
        1 => Err(Error::Stopped),
        2 => Err(Error::ModelBusy),
        3 => Err(Error::TooLong),
        4 => Err(Error::WontAnswer),
        _ => Err(Error::ModelFailed),
    });
}
