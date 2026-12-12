//! HackDesk's settings: what they hold, how they are read, and how they are stored.
//!
//! The settings file is the one the Electron app writes (`settings.json`), in the same format,
//! so switching between the two apps keeps every setting.
//!
//! - [`Settings`] (in `model`) holds every setting and its default.
//! - `parse` reads JSON: strictly before a save, or forgivingly from the file, where one damaged
//!   section falls back alone.
//! - [`HackmdAccounts`] and [`LocalVaults`] are the account and folder lists, with the changes
//!   the app makes to them.
//! - `shortcut` decides which keyboard shortcuts may be saved.
//! - [`Store`] reads and writes the file, keeps HackMD tokens encrypted, and never overwrites a
//!   damaged file; `recovery` asks the user what to do about one at startup.

mod accounts;
pub mod catalog;
mod json;
mod model;
mod parse;
pub mod recovery;
pub mod shortcut;
mod store;
mod token;
mod vaults;

pub use accounts::{Account, AccountLimitReached, HackmdAccounts};
pub use model::*;
pub use parse::is_safe_font_stack;
pub use store::{
    AccountSummaries, AccountSummary, CliConfigStatus, Problem, ProblemKind, QuickCaptureUpdate,
    SafeSettings, Store, StoreError, Update, VaultChange,
};
pub use token::TokenCipher;
pub use vaults::{LimitReached, LocalVaults, Vault, Workspace, WorkspaceChange};

/// Settings that cannot be read or saved, with a message for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invalid(pub String);

impl Invalid {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }

    pub(crate) fn expected(field: &str, kind: &str) -> Self {
        Self(format!("Invalid input: {field} must be a {kind}"))
    }
}

impl std::fmt::Display for Invalid {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Invalid {}
