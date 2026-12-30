//! Everything runs against a made-up Textile on a free port, with made-up people. Most tests run on a clock that jumps
//! ahead whenever nothing happens, so an hour of a call takes seconds.

mod commands;
mod drift;
mod lost;
mod notice;
mod people;
mod sign_in;
mod textile;
mod voices;
