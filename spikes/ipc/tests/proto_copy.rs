//! SwiftPM cannot read sources outside a package, so the Swift client keeps its own copy of
//! the contract. This test fails when the two drift apart.

#[test]
fn test_proto_swift_copy_matches_rust_contract() {
    assert_eq!(
        include_str!("../../macos/Sources/SpikeClient/spike.proto"),
        include_str!("../proto/spike.proto"),
        "copy spikes/ipc/proto/spike.proto to spikes/macos/Sources/SpikeClient/"
    );
}
