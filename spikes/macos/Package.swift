// swift-tools-version: 6.4

import PackageDescription

let swiftSettings: [SwiftSetting] = [
    .enableUpcomingFeature("ApproachableConcurrency"),
]

let package = Package(
    name: "SpikeClient",
    // grpc-swift-2 needs macOS 15.
    platforms: [.macOS(.v15)],
    products: [
        .library(
            name: "SpikeClient",
            targets: ["SpikeClient"]
        ),
        .executable(
            name: "spike-watch",
            targets: ["spike-watch"]
        ),
        .executable(
            name: "SpikeMenuBar",
            targets: ["SpikeMenuBar"]
        ),
    ],
    dependencies: [
        .package(url: "https://github.com/grpc/grpc-swift-2.git", from: "2.4.4"),
        .package(url: "https://github.com/grpc/grpc-swift-nio-transport.git", from: "2.13.3"),
        .package(url: "https://github.com/grpc/grpc-swift-protobuf.git", from: "2.5.0"),
        .package(url: "https://github.com/apple/swift-protobuf.git", from: "1.41.0"),
        .package(url: "https://github.com/orchetect/MenuBarExtraAccess.git", from: "1.3.1"),
    ],
    targets: [
        .target(
            name: "SpikeClient",
            dependencies: [
                .product(name: "GRPCCore", package: "grpc-swift-2"),
                .product(name: "GRPCNIOTransportHTTP2Posix", package: "grpc-swift-nio-transport"),
                .product(name: "GRPCProtobuf", package: "grpc-swift-protobuf"),
                .product(name: "SwiftProtobuf", package: "swift-protobuf"),
            ],
            swiftSettings: swiftSettings,
            plugins: [
                .plugin(name: "GRPCProtobufGenerator", package: "grpc-swift-protobuf"),
            ]
        ),
        .testTarget(
            name: "SpikeClientTests",
            dependencies: ["SpikeClient"],
            swiftSettings: swiftSettings
        ),
        .executableTarget(
            name: "spike-watch",
            dependencies: ["SpikeClient"],
            swiftSettings: swiftSettings
        ),
        .executableTarget(
            name: "SpikeMenuBar",
            dependencies: [
                "SpikeClient",
                .product(name: "MenuBarExtraAccess", package: "MenuBarExtraAccess"),
            ],
            swiftSettings: swiftSettings
        ),
    ]
)
