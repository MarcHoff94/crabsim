//! Gives crabsim's program its icon and name on Windows, as Explorer, the taskbar and the Task
//! Manager show them (spec issue 478, F12). Elsewhere it does nothing.

fn main() {
    println!("cargo:rerun-if-changed=logo/crabsim.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut about = winresource::WindowsResource::new();
    about.set_icon("logo/crabsim.ico").set("ProductName", "crabsim").set("FileDescription", "crabsim").set("LegalCopyright", "");
    // Needs Windows' SDK, without which the program is the same but for its icon.
    if let Err(error) = about.compile() {
        println!("cargo:warning=crabsim-ui is built without its icon: {error}");
    }
}
