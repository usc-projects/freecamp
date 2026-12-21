//! ZIP archive handling.
//!
//! Free (name-your-price) downloads and album downloads arrive as ZIP files.
//! Freecamp unpacks them into the destination directory, preserving paths and
//! skipping the macOS `__MACOSX` cruft and stray metadata files.

use std::io::{Read, Seek};
use std::path::Path;

use crate::error::{Error, Result};

/// Unpack the ZIP at `zip_path` into `dest_dir`.
///
/// Returns the list of extracted file paths. The archive is left in place; the
/// caller decides whether to delete it.
pub fn unpack(zip_path: &Path, dest_dir: &Path) -> Result<Vec<std::path::PathBuf>> {
    let file = std::fs::File::open(zip_path).map_err(|e| Error::io(zip_path, e))?;
    unpack_reader(file, dest_dir)
}

/// Unpack a ZIP from any reader.
pub fn unpack_reader<R: Read + Seek>(
    reader: R,
    dest_dir: &Path,
) -> Result<Vec<std::path::PathBuf>> {
    let mut zip =
        zip::ZipArchive::new(reader).map_err(|e| Error::other(format!("invalid zip: {e}")))?;
    std::fs::create_dir_all(dest_dir).map_err(|e| Error::io(dest_dir, e))?;

    let mut out = Vec::new();
    for i in 0..zip.len() {
        let mut entry = zip
            .by_index(i)
            .map_err(|e| Error::other(format!("zip entry: {e}")))?;
        let name = entry
            .name()
            .map_err(|e| Error::other(format!("zip entry name: {e}")))?;

        // Skip junk.
        if name.starts_with("__MACOSX/")
            || name.contains("/__MACOSX/")
            || name.ends_with(".DS_Store")
            || name == "Thumbs.db"
        {
            continue;
        }

        let is_dir = entry.is_dir();
        // Sanitise the path to avoid zip-slip.
        let rel = match safe_join(dest_dir, &name) {
            Some(p) => p,
            None => continue,
        };

        if is_dir {
            std::fs::create_dir_all(&rel).map_err(|e| Error::io(&rel, e))?;
            continue;
        }

        if let Some(parent) = rel.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        let mut f = std::fs::File::create(&rel).map_err(|e| Error::io(&rel, e))?;
        std::io::copy(&mut entry, &mut f).map_err(|e| Error::io(&rel, e))?;
        out.push(rel);
    }
    Ok(out)
}

/// Join `name` under `base`, rejecting path traversal and sanitising components.
fn safe_join(base: &Path, name: &str) -> Option<std::path::PathBuf> {
    let mut p = base.to_path_buf();
    for comp in Path::new(name).components() {
        use std::path::Component;
        match comp {
            Component::Normal(c) => {
                let safe_c = crate::sanitize::sanitize_filename(&c.to_string_lossy());
                p.push(safe_c);
            }
            Component::CurDir => {}
            _ => return None, // reject ParentDir, RootDir, Prefix
        }
    }
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    #[test]
    fn safe_join_rejects_traversal() {
        let base = Path::new("/tmp/x");
        assert!(safe_join(base, "../etc/passwd").is_none());
        assert!(safe_join(base, "a/b/c.txt").is_some());
        let joined = safe_join(base, "a/bad:name?.txt").unwrap();
        assert!(joined.ends_with("a/bad_name_.txt"));
    }

    #[test]
    fn unpacks_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("a.zip");
        let bytes = make_zip(&[("hello.txt", b"hi there")]);
        std::fs::write(&zip_path, bytes).unwrap();

        let out_dir = dir.path().join("out");
        let files = unpack(&zip_path, &out_dir).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read_to_string(&files[0]).unwrap(), "hi there");
    }

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default();
            for (name, data) in entries {
                w.start_file(*name, opts).unwrap();
                w.write_all(data).unwrap();
            }
            w.finish().unwrap();
        }
        buf.into_inner()
    }
}
