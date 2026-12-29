//! Where Tab may be, and what it reads there.

use steno_tab::{AppRules, Field, Kind, Role, SpaceWidth, field_kind};

#[test]
fn says_what_kind_of_field_it_is_and_which_to_stay_out_of() {
    let cases: [(Role, bool, &[&str], Option<Kind>); 9] = [
        (Role::TextArea, true, &["Add a comment"], Some(Kind::Comment)),
        (Role::TextField, false, &["", "Search mail"], Some(Kind::Search)),
        (Role::SearchField, false, &[], Some(Kind::Search)),
        (Role::Editable, true, &[], Some(Kind::Message)),
        (Role::TextArea, false, &[], Some(Kind::Document)),
        (Role::TextField, false, &[], Some(Kind::Text)),
        (Role::ComboBox, true, &[], Some(Kind::Text)),
        (Role::Secret, true, &["Message"], None),
        (Role::Other, true, &["Reply"], None),
    ];
    for (role, web, hints, kind) in cases {
        assert_eq!(field_kind(role, web, hints), kind, "{role:?} {hints:?}");
    }
}

#[test]
fn a_choice_for_an_app_wins_over_the_default() {
    let mut rules = AppRules::default();
    rules.choose("com.example.private", Some(false));
    rules.choose("com.example.always", Some(true));
    assert!(!rules.allows(Some("com.example.private")));
    assert!(rules.allows(Some("com.example.other")));
    assert!(rules.allows(None));

    rules.on_by_default = false;
    assert!(rules.allows(Some("com.example.always")));
    assert!(!rules.allows(Some("com.example.other")));
    assert!(!rules.allows(None));

    rules.choose("com.example.always", None);
    assert_eq!(rules.choice("com.example.always"), None);
    assert!(!rules.allows(Some("com.example.always")));
}

#[test]
fn seen_apps_keep_their_latest_name_and_time() {
    let mut rules = AppRules::default();
    rules.saw("com.example.editor", "", 200.0);
    assert_eq!(rules.seen().next().unwrap().1.name, "com.example.editor");
    rules.saw("com.example.editor", "Example Editor", 100.0);
    let seen: Vec<_> = rules.seen().collect();
    assert_eq!(seen.len(), 1);
    assert_eq!((seen[0].1.name.as_str(), seen[0].1.last_seen), ("Example Editor", 200.0));
}

#[test]
fn cuts_the_text_at_a_selection_in_utf16_units() {
    let field = Field::from_utf16("a👋bcd", 3, 2).unwrap();
    assert_eq!((field.before.as_str(), field.selected.as_str(), field.after.as_str()), ("a👋", "bc", "d"));
    assert_eq!(field.text(), "a👋bcd");
    for (start, length) in [(6, 0), (4, 2), (2, 0), (0, usize::MAX)] {
        assert_eq!(Field::from_utf16("a👋bc", start, length), None, "{start} {length}");
    }
}

#[test]
fn learns_how_wide_a_web_field_draws_a_space() {
    let mut width = SpaceWidth::default();
    assert_eq!(width.shift(" you", 32.0), 4.0);
    assert_eq!(width.shift("  indented", 40.0), 10.0);
    assert_eq!(width.shift("you", 32.0), 0.0);

    width.learn(" you", 44.0, 40.0, 32.0);
    width.learn(" you", 45.0, 40.0, 32.0);
    assert_eq!(width.shift(" you", 32.0), 5.0);
    assert_eq!(width.shift(" you", 64.0), 10.0);

    // The cursor jumped to the next line, or there was no space to learn from.
    width.learn(" you", -300.0, 40.0, 32.0);
    width.learn("you", 45.0, 40.0, 32.0);
    assert_eq!(width.shift(" you", 32.0), 5.0);
}
