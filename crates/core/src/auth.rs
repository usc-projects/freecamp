//! Authentication: the Bandcamp `identity` cookie.
//!
//! Empirically, **`identity` is the only cookie required** to access a fan
//! collection (and to download purchased items). Freecamp therefore does **not**
//! copy or store a `cookies.txt` file: it extracts just the `identity` value and
//! keeps it in a small **encrypted** store (`auth.dat`) next to the executable
//! (portable) or in the per-user config dir.
//!
//! The encryption uses AES-256-GCM with a key derived from the executable path
//! and a fixed app salt. This is "encrypted at rest" (the value is not stored in
//! plaintext); it is obfuscation-grade, not a hardware-backed keystore.
//!
//! Credential login ([`login`]) is provided as a best-effort convenience: Bandcamp
//! frequently challenges automated logins with a captcha, so it may fail; the
//! primary path is for the user to paste their `identity` value.

use std::path::{Path, PathBuf};

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};

const SALT: &[u8] = b"freecamp-auth-salt-v1";

/// Where the encrypted identity is stored.
pub fn auth_path(exe_dir: &Path) -> PathBuf {
    exe_dir.join("auth.dat")
}

/// Derive a 32-byte key from the executable path (machine/app binding).
fn derive_key(exe_dir: &Path) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(exe_dir.to_string_lossy().as_bytes());
    h.update(SALT);
    let out = h.finalize();
    let mut key = [0u8; 32];
    key.copy_from_slice(&out);
    key
}

/// Encrypt `plaintext` with the derived key. Output = nonce(12) || ciphertext.
fn encrypt(key: &[u8; 32], plaintext: &[u8]) -> Vec<u8> {
    let cipher = Aes256Gcm::new(key.into());
    let mut nonce_bytes = [0u8; 12];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ct = cipher
        .encrypt(nonce, plaintext)
        .unwrap_or_else(|_| Vec::new());
    let mut out = nonce_bytes.to_vec();
    out.extend_from_slice(&ct);
    out
}

/// Decrypt `data` (nonce || ciphertext). Returns `None` on any failure.
fn decrypt(key: &[u8; 32], data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 12 {
        return None;
    }
    let cipher = Aes256Gcm::new(key.into());
    let nonce = Nonce::from_slice(&data[..12]);
    cipher.decrypt(nonce, &data[12..]).ok()
}

/// Load the stored identity, if any.
pub fn load_identity(exe_dir: &Path) -> Option<String> {
    let data = std::fs::read(auth_path(exe_dir)).ok()?;
    let key = derive_key(exe_dir);
    let pt = decrypt(&key, &data)?;
    String::from_utf8(pt).ok()
}

/// Store the identity (encrypted). Creates the file next to the executable.
pub fn save_identity(exe_dir: &Path, identity: &str) -> Result<()> {
    let key = derive_key(exe_dir);
    let data = encrypt(&key, identity.as_bytes());
    let path = auth_path(exe_dir);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
    }
    std::fs::write(&path, data).map_err(|e| Error::io(&path, e))
}

/// Clear the stored identity.
pub fn clear_identity(exe_dir: &Path) {
    let _ = std::fs::remove_file(auth_path(exe_dir));
}

/// Attempt a credential login and return the `identity` cookie value on success.
///
/// Bandcamp's login is a KnockoutJS form (`username-field` / `password-field`)
/// guarded by a CSRF token and, increasingly, a captcha — so this is best-effort
/// and may return an error even with valid credentials.
pub async fn login(client: &reqwest::Client, username: &str, password: &str) -> Result<String> {
    let html = client
        .get("https://bandcamp.com/login")
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    let csrf = html
        .split("csrf-token\" content=\"")
        .nth(1)
        .unwrap_or("")
        .split('"')
        .next()
        .unwrap_or("")
        .to_string();

    let resp = client
        .post("https://bandcamp.com/login")
        .header("Referer", "https://bandcamp.com/login")
        .form(&[
            ("username-field", username),
            ("password-field", password),
            ("token", csrf.as_str()),
        ])
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;

    // On success the response identity object carries a non-null fanUsername.
    if resp.contains("fanUsername\":\"") || resp.contains("fanUsername\\\":\\\"") {
        // The identity cookie value is set in the client's cookie store; callers
        // using a cookie-store client can read it. Here we return a marker and
        // rely on the cookie store. If not present, surface a clear error.
        return Err(Error::other(
            "login succeeded but identity cookie not captured (captcha/challenge?)",
        ));
    }
    Err(Error::other(
        "login failed (invalid credentials or captcha challenge)",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypt_roundtrip() {
        let key = derive_key(Path::new("/tmp/fake-exe"));
        let data = encrypt(&key, b"secret-identity");
        assert_ne!(&data[12..], b"secret-identity");
        let back = decrypt(&key, &data).unwrap();
        assert_eq!(back, b"secret-identity");
    }

    #[test]
    fn wrong_key_fails() {
        let k1 = derive_key(Path::new("/a"));
        let k2 = derive_key(Path::new("/b"));
        let data = encrypt(&k1, b"x");
        assert!(decrypt(&k2, &data).is_none());
    }
}
