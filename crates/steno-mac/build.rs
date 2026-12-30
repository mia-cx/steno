//! Compiles the small Swift part, because Apple's language model has no other interface.
use std::{env, process::Command};

/// Steno's lowest macOS. The model itself needs 26, and the Swift code checks for that.
const TARGET: &str = "arm64-apple-macos15.0";

fn output(program: &str, arguments: &[&str]) -> String {
    let output = Command::new(program).args(arguments).output().unwrap_or_else(|error| panic!("{program}: {error}"));
    assert!(output.status.success(), "{program} failed:\n{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).expect("a path").trim().into()
}

fn main() {
    println!("cargo::rerun-if-changed=swift");
    let folder = env::var("OUT_DIR").expect("cargo sets it");
    let library = format!("{folder}/libsteno_apple_model.a");
    let sdk = output("xcrun", &["--sdk", "macosx", "--show-sdk-path"]);
    let swiftc = output("xcrun", &["--find", "swiftc"]);
    let source = "swift/AppleModel.swift";
    let kind = ["-emit-library", "-static", "-parse-as-library", "-O", "-swift-version", "6"];
    let names = ["-module-name", "StenoAppleModel", "-target", TARGET, "-sdk", &sdk, "-o", &library, source];
    output(&swiftc, &[&kind[..], &names[..]].concat());
    // The compiled Swift names the libraries it needs itself. These are the places to find them.
    println!("cargo::rustc-link-search=native={folder}");
    println!("cargo::rustc-link-search=native={sdk}/usr/lib/swift");
    println!("cargo::rustc-link-search=native={}", swiftc.replace("bin/swiftc", "lib/swift/macosx"));
    println!("cargo::rustc-link-lib=static=steno_apple_model");
    // Below macOS 12, which Rust links for unless `MACOSX_DEPLOYMENT_TARGET` says otherwise, a program looks for Swift's
    // concurrency library only where it is told to. Cargo gives this to the programs in this crate alone.
    println!("cargo::rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
}
