//! Gives the program its icon, its version details and the manifest that keeps it sharp on every screen.

fn main() {
    println!("cargo:rerun-if-changed=src/app.ico");
    println!("cargo:rerun-if-changed=src/app.manifest");
    winresource::WindowsResource::new()
        .set_icon("src/app.ico")
        .set_manifest_file("src/app.manifest")
        .set("ProductName", "PC Tune-Up")
        .set("FileDescription", "PC Tune-Up")
        .set("OriginalFilename", "PC Tune-Up.exe")
        .compile()
        .expect("the Windows resource compiler should be installed with the Windows SDK");
}
