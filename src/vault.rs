// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/vault.rs
// Description: Master-password encryption for saved credentials.
//              Argon2id key derivation, XChaCha20-Poly1305 per field.
// ============================================================================

use argon2::Argon2;
use chacha20poly1305::aead::{Aead, KeyInit, OsRng, Payload, rand_core::RngCore};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};

const PREFIX: &str = "v1:";
const CHECK: &str = "norva-vault-check";

/// An unlocked vault. The derived key lives only as long as this value.
pub struct Vault {
    cipher: XChaCha20Poly1305,
}

impl Vault {
    fn derive(password: &str, salt: &[u8]) -> Option<Self> {
        let mut key = [0u8; 32];
        Argon2::default().hash_password_into(password.as_bytes(), salt, &mut key).ok()?;
        let cipher = XChaCha20Poly1305::new(&key.into());
        key.fill(0);
        Some(Self { cipher })
    }

    /// Creates a new vault, returning the salt and verifier to persist.
    pub fn create(password: &str) -> Option<(Self, Vec<u8>, String)> {
        let mut salt = [0u8; 16];
        OsRng.fill_bytes(&mut salt);
        let vault = Self::derive(password, &salt)?;
        let verifier = vault.seal(CHECK, CHECK)?;
        Some((vault, salt.to_vec(), verifier))
    }

    /// Unlocks an existing vault; `None` if the password is wrong.
    pub fn open(password: &str, salt: &[u8], verifier: &str) -> Option<Self> {
        let vault = Self::derive(password, salt)?;
        (vault.open_field(verifier, CHECK)?.as_str() == CHECK).then_some(vault)
    }

    /// Encrypts `plain`, bound to `context` so ciphertexts cannot be swapped between rows.
    pub fn seal(&self, plain: &str, context: &str) -> Option<String> {
        let mut nonce = [0u8; 24];
        OsRng.fill_bytes(&mut nonce);
        let sealed = self
            .cipher
            .encrypt(XNonce::from_slice(&nonce), Payload { msg: plain.as_bytes(), aad: context.as_bytes() })
            .ok()?;
        let mut out = String::from(PREFIX);
        for b in nonce.iter().chain(sealed.iter()) {
            out.push_str(&format!("{b:02x}"));
        }
        Some(out)
    }

    pub fn open_field(&self, sealed: &str, context: &str) -> Option<String> {
        let hex = sealed.strip_prefix(PREFIX)?.as_bytes();
        if hex.len() % 2 != 0 {
            return None;
        }
        let bytes = hex
            .chunks(2)
            .map(|p| u8::from_str_radix(std::str::from_utf8(p).ok()?, 16).ok())
            .collect::<Option<Vec<u8>>>()?;
        if bytes.len() < 24 {
            return None;
        }
        let (nonce, body) = bytes.split_at(24);
        let plain = self
            .cipher
            .decrypt(XNonce::from_slice(nonce), Payload { msg: body, aad: context.as_bytes() })
            .ok()?;
        String::from_utf8(plain).ok()
    }

    pub fn is_sealed(value: &str) -> bool {
        value.starts_with(PREFIX)
    }

    /// The binding context for a credential row.
    pub fn context(domain: &str, username: &str) -> String {
        format!("{domain}\0{username}")
    }
}
