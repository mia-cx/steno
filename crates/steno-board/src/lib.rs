//! A drawing board that the owner and agents use together.
//!
//! - [`Drawing`] is what is on the board, in the format of [Excalidraw](https://github.com/excalidraw/excalidraw). It can be
//!   changed in every way that a hand can: [`Drawing::press`] and [`Drawing::select`] say what gets selected,
//!   [`Drawing::shift`], [`Drawing::pull`], [`Drawing::write`] and so on change it. A copy costs next to nothing, so the window
//!   tries every move of the mouse on one.
//!   [`Pen`] and [`Eraser`] follow the hand from the press until it lets go. [`Drawing::duplicate`], [`Drawing::layer`],
//!   [`Drawing::bundle`], [`Drawing::corner`], [`Drawing::align`] and [`Drawing::spread`] are for what is selected.
//!   [`Drawing::copy`], [`Drawing::cut`] and [`Drawing::paste`] are for the clipboard, also between here and Excalidraw.
//!   [`Drawing::snap_shift`] and its like say where a move lines up, and which lines to show for that.
//! - [`Step`] is what is different between two drawings. The owner's window sends steps and never a whole board, because an agent
//!   can have changed that meanwhile. A step can be taken back, and then it gives way to whatever is newer.
//! - [`Board`] is a drawing with what the owner decided about it. [`Board::edit`] takes a step of theirs. [`Board::change`] does
//!   what an agent wants, and says what it left out. One that draws by itself gets nothing that the owner has another opinion on.
//!   One that was asked for something can change what is theirs too, and then says so.
//!
//! All of it can be stored with serde. The place of a text in a box and the way of an attached arrow are never decided by
//! anybody: they follow from what they belong to, whoever moved that. The widths of letters are in here too, so the window, an
//! agent's picture and Excalidraw break a text at the same words.
//!
//! What Steno draws has straight lines and Helvetica, so that every program shows it the same way. What came from Excalidraw
//! keeps its own look, and every field that this crate doesn't know.
//!
//! How things are pressed, selected, resized and turned comes from Markup in Wadjet. Sizes and gaps, and how an arrow stops
//! before a box, are those of Excalidraw (MIT, Copyright (c) 2020 Excalidraw), so that files look the same there.

mod arrange;
mod board;
mod canvas;
mod clipboard;
mod corners;
mod drawing;
mod hand;
mod hatch;
mod image;
mod ink;
mod place;
mod press;
mod shape;
mod snap;
mod step;
mod svg;
mod thing;
mod words;

pub use arrange::Layer;
pub use board::{Agent, ArrowChange, Board, BoxChange, Change, Outcome, Refused};
pub use corners::corners;
pub use drawing::{Drawing, FONT_SIZE, HEIGHT, PAD, WIDTH};
pub use hand::{Color, Fill, Grip, Keys, Line, Look, Pen, Weight};
pub use image::{File, MOST_BYTES};
pub use press::{Drag, Eraser, Press};
pub use shape::{Outline, Point, Rect, bends, round};
pub use snap::{Align, Snap};
pub use step::{Step, Typing};
pub use thing::{Kind, Thing};

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("this is not a board")]
    NotABoard,
    #[error("this is not an image that a board can have")]
    NotAnImage,
    #[error("this is too big for a board")]
    TooBig,
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
