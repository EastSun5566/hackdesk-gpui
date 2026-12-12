//! Keyboard shortcuts as settings store them: text such as `mod+shift+p`, `control+alt+h` or
//! `none`. `mod` is Command on macOS and Control elsewhere.
//!
//! This module only decides which shortcuts settings accept, following HackDesk's
//! `src/lib/keyboard-shortcuts.ts` and `src/lib/quick-capture-shortcuts.ts`. Matching key presses
//! belongs to the app.

/// The platforms a stored shortcut is checked against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Mac,
    Other,
}

/// One key combination.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shortcut {
    pub key: String,
    pub alt: bool,
    pub ctrl: bool,
    pub meta: bool,
    pub shift: bool,
}

/// Shortcuts that belong to text editing or the system: select all, copy, quit, undo…
const RESERVED: [&str; 9] =
    ["mod+a", "mod+c", "mod+d", "mod+q", "mod+v", "mod+x", "mod+z", "mod+shift+z", "mod+alt+i"];

/// Keys Quick Hack's own editor uses: capture, bold, italic and redo (Ctrl+Y off macOS).
const QUICK_HACK_EDITOR: [&str; 4] = ["mod+enter", "mod+b", "mod+i", "mod+y"];

pub const DEFAULT_QUICK_CAPTURE_PIN: &str = "mod+shift+p";
pub const DEFAULT_QUICK_CAPTURE_TOGGLE: &str = "control+alt+h";

/// The key names settings use for keys that are awkward to write.
fn normalize_key(key: &str) -> String {
    let key = key.trim().to_lowercase();
    match key.as_str() {
        " " | "spacebar" => "space",
        "+" => "plus",
        "-" => "minus",
        "," => "comma",
        "esc" => "escape",
        "return" => "enter",
        "left" => "arrowleft",
        "right" => "arrowright",
        "up" => "arrowup",
        "down" => "arrowdown",
        _ => return key,
    }
    .to_string()
}

/// The combinations in `config` (several are separated by commas). `none` and blank give none.
pub fn parse(config: &str, platform: Platform) -> Vec<Shortcut> {
    if config.trim().is_empty() || config.trim() == "none" {
        return Vec::new();
    }
    config.split(',').filter_map(|combo| parse_combo(combo, platform)).collect()
}

fn parse_combo(combo: &str, platform: Platform) -> Option<Shortcut> {
    let mut shortcut = Shortcut::default();
    let combo = combo.trim().to_lowercase();
    for part in combo.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        match part {
            "alt" | "option" => shortcut.alt = true,
            "cmd" | "command" | "meta" => shortcut.meta = true,
            "control" | "ctrl" => shortcut.ctrl = true,
            "mod" if platform == Platform::Mac => shortcut.meta = true,
            "mod" => shortcut.ctrl = true,
            "shift" => shortcut.shift = true,
            key => shortcut.key = normalize_key(key),
        }
    }
    (!shortcut.key.is_empty()).then_some(shortcut)
}

/// Whether a user may set `config` as an app shortcut: one combination with a modifier (or a
/// non-character key such as F5), not reserved, or `none` to turn the action's shortcut off.
pub fn is_valid_custom(config: &str) -> bool {
    let value = config.trim();
    if value == "none" {
        return true;
    }
    if value.is_empty() || value.contains(',') {
        return false;
    }
    let Some(shortcut) = parse(value, Platform::Mac).into_iter().next() else { return false };
    let has_modifier = shortcut.alt || shortcut.ctrl || shortcut.meta || shortcut.shift;
    let printable = shortcut.key.encode_utf16().count() == 1;
    (has_modifier || !printable) && !is_reserved(value)
}

/// Reserved shortcuts, and `mod+1` to `mod+9`, which switch tabs.
pub fn is_reserved(config: &str) -> bool {
    if RESERVED.contains(&config.trim().to_lowercase().as_str()) {
        return true;
    }
    [Platform::Mac, Platform::Other].into_iter().any(|platform| {
        parse(config, platform).iter().any(|s| {
            let digit = s.key.len() == 1 && matches!(s.key.as_bytes()[0], b'1'..=b'9');
            let primary = match platform {
                Platform::Mac => s.meta && !s.ctrl,
                Platform::Other => s.ctrl && !s.meta,
            };
            digit && primary && !s.alt && !s.shift
        })
    })
}

/// Whether two configs share a combination on `platform`.
pub fn overlap(first: &str, second: &str, platform: Platform) -> bool {
    let a = parse(first, platform);
    parse(second, platform).iter().any(|s| a.contains(s))
}

/// Why a Quick Hack shortcut cannot be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickCaptureProblem {
    /// Reserved by the editor or the system.
    Reserved,
    /// Without Command, Control or Alt it would still type.
    Modifier,
    /// A key a global hotkey cannot name.
    Key,
    /// Taken by Quick Hack's editor.
    QuickHack,
    /// Taken by the other Quick Hack shortcut.
    Other,
}

fn quick_capture_problem(config: &str, other: Option<&str>) -> Option<QuickCaptureProblem> {
    let value = config.trim().to_lowercase();
    if value == "none" {
        return None;
    }
    if !is_valid_custom(&value) {
        return Some(if is_reserved(&value) {
            QuickCaptureProblem::Reserved
        } else {
            QuickCaptureProblem::Modifier
        });
    }
    match parse(&value, Platform::Mac).first() {
        Some(s) if s.alt || s.ctrl || s.meta => {}
        _ => return Some(QuickCaptureProblem::Modifier),
    }
    let overlaps =
        |kept: &str| [Platform::Mac, Platform::Other].into_iter().any(|p| overlap(kept, &value, p));
    if QUICK_HACK_EDITOR.iter().any(|kept| overlaps(kept)) {
        return Some(QuickCaptureProblem::QuickHack);
    }
    other.filter(|o| overlaps(o)).map(|_| QuickCaptureProblem::Other)
}

/// Why `config` cannot pin Quick Hack, or `None` when it can. Given the global hotkey, a pin on
/// the same keys is refused too: the system would take them first.
pub fn quick_capture_pin_problem(config: &str, toggle: Option<&str>) -> Option<QuickCaptureProblem> {
    quick_capture_problem(config, toggle)
}

/// Why `config` cannot be the global Quick Hack hotkey, or `None` when it can.
pub fn quick_capture_toggle_problem(config: &str, pin: Option<&str>) -> Option<QuickCaptureProblem> {
    if let problem @ Some(_) = quick_capture_problem(config, pin) {
        return problem;
    }
    let value = config.trim().to_lowercase();
    match parse(&value, Platform::Mac).first() {
        Some(s) if !is_global_key(&s.key) => Some(QuickCaptureProblem::Key),
        _ => None,
    }
}

/// Keys a global hotkey can name on every platform: letters, digits, F1–F24, Space, arrows and
/// some punctuation.
fn is_global_key(key: &str) -> bool {
    let single = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || ".;'/\\[]=`".contains(c);
    let function_key =
        key.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=24).contains(&n))
            && !key[1..].starts_with('0');
    let mut chars = key.chars();
    matches!((chars.next(), chars.next()), (Some(c), None) if single(c))
        || function_key
        || matches!(
            key,
            "space" | "arrowup" | "arrowdown" | "arrowleft" | "arrowright" | "comma" | "minus" | "plus"
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mod_means_command_on_a_mac_and_control_elsewhere() {
        assert!(parse("mod+k", Platform::Mac)[0].meta);
        assert!(parse("mod+k", Platform::Other)[0].ctrl);
        assert_eq!(parse("Ctrl+Left", Platform::Other)[0].key, "arrowleft");
        assert!(parse("none", Platform::Mac).is_empty());
    }

    #[test]
    fn custom_shortcuts_need_a_modifier_and_must_not_be_reserved() {
        assert!(is_valid_custom("mod+shift+p"));
        assert!(is_valid_custom("none"));
        assert!(is_valid_custom("f5"), "a key that types nothing needs no modifier");
        assert!(!is_valid_custom("j"));
        assert!(!is_valid_custom("mod+c"));
        assert!(!is_valid_custom("mod+3"), "switches tabs");
        assert!(!is_valid_custom("mod+k,mod+j"));
    }

    #[test]
    fn quick_hack_shortcuts_keep_clear_of_its_editor_and_each_other() {
        assert_eq!(quick_capture_pin_problem("mod+alt+k", None), None);
        assert_eq!(quick_capture_pin_problem("mod+b", None), Some(QuickCaptureProblem::QuickHack));
        assert_eq!(quick_capture_pin_problem("shift+f5", None), Some(QuickCaptureProblem::Modifier));
        assert_eq!(quick_capture_pin_problem("mod+c", None), Some(QuickCaptureProblem::Reserved));
        assert_eq!(
            quick_capture_pin_problem("control+alt+h", Some("control+alt+h")),
            Some(QuickCaptureProblem::Other)
        );
        assert_eq!(quick_capture_toggle_problem("control+shift+space", None), None);
        assert_eq!(quick_capture_toggle_problem("control+alt+f24", None), None);
        assert_eq!(quick_capture_toggle_problem("control+alt+f25", None), Some(QuickCaptureProblem::Key));
        assert_eq!(quick_capture_toggle_problem("control+alt+enter", None), Some(QuickCaptureProblem::Key));
    }
}
