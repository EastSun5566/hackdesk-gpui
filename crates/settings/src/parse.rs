//! Reading settings from JSON.
//!
//! There are two ways to read, as in HackDesk (`src/lib/settings.ts`):
//!
//! - [`Settings::parse`] is strict: any invalid value is an error. It checks settings before they
//!   are written.
//! - [`Settings::parse_stored`] reads the settings file. A damaged section falls back to its
//!   default on its own, so one bad value never resets everything. Only a file that is not JSON,
//!   or not a JSON object, is an error: then the user decides what to do (see `store`).
//!
//! In both, a missing field takes its default.

use crate::Invalid;
use crate::accounts::HackmdAccounts;
use crate::catalog::{ACTION_IDS, APP_ICON_IDS, DEFAULT_APP_ICON};
use crate::json::{self, Object, boolean, integer, is_uuid, js_len, nullable_string, one_of, string};
use crate::model::*;
use crate::shortcut;
use crate::vaults::LocalVaults;
use serde_json::Value;
use std::collections::BTreeMap;

const FONT_STACK_MESSAGE: &str =
    "Use comma-separated font family names without CSS functions or declarations.";
const SHORTCUT_MESSAGE: &str =
    "Use a modifier-based shortcut that is not reserved by the editor or operating system.";
const PIN_MESSAGE: &str = "Use a shortcut with Command, Control or Alt that Quick Hack does not already use.";
const TOGGLE_MESSAGE: &str =
    "Use a shortcut with Command, Control or Alt and a letter, number or function key.";

impl Settings {
    /// Reads settings strictly: any invalid value is an error.
    pub fn parse(content: &str) -> Result<Self, Invalid> {
        Self::from_value(&parse_json(content)?)
    }

    /// Reads the settings file: each damaged section falls back to its default alone.
    pub fn parse_stored(content: &str) -> Result<Self, Invalid> {
        let value = parse_json(content)?;
        let o = value.as_object().ok_or_else(|| Invalid::expected("settings", "object"))?;
        let d = Settings::default();
        Ok(Self {
            title: title(o.get("title")).unwrap_or(d.title),
            hackmd_api_token: api_token(o.get("hackmdApiToken")).unwrap_or(d.hackmd_api_token),
            hackmd_accounts: HackmdAccounts::from_stored(o.get("hackmdAccounts")),
            appearance: appearance(o.get("appearance")).unwrap_or(d.appearance),
            onboarding: onboarding(o.get("onboarding")).unwrap_or(d.onboarding),
            local_vault: LocalVaults::from_stored(o.get("localVault")),
            editor: editor(o.get("editor")).unwrap_or(d.editor),
            shortcuts: stored_shortcuts(o.get("shortcuts")),
            keyboard_navigation: keyboard_navigation(o.get("keyboardNavigation"))
                .unwrap_or(d.keyboard_navigation),
            workspace_navigation: workspace_navigation(o.get("workspaceNavigation"))
                .unwrap_or(d.workspace_navigation),
            ai: ai(o.get("ai")).unwrap_or(d.ai),
            dictation: dictation(o.get("dictation")).unwrap_or(d.dictation),
            offline: offline(o.get("offline")).unwrap_or(d.offline),
            agent_bridge: agent_bridge(o.get("agentBridge")).unwrap_or(d.agent_bridge),
            quick_capture: stored_quick_capture(o.get("quickCapture")),
            app_icon: app_icon(o.get("appIcon")),
        })
    }

    /// Reads settings strictly from a JSON value.
    pub fn from_value(value: &Value) -> Result<Self, Invalid> {
        let o = value.as_object().ok_or_else(|| Invalid::expected("settings", "object"))?;
        Ok(Self {
            title: title(o.get("title"))?,
            hackmd_api_token: api_token(o.get("hackmdApiToken"))?,
            hackmd_accounts: HackmdAccounts::from_stored(o.get("hackmdAccounts")),
            appearance: appearance(o.get("appearance"))?,
            onboarding: onboarding(o.get("onboarding"))?,
            local_vault: LocalVaults::from_stored(o.get("localVault")),
            editor: editor(o.get("editor"))?,
            shortcuts: shortcuts(o.get("shortcuts"))?,
            keyboard_navigation: keyboard_navigation(o.get("keyboardNavigation"))?,
            workspace_navigation: workspace_navigation(o.get("workspaceNavigation"))?,
            ai: ai(o.get("ai"))?,
            dictation: dictation(o.get("dictation"))?,
            offline: offline(o.get("offline"))?,
            agent_bridge: agent_bridge(o.get("agentBridge"))?,
            quick_capture: quick_capture(o.get("quickCapture"))?,
            app_icon: app_icon(o.get("appIcon")),
        })
    }

    /// Checks settings before they are saved, and returns them normalized (trimmed text, known
    /// ids only, upper-case colors).
    pub fn validate(&self) -> Result<Self, Invalid> {
        let value = serde_json::to_value(self).map_err(|e| Invalid::new(e.to_string()))?;
        Self::from_value(&value)
    }

    /// The JSON HackDesk writes: validated, indented by two spaces.
    pub fn to_json(&self) -> Result<String, Invalid> {
        let valid = self.validate()?;
        serde_json::to_string_pretty(&valid).map_err(|e| Invalid::new(e.to_string()))
    }
}

fn parse_json(content: &str) -> Result<Value, Invalid> {
    serde_json::from_str(content).map_err(|_| Invalid::new("Invalid JSON format"))
}

fn title(value: Option<&Value>) -> Result<String, Invalid> {
    let title = match value {
        Some(Value::String(s)) => s,
        _ => return Err(Invalid::expected("title", "string")),
    };
    if title.is_empty() {
        return Err(Invalid::new("Title is required"));
    }
    if js_len(title) > 50 {
        return Err(Invalid::new("Title too long"));
    }
    Ok(title.clone())
}

fn api_token(value: Option<&Value>) -> Result<String, Invalid> {
    string(value, Some(""), true, (0, usize::MAX), "hackmdApiToken")
}

/// An optional section: missing gives an empty object, so each field takes its default.
fn section<'a>(value: Option<&'a Value>, name: &str) -> Result<&'a Object, Invalid> {
    static EMPTY: std::sync::OnceLock<Object> = std::sync::OnceLock::new();
    Ok(json::object(value, name)?.unwrap_or_else(|| EMPTY.get_or_init(Object::new)))
}

// Appearance

fn appearance(value: Option<&Value>) -> Result<Appearance, Invalid> {
    let o = section(value, "appearance")?;
    let d = Appearance::default();
    Ok(Appearance {
        theme: one_of(
            o.get("theme"),
            d.theme,
            &[("dark", ThemeMode::Dark), ("light", ThemeMode::Light), ("system", ThemeMode::System)],
        )?,
        preset_id: one_of(
            o.get("presetId"),
            d.preset_id,
            &[
                ("hackmd-neo", ThemePreset::HackmdNeo),
                ("solarized", ThemePreset::Solarized),
                ("catppuccin", ThemePreset::Catppuccin),
                ("dracula", ThemePreset::Dracula),
                ("gruvbox", ThemePreset::Gruvbox),
                ("noctis", ThemePreset::Noctis),
            ],
        )?,
        custom_seed: seed(o.get("customSeed"))?,
        typography: typography(o.get("typography"))?,
    })
}

fn seed(value: Option<&Value>) -> Result<ThemeSeed, Invalid> {
    let o = section(value, "customSeed")?;
    let color = |key: &str| -> Result<Option<String>, Invalid> {
        match o.get(key) {
            None => Ok(None),
            Some(Value::String(s)) if is_hex_color(s) => Ok(Some(s.to_uppercase())),
            Some(_) => Err(Invalid::new(format!("customSeed.{key} must be a color such as #1A2B3C"))),
        }
    };
    Ok(ThemeSeed {
        neutral: color("neutral")?,
        primary: color("primary")?,
        success: color("success")?,
        warning: color("warning")?,
        destructive: color("destructive")?,
    })
}

fn is_hex_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn typography(value: Option<&Value>) -> Result<Typography, Invalid> {
    let o = section(value, "typography")?;
    let d = Typography::default();
    let stack = |key: &str, default: &str| -> Result<String, Invalid> {
        let s = string(o.get(key), Some(default), true, (0, usize::MAX), key)?;
        if !s.is_empty() && !is_safe_font_stack(&s) {
            return Err(Invalid::new(FONT_STACK_MESSAGE));
        }
        // An empty stack means the default.
        Ok(if s.is_empty() { default.to_string() } else { normalize_font_stack(&s) })
    };
    Ok(Typography {
        ui_font_stack: stack("uiFontStack", &d.ui_font_stack)?,
        editor_font_stack: stack("editorFontStack", &d.editor_font_stack)?,
        ui_font_size: integer(o.get("uiFontSize"), d.ui_font_size, UI_FONT_SIZES, "uiFontSize")?,
        editor_font_size: integer(
            o.get("editorFontSize"),
            d.editor_font_size,
            EDITOR_FONT_SIZES,
            "editorFontSize",
        )?,
        font_smoothing: one_of(
            o.get("fontSmoothing"),
            d.font_smoothing,
            &[("antialiased", FontSmoothing::Antialiased), ("auto", FontSmoothing::Auto)],
        )?,
    })
}

/// Whether a font stack is only family names: no CSS declarations, functions or imports.
pub fn is_safe_font_stack(stack: &str) -> bool {
    let stack = stack.trim();
    let lower = stack.to_lowercase();
    let calls = ["url", "var", "expression"].iter().any(|f| has_call(&lower, f));
    if stack.is_empty()
        || js_len(stack) > 180
        || stack.contains([';', '{', '}'])
        || lower.contains("@import")
        || calls
    {
        return false;
    }
    stack.split(',').all(|family| {
        let family = family.trim();
        let quoted = |q: char| {
            family.len() >= 3
                && family.starts_with(q)
                && family.ends_with(q)
                && !family[1..family.len() - 1].contains([q, '\\', '\r', '\n'])
        };
        let plain = family.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ' '));
        !family.is_empty() && js_len(family) <= 64 && (quoted('"') || quoted('\'') || plain)
    })
}

/// Whether `text` has `name` followed by optional whitespace and `(`.
fn has_call(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(i, _)| text[i + name.len()..].trim_start().starts_with('('))
}

fn normalize_font_stack(stack: &str) -> String {
    stack.split(',').map(str::trim).filter(|f| !f.is_empty()).collect::<Vec<_>>().join(", ")
}

// Editing and navigation

fn onboarding(value: Option<&Value>) -> Result<Onboarding, Invalid> {
    let o = section(value, "onboarding")?;
    Ok(Onboarding {
        hackmd_token_setup_deferred: boolean(
            o.get("hackmdTokenSetupDeferred"),
            false,
            "hackmdTokenSetupDeferred",
        )?,
    })
}

fn editor(value: Option<&Value>) -> Result<Editor, Invalid> {
    let o = section(value, "editor")?;
    let modes = [
        ("standard", EditorMode::Standard),
        ("emacs", EditorMode::Emacs),
        ("vim", EditorMode::Vim),
        ("helix", EditorMode::Helix),
        ("kakoune", EditorMode::Kakoune),
    ];
    Ok(Editor { mode: one_of(o.get("mode"), EditorMode::Standard, &modes)? })
}

fn shortcuts(value: Option<&Value>) -> Result<BTreeMap<String, String>, Invalid> {
    let o = section(value, "shortcuts")?;
    let mut out = BTreeMap::new();
    for (action, shortcut) in o {
        let shortcut = shortcut.as_str().map(str::trim).filter(|s| shortcut::is_valid_custom(s));
        let shortcut = shortcut.ok_or_else(|| Invalid::new(SHORTCUT_MESSAGE))?;
        if !ACTION_IDS.contains(&action.as_str()) {
            return Err(Invalid::new(format!("Unknown shortcut action: {action}")));
        }
        out.insert(action.clone(), shortcut.to_string());
    }
    Ok(out)
}

/// Stored shortcuts keep every valid override: a removed action or a bad shortcut drops alone.
fn stored_shortcuts(value: Option<&Value>) -> BTreeMap<String, String> {
    let Some(o) = value.and_then(Value::as_object) else { return BTreeMap::new() };
    o.iter()
        .filter(|(action, _)| ACTION_IDS.contains(&action.as_str()))
        .filter_map(|(action, s)| {
            let s = s.as_str()?.trim();
            shortcut::is_valid_custom(s).then(|| (action.clone(), s.to_string()))
        })
        .collect()
}

fn keyboard_navigation(value: Option<&Value>) -> Result<KeyboardNavigation, Invalid> {
    let o = section(value, "keyboardNavigation")?;
    Ok(KeyboardNavigation {
        character_shortcuts_enabled: boolean(
            o.get("characterShortcutsEnabled"),
            true,
            "characterShortcutsEnabled",
        )?,
        key_hints_visible: boolean(o.get("keyHintsVisible"), true, "keyHintsVisible")?,
    })
}

fn workspace_navigation(value: Option<&Value>) -> Result<WorkspaceNavigation, Invalid> {
    let o = section(value, "workspaceNavigation")?;
    let pinned = match o.get("pinnedTeamIds") {
        None | Some(Value::Null) => None,
        Some(Value::Array(ids)) => {
            let ids = ids
                .iter()
                .map(|id| string(Some(id), None, true, (1, usize::MAX), "pinnedTeamIds"))
                .collect::<Result<Vec<_>, _>>()?;
            let unique: std::collections::HashSet<&String> = ids.iter().collect();
            if unique.len() != ids.len() {
                return Err(Invalid::new("Pinned team IDs must be unique."));
            }
            Some(ids)
        }
        Some(_) => return Err(Invalid::expected("pinnedTeamIds", "array")),
    };
    Ok(WorkspaceNavigation { pinned_team_ids: pinned })
}

// Features that are off until turned on

fn ai(value: Option<&Value>) -> Result<Ai, Invalid> {
    let o = section(value, "ai")?;
    let providers = section(o.get("providers"), "providers")?;
    let d = Ai::default();
    let default_provider = match o.get("defaultProvider") {
        None | Some(Value::Null) => None,
        some => Some(one_of(
            some,
            AiProvider::Codex,
            &[("codex", AiProvider::Codex), ("claude", AiProvider::Claude)],
        )?),
    };
    let custom_commands = match o.get("customCommands") {
        None => Vec::new(),
        Some(Value::Array(items)) => ai_commands(items),
        Some(_) => return Err(Invalid::expected("customCommands", "array")),
    };
    Ok(Ai {
        providers: AiProviders {
            codex: ai_provider(providers.get("codex"))?,
            claude: ai_provider(providers.get("claude"))?,
        },
        default_provider,
        selection_chip: boolean(o.get("selectionChip"), true, "selectionChip")?,
        translate_language: string(
            o.get("translateLanguage"),
            Some(&d.translate_language),
            true,
            (1, 64),
            "translateLanguage",
        )?,
        custom_commands,
    })
}

fn ai_provider(value: Option<&Value>) -> Result<AiProviderSettings, Invalid> {
    let o = section(value, "provider")?;
    Ok(AiProviderSettings {
        enabled: boolean(o.get("enabled"), false, "enabled")?,
        model: nullable_string(o.get("model"), (1, 200), "model")?,
        command_path: nullable_string(o.get("commandPath"), (1, 4096), "commandPath")?,
        ignore_api_key: boolean(o.get("ignoreApiKey"), false, "ignoreApiKey")?,
    })
}

/// A damaged command is dropped alone: failing the list would reset the whole AI section, and
/// with it the provider switches.
fn ai_commands(items: &[Value]) -> Vec<AiCommand> {
    let mut commands: Vec<AiCommand> = Vec::new();
    for item in items {
        let Some(command) = ai_command(item) else { continue };
        if commands.iter().any(|c| c.id == command.id) {
            continue;
        }
        commands.push(command);
    }
    commands.truncate(MAX_AI_COMMANDS);
    commands
}

fn ai_command(value: &Value) -> Option<AiCommand> {
    let o = value.as_object()?;
    let id = o.get("id")?.as_str().filter(|id| is_uuid(id))?.to_string();
    let name = string(o.get("name"), None, true, (1, MAX_AI_COMMAND_NAME), "name").ok()?;
    let prompt = string(o.get("prompt"), None, true, (1, MAX_AI_COMMAND_PROMPT), "prompt").ok()?;
    let delivery = match o.get("delivery")?.as_str()? {
        "replace" => AiDelivery::Replace,
        "insert-below" => AiDelivery::InsertBelow,
        _ => return None,
    };
    Some(AiCommand { id, name, prompt, delivery })
}

fn dictation(value: Option<&Value>) -> Result<Dictation, Invalid> {
    let o = section(value, "dictation")?;
    Ok(Dictation {
        enabled: boolean(o.get("enabled"), false, "enabled")?,
        locale: nullable_string(o.get("locale"), (1, MAX_DICTATION_LOCALE), "locale")?,
    })
}

fn offline(value: Option<&Value>) -> Result<Offline, Invalid> {
    let o = section(value, "offline")?;
    Ok(Offline { keep_hackmd_notes: boolean(o.get("keepHackmdNotes"), true, "keepHackmdNotes")? })
}

fn agent_bridge(value: Option<&Value>) -> Result<AgentBridge, Invalid> {
    let o = section(value, "agentBridge")?;
    Ok(AgentBridge { enabled: boolean(o.get("enabled"), false, "enabled")? })
}

// Quick Hack

fn pin_shortcut(value: Option<&Value>) -> Result<String, Invalid> {
    let s = string(value, Some(shortcut::DEFAULT_QUICK_CAPTURE_PIN), true, (0, usize::MAX), "pinShortcut")?;
    let s = s.to_lowercase();
    match shortcut::quick_capture_pin_problem(&s, None) {
        None => Ok(s),
        Some(_) => Err(Invalid::new(PIN_MESSAGE)),
    }
}

fn toggle_shortcut(value: Option<&Value>) -> Result<String, Invalid> {
    let s =
        string(value, Some(shortcut::DEFAULT_QUICK_CAPTURE_TOGGLE), true, (0, usize::MAX), "toggleShortcut")?;
    let s = s.to_lowercase();
    match shortcut::quick_capture_toggle_problem(&s, None) {
        None => Ok(s),
        Some(_) => Err(Invalid::new(TOGGLE_MESSAGE)),
    }
}

fn quick_capture(value: Option<&Value>) -> Result<QuickCapture, Invalid> {
    let o = section(value, "quickCapture")?;
    Ok(QuickCapture {
        keep_open: boolean(o.get("keepOpen"), false, "keepOpen")?,
        pin_shortcut: pin_shortcut(o.get("pinShortcut"))?,
        toggle_shortcut: toggle_shortcut(o.get("toggleShortcut"))?,
    })
}

/// Each field falls back alone, so a hand-edited shortcut does not also turn off Keep open.
fn stored_quick_capture(value: Option<&Value>) -> QuickCapture {
    let d = QuickCapture::default();
    let Some(o) = value.and_then(Value::as_object) else { return d };
    QuickCapture {
        keep_open: boolean(o.get("keepOpen"), d.keep_open, "keepOpen").unwrap_or(d.keep_open),
        pin_shortcut: pin_shortcut(o.get("pinShortcut")).unwrap_or(d.pin_shortcut),
        toggle_shortcut: toggle_shortcut(o.get("toggleShortcut")).unwrap_or(d.toggle_shortcut),
    }
}

/// An icon that no longer exists falls back to the default, even in a strict read.
fn app_icon(value: Option<&Value>) -> String {
    value
        .and_then(Value::as_str)
        .filter(|id| APP_ICON_IDS.contains(id))
        .unwrap_or(DEFAULT_APP_ICON)
        .to_string()
}
