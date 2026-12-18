// swift-tools-version: 6.1
// 6.1 is the oldest tools version the grpc packages take, so the CI runner's Xcode 26 and a Mac
// with Xcode 27 both build this package.

import PackageDescription

let package = Package(
    name: "AgentContract",
    // grpc-swift-2 needs macOS 15.
    platforms: [.macOS(.v15)],
    products: [
        .library(
            name: "AgentContract",
            targets: ["AgentContract"]
        ),
    ],
    dependencies: [
        .package(url: "https://github.com/grpc/grpc-swift-2.git", from: "2.4.4"),
        .package(url: "https://github.com/grpc/grpc-swift-protobuf.git", from: "2.5.0"),
        .package(url: "https://github.com/apple/swift-protobuf.git", from: "1.41.0"),
    ],
    targets: [
        .target(
            name: "AgentContract",
            dependencies: [
                .product(name: "GRPCCore", package: "grpc-swift-2"),
                .product(name: "GRPCProtobuf", package: "grpc-swift-protobuf"),
                .product(name: "SwiftProtobuf", package: "swift-protobuf"),
            ],
            // The proto is generate.sh's input; its output in Generated/ is checked in, because a
            // build plugin builds protoc from source on every CI run.
            exclude: ["groupn"],
            swiftSettings: [
                .enableUpcomingFeature("ApproachableConcurrency"),
            ]
        ),
        .testTarget(
            name: "AgentContractTests",
            dependencies: [
                "AgentContract",
                .product(name: "SwiftProtobuf", package: "swift-protobuf"),
            ],
            swiftSettings: [
                .enableUpcomingFeature("ApproachableConcurrency"),
            ],
        ),
    ]
)
