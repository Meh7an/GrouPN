// swift-tools-version: 6.2
// 6.2 is MenuBarExtraAccess's tools version and older than the CI runner's Xcode 26 Swift, so
// CI and a Mac with Xcode 27 both build this package.

import PackageDescription

let package = Package(
    name: "GrouPN",
    // grpc-swift-2 needs macOS 15.
    platforms: [.macOS(.v15)],
    dependencies: [
        .package(path: "../AgentContract"),
        .package(url: "https://github.com/grpc/grpc-swift-2.git", from: "2.4.4"),
        .package(url: "https://github.com/grpc/grpc-swift-nio-transport.git", from: "2.13.3"),
        .package(url: "https://github.com/apple/swift-protobuf.git", from: "1.41.0"),
        .package(url: "https://github.com/orchetect/MenuBarExtraAccess.git", from: "1.3.1"),
    ],
    targets: [
        // The app's state: the agent client and the view models, with no SwiftUI, so tests
        // can drive it.
        .target(
            name: "GrouPNCore",
            dependencies: [
                .product(name: "AgentContract", package: "AgentContract"),
                .product(name: "GRPCCore", package: "grpc-swift-2"),
                .product(name: "GRPCNIOTransportHTTP2Posix", package: "grpc-swift-nio-transport"),
                .product(name: "SwiftProtobuf", package: "swift-protobuf"),
            ],
            swiftSettings: [
                .enableUpcomingFeature("ApproachableConcurrency"),
            ],
        ),
        // The menu-bar app; make-app.sh wraps it in GrouPN.app.
        .executableTarget(
            name: "GrouPN",
            dependencies: [
                .target(name: "GrouPNCore"),
                .product(name: "AgentContract", package: "AgentContract"),
                .product(name: "MenuBarExtraAccess", package: "MenuBarExtraAccess"),
            ],
            swiftSettings: [
                .enableUpcomingFeature("ApproachableConcurrency"),
            ],
        ),
        .testTarget(
            name: "GrouPNTests",
            dependencies: [
                "GrouPNCore",
                .product(name: "AgentContract", package: "AgentContract"),
                .product(name: "SwiftProtobuf", package: "swift-protobuf"),
            ],
            swiftSettings: [
                .enableUpcomingFeature("ApproachableConcurrency"),
            ],
        ),
    ]
)
