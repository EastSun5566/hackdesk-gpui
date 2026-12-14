//! The colours, fonts and sizes the app draws with.
//!
//! Colours are semantic tokens, named after HackDesk's CSS variables in `src/lib/themes.ts`
//! (`--text-default` is `text_default`, and so on), so a view asks for "the subtle text colour",
//! not for a hex value. Views read them with `cx.colors()` ([`ActiveTheme`]). Swapping the
//! [`Theme`] global swaps every colour at once; that is how a dark theme will plug in.
//!
//! ```
//! use hackdesk_rs::theme::Colors;
//! let light = Colors::light();
//! assert_ne!(light.text_default, light.background_default);
//! ```

use crate::markdown::Block;
use gpui::{App, Global, Hsla, rgb, rgba};
use std::sync::LazyLock;

/// Every colour the app uses, by what it is for.
#[derive(Clone, Debug, PartialEq)]
pub struct Colors {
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
    /// Text on a primary or destructive button.
    pub primary_solid_foreground: Hsla,
    /// Errors, and the fill of a destructive button.
    pub destructive_default: Hsla,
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
