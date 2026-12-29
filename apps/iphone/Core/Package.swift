// swift-tools-version: 6.2
import PackageDescription

let package = Package(
    name: "Core",
    platforms: [.macOS("26.0"), .iOS("26.0"), .macCatalyst("26.0")],
    products: [
        .library(name: "Core", targets: ["StenoKit", "Speech", "Screens"]),
        // For the widgets, which don't need the rest.
        .library(name: "StenoStatus", targets: ["StenoStatus"]),
        .executable(name: "captures", targets: ["captures"]),
    ],
    dependencies: [
        // Without its parts for speech synthesis, which would add 8 MB to the app.
        .package(
            url: "https://github.com/FluidInference/FluidAudio", revision: "07346bf506b60968f88054d58d21e2e0fd66417a",
            traits: ["Diarizer"])
    ],
    targets: [
        // Made by ../build-core.
        .binaryTarget(name: "steno_phoneFFI", path: "steno_phoneFFI.xcframework"),
        .target(name: "StenoPhone", dependencies: ["steno_phoneFFI"]),
        // What the app does, apart from the system and the models themselves.
        .target(name: "StenoKit", dependencies: ["StenoPhone", "StenoStatus"]),
        .target(name: "StenoStatus"),
        // The speech models, on the Neural Engine.
        .target(name: "Speech", dependencies: ["StenoKit", .product(name: "FluidAudio", package: "FluidAudio")]),
        .target(name: "Screens", dependencies: ["StenoKit"]),
        // Plays a WAV file through the app's own code, to count the words that are wrong.
        .executableTarget(name: "measure", dependencies: ["StenoKit", "Speech"]),
        // Draws every screen into a picture on the Mac, without a window.
        .executableTarget(name: "captures", dependencies: ["Screens"]),
        .testTarget(name: "StenoKitTests", dependencies: ["StenoKit"]),
    ]
)
