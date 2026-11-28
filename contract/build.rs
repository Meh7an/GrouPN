use std::error::Error;

// protox parses the contract in Rust, so neither developers nor CI runners need a protoc binary.
// The code is generated at build time from `proto/`, so it can never be stale.
fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed=../proto");
    let descriptors = protox::compile(["groupn/agent/v1/agent.proto"], ["../proto"])?;
    // No TCP `AgentClient::connect(url)`: callers dial the pipe or socket through
    // `connect_with_connector`, and the constructor would clash with the `Connect` call.
    tonic_prost_build::configure()
        .build_transport(false)
        .compile_fds(descriptors)?;
    Ok(())
}
