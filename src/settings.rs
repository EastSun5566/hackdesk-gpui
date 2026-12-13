//! The app's settings: HackDesk's settings file (`~/.hackdesk/settings.json`), read and saved
//! through [`hackdesk_settings::Store`].
//!
//! HackMD tokens are not supported yet: [`NoKeyring`] says secure storage is unavailable, so the
//! store refuses to save a token, and reads a saved one as locked.

pub use hackdesk_settings::*;
use std::path::Path;

/// A keyring that is never available. A real one comes with the HackMD workspace.
pub struct NoKeyring;

impl TokenCipher for NoKeyring {
    fn is_available(&self) -> bool {
        false
    }

    fn encrypt(&self, _: &str) -> Option<Vec<u8>> {
        None
    }

    fn decrypt(&self, _: &[u8]) -> Option<String> {
        None
    }
}

/// The settings file, and what was last read from or saved to it.
pub struct AppSettings {
    store: Store<NoKeyring>,
    saved: SafeSettings,
}

impl AppSettings {
    /// Reads the settings in `home`. A missing file reads as the defaults.
    pub fn open(home: &Path) -> Result<Self, StoreError> {
        let mut store = Store::new(home, NoKeyring);
        let saved = store.safe_settings()?;
        Ok(Self { store, saved })
    }

    pub fn saved(&self) -> &SafeSettings {
        &self.saved
    }

    /// Saves a change, and returns the settings as saved.
    pub fn update(&mut self, update: Update) -> Result<&SafeSettings, StoreError> {
        self.saved = self.store.update(update)?;
        Ok(&self.saved)
    }
}
