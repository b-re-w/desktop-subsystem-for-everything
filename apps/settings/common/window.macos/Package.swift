// swift-tools-version:5.9
// The licence screen of the settings apps for macOS: the works that a product is made from, whose they
// are, and their licences in full. The settings app of each repository has this package by its path.
import PackageDescription

let package = Package(
    name: "window.macos",
    platforms: [.macOS(.v13)],
    products: [.library(name: "Licences", targets: ["Licences", "LicencesCore"])],
    targets: [
        // What the screen shows, without a window.
        .target(name: "LicencesCore"),
        .target(name: "Licences", dependencies: ["LicencesCore"]),
        .testTarget(name: "LicencesCoreTests", dependencies: ["LicencesCore"]),
    ]
)
