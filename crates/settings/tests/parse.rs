//! Reading and writing settings JSON. Each test names the HackDesk test it ports, from
//! `src/lib/settings.test.ts`.

use hackdesk_settings::*;
use serde_json::json;

fn stored(value: serde_json::Value) -> Settings {
    Settings::parse_stored(&value.to_string()).unwrap()
}

fn strict(value: serde_json::Value) -> Result<Settings, Invalid> {
    Settings::parse(&value.to_string())
}

// "defaults older settings to character navigation and preserves explicit disable"
#[test]
fn older_files_get_character_navigation_and_key_hints() {
    assert!(
        Settings::parse(r#"{"title":"HackDesk"}"#).unwrap().keyboard_navigation.character_shortcuts_enabled
    );
    let off =
        stored(json!({ "title": "HackDesk", "keyboardNavigation": { "characterShortcutsEnabled": false } }));
    assert!(!off.keyboard_navigation.character_shortcuts_enabled);
    assert!(off.keyboard_navigation.key_hints_visible, "files from before key hints show them");
}

// "parses valid settings content"
#[test]
fn a_title_alone_gets_every_default() {
    let parsed = Settings::parse(r#"{"title":"Workspace"}"#).unwrap();
    assert_eq!(parsed, Settings { title: "Workspace".into(), ..Settings::default() });
}

// "keeps agent access off by default and drops a damaged agent bridge section"
#[test]
fn agent_access_is_off_by_default() {
    assert!(!Settings::default().agent_bridge.enabled);
    assert!(stored(json!({ "title": "W", "agentBridge": { "enabled": true } })).agent_bridge.enabled);
    assert!(!stored(json!({ "title": "W", "agentBridge": { "enabled": "yes" } })).agent_bridge.enabled);
}

// "keeps opened HackMD notes offline by default and drops a damaged offline section"
#[test]
fn opened_notes_are_kept_offline_by_default() {
    assert!(Settings::default().offline.keep_hackmd_notes);
    assert!(
        !stored(json!({ "title": "W", "offline": { "keepHackmdNotes": false } })).offline.keep_hackmd_notes
    );
    assert!(
        stored(json!({ "title": "W", "offline": { "keepHackmdNotes": "no" } })).offline.keep_hackmd_notes
    );
}

// "closes Quick Hack after capture by default and drops a damaged Quick Hack setting alone"
#[test]
fn a_damaged_quick_hack_setting_falls_back_alone() {
    let d = QuickCapture::default();
    assert_eq!(
        (d.keep_open, d.pin_shortcut.as_str(), d.toggle_shortcut.as_str()),
        (false, "mod+shift+p", "control+alt+h")
    );
    let qc = |value| stored(json!({ "title": "W", "quickCapture": value })).quick_capture;
    let open = QuickCapture { keep_open: true, ..QuickCapture::default() };
    assert_eq!(qc(json!({ "keepOpen": true })), open);
    assert_eq!(qc(json!({ "keepOpen": "yes" })), d);
    assert_eq!(
        qc(json!({ "keepOpen": true, "pinShortcut": "Mod+Alt+K" })),
        QuickCapture { pin_shortcut: "mod+alt+k".into(), ..open.clone() }
    );
    // Mod+B is bold in Quick Hack: the pin falls back without turning Keep open off.
    assert_eq!(
        qc(json!({ "keepOpen": true, "pinShortcut": "mod+b", "toggleShortcut": "Control+Shift+Space" })),
        QuickCapture { toggle_shortcut: "control+shift+space".into(), ..open.clone() }
    );
    // A global hotkey without Command, Control or Alt would take keys from every app.
    assert_eq!(qc(json!({ "keepOpen": true, "toggleShortcut": "shift+f5" })), open);
    assert_eq!(qc(json!("on")), d);
}

// "keeps dictation off until turned on and drops a damaged dictation section"
#[test]
fn dictation_is_off_until_turned_on() {
    assert_eq!(Settings::default().dictation, Dictation { enabled: false, locale: None });
    assert_eq!(
        stored(json!({ "title": "W", "dictation": { "enabled": true, "locale": "zh-TW" } })).dictation,
        Dictation { enabled: true, locale: Some("zh-TW".into()) }
    );
    assert_eq!(
        stored(json!({ "title": "W", "dictation": { "enabled": "yes" } })).dictation,
        Dictation::default()
    );
}

// "keeps AI providers off unless turned on and drops a damaged AI section"
#[test]
fn ai_providers_are_off_unless_turned_on() {
    let d = Settings::default();
    assert!(!d.ai.providers.codex.enabled && !d.ai.providers.claude.enabled);
    let s = stored(json!({
        "title": "HackDesk",
        "ai": { "providers": { "claude": { "enabled": true, "model": "haiku" } }, "defaultProvider": "claude" },
    }));
    assert_eq!(
        s.ai.providers.claude,
        AiProviderSettings {
            enabled: true,
            model: Some("haiku".into()),
            command_path: None,
            ignore_api_key: false
        }
    );
    assert!(!s.ai.providers.codex.enabled);
    assert_eq!(s.ai.default_provider, Some(AiProvider::Claude));
    assert_eq!(
        stored(json!({ "title": "HackDesk", "ai": { "defaultProvider": "gemini" } })).ai,
        Ai::default()
    );
}

// "keeps saved AI commands and drops only a damaged one"
#[test]
fn a_damaged_ai_command_is_dropped_alone() {
    let command = json!({
        "id": "0b6a8f4e-2d64-4f0e-9a6c-3f1f2a1c9d10",
        "name": "Meeting notes",
        "prompt": "Turn into meeting notes",
        "delivery": "insert-below",
    });
    let mut duplicate = command.clone();
    duplicate["name"] = json!("Duplicate id");
    let mut not_uuid = command.clone();
    not_uuid["id"] = json!("c1");
    let s = stored(json!({
        "title": "HackDesk",
        "ai": {
            "providers": { "claude": { "enabled": true } },
            "customCommands": [
                command,
                { "id": "1b6a8f4e-2d64-4f0e-9a6c-3f1f2a1c9d10", "name": "", "prompt": "x", "delivery": "replace" },
                duplicate,
                not_uuid,
                "junk",
            ],
        },
    }));
    assert_eq!(
        s.ai.custom_commands,
        [AiCommand {
            id: "0b6a8f4e-2d64-4f0e-9a6c-3f1f2a1c9d10".into(),
            name: "Meeting notes".into(),
            prompt: "Turn into meeting notes".into(),
            delivery: AiDelivery::InsertBelow,
        }]
    );
    assert!(s.ai.providers.claude.enabled, "a damaged command must not reset the provider switches");
    assert!(Settings::parse(r#"{"title":"HackDesk"}"#).unwrap().ai.custom_commands.is_empty());
}

// "parses appearance settings when present"
#[test]
fn appearance_is_read_when_present() {
    let s = strict(json!({
        "title": "Workspace",
        "appearance": { "theme": "dark", "presetId": "noctis", "customSeed": { "primary": "#123ABC" } },
    }))
    .unwrap();
    assert_eq!(
        s.appearance,
        Appearance {
            theme: ThemeMode::Dark,
            preset_id: ThemePreset::Noctis,
            custom_seed: ThemeSeed { primary: Some("#123ABC".into()), ..ThemeSeed::default() },
            typography: Typography::default(),
        }
    );
    assert_eq!(
        s,
        Settings { title: "Workspace".into(), appearance: s.appearance.clone(), ..Settings::default() }
    );
}

// "parses the %s editor mode"
#[test]
fn every_editor_mode_is_read() {
    for (name, mode) in [
        ("standard", EditorMode::Standard),
        ("vim", EditorMode::Vim),
        ("helix", EditorMode::Helix),
        ("emacs", EditorMode::Emacs),
        ("kakoune", EditorMode::Kakoune),
    ] {
        assert_eq!(strict(json!({ "title": "W", "editor": { "mode": name } })).unwrap().editor.mode, mode);
    }
}

// "parses a stored app icon" and "falls back to the default app icon when the stored one no longer exists"
#[test]
fn an_icon_that_no_longer_exists_falls_back() {
    assert_eq!(strict(json!({ "title": "W", "appIcon": "nightly" })).unwrap().app_icon, "nightly");
    assert_eq!(strict(json!({ "title": "W", "appIcon": "retired-icon" })).unwrap().app_icon, "system");
}

// "rejects an unknown editor mode"
#[test]
fn an_unknown_editor_mode_is_an_error() {
    assert_eq!(
        strict(json!({ "title": "W", "editor": { "mode": "nano" } })),
        Err(Invalid("Invalid option".into()))
    );
}

// "parses appearance typography and mainstream presets"
#[test]
fn typography_and_presets_are_read() {
    let s = strict(json!({
        "title": "W",
        "appearance": {
            "theme": "dark",
            "presetId": "gruvbox",
            "customSeed": {},
            "typography": {
                "uiFontStack": "system-ui, sans-serif",
                "editorFontStack": "\"JetBrains Mono\", ui-monospace, monospace",
                "uiFontSize": 16,
                "editorFontSize": 18,
            },
        },
    }))
    .unwrap();
    assert_eq!(s.appearance.preset_id, ThemePreset::Gruvbox);
    assert_eq!(
        s.appearance.typography,
        Typography {
            ui_font_stack: "system-ui, sans-serif".into(),
            editor_font_stack: "\"JetBrains Mono\", ui-monospace, monospace".into(),
            ui_font_size: 16,
            editor_font_size: 18,
            // Files from before the setting existed get the default.
            font_smoothing: FontSmoothing::Antialiased,
        }
    );
}

// "fills missing font sizes from the typography defaults"
#[test]
fn missing_font_sizes_take_the_defaults() {
    let s = strict(json!({
        "title": "W",
        "appearance": { "typography": { "uiFontStack": "system-ui, sans-serif", "editorFontStack": "ui-monospace, monospace" } },
    }))
    .unwrap();
    assert_eq!((s.appearance.typography.ui_font_size, s.appearance.typography.editor_font_size), (14, 15));
}

// "rejects unsafe custom font stacks"
#[test]
fn unsafe_font_stacks_are_errors() {
    let s = strict(
        json!({ "title": "W", "appearance": { "typography": { "uiFontStack": "Inter; color: red" } } }),
    );
    assert_eq!(
        s,
        Err(Invalid("Use comma-separated font family names without CSS functions or declarations.".into()))
    );
    assert!(!is_safe_font_stack("url(evil)"));
    assert!(!is_safe_font_stack("var (--x)"));
    assert!(is_safe_font_stack("\"Source Code Pro\", 'PingFang TC', monospace"));
}

// "rejects %s" (font sizes out of range or fractional)
#[test]
fn font_sizes_out_of_range_are_errors() {
    for (ui, editor) in [(11.0, 14.0), (19.0, 14.0), (14.5, 14.0), (14.0, 9.0), (14.0, 33.0)] {
        let s = strict(
            json!({ "title": "W", "appearance": { "typography": { "uiFontSize": ui, "editorFontSize": editor } } }),
        );
        assert!(s.is_err(), "{ui} {editor}");
    }
    let whole = strict(json!({ "title": "W", "appearance": { "typography": { "uiFontSize": 14.0 } } }));
    assert_eq!(
        whole.unwrap().appearance.typography.ui_font_size,
        14,
        "14.0 is a whole number, as in JavaScript"
    );
}

// "throws a clear error for invalid JSON" and "reports malformed stored JSON instead of replacing it with defaults"
#[test]
fn invalid_json_is_reported() {
    assert_eq!(Settings::parse("{"), Err(Invalid("Invalid JSON format".into())));
    assert_eq!(Settings::parse_stored("{"), Err(Invalid("Invalid JSON format".into())));
}

// "throws a validation error for invalid settings shape"
#[test]
fn an_empty_title_is_an_error() {
    let s = Settings { title: String::new(), ..Settings::default() };
    assert_eq!(s.validate(), Err(Invalid("Title is required".into())));
}

// "parses valid shortcut overrides and rejects invalid shortcut settings"
#[test]
fn shortcut_overrides_are_checked() {
    let s = strict(json!({
        "title": "W",
        "shortcuts": { "open-command-palette": "mod+shift+p", "open-quick-open": "none" },
    }))
    .unwrap();
    assert_eq!(s.shortcuts.get("open-command-palette").map(String::as_str), Some("mod+shift+p"));
    assert_eq!(s.shortcuts.get("open-quick-open").map(String::as_str), Some("none"));
    assert_eq!(
        strict(json!({ "title": "W", "shortcuts": { "not-real": "mod+j" } })),
        Err(Invalid("Unknown shortcut action: not-real".into()))
    );
    let bare = strict(json!({ "title": "W", "shortcuts": { "open-command-palette": "j" } }));
    assert!(bare.unwrap_err().0.starts_with("Use a modifier-based shortcut"));
}

// "defaults old settings to all-current-teams navigation and parses an explicit pin order"
#[test]
fn pinned_teams_keep_their_order() {
    assert_eq!(strict(json!({ "title": "W" })).unwrap().workspace_navigation.pinned_team_ids, None);
    let s = strict(json!({ "title": "W", "workspaceNavigation": { "pinnedTeamIds": ["team-2", "team-1"] } }));
    assert_eq!(s.unwrap().workspace_navigation.pinned_team_ids, Some(vec!["team-2".into(), "team-1".into()]));
}

// "rejects duplicate pinned team IDs"
#[test]
fn pinned_teams_must_be_unique() {
    let s = strict(json!({ "title": "W", "workspaceNavigation": { "pinnedTeamIds": ["team-1", "team-1"] } }));
    assert_eq!(s, Err(Invalid("Pinned team IDs must be unique.".into())));
}

// "keeps valid stored fields when another field is invalid"
#[test]
fn one_invalid_field_leaves_the_others() {
    let s = stored(json!({
        "title": "Workspace",
        "hackmdApiToken": "secret-token",
        "localVault": { "vaults": [{ "id": "vault-1", "path": "/tmp/vault" }], "activeVaultId": "vault-1" },
        "editor": { "mode": "nano" },
        "shortcuts": { "open-command-palette": "mod+shift+p", "removed-action": "mod+j" },
    }));
    assert_eq!(s.title, "Workspace");
    assert_eq!(s.hackmd_api_token, "secret-token");
    assert_eq!(s.editor, Editor::default());
    assert_eq!(s.shortcuts.keys().collect::<Vec<_>>(), ["open-command-palette"]);
    assert_eq!(s.local_vault.active_path(), Some("/tmp/vault"));
}

// "serializes validated settings with stable formatting"
#[test]
fn settings_are_written_as_hackdesk_writes_them() {
    let s =
        Settings { title: "Workspace".into(), hackmd_api_token: "token-123".into(), ..Settings::default() };
    let expected = include_str!("fixtures/default-settings.json");
    assert_eq!(s.to_json().unwrap(), expected.trim_end());
}

#[test]
fn a_file_that_is_not_an_object_is_an_error() {
    assert!(Settings::parse_stored("[]").is_err());
    assert!(Settings::parse_stored("\"x\"").is_err());
}

#[test]
fn strict_reads_refuse_null_where_a_section_is_expected() {
    assert!(strict(json!({ "title": "W", "editor": null })).is_err());
    assert!(strict(json!({ "title": "W", "dictation": { "locale": null } })).is_ok(), "locale may be null");
}
