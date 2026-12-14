//! The HackMD account: where its API token comes from, and the client that uses it.
//!
//! This prototype only reads a token; it never saves one. It takes the first of:
//! 1. the `HACKMD_API_TOKEN` environment variable, as hackmd-cli reads it;
//! 2. hackmd-cli's configuration file, `~/.hackmd/config.json`.
//!
//! The token HackDesk keeps in its own settings is encrypted with the system keyring, which this
//! port does not support yet, so it is not read. Settings › HackMD says which source was used.
//!
//! The client is `hackdesk-hackmd`'s [`HackmdService`], re-exported here with its types.

use crate::settings::{NoKeyring, Store};
pub use hackdesk_hackmd::*;
use std::path::Path;
use std::sync::Arc;

/// The environment variable hackmd-cli reads its token from.
pub const TOKEN_VAR: &str = "HACKMD_API_TOKEN";

/// Where the token came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenOrigin {
    Env,
    Cli,
}

impl TokenOrigin {
    pub fn label(self) -> &'static str {
        match self {
            TokenOrigin::Env => "the HACKMD_API_TOKEN environment variable",
            TokenOrigin::Cli => "hackmd-cli (~/.hackmd/config.json)",
        }
    }
}

/// The token to use: `env`, the value of [`TOKEN_VAR`], unless it is blank, or else
/// hackmd-cli's token in `home`.
///
/// ```
/// use hackdesk_gpui::hackmd::{find_token, TokenOrigin};
/// let home = std::env::temp_dir().join("no-such-home");
/// assert_eq!(find_token(&home, Some(" abc ")), Some(("abc".into(), TokenOrigin::Env)));
/// assert_eq!(find_token(&home, Some("  ")), None);
/// ```
pub fn find_token(home: &Path, env: Option<&str>) -> Option<(String, TokenOrigin)> {
    if let Some(token) = env.map(str::trim).filter(|t| !t.is_empty()) {
        return Some((token.to_owned(), TokenOrigin::Env));
    }
    let token = Store::new(home, NoKeyring).read_cli_token().ok()?;
    Some((token, TokenOrigin::Cli))
}

/// A HackMD client with its token, and where the token came from.
pub struct Account {
    pub service: Arc<HackmdService>,
    pub origin: TokenOrigin,
}

impl Account {
    /// A client that sends `token` over `transport`. Tests pass a fake transport.
    pub fn new(transport: Arc<dyn Transport>, token: String, origin: TokenOrigin) -> Self {
        let service = HackmdService::new(transport, move || Ok(token.clone()), Options::default());
        Self { service: Arc::new(service), origin }
    }

    /// The account for the token found in the environment or in hackmd-cli's file, if any.
    pub fn connect(home: &Path) -> Option<Self> {
        let env = std::env::var(TOKEN_VAR).ok();
        let (token, origin) = find_token(home, env.as_deref())?;
        Some(Self::new(Arc::new(UreqTransport::default()), token, origin))
    }
}

/// What the sidebar shows: the Local Vault folder, or a HackMD workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Workspace {
    Local,
    /// My Workspace (`team: None`) or a team, by path.
    Hackmd {
        team: Option<String>,
        name: String,
    },
}

impl Workspace {
    pub fn personal() -> Self {
        Workspace::Hackmd { team: None, name: "My Workspace".into() }
    }

    pub fn name(&self) -> &str {
        match self {
            Workspace::Local => "Local Vault",
            Workspace::Hackmd { name, .. } => name,
        }
    }

    pub fn is_hackmd(&self) -> bool {
        matches!(self, Workspace::Hackmd { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_environment_wins_over_hackmd_cli() {
        let home = tempfile::tempdir().unwrap();
        let cli = home.path().join(".hackmd");
        std::fs::create_dir_all(&cli).unwrap();
        std::fs::write(cli.join("config.json"), r#"{"accessToken":"from-cli"}"#).unwrap();
        assert_eq!(find_token(home.path(), Some("from-env")), Some(("from-env".into(), TokenOrigin::Env)));
        assert_eq!(find_token(home.path(), None), Some(("from-cli".into(), TokenOrigin::Cli)));
        assert_eq!(find_token(home.path(), Some(" ")), Some(("from-cli".into(), TokenOrigin::Cli)));
    }
}
