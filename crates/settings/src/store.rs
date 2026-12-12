//! The settings file on disk: `~/.hackdesk/settings.json`, shared with the Electron app.
//!
//! [`Store`] reads, migrates and writes it. Ported from HackDesk's
//! `electron/src/main/settings.ts`. What it guarantees:
//!
//! - **Writes are atomic.** A save goes to a temporary file (mode 0600), is flushed, then renamed
//!   over the old file, so a crash never leaves half a file.
//! - **A damaged file is never overwritten.** Reads and updates fail on it; only
//!   [`Store::reset_damaged`], after the user confirms, moves it aside and writes defaults.
//! - **Tokens are only stored encrypted**, by account id, in `hackmdAccountTokensEncrypted`.
//!   Older files are migrated: a plain-text `hackmdApiToken` is encrypted on the next read, and a
//!   single `hackmdApiTokenEncrypted` becomes one unnamed account. If the keyring is locked, the
//!   old token stays where it is, and the error says so, so no token is ever lost.
//! - **One operation at a time.** Every method takes `&mut self`; share a store behind a mutex.
//!
//! Tokens the Electron app encrypted use its own keyring entry, so this app may not be able to
//! unlock them. They then read as "could not unlock", and the user reconnects.

use crate::token::{self, TokenCipher};
use crate::{
    Account, AgentBridge, Ai, Appearance, Dictation, Editor, HackmdAccounts, Invalid, KeyboardNavigation,
    LocalVaults, Offline, Onboarding, QuickCapture, Settings, WorkspaceChange, WorkspaceNavigation,
};
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[cfg(test)]
mod tests;

const LEGACY_TOKEN_ERROR: &str = "Your saved HackMD token could not be protected. Unlock your system keyring and try again, or disconnect HackMD.";
const NO_CLI_TOKEN: &str = "No hackmd-cli token was found. Paste a HackMD API token manually.";
const NOT_CONFIGURED: &str = "HackMD API token is not configured. Please add it in Settings.";

/// Encrypted tokens by account id, as stored.
type Tokens = Map<String, Value>;

#[derive(Debug)]
pub enum StoreError {
    /// The file could not be read or written.
    Io(io::Error),
    /// The file, or an update, holds invalid settings.
    Invalid(Invalid),
    /// A HackMD token could not be stored, unlocked or found.
    Token(String),
    /// A damaged file could not be reset; the message says where the file is now.
    Reset(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Io(e) => e.fmt(f),
            Self::Invalid(e) => e.fmt(f),
            Self::Token(m) | Self::Reset(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<io::Error> for StoreError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<Invalid> for StoreError {
    fn from(e: Invalid) -> Self {
        Self::Invalid(e)
    }
}

/// A settings file that exists but cannot be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub kind: ProblemKind,
    pub message: String,
    pub path: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProblemKind {
    /// It is not valid JSON, or not a JSON object.
    Invalid,
    /// It could not be read at all, for example because it is a folder.
    Unreadable,
}

/// A change to settings. Fields left as `None` keep their saved values.
#[derive(Clone, Debug, Default)]
pub struct Update {
    pub title: Option<String>,
    pub appearance: Option<Appearance>,
    pub editor: Option<Editor>,
    pub shortcuts: Option<BTreeMap<String, String>>,
    pub onboarding: Option<Onboarding>,
    pub workspace_navigation: Option<WorkspaceNavigation>,
    pub keyboard_navigation: Option<KeyboardNavigation>,
    pub ai: Option<Ai>,
    pub dictation: Option<Dictation>,
    pub offline: Option<Offline>,
    pub agent_bridge: Option<AgentBridge>,
    pub app_icon: Option<String>,
    /// Each Quick Hack setting saves on its own.
    pub quick_capture: QuickCaptureUpdate,
    /// Saves a token for the active account; an empty one disconnects it.
    pub hackmd_api_token: Option<String>,
    /// Labels a newly connected account; also renames the active one when replacing its token.
    pub hackmd_account_label: Option<String>,
    /// Connects the token as a new account instead of replacing the active one.
    pub hackmd_add_account: bool,
    /// Switches the active account; an unknown id keeps the current one.
    pub hackmd_active_account_id: Option<String>,
    /// Forgets one account and its token.
    pub hackmd_remove_account_id: Option<String>,
    pub vault: Option<VaultChange>,
}

#[derive(Clone, Debug, Default)]
pub struct QuickCaptureUpdate {
    pub keep_open: Option<bool>,
    pub pin_shortcut: Option<String>,
    pub toggle_shortcut: Option<String>,
}

/// A change to the Local Vault folders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VaultChange {
    /// Adds a chosen folder and opens it; a known folder is only opened.
    Choose(String),
    /// Forgets the open folder and opens the first remaining one.
    ForgetActive,
    /// Opens a known folder; an unknown id changes nothing.
    Activate(String),
    /// Forgets a folder, opening the first remaining one if it was open.
    Remove(String),
    Workspace(WorkspaceChange),
}

/// What the UI may see of the settings: everything except tokens.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SafeSettings {
    pub title: String,
    pub appearance: Appearance,
    pub editor: Editor,
    pub shortcuts: BTreeMap<String, String>,
    pub keyboard_navigation: KeyboardNavigation,
    pub workspace_navigation: WorkspaceNavigation,
    pub ai: Ai,
    pub dictation: Dictation,
    pub offline: Offline,
    pub agent_bridge: AgentBridge,
    pub quick_capture: QuickCapture,
    pub app_icon: String,
    pub has_hackmd_api_token: bool,
    pub hackmd_accounts: AccountSummaries,
    /// Why the saved token cannot be used right now, if it cannot.
    pub hackmd_token_storage_error: Option<String>,
    /// False for a first run, or a file from before appearance settings existed.
    pub has_appearance_settings: bool,
    pub has_local_vault: bool,
    pub local_vault: LocalVaults,
    pub hackmd_cli_config: CliConfigStatus,
    pub onboarding: Onboarding,
    /// No folder, no token, and the user has not postponed connecting.
    pub should_show_hackmd_onboarding: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSummaries {
    pub accounts: Vec<AccountSummary>,
    pub active_account_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSummary {
    pub id: String,
    pub label: String,
    pub has_token: bool,
}

/// What the hackmd-cli configuration (`~/.hackmd/config.json`) offers, without its token.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliConfigStatus {
    pub has_access_token: bool,
    pub has_custom_endpoint: bool,
}

/// Settings as read from the file, with what lives next to them.
struct Stored {
    settings: Settings,
    has_appearance: bool,
    tokens: Tokens,
    token_error: Option<String>,
}

/// The file as written: the settings, then the encrypted tokens.
#[derive(Serialize)]
struct File<'a> {
    #[serde(flatten)]
    settings: &'a Settings,
    #[serde(rename = "hackmdAccountTokensEncrypted", skip_serializing_if = "Map::is_empty")]
    tokens: &'a Tokens,
}

pub struct Store<C> {
    root: PathBuf,
    path: PathBuf,
    cli_config: PathBuf,
    cipher: C,
    #[cfg(test)]
    faults: tests::Faults,
}

impl<C: TokenCipher> Store<C> {
    /// The store in the user's home folder, as HackDesk uses it.
    pub fn new(home: &Path, cipher: C) -> Self {
        let root = home.join(".hackdesk");
        Self {
            path: root.join("settings.json"),
            root,
            cli_config: home.join(".hackmd").join("config.json"),
            cipher,
            #[cfg(test)]
            faults: tests::Faults::default(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reports a settings file that exists but cannot be read or parsed. Never writes.
    pub fn inspect(&self) -> Option<Problem> {
        let problem = |kind, message: String| Some(Problem { kind, message, path: self.path.clone() });
        match read_text(&self.path) {
            Ok(None) => None,
            Err(e) => problem(ProblemKind::Unreadable, e.to_string()),
            Ok(Some(content)) => match Settings::parse_stored(&content) {
                Ok(_) => None,
                Err(e) => problem(ProblemKind::Invalid, e.0),
            },
        }
    }

    /// Moves a damaged file aside and writes default settings. Call it only after the user
    /// confirmed. Returns the backup's path, or `None` (doing nothing) if the file is fine.
    pub fn reset_damaged(&mut self) -> Result<Option<PathBuf>, StoreError> {
        if self.inspect().is_none() {
            return Ok(None);
        }
        let backup = unused_backup_path(&self.path)?;
        // A rename keeps the exact original bytes; defaults are written only after it worked.
        self.rename(&self.path, &backup)?;
        if let Err(error) = self.write(&Settings::default(), None, None) {
            // A missing file would start as a first run, so put the damaged file back.
            let saved_as = match self.rename(&backup, &self.path) {
                Ok(()) => "The original file was restored.".to_string(),
                Err(_) => format!("The damaged file is saved as {}.", backup.display()),
            };
            return Err(StoreError::Reset(format!(
                "Default settings could not be written ({error}). {saved_as}"
            )));
        }
        Ok(Some(backup))
    }

    /// The settings, without any token. Works while the keyring is locked.
    pub fn read(&mut self) -> Result<Settings, StoreError> {
        let mut settings = self.read_and_migrate()?.settings;
        settings.hackmd_api_token.clear();
        Ok(settings)
    }

    pub fn safe_settings(&mut self) -> Result<SafeSettings, StoreError> {
        let stored = self.read_and_migrate()?;
        Ok(self.safe(stored))
    }

    /// The active account's token, decrypted.
    pub fn read_token(&mut self) -> Result<String, StoreError> {
        let stored = self.read_and_migrate()?;
        if let Some(error) = stored.token_error {
            return Err(StoreError::Token(error));
        }
        let blob = stored.settings.hackmd_accounts.active().and_then(|a| stored.tokens.get(&a.id));
        let token = match blob {
            Some(blob) => token::decrypt(&self.cipher, blob)?.trim().to_string(),
            None => String::new(),
        };
        if token.is_empty() {
            return Err(StoreError::Token(NOT_CONFIGURED.into()));
        }
        Ok(token)
    }

    /// Applies a change and saves it. Fails, writing nothing, on a damaged file or invalid
    /// settings.
    pub fn update(&mut self, update: Update) -> Result<SafeSettings, StoreError> {
        let Stored { settings: current, tokens, .. } = self.read_stored()?;
        let mut accounts = current.hackmd_accounts.clone();
        let mut tokens = tokens;
        let mut retained_legacy_token = String::new();
        let mut token_error = None;
        let label =
            update.hackmd_account_label.as_deref().map(|l| l.trim().chars().take(200).collect::<String>());

        if let Some(token) = &update.hackmd_api_token {
            let token = token.trim();
            if token.is_empty() {
                // Disconnecting forgets the active account and falls back to the next one.
                if let Some(id) = accounts.active().map(|a| a.id.clone()) {
                    accounts.remove(&id);
                    tokens.remove(&id);
                }
            } else {
                let blob = token::encrypt(&self.cipher, token)?;
                // A token that cannot be decrypted never matches: the save replaces it.
                let active_token = accounts
                    .active()
                    .and_then(|a| tokens.get(&a.id))
                    .and_then(|blob| token::decrypt(&self.cipher, blob).ok())
                    .map(|t| t.trim().to_string());
                let has_active = accounts.active().is_some();
                if !has_active || (update.hackmd_add_account && active_token.as_deref() != Some(token)) {
                    add_account(&mut accounts, label.as_deref().unwrap_or(""))?;
                } else if let Some(label) = &label {
                    accounts.set_active_label(label);
                }
                if let Some(active) = accounts.active() {
                    tokens.insert(active.id.clone(), blob);
                }
            }
        } else if !current.hackmd_api_token.is_empty() {
            // A plain-text token from before accounts moves into the active account now.
            let moved = token::encrypt(&self.cipher, &current.hackmd_api_token).and_then(|blob| {
                let id = active_or_new(&mut accounts, label.as_deref().unwrap_or(""))?;
                tokens.insert(id, blob);
                Ok(())
            });
            if moved.is_err() {
                // Keep the existing token as it was. A new token never falls back to plain text.
                retained_legacy_token = current.hackmd_api_token.clone();
                token_error = Some(LEGACY_TOKEN_ERROR.to_string());
            }
        }
        if let Some(id) = &update.hackmd_active_account_id {
            accounts.activate(id);
        }
        if let Some(id) = &update.hackmd_remove_account_id {
            accounts.remove(id);
        }
        // Tokens without an account are dropped, so a removed account leaves nothing behind.
        tokens.retain(|id, _| accounts.accounts.iter().any(|a| &a.id == id));

        let mut vaults = current.local_vault.clone();
        let limit = |e: crate::LimitReached| StoreError::Invalid(Invalid::new(e.to_string()));
        match update.vault {
            None => {}
            Some(VaultChange::Choose(path)) => vaults.add(&path).map_err(limit)?,
            Some(VaultChange::ForgetActive) => {
                if let Some(id) = vaults.active_vault_id.clone() {
                    vaults.remove(&id);
                }
            }
            Some(VaultChange::Activate(id)) => _ = vaults.activate(&id),
            Some(VaultChange::Remove(id)) => _ = vaults.remove(&id),
            Some(VaultChange::Workspace(change)) => _ = vaults.apply(change).map_err(limit)?,
        }

        let saves_token = update.hackmd_api_token.as_deref().is_some_and(|t| !t.trim().is_empty());
        let onboarding = if saves_token {
            Onboarding { hackmd_token_setup_deferred: false }
        } else {
            update.onboarding.unwrap_or(current.onboarding)
        };
        let qc = update.quick_capture;
        let next = Settings {
            title: update.title.unwrap_or(current.title),
            hackmd_api_token: retained_legacy_token,
            hackmd_accounts: accounts,
            appearance: update.appearance.unwrap_or(current.appearance),
            onboarding,
            local_vault: vaults,
            editor: update.editor.unwrap_or(current.editor),
            shortcuts: update.shortcuts.unwrap_or(current.shortcuts),
            keyboard_navigation: update.keyboard_navigation.unwrap_or(current.keyboard_navigation),
            workspace_navigation: update.workspace_navigation.unwrap_or(current.workspace_navigation),
            ai: update.ai.unwrap_or(current.ai),
            dictation: update.dictation.unwrap_or(current.dictation),
            offline: update.offline.unwrap_or(current.offline),
            agent_bridge: update.agent_bridge.unwrap_or(current.agent_bridge),
            quick_capture: QuickCapture {
                keep_open: qc.keep_open.unwrap_or(current.quick_capture.keep_open),
                pin_shortcut: qc.pin_shortcut.unwrap_or(current.quick_capture.pin_shortcut),
                toggle_shortcut: qc.toggle_shortcut.unwrap_or(current.quick_capture.toggle_shortcut),
            },
            app_icon: update.app_icon.unwrap_or(current.app_icon),
        }
        .validate()?;

        let legacy = (!next.hackmd_api_token.is_empty()).then(|| next.hackmd_api_token.clone());
        self.write(&next, Some(&tokens), legacy.as_deref())?;
        Ok(self.safe(Stored { settings: next, has_appearance: true, tokens, token_error }))
    }

    /// What `~/.hackmd/config.json` offers. A missing or damaged file offers nothing.
    pub fn cli_config_status(&self) -> CliConfigStatus {
        let Some(config) = self.cli_config() else { return CliConfigStatus::default() };
        CliConfigStatus {
            has_access_token: non_blank(config.get("accessToken")).is_some(),
            has_custom_endpoint: non_blank(config.get("hackmdAPIEndpointURL")).is_some(),
        }
    }

    /// The hackmd-cli token, to import it. Its configuration file is never changed.
    pub fn read_cli_token(&self) -> Result<String, StoreError> {
        let config = self.cli_config().ok_or_else(|| StoreError::Token(NO_CLI_TOKEN.into()))?;
        if non_blank(config.get("hackmdAPIEndpointURL")).is_some() {
            return Err(StoreError::Token("hackmd-cli custom endpoint import is not supported yet.".into()));
        }
        non_blank(config.get("accessToken"))
            .map(str::to_string)
            .ok_or_else(|| StoreError::Token(NO_CLI_TOKEN.into()))
    }

    fn cli_config(&self) -> Option<Map<String, Value>> {
        let content = fs::read(&self.cli_config).ok()?;
        match serde_json::from_slice(&content).ok()? {
            Value::Object(o) => Some(o),
            _ => None,
        }
    }

    /// Reads the file, and moves a token from the single-token format into the account list.
    /// Never writes. A missing file gives the defaults.
    fn read_stored(&self) -> Result<Stored, StoreError> {
        let Some(content) = read_text(&self.path)? else {
            return Ok(Stored {
                settings: Settings::default(),
                has_appearance: false,
                tokens: Tokens::new(),
                token_error: None,
            });
        };
        let mut settings = Settings::parse_stored(&content)?;
        let raw: Map<String, Value> = serde_json::from_str(&content).unwrap_or_default();
        let mut tokens = match raw.get("hackmdAccountTokensEncrypted") {
            Some(Value::Object(tokens)) => tokens.clone(),
            _ => Tokens::new(),
        };
        // A file from before several accounts becomes one unnamed account. If a migration was
        // interrupted, both shapes exist: the old token joins as one more account, and the
        // active account stays active.
        if let Some(legacy) = raw.get("hackmdApiTokenEncrypted") {
            let accounts = &mut settings.hackmd_accounts;
            let previous = accounts.active_account_id.clone();
            let id = add_account(accounts, "")?;
            tokens.insert(id, legacy.clone());
            if let Some(previous) = previous {
                accounts.activate(&previous);
            }
            settings.hackmd_api_token.clear();
        }
        Ok(Stored { settings, has_appearance: raw.contains_key("appearance"), tokens, token_error: None })
    }

    /// Reads the file and encrypts a plain-text token from before tokens were encrypted. If that
    /// fails, the file is left as it was and the error is reported with the settings.
    fn read_and_migrate(&mut self) -> Result<Stored, StoreError> {
        let mut stored = self.read_stored()?;
        if !stored.tokens.is_empty() || stored.settings.hackmd_api_token.is_empty() {
            return Ok(stored);
        }
        let migrated = (|| {
            let blob = token::encrypt(&self.cipher, &stored.settings.hackmd_api_token)?;
            let mut settings = stored.settings.clone();
            let id = active_or_new(&mut settings.hackmd_accounts, "")?;
            settings.hackmd_api_token.clear();
            let tokens = Tokens::from_iter([(id, blob)]);
            self.write(&settings, Some(&tokens), None)?;
            Ok::<_, StoreError>((settings, tokens))
        })();
        match migrated {
            Ok((settings, tokens)) => {
                stored.settings = settings;
                stored.tokens = tokens;
            }
            // Keeping the old file means a locked keyring or a failed write never loses a token.
            Err(_) => stored.token_error = Some(LEGACY_TOKEN_ERROR.into()),
        }
        Ok(stored)
    }

    fn safe(&self, stored: Stored) -> SafeSettings {
        let Stored { settings, has_appearance, tokens, mut token_error } = stored;
        let active = settings.hackmd_accounts.active();
        let active_blob = active.and_then(|a| tokens.get(&a.id));
        if let Some(blob) = active_blob
            && let Err(e) = token::decrypt(&self.cipher, blob)
        {
            token_error = Some(e.to_string());
        }
        let has_token = active_blob.is_some() || !settings.hackmd_api_token.trim().is_empty();
        let has_local_vault = settings.local_vault.active_path().is_some();
        let summary = |a: &Account| AccountSummary {
            id: a.id.clone(),
            label: a.label.clone(),
            has_token: tokens.contains_key(&a.id),
        };
        SafeSettings {
            hackmd_accounts: AccountSummaries {
                accounts: settings.hackmd_accounts.accounts.iter().map(summary).collect(),
                active_account_id: active.map(|a| a.id.clone()),
            },
            has_hackmd_api_token: has_token,
            hackmd_token_storage_error: token_error,
            has_appearance_settings: has_appearance,
            has_local_vault,
            hackmd_cli_config: self.cli_config_status(),
            should_show_hackmd_onboarding: !has_local_vault
                && !has_token
                && !settings.onboarding.hackmd_token_setup_deferred,
            title: settings.title,
            appearance: settings.appearance,
            editor: settings.editor,
            shortcuts: settings.shortcuts,
            keyboard_navigation: settings.keyboard_navigation,
            workspace_navigation: settings.workspace_navigation,
            ai: settings.ai,
            dictation: settings.dictation,
            offline: settings.offline,
            agent_bridge: settings.agent_bridge,
            quick_capture: settings.quick_capture,
            app_icon: settings.app_icon,
            local_vault: settings.local_vault,
            onboarding: settings.onboarding,
        }
    }

    /// Validates and atomically writes the settings. With `tokens`, the plain-text token is
    /// blanked unless `legacy_token` keeps one that could not be encrypted yet.
    fn write(
        &self,
        settings: &Settings,
        tokens: Option<&Tokens>,
        legacy_token: Option<&str>,
    ) -> Result<(), StoreError> {
        let mut settings = settings.clone();
        if let Some(token) = legacy_token {
            settings.hackmd_api_token = token.to_string();
        } else if tokens.is_some() {
            settings.hackmd_api_token.clear();
        }
        let settings = settings.validate()?;
        let empty = Tokens::new();
        let file = File { settings: &settings, tokens: tokens.unwrap_or(&empty) };
        let content = serde_json::to_string_pretty(&file).map_err(io::Error::other)?;

        create_private_dir(&self.root)?;
        let temporary = PathBuf::from(format!("{}.tmp-{}", self.path.display(), uuid::Uuid::new_v4()));
        let mut file = self.create_private_file(&temporary)?;
        let written = file
            .write_all(content.as_bytes())
            .and_then(|()| file.sync_data())
            .and_then(|()| self.rename(&temporary, &self.path));
        if written.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        Ok(written?)
    }

    fn create_private_file(&self, path: &Path) -> io::Result<fs::File> {
        #[cfg(test)]
        self.faults.open()?;
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(path)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        #[cfg(test)]
        self.faults.rename()?;
        fs::rename(from, to)
    }
}

/// Adds an account, returning its id.
fn add_account(accounts: &mut HackmdAccounts, label: &str) -> Result<String, StoreError> {
    match accounts.add(label) {
        Ok(account) => Ok(account.id.clone()),
        Err(e) => Err(StoreError::Invalid(Invalid::new(e.to_string()))),
    }
}

/// The active account's id, adding an account if there is none.
fn active_or_new(accounts: &mut HackmdAccounts, label: &str) -> Result<String, StoreError> {
    match accounts.active() {
        Some(active) => Ok(active.id.clone()),
        None => add_account(accounts, label),
    }
}

fn non_blank(value: Option<&Value>) -> Option<&str> {
    value?.as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// The file's text, or `None` when there is no file.
fn read_text(path: &Path) -> io::Result<Option<String>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn create_private_dir(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

/// `settings.json.damaged-2026-12-12T09-30-00-000Z`, with a random suffix if that is taken.
fn unused_backup_path(path: &Path) -> Result<PathBuf, StoreError> {
    let base = format!("{}.damaged-{}", path.display(), iso_stamp(SystemTime::now()));
    for candidate in [base.clone(), format!("{base}-{}", uuid::Uuid::new_v4())] {
        match fs::symlink_metadata(&candidate) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(candidate.into()),
            Err(e) => return Err(e.into()),
            Ok(_) => {}
        }
    }
    Err(StoreError::Reset("Could not choose a backup path for the damaged settings file.".into()))
}

/// A UTC time as ISO 8601 with milliseconds, with `:` and `.` replaced by `-` so it fits in a
/// file name on every system.
fn iso_stamp(time: SystemTime) -> String {
    let since_epoch = time.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    let secs = since_epoch.as_secs();
    let (days, rest) = (secs / 86_400, secs % 86_400);
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}-{:02}-{:02}-{:03}Z",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60,
        since_epoch.subsec_millis(),
    )
}
