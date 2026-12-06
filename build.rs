//! Embeds the app icon and a version resource in the Windows executable, so Explorer and the
//! file associations (`DefaultIcon` = `"{exe}",0`) show it.

#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

#[cfg(windows)]
#[path = "src/icon.rs"]
#[allow(dead_code)]
mod icon;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/icon.rs");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        if let Err(e) = windows_resources() {
            // A build without the Windows SDK still works, only without the icon.
            println!("cargo:warning=no icon or version resource embedded: {e}");
        }
    }
}

#[cfg(windows)]
fn windows_resources() -> Result<(), Box<dyn std::error::Error>> {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").ok_or("OUT_DIR is not set")?);
    let ico = out.join("md-view.ico");
    std::fs::write(&ico, icon::ico())?;
    let mut res = winresource::WindowsResource::new();
    res.set_icon(&ico.to_string_lossy())
        .set("ProductName", "md-view")
        .set("FileDescription", "md-view")
        .set("InternalName", "md-view")
        .set("OriginalFilename", "md-view.exe");
    res.compile()?;
    Ok(())
}
