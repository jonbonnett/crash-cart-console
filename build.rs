//! Windows only: puts the app's icon, version details and manifest into the .exe, so it shows
//! its own icon in File Explorer and the taskbar and is a single file with nothing to install.
//! Other systems need nothing here.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=packaging/windows/icon.ico");
    println!("cargo:rerun-if-changed=packaging/windows/app.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let version = env!("CARGO_PKG_VERSION");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("packaging/windows/icon.ico")
        .set_manifest_file("packaging/windows/app.manifest")
        .set("ProductName", "Crash Cart Console")
        .set("FileDescription", "Crash Cart Console")
        .set("InternalName", "crash-cart-console")
        .set("OriginalFilename", "CrashCartConsole.exe")
        .set("ProductVersion", version)
        .set("FileVersion", version);
    if let Err(e) = res.compile() {
        // Still build without them (e.g. no resource compiler), but say so.
        println!("cargo:warning=Windows resources not added: {e}");
    }
}
