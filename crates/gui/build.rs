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
        res.set("LegalCopyright", "USC Projects");
        let parts: Vec<u64> = version
            .split('.')
            .map(|p| p.parse::<u64>().unwrap_or(0))
            .collect();
        let numeric = (parts.first().copied().unwrap_or(0) << 48)
            | (parts.get(1).copied().unwrap_or(0) << 32)
            | (parts.get(2).copied().unwrap_or(0) << 16)
            | parts.get(3).copied().unwrap_or(0);
        res.set_version_info(winresource::VersionInfo::FILEVERSION, numeric);
        res.set_version_info(winresource::VersionInfo::PRODUCTVERSION, numeric);
        res.compile().expect("embed Windows icon resource");
    }
}
