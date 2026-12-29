//! The program that runs the speech models for Steno. The app starts it and talks to it, nobody else does.

fn main() -> std::io::Result<()> {
    steno_speech::serve(std::io::stdin().lock(), std::io::stdout())
}
