//! Ported from HackDesk's `electron/src/main/settings.test.ts`. Each test names the one it ports.
//!
//! These are unit tests, not integration tests, so they can make the disk fail on purpose
//! ([`Faults`]). HackDesk's tests of concurrent calls become sequential ones here: a store takes
//! `&mut self`, so the compiler already rules out overlapping operations.

use super::*;
use crate::{EditorMode, FontSmoothing, ThemeMode, ThemePreset, ThemeSeed, Typography};
use serde_json::json;
use std::cell::Cell;
use std::rc::Rc;
use tempfile::TempDir;

/// Disk failures the tests switch on.
#[derive(Default)]
pub(super) struct Faults {
    fail_open: Cell<bool>,
    fail_rename: Cell<bool>,
    /// Renames that still succeed before every later one fails.
    renames_left: Cell<Option<usize>>,
}

impl Faults {
    pub(super) fn open(&self) -> io::Result<()> {
        if self.fail_open.get() {
            return Err(io::Error::other("ENOSPC: no space left on device"));
        }
        Ok(())
    }

    pub(super) fn rename(&self) -> io::Result<()> {
        let fail = || Err(io::Error::other("Test disk failure"));
        if self.fail_rename.get() {
            return fail();
        }
        match self.renames_left.get() {
            Some(0) => fail(),
            Some(n) => {
                self.renames_left.set(Some(n - 1));
                Ok(())
            }
            None => Ok(()),
        }
    }
}

/// A stand-in for the system keyring.
struct FakeCipher {
    available: Cell<bool>,
    encryptions: Cell<usize>,
}

impl TokenCipher for Rc<FakeCipher> {
    fn is_available(&self) -> bool {
        self.available.get()
    }

    fn encrypt(&self, token: &str) -> Option<Vec<u8>> {
        self.encryptions.set(self.encryptions.get() + 1);
        Some([b"fake:".as_slice(), &token.bytes().rev().collect::<Vec<_>>()].concat())
    }

    fn decrypt(&self, ciphertext: &[u8]) -> Option<String> {
        let reversed = ciphertext.strip_prefix(b"fake:")?;
        String::from_utf8(reversed.iter().rev().copied().collect()).ok()
    }
}

type TestStore = Store<Rc<FakeCipher>>;

struct Setup {
    home: TempDir,
    cipher: Rc<FakeCipher>,
}

fn setup() -> Setup {
    let cipher = Rc::new(FakeCipher { available: Cell::new(true), encryptions: Cell::new(0) });
    Setup { home: tempfile::tempdir().unwrap(), cipher }
}

impl Setup {
    fn store(&self) -> TestStore {
        Store::new(self.home.path(), self.cipher.clone())
    }

    fn settings_path(&self) -> PathBuf {
        self.home.path().join(".hackdesk/settings.json")
    }

    fn write_settings(&self, content: &str) {
        fs::create_dir_all(self.home.path().join(".hackdesk")).unwrap();
        fs::write(self.settings_path(), content).unwrap();
    }

    fn write_cli_config(&self, content: &str) {
        fs::create_dir_all(self.home.path().join(".hackmd")).unwrap();
        fs::write(self.home.path().join(".hackmd/config.json"), content).unwrap();
    }

    fn content(&self) -> String {
        fs::read_to_string(self.settings_path()).unwrap()
    }

    fn json(&self) -> Value {
        serde_json::from_str(&self.content()).unwrap()
    }

    fn files(&self) -> Vec<String> {
        let mut files: Vec<String> = fs::read_dir(self.home.path().join(".hackdesk"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        files.sort();
        files
    }
}

fn token(value: &str) -> Update {
    Update { hackmd_api_token: Some(value.into()), ..Update::default() }
}

fn title(value: &str) -> Update {
    Update { title: Some(value.into()), ..Update::default() }
}

fn vault(change: VaultChange) -> Update {
    Update { vault: Some(change), ..Update::default() }
}

fn choose(path: &str) -> Update {
    vault(VaultChange::Choose(path.into()))
}

fn paths(vaults: &LocalVaults) -> Vec<&str> {
    vaults.vaults.iter().map(|v| v.path.as_str()).collect()
}

fn token_error(store: &mut TestStore) -> Option<String> {
    store.safe_settings().unwrap().hackmd_token_storage_error
}

// "persists keyboard navigation through the existing settings update"
#[test]
fn keyboard_navigation_is_saved() {
    let s = setup();
    let mut store = s.store();
    let keyboard = KeyboardNavigation { character_shortcuts_enabled: false, key_hints_visible: false };
    let saved =
        store.update(Update { keyboard_navigation: Some(keyboard.clone()), ..Update::default() }).unwrap();
    assert_eq!(saved.keyboard_navigation, keyboard);
    assert_eq!(store.safe_settings().unwrap().keyboard_navigation, keyboard);
    assert_eq!(
        s.json()["keyboardNavigation"],
        json!({ "characterShortcutsEnabled": false, "keyHintsVisible": false })
    );
}

// "keeps agent access off until it is turned on, and keeps it across other updates"
#[test]
fn agent_access_stays_off_until_turned_on() {
    let s = setup();
    let mut store = s.store();
    assert!(!store.safe_settings().unwrap().agent_bridge.enabled);
    let saved =
        store.update(Update { agent_bridge: Some(AgentBridge { enabled: true }), ..Update::default() });
    assert!(saved.unwrap().agent_bridge.enabled);
    store.update(title("Renamed")).unwrap();
    assert!(store.safe_settings().unwrap().agent_bridge.enabled);
    assert_eq!(s.json()["agentBridge"], json!({ "enabled": true }));
}

// "persists Quick Hack keep-open and shortcuts through the settings update"
#[test]
fn quick_hack_settings_save_one_at_a_time() {
    let s = setup();
    let mut store = s.store();
    let qc = |keep_open, pin: &str, toggle: &str| QuickCapture {
        keep_open,
        pin_shortcut: pin.into(),
        toggle_shortcut: toggle.into(),
    };
    assert_eq!(store.safe_settings().unwrap().quick_capture, qc(false, "mod+shift+p", "control+alt+h"));
    let update = |q: QuickCaptureUpdate| Update { quick_capture: q, ..Update::default() };

    let saved =
        store.update(update(QuickCaptureUpdate { keep_open: Some(true), ..Default::default() })).unwrap();
    assert_eq!(saved.quick_capture, qc(true, "mod+shift+p", "control+alt+h"));
    assert_eq!(s.json()["quickCapture"]["keepOpen"], true);
    // Each saves on its own, from its own Settings tab, without changing the others.
    let pin = QuickCaptureUpdate { pin_shortcut: Some("mod+alt+k".into()), ..Default::default() };
    assert_eq!(store.update(update(pin)).unwrap().quick_capture, qc(true, "mod+alt+k", "control+alt+h"));
    let toggle =
        QuickCaptureUpdate { toggle_shortcut: Some("control+shift+space".into()), ..Default::default() };
    assert_eq!(
        store.update(update(toggle)).unwrap().quick_capture,
        qc(true, "mod+alt+k", "control+shift+space")
    );
    // Saving another section keeps them.
    assert_eq!(
        store.update(title("Other")).unwrap().quick_capture,
        qc(true, "mod+alt+k", "control+shift+space")
    );
}

// "defaults onboarding state for old settings files without exposing the token"
#[test]
fn old_files_get_onboarding_defaults_and_their_token_is_encrypted() {
    let s = setup();
    s.write_settings(r#"{ "title": "Workspace", "hackmdApiToken": "secret-token" }"#);
    let mut store = s.store();
    let safe = store.safe_settings().unwrap();
    assert_eq!(safe.title, "Workspace");
    assert_eq!(safe.editor.mode, EditorMode::Standard);
    assert!(safe.has_hackmd_api_token);
    assert_eq!(safe.hackmd_cli_config, CliConfigStatus::default());
    assert!(!safe.onboarding.hackmd_token_setup_deferred);
    assert_eq!(safe.workspace_navigation.pinned_team_ids, None);
    assert!(!safe.should_show_hackmd_onboarding);
    assert_eq!(safe.hackmd_token_storage_error, None);
    assert!(!serde_json::to_string(&safe).unwrap().contains("hackmdApiToken\""));
    assert_eq!(store.read_token().unwrap(), "secret-token");
    assert!(!s.content().contains("secret-token"));
}

// "stores only ciphertext with private permissions and restores it without an in-memory token cache"
#[test]
fn only_ciphertext_is_stored_with_private_permissions() {
    let s = setup();
    let mut store = s.store();
    store
        .update(Update {
            hackmd_api_token: Some("private-secret".into()),
            title: Some("Workspace".into()),
            hackmd_account_label: Some("@ada".into()),
            ..Update::default()
        })
        .unwrap();
    let stored = s.json();
    assert_eq!(stored["hackmdApiToken"], "");
    assert!(stored.get("hackmdApiTokenEncrypted").is_none());
    let blobs: Vec<&Value> = stored["hackmdAccountTokensEncrypted"].as_object().unwrap().values().collect();
    assert_eq!(blobs.len(), 1);
    assert_eq!(blobs[0]["version"], 1);
    assert!(blobs[0]["ciphertext"].is_string());
    assert!(!s.content().contains("private-secret"));
    assert!(s.content().contains("@ada"));

    // A new store has nothing in memory: the token comes from the file.
    let mut store = s.store();
    assert_eq!(store.read_token().unwrap(), "private-secret");
    let settings = store.read().unwrap();
    assert_eq!((settings.title.as_str(), settings.hackmd_api_token.as_str()), ("Workspace", ""));
    let safe = store.safe_settings().unwrap();
    assert!(safe.has_hackmd_api_token);
    assert_eq!(safe.hackmd_accounts.accounts[0].label, "@ada");
    assert!(safe.hackmd_accounts.accounts[0].has_token);
    assert!(safe.hackmd_accounts.active_account_id.is_some());
    assert_eq!(s.files(), ["settings.json"]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(s.settings_path()).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

// "serializes legacy migration with settings updates and preserves unrelated fields"
#[test]
fn legacy_migration_then_an_update_keep_every_field() {
    let s = setup();
    s.write_settings(r#"{ "title": "Old", "hackmdApiToken": "legacy-secret" }"#);
    let mut store = s.store();
    store.safe_settings().unwrap();
    store.update(Update { title: Some("New".into()), ..choose("/tmp/vault") }).unwrap();
    let settings = store.read().unwrap();
    assert_eq!(settings.title, "New");
    assert_eq!(settings.local_vault.active_path(), Some("/tmp/vault"));
    assert_eq!(store.read_token().unwrap(), "legacy-secret");
    assert!(!s.content().contains("legacy-secret"));
    assert_eq!(s.cipher.encryptions.get(), 1);
}

// "keeps the legacy file on migration write failure, reports it and retries later"
#[test]
fn a_failed_migration_keeps_the_old_file_and_retries_later() {
    let s = setup();
    let original =
        r#"{"title":"Workspace","hackmdApiToken":"legacy-secret","localVault":{"path":"/tmp/vault"}}"#;
    s.write_settings(original);
    let mut store = s.store();
    store.faults.fail_rename.set(true);
    let safe = store.safe_settings().unwrap();
    assert!(safe.has_hackmd_api_token);
    assert!(safe.hackmd_token_storage_error.unwrap().contains("could not be protected"));
    let settings = store.read().unwrap();
    assert_eq!(settings.title, "Workspace");
    assert_eq!(settings.local_vault.active_path(), Some("/tmp/vault"));
    assert_eq!(s.content(), original);
    assert_eq!(s.files(), ["settings.json"]);

    store.faults.fail_rename.set(false);
    assert_eq!(token_error(&mut store), None);
    assert_eq!(store.read_token().unwrap(), "legacy-secret");
}

// "keeps local settings editable during a blocked legacy migration and retries protection later"
#[test]
fn settings_stay_editable_while_a_legacy_token_cannot_be_protected() {
    let s = setup();
    s.write_settings(r#"{ "hackmdApiToken": "legacy-secret" }"#);
    let mut store = s.store();
    s.cipher.available.set(false);
    let saved = store.update(Update { title: Some("Still local".into()), ..choose("/tmp/vault") }).unwrap();
    assert_eq!(saved.title, "Still local");
    assert_eq!(saved.local_vault.active_path(), Some("/tmp/vault"));
    assert!(saved.hackmd_token_storage_error.unwrap().contains("could not be protected"));
    assert_eq!(s.json()["hackmdApiToken"], "legacy-secret");
    assert!(store.read_token().unwrap_err().to_string().contains("could not be protected"));
    assert!(store.update(token("new-secret")).unwrap_err().to_string().contains("unavailable"));
    store.update(vault(VaultChange::ForgetActive)).unwrap();

    s.cipher.available.set(true);
    assert_eq!(store.read_token().unwrap(), "legacy-secret");
    let settings = store.read().unwrap();
    assert_eq!(settings.title, "Still local");
    assert_eq!(settings.local_vault, LocalVaults::default());
    assert!(!s.content().contains("legacy-secret"));
}

// "preserves encrypted tokens and local settings when the keyring is unavailable, but allows explicit clearing"
#[test]
fn a_locked_keyring_keeps_tokens_and_still_allows_disconnecting() {
    let s = setup();
    let mut store = s.store();
    store.update(Update { hackmd_api_token: Some("saved-secret".into()), ..choose("/tmp/vault") }).unwrap();
    let blobs = s.json()["hackmdAccountTokensEncrypted"].clone();
    s.cipher.available.set(false);
    assert_eq!(store.read().unwrap().local_vault.active_path(), Some("/tmp/vault"));
    let safe = store.safe_settings().unwrap();
    assert!(safe.has_hackmd_api_token);
    assert!(safe.hackmd_token_storage_error.unwrap().contains("unavailable"));
    assert!(store.read_token().unwrap_err().to_string().contains("unavailable"));
    store.update(title("Still local")).unwrap();
    assert!(store.update(token("new-secret")).unwrap_err().to_string().contains("unavailable"));
    assert_eq!(s.json()["title"], "Still local");
    assert_eq!(s.json()["hackmdAccountTokensEncrypted"], blobs);

    store.update(token("")).unwrap();
    let safe = store.safe_settings().unwrap();
    assert!(!safe.has_hackmd_api_token);
    assert_eq!(safe.hackmd_accounts, AccountSummaries { accounts: vec![], active_account_id: None });
    assert!(s.json().get("hackmdAccountTokensEncrypted").is_none());
}

// "refuses Linux %s storage without storing a new plaintext token" (basic_text, unknown): those
// backends are a cipher that reports itself unavailable.
#[test]
fn an_unavailable_keyring_never_stores_a_new_plain_text_token() {
    let s = setup();
    let mut store = s.store();
    s.cipher.available.set(false);
    assert!(store.update(token("new-secret")).unwrap_err().to_string().contains("unavailable"));
    assert_eq!(s.cipher.encryptions.get(), 0);
    assert!(!s.settings_path().exists());
    assert_eq!(store.read().unwrap().title, "HackDesk");
}

// "preserves invalid ciphertext without falling back to a second plaintext credential: %j"
#[test]
fn invalid_ciphertext_is_kept_and_never_falls_back_to_plain_text() {
    for envelope in [
        Value::Null,
        json!({ "version": 2, "ciphertext": "AA==" }),
        json!({ "version": 1, "ciphertext": "invalid!" }),
        json!({ "version": 1, "ciphertext": "AA==" }),
    ] {
        let s = setup();
        let file = json!({ "title": "Workspace", "hackmdApiToken": "must-not-fallback", "hackmdApiTokenEncrypted": envelope });
        s.write_settings(&file.to_string());
        let mut store = s.store();
        assert!(store.read_token().unwrap_err().to_string().contains("Could not unlock"), "{envelope}");
        let safe = store.safe_settings().unwrap();
        assert!(safe.has_hackmd_api_token);
        assert!(safe.hackmd_token_storage_error.unwrap().contains("Could not unlock"));
        store.update(title("Updated")).unwrap();
        // The legacy envelope moves into the account list untouched.
        let blobs: Vec<Value> =
            s.json()["hackmdAccountTokensEncrypted"].as_object().unwrap().values().cloned().collect();
        assert_eq!(blobs, [envelope]);
        store.update(token("replacement")).unwrap();
        assert_eq!(store.read_token().unwrap(), "replacement");
    }
}

// "migrates a legacy encrypted token file into an unnamed account"
#[test]
fn a_legacy_encrypted_token_becomes_an_unnamed_account() {
    let s = setup();
    let envelope = token::encrypt(&s.cipher, "migrated-secret").unwrap();
    s.write_settings(&json!({ "title": "Workspace", "hackmdApiTokenEncrypted": envelope }).to_string());
    let mut store = s.store();
    let safe = store.safe_settings().unwrap();
    assert!(safe.has_hackmd_api_token);
    assert_eq!(safe.hackmd_token_storage_error, None);
    let accounts = &safe.hackmd_accounts.accounts;
    assert_eq!(accounts.len(), 1);
    assert_eq!((accounts[0].label.as_str(), accounts[0].has_token), ("", true));
    assert_eq!(safe.hackmd_accounts.active_account_id.as_ref(), Some(&accounts[0].id));
    assert_eq!(store.read_token().unwrap(), "migrated-secret");
    // The legacy key is gone after the next write.
    store.update(title("Renamed")).unwrap();
    let stored = s.json();
    assert!(stored.get("hackmdApiTokenEncrypted").is_none());
    assert_eq!(stored["hackmdAccountTokensEncrypted"].as_object().unwrap().len(), 1);
}

// "upserts the active token, adds a second account on request, and switches and forgets"
#[test]
fn accounts_are_upserted_added_switched_and_forgotten() {
    let s = setup();
    let mut store = s.store();
    let connect = |token: &str, label: &str, add: bool| Update {
        hackmd_api_token: Some(token.into()),
        hackmd_account_label: Some(label.into()),
        hackmd_add_account: add,
        ..Update::default()
    };
    let first = store.update(connect("token-a", "@ada", false)).unwrap().hackmd_accounts;
    let a = first.accounts[0].id.clone();
    assert_eq!(first.accounts, [AccountSummary { id: a.clone(), label: "@ada".into(), has_token: true }]);
    assert_eq!(first.active_account_id.as_ref(), Some(&a));
    assert_eq!(store.read_token().unwrap(), "token-a");

    // Replacing the active token keeps the one account.
    let replaced = store.update(connect("token-a2", "@ada-new", false)).unwrap().hackmd_accounts;
    assert_eq!(
        replaced.accounts,
        [AccountSummary { id: a.clone(), label: "@ada-new".into(), has_token: true }]
    );
    assert_eq!(store.read_token().unwrap(), "token-a2");

    // Connecting another account adds and activates it without touching the first token.
    let second = store.update(connect("token-b", "@grace", true)).unwrap().hackmd_accounts;
    let b = second.active_account_id.clone().unwrap();
    assert_ne!(b, a);
    assert_eq!(second.accounts.len(), 2);
    assert_eq!(store.read_token().unwrap(), "token-b");

    // Re-saving the active token refreshes its label instead of duplicating the account.
    let same = store.update(connect("token-b", "@grace-hopper", true)).unwrap().hackmd_accounts;
    assert_eq!(same.accounts.len(), 2);
    assert_eq!(same.active_account_id.as_ref(), Some(&b));

    // Switching reads the other account's token.
    let switch = |id: &str| Update { hackmd_active_account_id: Some(id.into()), ..Update::default() };
    assert_eq!(store.update(switch(&a)).unwrap().hackmd_accounts.active_account_id.as_ref(), Some(&a));
    assert_eq!(store.read_token().unwrap(), "token-a2");
    // Switching to an unknown account keeps the current one.
    assert_eq!(store.update(switch("missing")).unwrap().hackmd_accounts.active_account_id.as_ref(), Some(&a));

    // Forgetting the active account falls back to the next one and drops its token.
    let forget = |id: &str| Update { hackmd_remove_account_id: Some(id.into()), ..Update::default() };
    let forgotten = store.update(forget(&a)).unwrap().hackmd_accounts;
    assert_eq!(forgotten.accounts.iter().map(|a| (&a.id, a.has_token)).collect::<Vec<_>>(), [(&b, true)]);
    assert_eq!(forgotten.active_account_id.as_ref(), Some(&b));
    assert_eq!(store.read_token().unwrap(), "token-b");
    let ids: Vec<String> =
        s.json()["hackmdAccountTokensEncrypted"].as_object().unwrap().keys().cloned().collect();
    assert_eq!(ids, std::slice::from_ref(&b));

    // Forgetting the last account leaves no accounts behind.
    let emptied = store.update(forget(&b)).unwrap();
    assert_eq!(emptied.hackmd_accounts, AccountSummaries { accounts: vec![], active_account_id: None });
    assert!(!emptied.has_hackmd_api_token);
    assert!(store.read_token().unwrap_err().to_string().contains("not configured"));
}

// "encrypts the HackDesk copy of an imported CLI token and leaves the CLI configuration alone"
#[test]
fn an_imported_cli_token_is_encrypted_and_the_cli_file_is_untouched() {
    let s = setup();
    let original = r#"{"accessToken":"cli-private-secret"}"#;
    s.write_cli_config(original);
    let mut store = s.store();
    let cli_token = store.read_cli_token().unwrap();
    store.update(token(&cli_token)).unwrap();
    assert_eq!(store.read_token().unwrap(), "cli-private-secret");
    assert!(!s.content().contains("cli-private-secret"));
    assert_eq!(fs::read_to_string(s.home.path().join(".hackmd/config.json")).unwrap(), original);
}

// "preserves valid settings when a stored field or shortcut action is unknown"
#[test]
fn unknown_values_fall_back_and_the_rest_is_kept() {
    let s = setup();
    s.write_settings(
        &json!({
            "title": "Workspace",
            "hackmdApiToken": "secret-token",
            "localVault": { "path": "/tmp/vault" },
            "editor": { "mode": "nano" },
            "shortcuts": { "open-command-palette": "mod+shift+p", "removed-action": "mod+j" },
        })
        .to_string(),
    );
    let mut store = s.store();
    let check = |settings: &Settings| {
        assert_eq!(settings.title, "Workspace");
        assert_eq!(settings.hackmd_api_token, "");
        assert_eq!(settings.local_vault.active_path(), Some("/tmp/vault"));
        assert_eq!(settings.editor.mode, EditorMode::Standard);
        let shortcuts: Vec<(&str, &str)> =
            settings.shortcuts.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(shortcuts, [("open-command-palette", "mod+shift+p")]);
    };
    check(&store.read().unwrap());

    store.update(title("Updated workspace")).unwrap();
    let mut stored = Settings::parse(&s.content()).unwrap();
    assert_eq!(stored.title, "Updated workspace");
    stored.title = "Workspace".into();
    check(&stored);
    assert_eq!(store.read_token().unwrap(), "secret-token");
    assert!(!s.content().contains("secret-token"));
}

// "does not overwrite malformed settings during an update"
#[test]
fn a_malformed_file_is_not_overwritten_by_an_update() {
    let s = setup();
    s.write_settings("{ invalid json");
    let mut store = s.store();
    assert_eq!(store.update(title("New title")).unwrap_err().to_string(), "Invalid JSON format");
    assert_eq!(s.content(), "{ invalid json");
}

// "serializes concurrent settings updates without losing fields"
#[test]
fn consecutive_updates_keep_each_other_s_fields() {
    let s = setup();
    let mut store = s.store();
    assert!(store.update(token("token-123")).unwrap().has_hackmd_api_token);
    let second = store.update(choose("/tmp/vault")).unwrap();
    assert!(second.has_hackmd_api_token);
    assert_eq!(second.local_vault.active_path(), Some("/tmp/vault"));
    assert_eq!(s.json()["hackmdApiToken"], "");
    assert_eq!(s.json()["localVault"]["vaults"][0]["path"], "/tmp/vault");
    assert_eq!(store.read_token().unwrap(), "token-123");
}

// "choosing folders accumulates vaults and activates the latest one"
#[test]
fn choosing_folders_adds_them_and_opens_the_latest() {
    let s = setup();
    let mut store = s.store();
    let first = store.update(choose("/tmp/vault-a")).unwrap();
    assert_eq!(paths(&first.local_vault), ["/tmp/vault-a"]);
    assert!(first.has_local_vault);

    let second = store.update(choose("/tmp/vault-b")).unwrap().local_vault;
    assert_eq!(paths(&second), ["/tmp/vault-a", "/tmp/vault-b"]);
    assert_eq!(second.active_vault_id.as_ref(), Some(&second.vaults[1].id));

    // Choosing a known folder only opens it.
    let again = store.update(choose("/tmp/vault-a")).unwrap().local_vault;
    assert_eq!(again.vaults.len(), 2);
    assert_eq!(again.active_vault_id.as_ref(), Some(&again.vaults[0].id));
    assert_eq!(paths(&store.read().unwrap().local_vault), ["/tmp/vault-a", "/tmp/vault-b"]);
}

// "forgetting the active vault falls back to the first remaining one"
#[test]
fn forgetting_the_open_folder_opens_the_first_remaining_one() {
    let s = setup();
    let mut store = s.store();
    store.update(choose("/tmp/vault-a")).unwrap();
    store.update(choose("/tmp/vault-b")).unwrap();

    let after = store.update(vault(VaultChange::ForgetActive)).unwrap();
    assert_eq!(paths(&after.local_vault), ["/tmp/vault-a"]);
    assert_eq!(after.local_vault.active_vault_id.as_ref(), Some(&after.local_vault.vaults[0].id));
    assert!(after.has_local_vault);

    let emptied = store.update(vault(VaultChange::ForgetActive)).unwrap();
    assert_eq!(emptied.local_vault, LocalVaults::default());
    assert!(!emptied.has_local_vault);
}

// "persists named workspaces and opens one as it is created"
#[test]
fn workspaces_are_saved_and_open_when_created() {
    let s = setup();
    let mut store = s.store();
    let a = store.update(choose("/tmp/vault-a")).unwrap().local_vault.vaults[0].id.clone();
    let b = store.update(choose("/tmp/vault-b")).unwrap().local_vault.vaults[1].id.clone();
    let mut change = |change| store.update(vault(VaultChange::Workspace(change))).unwrap().local_vault;

    let created = change(WorkspaceChange::Create { name: "  Work  ".into(), vault_ids: vec![a.clone()] });
    let id = created.workspaces[0].id.clone();
    assert_eq!(
        (created.workspaces[0].name.as_str(), &created.workspaces[0].vault_ids),
        ("Work", &vec![a.clone()])
    );
    // Creating opens the set, and with it one of its folders.
    assert_eq!(created.active_workspace_id.as_ref(), Some(&id));
    assert_eq!(created.active_vault_id.as_ref(), Some(&a));

    let renamed = change(WorkspaceChange::Rename { id: id.clone(), name: "Studio".into() });
    assert_eq!(renamed.workspaces[0].name, "Studio");
    let widened = change(WorkspaceChange::SetVaults { id: id.clone(), vault_ids: vec![a.clone(), b] });
    assert_eq!(widened.workspaces[0].vault_ids.len(), 2);
    assert_eq!(change(WorkspaceChange::Activate { id: None }).active_workspace_id, None);
    let reopened = change(WorkspaceChange::Activate { id: Some(id.clone()) });
    assert_eq!(reopened.active_workspace_id.as_ref(), Some(&id));

    let deleted = change(WorkspaceChange::Delete { id });
    assert!(deleted.workspaces.is_empty());
    assert_eq!(deleted.active_workspace_id, None);
    // The folders stay known after their set is gone.
    assert_eq!(deleted.vaults.len(), 2);
    let stored = store.read().unwrap().local_vault;
    assert!(stored.workspaces.is_empty());
    assert_eq!(stored.active_workspace_id, None);
}

// "rejects an unknown workspace mutation without touching settings"
#[test]
fn a_change_to_an_unknown_workspace_changes_nothing() {
    let s = setup();
    let mut store = s.store();
    store.update(choose("/tmp/vault-a")).unwrap();
    let before = store.read().unwrap().local_vault;
    let change = WorkspaceChange::Rename { id: "missing".into(), name: "X".into() };
    let after = store.update(vault(VaultChange::Workspace(change))).unwrap().local_vault;
    assert!(after.workspaces.is_empty());
    assert_eq!(after.vaults, before.vaults);
}

// "persists and returns the %s editor mode" (emacs, kakoune)
#[test]
fn editor_modes_are_saved() {
    for (mode, name) in [(EditorMode::Emacs, "emacs"), (EditorMode::Kakoune, "kakoune")] {
        let s = setup();
        let mut store = s.store();
        let saved = store.update(Update { editor: Some(Editor { mode }), ..Update::default() }).unwrap();
        assert_eq!(saved.editor.mode, mode);
        assert!(s.content().contains(&format!("\"mode\": \"{name}\"")));
    }
}

// "persists and returns shortcut overrides"
#[test]
fn shortcut_overrides_are_saved() {
    let s = setup();
    let mut store = s.store();
    let shortcuts = BTreeMap::from([
        ("open-command-palette".to_string(), "mod+j".to_string()),
        ("open-quick-open".to_string(), "none".to_string()),
    ]);
    let saved = store.update(Update { shortcuts: Some(shortcuts.clone()), ..Update::default() }).unwrap();
    assert_eq!(saved.shortcuts, shortcuts);
    assert!(s.content().contains(r#""open-command-palette": "mod+j""#));
}

// "persists and returns the pinned workspace order"
#[test]
fn the_pinned_team_order_is_saved() {
    let s = setup();
    let mut store = s.store();
    let pinned = WorkspaceNavigation { pinned_team_ids: Some(vec!["team-2".into(), "team-1".into()]) };
    let saved =
        store.update(Update { workspace_navigation: Some(pinned.clone()), ..Update::default() }).unwrap();
    assert_eq!(saved.workspace_navigation, pinned);
    let content = s.content();
    assert!(content.contains("\"pinnedTeamIds\""));
    assert!(content.find("team-2") < content.find("team-1"));
}

// "rejects invalid shortcut overrides"
#[test]
fn invalid_shortcut_overrides_are_rejected() {
    let s = setup();
    let mut store = s.store();
    let shortcuts = BTreeMap::from([("open-command-palette".to_string(), "mod+d".to_string())]);
    let error = store.update(Update { shortcuts: Some(shortcuts), ..Update::default() }).unwrap_err();
    assert!(error.to_string().contains("Use a modifier-based shortcut"));
}

// "persists and returns appearance typography settings"
#[test]
fn typography_is_saved() {
    let s = setup();
    let mut store = s.store();
    let appearance = Appearance {
        theme: ThemeMode::Dark,
        preset_id: ThemePreset::Catppuccin,
        custom_seed: ThemeSeed::default(),
        typography: Typography {
            ui_font_stack: "system-ui, sans-serif".into(),
            editor_font_stack: "\"JetBrains Mono\", ui-monospace, monospace".into(),
            ui_font_size: 16,
            editor_font_size: 18,
            font_smoothing: FontSmoothing::Auto,
        },
    };
    let saved = store.update(Update { appearance: Some(appearance.clone()), ..Update::default() }).unwrap();
    assert_eq!(saved.appearance, appearance);
    let content = s.content();
    for expected in
        [r#""presetId": "catppuccin""#, "JetBrains Mono", r#""uiFontSize": 16"#, r#""editorFontSize": 18"#]
    {
        assert!(content.contains(expected), "{expected}");
    }
}

// "defers first-run onboarding without configuring a token"
#[test]
fn onboarding_can_be_deferred_without_a_token() {
    let s = setup();
    let mut store = s.store();
    let deferred = Onboarding { hackmd_token_setup_deferred: true };
    let safe = store.update(Update { onboarding: Some(deferred.clone()), ..Update::default() }).unwrap();
    assert!(!safe.has_hackmd_api_token);
    assert_eq!(safe.hackmd_cli_config, CliConfigStatus::default());
    assert_eq!(safe.onboarding, deferred);
    assert!(!safe.should_show_hackmd_onboarding);
}

// "clears deferred onboarding when a token is saved"
#[test]
fn saving_a_token_clears_deferred_onboarding() {
    let s = setup();
    let mut store = s.store();
    let deferred = Onboarding { hackmd_token_setup_deferred: true };
    store.update(Update { onboarding: Some(deferred), ..Update::default() }).unwrap();
    let safe = store.update(token(" token-123 ")).unwrap();
    assert!(safe.has_hackmd_api_token);
    assert!(!safe.onboarding.hackmd_token_setup_deferred);
    assert!(!safe.should_show_hackmd_onboarding);
    assert!(!s.content().contains("token-123"));
    assert_eq!(store.read_token().unwrap(), "token-123");
}

// "clears a token without reopening deferred onboarding"
#[test]
fn clearing_a_token_with_deferral_keeps_onboarding_closed() {
    let s = setup();
    let mut store = s.store();
    store.update(token("token-123")).unwrap();
    let deferred = Onboarding { hackmd_token_setup_deferred: true };
    let safe = store.update(Update { onboarding: Some(deferred), ..token("") }).unwrap();
    assert!(!safe.has_hackmd_api_token);
    assert!(safe.onboarding.hackmd_token_setup_deferred);
    assert!(!safe.should_show_hackmd_onboarding);
    assert!(s.content().contains(r#""hackmdApiToken": """#));
}

// "reports missing hackmd-cli config as unavailable"
#[test]
fn a_missing_cli_config_offers_nothing() {
    assert_eq!(setup().store().cli_config_status(), CliConfigStatus::default());
}

// "reports hackmd-cli token availability without exposing the token"
#[test]
fn a_cli_token_is_reported_but_not_exposed() {
    let s = setup();
    s.write_cli_config(r#"{"accessToken":"cli-secret"}"#);
    let safe = s.store().safe_settings().unwrap();
    assert_eq!(
        safe.hackmd_cli_config,
        CliConfigStatus { has_access_token: true, has_custom_endpoint: false }
    );
    assert!(!serde_json::to_string(&safe).unwrap().contains("cli-secret"));
}

// "ignores invalid hackmd-cli config JSON for safe settings"
#[test]
fn an_invalid_cli_config_offers_nothing() {
    let s = setup();
    s.write_cli_config("{ invalid json");
    assert_eq!(s.store().cli_config_status(), CliConfigStatus::default());
}

// "reports custom hackmd-cli endpoints and blocks token import"
#[test]
fn a_custom_cli_endpoint_blocks_import() {
    let s = setup();
    s.write_cli_config(
        r#"{"accessToken":"enterprise-token","hackmdAPIEndpointURL":"https://hackmd.example.com/api"}"#,
    );
    let store = s.store();
    assert_eq!(
        store.cli_config_status(),
        CliConfigStatus { has_access_token: true, has_custom_endpoint: true }
    );
    assert!(
        store.read_cli_token().unwrap_err().to_string().contains("custom endpoint import is not supported")
    );
}

// "reads the hackmd-cli access token only for main-process import"
#[test]
fn the_cli_token_is_read_trimmed() {
    let s = setup();
    s.write_cli_config(r#"{"accessToken":" cli-secret "}"#);
    assert_eq!(s.store().read_cli_token().unwrap(), "cli-secret");
}

// Damaged settings file

const DAMAGED: &str =
    r#"{"title":"Workspace","hackmdApiTokenEncrypted":{"version":1},"localVault":{"path":"/tmp/vault"}"#;

// "reports missing and valid files as readable, and malformed or unreadable files as problems"
#[test]
fn inspect_reports_only_damaged_files() {
    let s = setup();
    let mut store = s.store();
    assert_eq!(store.inspect(), None);
    store.update(title("Valid")).unwrap();
    assert_eq!(store.inspect(), None);
    s.write_settings(DAMAGED);
    let problem = store.inspect().unwrap();
    assert_eq!(
        problem,
        Problem {
            kind: ProblemKind::Invalid,
            message: "Invalid JSON format".into(),
            path: s.settings_path()
        }
    );
    s.write_settings("[]");
    assert_eq!(store.inspect().unwrap().kind, ProblemKind::Invalid);
    fs::remove_file(s.settings_path()).unwrap();
    fs::create_dir(s.settings_path()).unwrap();
    assert_eq!(store.inspect().unwrap().kind, ProblemKind::Unreadable);
}

// "never writes defaults over a damaged file during normal reads and updates"
#[test]
fn reads_and_updates_never_overwrite_a_damaged_file() {
    let s = setup();
    s.write_settings(DAMAGED);
    let mut store = s.store();
    assert_eq!(store.read().unwrap_err().to_string(), "Invalid JSON format");
    assert_eq!(store.safe_settings().unwrap_err().to_string(), "Invalid JSON format");
    assert_eq!(store.update(title("Overwrite")).unwrap_err().to_string(), "Invalid JSON format");
    assert_eq!(store.read_token().unwrap_err().to_string(), "Invalid JSON format");
    assert_eq!(s.content(), DAMAGED);
    assert_eq!(s.files(), ["settings.json"]);
}

// "keeps the exact damaged bytes as a backup before writing valid defaults"
#[test]
fn reset_backs_up_the_exact_bytes_then_writes_defaults() {
    let s = setup();
    s.write_settings(DAMAGED);
    let mut store = s.store();
    let backup = store.reset_damaged().unwrap().unwrap();
    assert!(backup.to_string_lossy().contains("settings.json.damaged-"));
    assert_eq!(fs::read_to_string(&backup).unwrap(), DAMAGED);
    assert_eq!(store.inspect(), None);
    let settings = store.read().unwrap();
    assert_eq!(settings.title, crate::DEFAULT_TITLE);
    assert_eq!(settings.local_vault, LocalVaults::default());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(s.settings_path()).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

// "leaves a readable file alone and keeps the damaged file when the backup move fails"
#[test]
fn reset_leaves_a_readable_file_alone_and_survives_a_failed_backup() {
    let s = setup();
    let mut store = s.store();
    store.update(Update { title: Some("Valid".into()), ..choose("/tmp/vault") }).unwrap();
    let valid = s.content();
    assert_eq!(store.reset_damaged().unwrap(), None);
    assert_eq!(s.content(), valid);

    s.write_settings(DAMAGED);
    store.faults.fail_rename.set(true);
    assert_eq!(store.reset_damaged().unwrap_err().to_string(), "Test disk failure");
    assert_eq!(s.content(), DAMAGED);
    assert_eq!(s.files(), ["settings.json"]);
}

// "restores the damaged file when defaults cannot be written, so startup stays blocked"
#[test]
fn reset_restores_the_damaged_file_when_defaults_cannot_be_written() {
    let s = setup();
    s.write_settings(DAMAGED);
    let mut store = s.store();
    store.faults.fail_open.set(true);
    let error = store.reset_damaged().unwrap_err().to_string();
    assert!(error.ends_with("The original file was restored."), "{error}");
    assert_eq!(s.content(), DAMAGED);
    assert_eq!(s.files(), ["settings.json"]);
    assert_eq!(store.inspect().unwrap().kind, ProblemKind::Invalid);
}

// "reports the backup path when defaults cannot be written and the restore fails"
#[test]
fn reset_names_the_backup_when_the_restore_fails_too() {
    let s = setup();
    s.write_settings(DAMAGED);
    let mut store = s.store();
    store.faults.fail_open.set(true);
    store.faults.renames_left.set(Some(1));
    let error = store.reset_damaged().unwrap_err().to_string();
    let backup = s.files().into_iter().find(|f| f.starts_with("settings.json.damaged-")).unwrap();
    let backup = s.home.path().join(".hackdesk").join(backup);
    assert!(error.contains(&format!("The damaged file is saved as {}.", backup.display())), "{error}");
    assert_eq!(fs::read_to_string(backup).unwrap(), DAMAGED);
}

#[test]
fn backup_names_use_an_iso_time() {
    let time = SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(1_765_531_800_123);
    assert_eq!(iso_stamp(time), "2025-12-12T09-30-00-123Z");
    assert_eq!(iso_stamp(SystemTime::UNIX_EPOCH), "1970-01-01T00-00-00-000Z");
}
