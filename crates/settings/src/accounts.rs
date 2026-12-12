//! The HackMD accounts HackDesk is signed in to. Tokens are not here: they are stored
//! encrypted, by account id, next to the settings (see `store`).

use crate::json::{js_len, new_id, stored_id};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashSet;

pub const MAX_ACCOUNTS: usize = 10;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HackmdAccounts {
    pub accounts: Vec<Account>,
    pub active_account_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Account {
    /// Stable, so switching accounts never pairs one account with another's token.
    pub id: String,
    /// Usually the HackMD username; blank until one is known.
    pub label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccountLimitReached;

impl std::fmt::Display for AccountLimitReached {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Account limit reached. Remove an account before adding another.")
    }
}

impl std::error::Error for AccountLimitReached {}

/// A label is trimmed; one longer than 200 characters is dropped.
fn label(value: Option<&Value>) -> String {
    let label = value.and_then(Value::as_str).unwrap_or("").trim();
    if js_len(label) <= 200 { label.to_string() } else { String::new() }
}

impl HackmdAccounts {
    /// Reads any stored value. Never fails: damaged entries are dropped, entries without an id
    /// get one, and an unknown active id falls back to the first account.
    pub fn from_stored(value: Option<&Value>) -> Self {
        let source = value.and_then(Value::as_object);
        let mut seen = HashSet::new();
        let mut accounts = Vec::new();
        for raw in source.and_then(|s| s.get("accounts")).and_then(Value::as_array).into_iter().flatten() {
            let Some(raw) = raw.as_object() else { continue };
            let id = stored_id(raw.get("id")).unwrap_or_else(new_id);
            if !seen.insert(id.clone()) {
                continue;
            }
            accounts.push(Account { id, label: label(raw.get("label")) });
            if accounts.len() >= MAX_ACCOUNTS {
                break;
            }
        }
        let active = source
            .and_then(|s| s.get("activeAccountId"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| seen.contains(*id))
            .map(str::to_string);
        let active_account_id = active.or_else(|| accounts.first().map(|a| a.id.clone()));
        Self { accounts, active_account_id }
    }

    /// The active account, or the first one if the active id is unknown.
    pub fn active(&self) -> Option<&Account> {
        self.accounts
            .iter()
            .find(|a| Some(&a.id) == self.active_account_id.as_ref())
            .or(self.accounts.first())
    }

    /// Adds an account and makes it active. A blank label stays blank until a username names it.
    pub fn add(&mut self, label: &str) -> Result<&Account, AccountLimitReached> {
        if self.accounts.len() >= MAX_ACCOUNTS {
            return Err(AccountLimitReached);
        }
        let label = label.trim();
        let label = if js_len(label) <= 200 { label.to_string() } else { String::new() };
        let id = new_id();
        self.active_account_id = Some(id.clone());
        self.accounts.push(Account { id, label });
        Ok(self.accounts.last().expect("just pushed"))
    }

    /// Makes `id` active. Returns false, changing nothing, when there is no such account.
    pub fn activate(&mut self, id: &str) -> bool {
        if !self.accounts.iter().any(|a| a.id == id) {
            return false;
        }
        self.active_account_id = Some(id.to_string());
        true
    }

    /// Forgets `id`. If it was active, the first remaining account becomes active. Returns false,
    /// changing nothing, when there is no such account.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.accounts.len();
        self.accounts.retain(|a| a.id != id);
        if self.accounts.len() == before {
            return false;
        }
        let still_known = |active: &String| self.accounts.iter().any(|a| &a.id == active);
        if !self.active_account_id.as_ref().is_some_and(still_known) {
            self.active_account_id = self.accounts.first().map(|a| a.id.clone());
        }
        true
    }

    /// Renames the active account.
    pub fn set_active_label(&mut self, label: &str) {
        let Some(id) = self.active().map(|a| a.id.clone()) else { return };
        if let Some(account) = self.accounts.iter_mut().find(|a| a.id == id) {
            account.label = label.trim().chars().take(200).collect();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // src/lib/settings.test.ts: "normalizes stored account lists and repairs the active account"
    #[test]
    fn stored_lists_are_repaired() {
        assert_eq!(HackmdAccounts::from_stored(Some(&json!({ "nope": true }))), HackmdAccounts::default());
        let stored = HackmdAccounts::from_stored(Some(&json!({
            "accounts": [
                { "id": "one", "label": "@ada" },
                { "id": "two", "label": "second" },
                { "id": "", "label": "blank id" },
                "junk",
            ],
            "activeAccountId": "missing",
        })));
        let labels: Vec<&str> = stored.accounts.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels, ["@ada", "second", "blank id"]);
        assert_eq!(stored.active_account_id.as_deref(), Some("one"));
        assert_eq!(stored.active().unwrap().label, "@ada");
    }

    // src/lib/settings.test.ts: "adds, activates and forgets accounts through pure helpers"
    #[test]
    fn accounts_are_added_activated_and_forgotten() {
        let mut accounts = HackmdAccounts::default();
        accounts.add("@ada").unwrap();
        assert_eq!(accounts.active().unwrap().label, "@ada");
        accounts.add("  ").unwrap();
        assert_eq!(accounts.accounts.iter().map(|a| a.label.as_str()).collect::<Vec<_>>(), ["@ada", ""]);
        assert_eq!(accounts.active().unwrap().label, "");

        let first = accounts.accounts[0].id.clone();
        let second = accounts.accounts[1].id.clone();
        assert!(accounts.activate(&first));
        assert_eq!(accounts.active().unwrap().label, "@ada");
        let before = accounts.clone();
        assert!(!accounts.activate("missing"));
        assert!(!accounts.remove("missing"));
        assert_eq!(accounts, before);

        assert!(accounts.remove(&second));
        assert_eq!(accounts.active().unwrap().label, "@ada");
        assert!(accounts.remove(&first));
        assert_eq!(accounts, HackmdAccounts::default());
    }

    #[test]
    fn there_are_at_most_ten_accounts() {
        let mut accounts = HackmdAccounts::default();
        for _ in 0..MAX_ACCOUNTS {
            accounts.add("").unwrap();
        }
        assert_eq!(accounts.add(""), Err(AccountLimitReached));
    }
}
