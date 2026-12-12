//! What settings hold, and their defaults.
//!
//! Fields serialize in the order and with the names HackDesk writes (`settings.json`), so the
//! native app reads and writes the same file.

use crate::accounts::HackmdAccounts;
use crate::catalog::DEFAULT_APP_ICON;
use crate::shortcut::{DEFAULT_QUICK_CAPTURE_PIN, DEFAULT_QUICK_CAPTURE_TOGGLE};
use crate::vaults::LocalVaults;
use serde::Serialize;
use std::collections::BTreeMap;

pub const DEFAULT_TITLE: &str = "HackDesk";

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub title: String,
    /// Only set in files from before tokens were encrypted; see `store`.
    pub hackmd_api_token: String,
    pub hackmd_accounts: HackmdAccounts,
    pub appearance: Appearance,
    pub onboarding: Onboarding,
    pub local_vault: LocalVaults,
    pub editor: Editor,
    /// Action id → shortcut (`mod+shift+p`, or `none` to turn the action's shortcut off).
    pub shortcuts: BTreeMap<String, String>,
    pub keyboard_navigation: KeyboardNavigation,
    pub workspace_navigation: WorkspaceNavigation,
    pub ai: Ai,
    pub dictation: Dictation,
    pub offline: Offline,
    pub agent_bridge: AgentBridge,
    pub quick_capture: QuickCapture,
    pub app_icon: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            title: DEFAULT_TITLE.into(),
            hackmd_api_token: String::new(),
            hackmd_accounts: HackmdAccounts::default(),
            appearance: Appearance::default(),
            onboarding: Onboarding::default(),
            local_vault: LocalVaults::default(),
            editor: Editor::default(),
            shortcuts: BTreeMap::new(),
            keyboard_navigation: KeyboardNavigation::default(),
            workspace_navigation: WorkspaceNavigation::default(),
            ai: Ai::default(),
            dictation: Dictation::default(),
            offline: Offline::default(),
            agent_bridge: AgentBridge::default(),
            quick_capture: QuickCapture::default(),
            app_icon: DEFAULT_APP_ICON.into(),
        }
    }
}

// Appearance

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Appearance {
    pub theme: ThemeMode,
    pub preset_id: ThemePreset,
    /// Colors the user picked over the preset's, as `#RRGGBB`.
    pub custom_seed: ThemeSeed,
    pub typography: Typography,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Dark,
    Light,
    #[default]
    System,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemePreset {
    #[default]
    HackmdNeo,
    Solarized,
    Catppuccin,
    Dracula,
    Gruvbox,
    Noctis,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ThemeSeed {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neutral: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub success: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destructive: Option<String>,
}

pub const DEFAULT_UI_FONT_STACK: &str = "Inter, system-ui, sans-serif";
pub const DEFAULT_EDITOR_FONT_STACK: &str = "Inter, system-ui, sans-serif";
pub const UI_FONT_SIZES: (i64, i64) = (12, 18);
pub const EDITOR_FONT_SIZES: (i64, i64) = (10, 32);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Typography {
    /// A CSS-style list of font families, such as `Inter, system-ui, sans-serif`.
    pub ui_font_stack: String,
    pub editor_font_stack: String,
    pub ui_font_size: i64,
    pub editor_font_size: i64,
    pub font_smoothing: FontSmoothing,
}

impl Default for Typography {
    fn default() -> Self {
        Self {
            ui_font_stack: DEFAULT_UI_FONT_STACK.into(),
            editor_font_stack: DEFAULT_EDITOR_FONT_STACK.into(),
            ui_font_size: 14,
            editor_font_size: 15,
            font_smoothing: FontSmoothing::Antialiased,
        }
    }
}

/// `Antialiased` draws text in grayscale with thin stems, as native macOS apps do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FontSmoothing {
    #[default]
    Antialiased,
    Auto,
}

// The rest

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Onboarding {
    /// The user chose "Later" when asked to connect HackMD.
    pub hackmd_token_setup_deferred: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Editor {
    pub mode: EditorMode,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EditorMode {
    #[default]
    Standard,
    Emacs,
    Vim,
    Helix,
    Kakoune,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyboardNavigation {
    pub character_shortcuts_enabled: bool,
    /// The line of keys for where focus is, at the bottom of the window.
    pub key_hints_visible: bool,
}

impl Default for KeyboardNavigation {
    fn default() -> Self {
        Self { character_shortcuts_enabled: true, key_hints_visible: true }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceNavigation {
    /// HackMD teams pinned in the sidebar, in order; `None` shows all current teams.
    pub pinned_team_ids: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ai {
    pub providers: AiProviders,
    pub default_provider: Option<AiProvider>,
    /// Shows the "✦ AI" button after selecting text with the mouse.
    pub selection_chip: bool,
    pub translate_language: String,
    pub custom_commands: Vec<AiCommand>,
}

impl Default for Ai {
    fn default() -> Self {
        Self {
            providers: AiProviders::default(),
            default_provider: None,
            selection_chip: true,
            translate_language: "English".into(),
            custom_commands: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AiProvider {
    Codex,
    Claude,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct AiProviders {
    pub codex: AiProviderSettings,
    pub claude: AiProviderSettings,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderSettings {
    /// Off until the user turns it on: the switch is their permission to run that command.
    pub enabled: bool,
    pub model: Option<String>,
    pub command_path: Option<String>,
    /// Claude only: run without `ANTHROPIC_API_KEY`, so the claude.ai sign-in is used.
    pub ignore_api_key: bool,
}

pub const MAX_AI_COMMANDS: usize = 50;
pub const MAX_AI_COMMAND_NAME: usize = 60;
pub const MAX_AI_COMMAND_PROMPT: usize = 2_000;

/// A prompt saved under a name, offered in the ⌘K menu.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AiCommand {
    pub id: String,
    pub name: String,
    pub prompt: String,
    pub delivery: AiDelivery,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum AiDelivery {
    Replace,
    InsertBelow,
}

pub const MAX_DICTATION_LOCALE: usize = 35;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Dictation {
    /// Off until the user turns it on, which is their consent to using the microphone.
    pub enabled: bool,
    /// A BCP 47 tag such as `zh-TW`; `None` follows the system's preferred languages.
    pub locale: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Offline {
    /// Keeps opened HackMD notes on this computer for reading and searching offline.
    pub keep_hackmd_notes: bool,
}

impl Default for Offline {
    fn default() -> Self {
        Self { keep_hackmd_notes: true }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct AgentBridge {
    /// Lets coding agents on this computer reach HackDesk's local API. Off until turned on.
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickCapture {
    /// Keeps the Quick Hack popup open after a capture, ready for the next one.
    pub keep_open: bool,
    /// Pins or unpins the open popup; `none` turns it off.
    pub pin_shortcut: String,
    /// The global hotkey that opens and closes Quick Hack from any app; `none` turns it off.
    pub toggle_shortcut: String,
}

impl Default for QuickCapture {
    fn default() -> Self {
        Self {
            keep_open: false,
            pin_shortcut: DEFAULT_QUICK_CAPTURE_PIN.into(),
            toggle_shortcut: DEFAULT_QUICK_CAPTURE_TOGGLE.into(),
        }
    }
}
