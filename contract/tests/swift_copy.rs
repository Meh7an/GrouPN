//! SwiftPM cannot read files outside a package, so the Swift package keeps its own copy of the
//! contract, which its build plugin compiles. This test fails when the copy is stale.

#[test]
fn test_swift_package_copy_matches_the_contract() {
    assert_eq!(
        include_str!(
            "../../apps/macos/AgentContract/Sources/AgentContract/groupn/agent/v1/agent.proto"
        ),
        include_str!("../../proto/groupn/agent/v1/agent.proto"),
        "copy proto/groupn/agent/v1/agent.proto to \
         apps/macos/AgentContract/Sources/AgentContract/groupn/agent/v1/"
    );
}
