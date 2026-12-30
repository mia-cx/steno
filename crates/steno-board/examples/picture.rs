//! Draws boards, to look at what Steno makes: `cargo run --example picture -- board.excalidraw old.canvas change.json`
//!
//! Each gets an SVG beside it. A `.canvas` becomes a board first, and a `.json` holds the changes of an agent, one after
//! another in a list. Both leave an `.excalidraw` file too.

use std::{env, fs, path::Path};

use steno_board::{Agent, Board, Change, Drawing};

fn main() {
    for name in env::args().skip(1) {
        let (path, text) = (Path::new(&name), fs::read_to_string(&name).expect("a file"));
        let drawing = match path.extension().and_then(|end| end.to_str()) {
            Some("canvas") => Drawing::from_canvas(&text).expect("a canvas"),
            Some("json") => {
                let mut board = Board::default();
                for change in serde_json::from_str::<Vec<Change>>(&text).expect("a list of changes") {
                    let outcome = board.change(Agent::ByItself, change);
                    println!("{:?}\n{:?}\n{}", outcome.names, outcome.refused, board.read());
                }
                board.drawing().clone()
            }
            _ => Drawing::open(&text).expect("a board"),
        };
        fs::write(path.with_extension("svg"), drawing.picture(&[])).expect("a place for the picture");
        if path.extension().is_some_and(|end| end != "excalidraw") {
            fs::write(path.with_extension("excalidraw"), drawing.file()).expect("a place for the board");
        }
    }
}
