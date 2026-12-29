// swift-tools-version: 6.2

import PackageDescription

// What the app and its VPN extension share. `build-core.sh` makes the core's library and its Swift
// interface first; neither is in git.
let package = Package(
    name: "GrouPNKit",
    platforms: [.iOS(.v26)],
    products: [
        .library(name: "GrouPNKit", targets: ["GrouPNKit", "MobileCore"]),
    ],
    targets: [
        .binaryTarget(name: "MobileCoreFFI", path: "Core/MobileCoreFFI.xcframework"),
        .target(
            name: "MobileCore",
            dependencies: ["MobileCoreFFI"],
            swiftSettings: [.swiftLanguageMode(.v5)],
            linkerSettings: [
                .linkedFramework("Security"),
                .linkedFramework("SystemConfiguration"),
                .linkedLibrary("resolv"),
            ]
        ),
        .target(name: "GrouPNKit", dependencies: ["MobileCore"]),
        .testTarget(name: "GrouPNKitTests", dependencies: ["GrouPNKit"]),
    ]
)
