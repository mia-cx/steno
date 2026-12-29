// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "Core",
    platforms: [.macOS(.v15), .iOS(.v18)],
    products: [.library(name: "CallCore", targets: ["CallCore"])],
    dependencies: [
        .package(url: "https://github.com/FluidInference/FluidAudio", revision: "07346bf506b60968f88054d58d21e2e0fd66417a")
    ],
    targets: [
        .target(name: "CallCore", dependencies: ["FluidAudio"], swiftSettings: [.swiftLanguageMode(.v5)]),
        .executableTarget(name: "check", dependencies: ["CallCore"], swiftSettings: [.swiftLanguageMode(.v5)]),
    ]
)
