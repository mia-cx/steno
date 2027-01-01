//! What Tab takes from the window around the field.

use steno_tab::{around, names};

fn lines(texts: &[(&str, f64)]) -> Vec<(String, f64)> {
    texts.iter().map(|(text, distance)| ((*text).into(), *distance)).collect()
}

#[test]
fn what_is_in_the_field_already_is_left_out() {
    let window = lines(&[
        ("Priya:  Did the export   finish?", 80.0),
        ("Priya: Did the export finish?", 60.0),
        ("•", 50.0),
        ("I restarted the replica, Prlya", 0.0),
        ("Draft: I restarted the replica", 90.0),
        ("I will look at the replica later today, after the meeting with the others", 70.0),
    ]);
    let field = "I restarted the replica.\nI";
    assert_eq!(
        around(&window, field),
        "Priya: Did the export finish?\nI will look at the replica later today, after the meeting with the others"
    );
    assert_eq!(around(&[], field), "");
}

#[test]
fn the_nearest_lines_stay_in_the_order_of_the_window() {
    let long = "word ".repeat(80);
    let window: Vec<_> = (0..9).map(|n| (format!("{n} {long}"), f64::from(9 - n))).collect();
    let text = around(&window, "");
    let first: Vec<_> = text.lines().map(|line| &line[..1]).collect();
    assert_eq!(first, ["7", "8"]);
    assert!(text.chars().count() <= 1_000);
}

#[test]
fn names_are_the_words_with_a_capital() {
    let text = "Tobias Lindqvist 10:44\nthe Fat-Domino is sold out (Joanneke's plants)";
    assert_eq!(names(text), ["Tobias", "Lindqvist", "Fat-Domino", "Joanneke's"]);
}
