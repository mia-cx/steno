//! Everything runs against small fakes: servers on a free port, and shell scripts in place of the command line tools.
//! The tests in `live` need the real thing, so they only run when asked for.

mod fake;
mod harness;
mod live;
mod llama;
mod models;
mod privacy;
mod t3;
mod tools;
