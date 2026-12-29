//! Small cuts in text that several modules share.

/// The first `count` characters.
pub fn head(text: &str, count: usize) -> &str {
    text.char_indices().nth(count).map_or(text, |(end, _)| &text[..end])
}

/// The last `count` characters.
pub fn tail(text: &str, count: usize) -> &str {
    let Some(before) = count.checked_sub(1) else { return "" };
    text.char_indices().nth_back(before).map_or(text, |(start, _)| &text[start..])
}

/// Where the `count`th word ends, or the end of the text when it has fewer.
pub fn end_of_word(text: &str, count: usize) -> usize {
    let (mut words, mut inside) = (0, false);
    for (index, character) in text.char_indices() {
        if !character.is_whitespace() {
            words += usize::from(!inside);
            inside = true;
        } else if inside && words == count {
            return index;
        } else {
            inside = false;
        }
    }
    text.len()
}
