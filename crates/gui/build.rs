//! Embed the Freecamp icon and version metadata into the Windows executable.
fn main() {
    println!("cargo:rerun-if-changed=../../assets/icons/freecamp_logo.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icons/freecamp_logo.ico");
        res.set("FileDescription", "Freecamp — Bandcamp downloader (GUI)");
        res.set("ProductName", "Freecamp");
        res.compile().expect("embed Windows icon resource");
    }
}
