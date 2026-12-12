//! Gives `groupn-keeper.exe` the crate's version as its file version. The MSI replaces a
//! versioned file only for a higher version, so the keeper, and the adapters it holds, stay
//! through every upgrade that does not raise it.

fn main() {
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource
            .set("FileDescription", "GrouPN Keeper")
            .set("ProductName", "GrouPN");
        resource
            .compile_for("groupn-keeper")
            .expect("compiling the keeper's version resource failed");
    }
}
