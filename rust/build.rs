//! Gives the programs their icon and name on Windows.

#[cfg(windows)]
fn main() {
    println!("cargo::rerun-if-changed=app/icon.ico");
    println!("cargo::rerun-if-changed=app/manifest.xml");
    winresource::WindowsResource::new()
        .set_icon("app/icon.ico")
        .set_manifest_file("app/manifest.xml")
        .set("ProductName", "Bot Console")
        .set("FileDescription", "Bot Console")
        .compile()
        .expect("the icon goes into the programs");
}

#[cfg(not(windows))]
fn main() {}
