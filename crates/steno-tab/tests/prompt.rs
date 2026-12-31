//! The text a model gets.

use steno_tab::{Context, How, Kind, Passage, Place, PromptSettings, prompt};

fn safari() -> Place {
    Place {
        app: Some("com.apple.Safari".into()),
        app_name: Some("Safari".into()),
        website: Some("youtube.com".into()),
        kind: Kind::Comment,
    }
}

fn passage(before: &str, text: &str) -> Passage {
    Passage { how: How::Typed, before: before.into(), text: text.into(), place: safari(), at: 0.0 }
}

fn everything() -> PromptSettings {
    PromptSettings {
        place: true,
        screen: true,
        clipboard: true,
        recent: true,
        about_me: "I usually type in English or Dutch.".into(),
    }
}

#[test]
fn builds_the_whole_prompt_in_order() {
    let recent = [passage("deleting the stale entry", " fixed it for me too"), passage("I think the", " name changed")];
    let context = Context {
        place: safari(),
        screen: "Alex: This shortcut stopped working.\n\nRobin: Adding the app again fixed it.",
        clipboard: "The app needs a stable name.",
        recent: recent.iter().collect(),
    };
    let expected = "\
I am typing the text at the end of this document on my computer.

Some additional context that may or may not be relevant to my writing:

I am writing a comment on youtube.com in Safari.

I have recently written text like:

Text:
§deleting the stale entry
Insertion:
§ fixed it for me too

Text:
§I think the
Insertion:
§ name changed

I describe myself like this:

I usually type in English or Dutch.

I am not an assistant and won't explain more than what the conversation requires.

Some text that is visible on the screen around where I am typing:

Alex: This shortcut stopped working.

Robin: Adding the app again fixed it.

I have this saved to my clipboard:

The app needs a stable name.

From this point forward I will only write real text.

My writing:
§oh nice, I didn't realise ";
    assert_eq!(prompt(&everything(), &context, "oh nice, I didn't realise ", ""), expected);
}

#[test]
fn leaves_out_what_the_owner_turned_off() {
    let recent = passage("RECENT", "one");
    let context = Context { place: safari(), screen: "SCREEN", clipboard: "CLIPBOARD", recent: vec![&recent] };
    let shown = |settings: &PromptSettings| {
        let text = prompt(settings, &context, "hello", "");
        ["Safari", "SCREEN", "CLIPBOARD", "RECENT", "Dutch"].map(|part| text.contains(part))
    };
    assert_eq!(shown(&everything()), [true; 5]);
    assert_eq!(shown(&PromptSettings::default()), [true, false, false, true, false]);
    let nothing = PromptSettings { place: false, recent: false, ..PromptSettings::default() };
    assert_eq!(shown(&nothing), [false; 5]);
}

#[test]
fn uses_made_up_examples_until_there_are_real_ones() {
    let example = passage("yo, did you", " see it?");
    let settings = PromptSettings::default();
    let without = prompt(&settings, &Context::default(), "yo what's up", "");
    let with = prompt(&settings, &Context { recent: vec![&example], ..Context::default() }, "yo what's up", "");
    assert!(without.contains("Some examples of my writing:\n\n§yo what's up with you?\n\n§hey, are you around later?"));
    assert!(!with.contains("Some examples of my writing:"));
}

#[test]
fn long_examples_leave_room_for_the_text() {
    let examples: Vec<_> = (0..10).map(|n| passage(&format!("{n}{}", "é".repeat(400)), &"long ".repeat(200))).collect();
    let context = Context { recent: examples.iter().collect(), ..Context::default() };
    let with = prompt(&PromptSettings::default(), &context, "hello", "");
    assert!(with.chars().count() < 4_000 && with.matches("Insertion:").count() == 5, "{}", with.chars().count());
    let short: Vec<_> = (0..20).map(|n| passage("", &format!("short {n}"))).collect();
    let context = Context { recent: short.iter().collect(), ..Context::default() };
    assert_eq!(prompt(&PromptSettings::default(), &context, "hello", "").matches("Insertion:").count(), 20);
}

#[test]
fn in_the_middle_of_a_text_it_shows_both_sides_and_ends_on_the_current_part() {
    let text = prompt(&PromptSettings::default(), &Context::default(), "this sounds", " like me");
    assert!(text.ends_with(
        "My text so far, up to the part I am currently typing:\n§this sounds\n\n\
         What comes right after the part I am currently typing:\n like me\n\n\
         The part of my writing I am currently typing:\n§this sounds"
    ));
}

#[test]
fn a_long_document_as_an_example_keeps_the_part_around_the_cursor() {
    let example = passage(&format!("START {} END", "word ".repeat(2_000)), " and on");
    let context = Context { recent: vec![&example], ..Context::default() };
    let text = prompt(&PromptSettings::default(), &context, "hello", "");
    assert!(text.contains(" END\nInsertion:\n§ and on"));
    assert!(!text.contains("START"));
}

/// A model only reads again what comes after the first difference, so typing on may not move the start of a long text.
#[test]
fn a_long_text_keeps_its_start_while_somebody_types() {
    let sentence =
        |n: usize| format!("Tulip {n} stands in {}the shed.{}", "a corner of ".repeat(n * 7 % 11), [" ", "\n"][n % 2]);
    let text: String = (0..100).map(sentence).collect();
    let settings = PromptSettings::default();
    let after = |count: usize| prompt(&settings, &Context::default(), &text[..count], "");
    let moves = (4_000..5_000).filter(|count| !after(count + 1).starts_with(&after(*count))).count();
    assert!((1..=6).contains(&moves), "{moves} of 1000 letters");
    let (_, writing) = after(4_321).rsplit_once('§').map(|(head, text)| (head.len(), text.to_owned())).unwrap();
    assert!((750..=1_500).contains(&writing.len()));
    assert!(writing.starts_with("Tulip"), "{writing}");
    // Without a sentence, it is just the end.
    let one = "word ".repeat(1_000);
    assert!(prompt(&settings, &Context::default(), &one, "").ends_with(&one[one.len() - 1_500..]));
}
