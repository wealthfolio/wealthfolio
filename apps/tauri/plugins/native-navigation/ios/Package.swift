// swift-tools-version:5.3

import PackageDescription

let package = Package(
  name: "tauri-plugin-native-navigation",
  platforms: [
    // As a string: `.v16` needs newer tools than the Tauri package is written for.
    .iOS("16.0")
  ],
  products: [
    .library(
      name: "tauri-plugin-native-navigation",
      type: .static,
      targets: ["tauri-plugin-native-navigation"])
  ],
  dependencies: [
    .package(name: "Tauri", path: "../.tauri/tauri-api")
  ],
  targets: [
    .target(
      name: "tauri-plugin-native-navigation",
      dependencies: [
        .byName(name: "Tauri")
      ],
      path: "Sources")
  ]
)
