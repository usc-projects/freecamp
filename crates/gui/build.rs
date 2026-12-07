//! Embed the Freecamp icon and version metadata into the Windows executable.
fn main() {
    println!("cargo:rerun-if-changed=../../assets/icons/freecamp_logo.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icons/freecamp_logo.ico");
        res.set("FileDescription", "Freecamp — Bandcamp downloader (GUI)");
        res.set("ProductName", "Freecamp");
        let version =
            std::fs::read_to_string("../../VERSION").unwrap_or_else(|_| "0.0.0.0".to_string());
        let version = version.trim();
        res.set("FileVersion", version);
        res.set("ProductVersion", version);
        res.compile().expect("embed Windows icon resource");
    }
}
