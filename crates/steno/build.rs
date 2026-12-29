//! Tells programs of this crate where Swift's library is.

fn main() {
    // Apple's model in `steno-mac` is Swift. Below macOS 12, which Rust links for by default, a program looks for Swift's
    // concurrency library only where it is told to, and doesn't start without it.
    println!("cargo::rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
}
