// swift-tools-version:5.9
// DSX Settings for macOS: every system DSX runs, its ports at localhost and its shared folders.
// It runs the subsystems' own programs, which list their systems and make each change.
import PackageDescription

let package = Package(
    name: "DsxSettings",
    platforms: [.macOS(.v13)],
    dependencies: [
        // The licence screen, which the settings apps of every repository share.
        .package(path: "../common/window.macos")
    ],
    targets: [
        // Everything the window shows and asks for, without a window.
        .target(name: "DsxSettingsCore", dependencies: [.product(name: "Licences", package: "window.macos")]),
        .executableTarget(
            name: "DsxSettings",
            dependencies: ["DsxSettingsCore", .product(name: "Licences", package: "window.macos")]),
        .testTarget(name: "DsxSettingsCoreTests", dependencies: ["DsxSettingsCore"]),
    ]
)
