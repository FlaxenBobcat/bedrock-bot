//! Gives the programs their icon and name on Windows.

#[cfg(windows)]
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os != "windows") {
        return; // built here for another system
    }
    println!("cargo::rerun-if-changed=assets/windows/icon.ico");
    println!("cargo::rerun-if-changed=assets/windows/manifest.xml");
    winresource::WindowsResource::new()
        .set_icon("assets/windows/icon.ico")
        .set_manifest_file("assets/windows/manifest.xml")
        .set("ProductName", "Bot Console")
        .set("FileDescription", "Bot Console")
        .compile()
        .expect("the icon goes into the programs");
}

#[cfg(not(windows))]
fn main() {}
