// swift-tools-version:5.9
import PackageDescription

// Only for `swift test` in this folder. The app compiles Sources/ itself in
// apps/tauri/build.rs, which does not read this file.
let package = Package(
    name: "AppleIntelligence",
    // The app's own minimum. FoundationModels needs macOS 26, so every use of
    // it is behind an availability check and the framework links weakly.
    platforms: [.macOS(.v12)],
    targets: [
        .target(name: "AppleIntelligence"),
        .testTarget(
            name: "AppleIntelligenceTests",
            dependencies: ["AppleIntelligence"]),
    ]
)
