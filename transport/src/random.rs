/// Fills `out` from the operating system's randomness through aws-lc.
///
/// # Panics
/// aws-lc's generator aborts the process instead of failing, so `fill` never returns an error.
pub(crate) fn fill(out: &mut [u8]) {
    aws_lc_rs::rand::fill(out).expect("aws-lc's random generator does not fail");
}

/// A uniform value in `0..bound`, from two random bytes; `bound` is far below 2^16, so the
/// bias is negligible for padding lengths.
pub(crate) fn below(bound: u16) -> u16 {
    let mut bytes = [0; 2];
    fill(&mut bytes);
    u16::from_be_bytes(bytes) % bound
}
