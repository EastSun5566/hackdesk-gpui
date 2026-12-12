//! HackMD tokens are never written in plain text. The system keyring encrypts each one, and the
//! settings file keeps the result in an envelope: `{ "version": 1, "ciphertext": "<base64>" }`.
//!
//! The keyring is behind [`TokenCipher`], so tests can use a fake one.

use crate::store::StoreError;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

/// Encrypts and decrypts tokens with the system keyring.
pub trait TokenCipher {
    /// False when the keyring is locked, or only offers plain-text storage.
    fn is_available(&self) -> bool;
    /// `None` when encryption failed.
    fn encrypt(&self, token: &str) -> Option<Vec<u8>>;
    /// `None` when the bytes are not a token this keyring encrypted.
    fn decrypt(&self, ciphertext: &[u8]) -> Option<String>;
}

const UNAVAILABLE: &str = "Secure token storage is unavailable. Unlock your system keyring and try again.";
const NOT_PROTECTED: &str = "Could not protect the HackMD token. Your saved settings have not changed.";
const NOT_UNLOCKED: &str =
    "Could not unlock the saved HackMD token. Unlock your system keyring or reconnect in Settings.";

fn require(cipher: &impl TokenCipher) -> Result<(), StoreError> {
    if cipher.is_available() { Ok(()) } else { Err(StoreError::Token(UNAVAILABLE.into())) }
}

/// Encrypts a token into its envelope.
pub(crate) fn encrypt(cipher: &impl TokenCipher, token: &str) -> Result<Value, StoreError> {
    require(cipher)?;
    let bytes = cipher.encrypt(token).ok_or_else(|| StoreError::Token(NOT_PROTECTED.into()))?;
    Ok(json!({ "version": 1, "ciphertext": STANDARD.encode(bytes) }))
}

/// Opens an envelope. Any damage to it reads as a token that cannot be unlocked.
pub(crate) fn decrypt(cipher: &impl TokenCipher, envelope: &Value) -> Result<String, StoreError> {
    require(cipher)?;
    let ciphertext = envelope
        .as_object()
        .filter(|o| o.get("version").and_then(Value::as_f64) == Some(1.0))
        .and_then(|o| o.get("ciphertext"))
        .and_then(Value::as_str)
        .filter(|c| !c.is_empty());
    ciphertext
        .and_then(|c| STANDARD.decode(c).ok())
        .and_then(|bytes| cipher.decrypt(&bytes))
        .ok_or_else(|| StoreError::Token(NOT_UNLOCKED.into()))
}
