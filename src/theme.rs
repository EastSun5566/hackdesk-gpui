//! The colours, fonts and sizes the app draws with.
//!
//! Colours are semantic tokens, named after HackDesk's CSS variables in `src/lib/themes.ts`
//! (`--text-default` is `text_default`, and so on), so a view asks for "the subtle text colour",
//! not for a hex value. Views read them with `cx.colors()` ([`ActiveTheme`]). Swapping the
//! [`Theme`] global swaps every colour at once: [`apply`] picks light or dark colours from the
//! settings' theme mode (System, Light or Dark) and redraws every window.
//!
//! ```
//! use hackdesk_rs::theme::Colors;
//! let light = Colors::light();
//! assert_ne!(light.text_default, light.background_default);
//! ```

use crate::markdown::Block;
use crate::settings::ThemeMode;
use gpui::{App, Global, Hsla, WindowAppearance, rgb, rgba};
use std::sync::LazyLock;

/// Every colour the app uses, by what it is for.
#[derive(Clone, Debug, PartialEq)]
pub struct Colors {
    /// Whether these are dark colours, for pictures drawn outside GPUI (diagrams, math).
    pub dark: bool,
    /// Body text.
    pub text_default: Hsla,
    /// Secondary text: placeholders, hints, folder names.
    pub text_subtle: Hsla,
    /// The editor and dialogs.
    pub background_default: Hsla,
    /// The chrome around the editor: sidebar, tab bar, status line.
    pub background_muted: Hsla,
    /// A row or button under the pointer.
    pub background_hover: Hsla,
    /// A small control under the pointer inside a hovered row, such as a tab's close button.
    pub element_hover: Hsla,
    /// The chosen row: the open note, the selected result, the current page.
    pub background_selected: Hsla,
    /// The dimmed backdrop behind a dialog.
    pub background_overlay: Hsla,
    pub border_default: Hsla,
    /// Links, list markers, the caret.
    pub primary_default: Hsla,
    /// The fill of a primary button.
    pub primary_solid: Hsla,
    /// Text on a primary button.
    pub primary_solid_foreground: Hsla,
    /// Errors, and the fill of a destructive button.
    pub destructive_default: Hsla,
    /// Text on a destructive button.
    pub destructive_foreground: Hsla,
    /// Selected text in the editor.
    pub selection_background: Hsla,
    /// Inline code and code blocks.
    pub code_background: Hsla,
    /// `==mark==`, a highlighter yellow.
    pub highlight: Hsla,
    /// Fills of `:::` containers, by variant: info (the default), success, warning, danger, spoiler.
    pub container_info: Hsla,
    pub container_success: Hsla,
    pub container_warning: Hsla,
    pub container_danger: Hsla,
    pub container_spoiler: Hsla,
    /// Edges of `> [!NOTE]` alerts, by variant: note (the default), tip, warning, caution.
    pub alert_note: Hsla,
    pub alert_tip: Hsla,
    pub alert_warning: Hsla,
    pub alert_caution: Hsla,
}

impl Colors {
    /// The light theme.
    pub fn light() -> Self {
        let c = |hex: u32| -> Hsla { rgb(hex).into() };
        Self {
            dark: false,
            text_default: c(0x24292f),
            text_subtle: c(0x8c959f),
            background_default: c(0xffffff),
            background_muted: c(0xf6f7f9),
            background_hover: c(0xeceef1),
            element_hover: c(0xe3e5e8),
            background_selected: rgba(0x0969da33).into(),
            background_overlay: rgba(0x0000001f).into(),
            border_default: c(0xd0d7de),
            primary_default: c(0x0969da),
            primary_solid: c(0x24292f),
            primary_solid_foreground: c(0xffffff),
            destructive_default: c(0xcf222e),
            destructive_foreground: c(0xffffff),
            selection_background: rgba(0x0969da33).into(),
            code_background: c(0xf3f4f6),
            highlight: c(0xfff3a3),
            container_info: c(0xe0defe),
            container_success: c(0xd7f0de),
            container_warning: c(0xf8ebcc),
            container_danger: c(0xfce0e0),
            container_spoiler: c(0xf3f4f6),
            alert_note: c(0x564dff),
            alert_tip: c(0x357520),
            alert_warning: c(0xb45309),
            alert_caution: c(0xdc2626),
        }
    }

    /// The dark theme: HackDesk's default dark palette (HackMD Neo), on zinc greys.
    pub fn dark() -> Self {
        let c = |hex: u32| -> Hsla { rgb(hex).into() };
        let a = |hex: u32| -> Hsla { rgba(hex).into() };
        Self {
            dark: true,
            text_default: c(0xd4d4d8),
            text_subtle: c(0xa1a1aa),
            background_default: c(0x27272a),
            background_muted: c(0x202022),
            background_hover: c(0x323236),
            element_hover: c(0x3f3f46),
            background_selected: a(0x9894f938),
            background_overlay: a(0x00000080),
            border_default: c(0x52525b),
            primary_default: c(0x9894f9),
            primary_solid: c(0x5e56fe),
            primary_solid_foreground: c(0xffffff),
            destructive_default: c(0xf87171),
            destructive_foreground: c(0x18181b),
            selection_background: a(0x9894f94d),
            code_background: c(0x323236),
            highlight: a(0xfbbf2459),
            container_info: a(0x9894f929),
            container_success: a(0x59c33529),
            container_warning: a(0xfbbf2424),
            container_danger: a(0xf8717133),
            container_spoiler: c(0x323236),
            alert_note: c(0x9894f9),
            alert_tip: c(0x59c335),
            alert_warning: c(0xfbbf24),
            alert_caution: c(0xf87171),
        }
    }

    /// The colours for a theme mode. System follows `system`, the OS's appearance.
    pub fn for_mode(mode: ThemeMode, system: WindowAppearance) -> Self {
        let dark = match mode {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => matches!(system, WindowAppearance::Dark | WindowAppearance::VibrantDark),
        };
        if dark { Self::dark() } else { Self::light() }
    }

    /// A container's fill, by its variant name.
    pub fn container(&self, variant: &str) -> Hsla {
        match variant {
            "success" => self.container_success,
            "warning" => self.container_warning,
            "danger" => self.container_danger,
            "spoiler" => self.container_spoiler,
            _ => self.container_info,
        }
    }

    /// An alert's edge, by its variant name.
    pub fn alert(&self, variant: &str) -> Hsla {
        match variant {
            "tip" => self.alert_tip,
            "warning" => self.alert_warning,
            "caution" => self.alert_caution,
            _ => self.alert_note,
        }
    }
}

/// The theme in use, kept as a GPUI global. Without one, the app draws in the light theme.
pub struct Theme {
    pub colors: Colors,
}

impl Global for Theme {}

impl Theme {
    /// The editor's body text size; headings and code scale from it.
    pub const BASE: f32 = 16.;
    /// How far each level of a quote is indented.
    pub const QUOTE_INDENT: f32 = 16.;
    /// The UI's text size, and a smaller one for hints and metadata.
    pub const UI_TEXT: f32 = 14.;
    pub const UI_TEXT_SMALL: f32 = 12.;
    /// Corner radii of controls and of dialogs.
    pub const RADIUS: f32 = 6.;
    pub const RADIUS_LARGE: f32 = 10.;

    pub fn sans() -> &'static str {
        if cfg!(target_os = "macos") { ".SystemUIFont" } else { "Inter" }
    }

    pub fn mono() -> &'static str {
        if cfg!(target_os = "macos") { "Menlo" } else { "JetBrains Mono" }
    }

    /// The font size of a line's block. Headings are bigger, code smaller.
    pub fn font_size(block: Block) -> f32 {
        match block {
            Block::Heading(1) => 2.0 * Self::BASE,
            Block::Heading(2) => 1.6 * Self::BASE,
            Block::Heading(3) => 1.3 * Self::BASE,
            Block::Heading(4) => 1.1 * Self::BASE,
            Block::Code | Block::Fence => 0.875 * Self::BASE,
            _ => Self::BASE,
        }
    }
}

/// Uses the colours for `mode` and redraws every window, if they changed. Call it when the
/// setting or the OS's appearance changes.
pub fn apply(mode: ThemeMode, cx: &mut App) {
    let colors = Colors::for_mode(mode, cx.window_appearance());
    if cx.colors() != &colors {
        cx.set_global(Theme { colors });
        cx.refresh_windows();
    }
}

static LIGHT: LazyLock<Colors> = LazyLock::new(Colors::light);

/// Reads the theme's colours from any context: `cx.colors().text_subtle`.
pub trait ActiveTheme {
    fn colors(&self) -> &Colors;
}

impl ActiveTheme for App {
    fn colors(&self) -> &Colors {
        self.try_global::<Theme>().map_or(&LIGHT, |theme| &theme.colors)
    }
}
