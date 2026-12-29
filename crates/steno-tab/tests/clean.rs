//! From what a model wrote to what goes in at the cursor.

use steno_tab::{Style, clean};

#[test]
fn keeps_one_short_line_with_the_right_space_before_it() {
    let cases = [
        // A chat model leaves out the space, and a base model means what it writes.
        (Style::Chat, "Thank you for sending this over, I’ll", "confirm the time", " confirm the time"),
        (Style::Base, "actually ty", "ping.", "ping."),
        (Style::Chat, "sounds good", "!", "!"),
        (Style::Base, "thank", " you", " you"),
        (Style::Base, "thank you ", " very much", "very much"),
        (Style::Base, "hello ", "world", "world"),
        (
            Style::Base,
            "Count",
            " one two three four five six seven eight nine",
            " one two three four five six seven eight",
        ),
        (Style::Base, "I think", "\n\n the server is down\n\nContext:", " the server is down"),
        (Style::Base, "Continue", " the first line\r\nsecond line", " the first line"),
        (Style::Base, "anyt", "§hing I can do", "hing I can do"),
        (Style::Base, "see you", " soon<|im_end|>", " soon"),
        (Style::Base, "I am", " writing to you", " writing to you"),
        (Style::Chat, "so", "I am writing to you", " I am writing to you"),
    ];
    for (style, before, raw, expected) in cases {
        assert_eq!(clean(raw, true, before, &[], style), expected, "{before:?} + {raw:?}");
    }
}

#[test]
fn drops_a_repeated_prompt_and_markup() {
    for raw in [
        "[Context]",
        "My writing:",
        "Text:\n§hello",
        "Insertion: hello",
        "Some examples of my writing:",
        "I am typing the text at the end of this document on my computer.",
        "I am writing a message in ChatGPT.",
        "I am writing an email on example.com",
        "I have this saved to my clipboard:",
        "I have recently written text like:",
        "Other relevant examples of my writing are:",
        "I have noticed that my writing typically looks like this:",
        "I describe myself like this:",
        "Some additional context that may or may not be relevant to my writing:",
        "\n some text that is visible on the screen around where I am typing:",
        "I am not an assistant and won't explain more than what the conversation requires.",
        "From this point forward I will only write real text.",
        "<code>\\n</code>",
        "```html",
    ] {
        assert_eq!(clean(raw, true, "a", &[], Style::Base), "", "{raw:?}");
    }
}

#[test]
fn finishes_half_a_word_with_a_word_from_the_dictionary() {
    let cases: [(&str, &[&str], &str, &str); 13] = [
        ("Do anyt", &["anything"], " hing\n\nText: something", "hing"),
        ("Do anyth", &["anything"], "ing", "ing"),
        ("Do anythi", &["anything"], " ng", "ng"),
        ("Do anythin", &["anything"], "g", "g"),
        ("Do anyt", &["anything", "anytime"], "hing else entirely", "hing else entirely"),
        ("Do Anyt", &["Anything"], "hi", "hing"),
        // One slip: two letters swapped, one wrong.
        ("Do anyt", &["anything", "anytime"], "ihng", "hing"),
        ("actually ty", &["type", "types", "typing"], "ring", "ping"),
        // The next word, not the rest of this one.
        ("thank", &["thanks", "thankful", "thanking"], "you", " you"),
        ("thank", &["thanks", "thankful"], " so much", " so much"),
        // Without words to choose from, the model is right.
        ("@mia", &[], "mi", "mi"),
        ("plan b", &[], "e", "e"),
        ("anything ", &[], "else", "else"),
    ];
    for (before, dictionary, raw, expected) in cases {
        let words: Vec<String> = dictionary.iter().map(|word| word.to_string()).collect();
        assert_eq!(clean(raw, true, before, &words, Style::Base), expected, "{before:?} + {raw:?}");
    }
}

#[test]
fn waits_with_half_a_word_until_the_model_is_past_it() {
    let words = ["thanks".to_string(), "thankful".to_string()];
    let shown = |raw, finished| clean(raw, finished, "thank", &words, Style::Base);
    assert_eq!(shown(" s", false), "");
    assert_eq!(shown(" so much", false), " so much");
    assert_eq!(shown("s for", false), "s for");
    assert_eq!(shown("s", true), "s");
}
