//! The editor view: GPUI glue around `Document`, `markdown` and `display`.
//!
//! - `Editor` is the GPUI entity. It owns the document, handles key actions and mouse events,
//!   and implements `EntityInputHandler`, which is how the platform's input method (IME)
//!   inserts and composes text. That part follows gpui's `examples/input.rs`.
//! - `EditorElement` is a custom element that lays out and paints every source line: one
//!   `DisplayLine` per line, shaped with its own font size and wrapped to the width. It keeps
//!   the result (`Layout`) so clicks and the cursor can be mapped between pixels and source
//!   offsets. Quiet's `src/editor/text.rs` does the same per block.
//!
//! The completion menu (`Menu`) floats under the word being completed. While it is open, Up,
//! Down, Enter and Escape act on it instead of the text.
//!
//! Each frame re-parses nothing: `analysis` is refreshed after each edit, in `changed`.
//! Only lines in view (and the cursor's line) are shaped. Other lines take the height they had
//! when last shaped, or one row if they never were, so a long note costs what a screenful does.

use crate::completion::Menu;
use crate::display::{DisplayLine, Style as RunStyle};
use crate::document::Document;
use crate::document::completions::{self, Host, LocalTime};
use crate::markdown::hfm::BlockKind;
use crate::markdown::{self, Analysis, Block, RichKind};
use crate::rich::{self, Picture};
use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, Font, FontStyle, FontWeight, GlobalElementId, Hsla,
    InspectorElementId, IntoElement, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Render, SharedString, StrikethroughStyle, Style, TextAlign, TextRun,
    UTF16Selection, UnderlineStyle, Window, WrappedLine, actions, anchored, deferred, div, fill, font, point,
    prelude::*, px, relative, rgb, size,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

mod table;

actions!(
    editor,
    [
        Backspace,
        Delete,
        Enter,
        Tab,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        Home,
        End,
        SelectAll,
        Copy,
        Cut,
        Paste,
        Undo,
        Redo,
        Save,
        ShowCompletions,
        CloseCompletions,
    ]
);

/// `secondary!("s")` is Cmd-S on macOS and Ctrl-S elsewhere.
macro_rules! secondary {
    ($keys:literal) => {
        if cfg!(target_os = "macos") { concat!("cmd-", $keys) } else { concat!("ctrl-", $keys) }
    };
}

/// The editor's key bindings.
pub fn bind_keys(cx: &mut App) {
    let editor = Some("Editor");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, editor),
        KeyBinding::new("delete", Delete, editor),
        KeyBinding::new("enter", Enter, editor),
        KeyBinding::new("tab", Tab, editor),
        KeyBinding::new("left", Left, editor),
        KeyBinding::new("right", Right, editor),
        KeyBinding::new("up", Up, editor),
        KeyBinding::new("down", Down, editor),
        KeyBinding::new("shift-left", SelectLeft, editor),
        KeyBinding::new("shift-right", SelectRight, editor),
        KeyBinding::new("shift-up", SelectUp, editor),
        KeyBinding::new("shift-down", SelectDown, editor),
        KeyBinding::new("home", Home, editor),
        KeyBinding::new("end", End, editor),
        KeyBinding::new(secondary!("left"), Home, editor),
        KeyBinding::new(secondary!("right"), End, editor),
        KeyBinding::new(secondary!("a"), SelectAll, editor),
        KeyBinding::new(secondary!("c"), Copy, editor),
        KeyBinding::new(secondary!("x"), Cut, editor),
        KeyBinding::new(secondary!("v"), Paste, editor),
        KeyBinding::new(secondary!("z"), Undo, editor),
        KeyBinding::new(secondary!("shift-z"), Redo, editor),
        KeyBinding::new(secondary!("s"), Save, editor),
        // CodeMirror's completion keys: Ctrl-Space on every platform, and Alt-` on macOS.
        KeyBinding::new("ctrl-space", ShowCompletions, editor),
        KeyBinding::new("alt-`", ShowCompletions, editor),
        KeyBinding::new("escape", CloseCompletions, editor),
    ]);
}

/// Colours and sizes in one place. Light mode only, for now.
pub struct Theme;

impl Theme {
    pub(crate) const BASE: f32 = 16.;
    pub(crate) fn text() -> Hsla {
        rgb(0x24292f).into()
    }
    pub(crate) fn muted() -> Hsla {
        rgb(0x8c959f).into()
    }
    pub(crate) fn accent() -> Hsla {
        rgb(0x0969da).into()
    }
    pub(crate) fn background() -> Hsla {
        rgb(0xffffff).into()
    }
    pub(crate) fn code_background() -> Hsla {
        rgb(0xf3f4f6).into()
    }
    pub(crate) fn quote_bar() -> Hsla {
        rgb(0xd0d7de).into()
    }
    pub(crate) fn error() -> Hsla {
        rgb(0xcf222e).into()
    }
    pub(crate) fn selection() -> Hsla {
        gpui::rgba(0x0969da33).into()
    }
    /// A container's fill, from HackDesk's light container tints.
    pub(crate) fn container_tint(variant: &str) -> Hsla {
        match variant {
            "success" => rgb(0xd7f0de),
            "warning" => rgb(0xf8ebcc),
            "danger" => rgb(0xfce0e0),
            "spoiler" => rgb(0xf3f4f6),
            _ => rgb(0xe0defe),
        }
        .into()
    }
    /// An alert's edge, from HackDesk's light theme.
    pub(crate) fn alert_bar(variant: &str) -> Hsla {
        match variant {
            "tip" => rgb(0x357520),
            "warning" => rgb(0xb45309),
            "caution" => rgb(0xdc2626),
            _ => rgb(0x564dff),
        }
        .into()
    }
    /// `==mark==`, a highlighter yellow.
    pub(crate) fn highlight() -> Hsla {
        rgb(0xfff3a3).into()
    }

    pub(crate) fn sans() -> &'static str {
        if cfg!(target_os = "macos") { ".SystemUIFont" } else { "Inter" }
    }
    pub(crate) fn mono() -> &'static str {
        if cfg!(target_os = "macos") { "Menlo" } else { "JetBrains Mono" }
    }

    /// Font size for a line's block. Headings get bigger.
    pub(crate) fn font_size(block: Block) -> f32 {
        match block {
            Block::Heading(1) => 2.0 * Self::BASE,
            Block::Heading(2) => 1.6 * Self::BASE,
            Block::Heading(3) => 1.3 * Self::BASE,
            Block::Heading(4) => 1.1 * Self::BASE,
            Block::Code | Block::Fence => 0.875 * Self::BASE,
            _ => Self::BASE,
        }
    }
    pub(crate) const QUOTE_INDENT: f32 = 16.;
}

/// A rendered picture is reused while the block's kind, source and the column width stay the same.
type PictureKey = (RichKind, String, u32);

pub struct Editor {
    focus_handle: FocusHandle,
    pub doc: Document,
    pub path: Option<PathBuf>,
    analysis: Analysis,
    /// What was painted last frame, for hit-testing and IME bounds.
    layout: Option<Rc<Layout>>,
    selecting: bool,
    /// The x the cursor aims for when moving up and down through lines of different lengths.
    goal_x: Option<Pixels>,
    dirty: bool,
    /// Rendered Mermaid and math, by kind, source and width. Rendering is too slow for every frame.
    pictures: RefCell<HashMap<PictureKey, Result<Picture, String>>>,
    /// Heights of lines shaped earlier, for laying out lines that are not in view.
    heights: RefCell<Heights>,
    /// The open completion menu.
    menu: Option<Menu>,
    /// What completions read from the app: notes, tags, the user's name, the time.
    host: Box<dyn Host>,
    /// HackMD's decorations of each line, kept between edits.
    lines: markdown::LineCache,
}

/// The host of a lone editor: it knows only the local time.
struct LocalHost;

impl Host for LocalHost {
    fn now(&self) -> LocalTime {
        let now = jiff::Zoned::now();
        let part = |n: i8| n as u32;
        LocalTime {
            year: now.year().into(),
            month: part(now.month()),
            day: part(now.day()),
            hour: part(now.hour()),
            minute: part(now.minute()),
        }
    }
}

/// Line heights by a hash of everything that decides them (text, block, cursor on it), at one
/// width. Wrapping depends on the width, so a new width starts over.
#[derive(Default)]
struct Heights {
    width: Pixels,
    by_key: HashMap<u64, Pixels>,
}

impl Heights {
    fn key(text: &str, info: markdown::LineInfo, active: bool) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        (text, info, active).hash(&mut h);
        h.finish()
    }
}

impl Editor {
    pub fn new(text: String, path: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let mut lines = markdown::LineCache::default();
        let analysis = markdown::analyze_cached(&text, &mut lines);
        let mut doc = Document::new(text);
        doc.move_to(markdown::index::initial_cursor(&doc.text), false);
        Self {
            focus_handle: cx.focus_handle(),
            doc,
            path,
            analysis,
            layout: None,
            selecting: false,
            goal_x: None,
            dirty: false,
            pictures: RefCell::default(),
            heights: RefCell::default(),
            menu: None,
            host: Box::new(LocalHost),
            lines,
        }
    }

    /// Lets completions read notes, tags and the user from the app.
    pub fn set_completion_host(&mut self, host: Box<dyn Host>) {
        self.host = host;
    }

    /// The open completion menu.
    pub fn menu(&self) -> Option<&Menu> {
        self.menu.as_ref()
    }

    /// Call after the text changed. Closes the completion menu; typing reopens it after.
    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.analysis = markdown::analyze_cached(&self.doc.text, &mut self.lines);
        // Forget pictures of blocks that are gone or changed.
        let blocks = &self.analysis.blocks;
        self.pictures
            .get_mut()
            .retain(|(kind, source, _), _| blocks.iter().any(|b| b.kind == *kind && b.source == *source));
        self.dirty = true;
        self.goal_x = None;
        cx.emit(EditorEvent::Changed);
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    /// Call after only the selection changed.
    fn moved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    // Key actions.

    fn backspace(&mut self, _: &Backspace, w: &mut Window, cx: &mut Context<Self>) {
        let menu = self.menu.take();
        self.doc.backspace();
        self.changed(w, cx);
        // Deleting filters an open menu again, but does not open one.
        self.menu = menu.and_then(|m| m.refresh(&self.doc.text, self.doc.cursor(), &*self.host));
    }
    fn delete(&mut self, _: &Delete, w: &mut Window, cx: &mut Context<Self>) {
        self.doc.delete();
        self.changed(w, cx);
    }
    fn enter(&mut self, _: &Enter, w: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_some() {
            return self.accept(w, cx);
        }
        self.doc.insert("\n");
        self.changed(w, cx);
    }
    fn tab(&mut self, _: &Tab, w: &mut Window, cx: &mut Context<Self>) {
        self.doc.insert("  ");
        self.changed(w, cx);
    }
    fn left(&mut self, _: &Left, w: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.doc.left(false);
        self.moved(w, cx);
    }
    fn right(&mut self, _: &Right, w: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.doc.right(false);
        self.moved(w, cx);
    }
    fn select_left(&mut self, _: &SelectLeft, w: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.doc.left(true);
        self.moved(w, cx);
    }
    fn select_right(&mut self, _: &SelectRight, w: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.doc.right(true);
        self.moved(w, cx);
    }
    fn up(&mut self, _: &Up, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.menu {
            menu.select(-1);
            return cx.notify();
        }
        self.vertical(-1, false, w, cx);
    }
    fn down(&mut self, _: &Down, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.menu {
            menu.select(1);
            return cx.notify();
        }
        self.vertical(1, false, w, cx);
    }
    fn select_up(&mut self, _: &SelectUp, w: &mut Window, cx: &mut Context<Self>) {
        self.vertical(-1, true, w, cx);
    }
    fn select_down(&mut self, _: &SelectDown, w: &mut Window, cx: &mut Context<Self>) {
        self.vertical(1, true, w, cx);
    }
    fn home(&mut self, _: &Home, w: &mut Window, cx: &mut Context<Self>) {
        let start = self.doc.line_bounds(self.doc.cursor()).start;
        self.doc.move_to(start, false);
        self.moved(w, cx);
    }
    fn end(&mut self, _: &End, w: &mut Window, cx: &mut Context<Self>) {
        let end = self.doc.line_bounds(self.doc.cursor()).end;
        self.doc.move_to(end, false);
        self.moved(w, cx);
    }
    fn select_all(&mut self, _: &SelectAll, w: &mut Window, cx: &mut Context<Self>) {
        self.doc.select_all();
        self.moved(w, cx);
    }
    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.doc.selection.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.doc.selected_text().to_string()));
        }
    }
    fn cut(&mut self, _: &Cut, w: &mut Window, cx: &mut Context<Self>) {
        if !self.doc.selection.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.doc.selected_text().to_string()));
            self.doc.replace(self.doc.selection.clone(), "", crate::document::EditKind::Other);
            self.changed(w, cx);
        }
    }
    fn paste(&mut self, _: &Paste, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.doc.replace(self.doc.selection.clone(), &text, crate::document::EditKind::Other);
            self.changed(w, cx);
        }
    }
    fn undo(&mut self, _: &Undo, w: &mut Window, cx: &mut Context<Self>) {
        self.doc.undo();
        self.changed(w, cx);
    }
    fn redo(&mut self, _: &Redo, w: &mut Window, cx: &mut Context<Self>) {
        self.doc.redo();
        self.changed(w, cx);
    }
    /// A note opened from a file saves to it; any other note asks its owner (`EditorEvent::Save`).
    fn save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        match &self.path {
            Some(path) => {
                match std::fs::write(path, &self.doc.text) {
                    Ok(()) => self.dirty = false,
                    Err(e) => eprintln!("save failed: {e}"),
                }
                cx.notify();
            }
            None => cx.emit(EditorEvent::Save),
        }
    }

    /// Whether the text changed since it was opened or last saved.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Call after the owner saved the text.
    pub fn mark_saved(&mut self, cx: &mut Context<Self>) {
        self.dirty = false;
        cx.notify();
    }

    // Completions.

    fn show_completions(&mut self, _: &ShowCompletions, _: &mut Window, cx: &mut Context<Self>) {
        self.menu = Menu::open(&self.doc.text, self.doc.cursor(), true, &*self.host);
        cx.notify();
    }
    fn close_completions(&mut self, _: &CloseCompletions, _: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            cx.notify();
        } else {
            cx.propagate();
        }
    }

    /// Applies the picked option. Some options lead on to more, like `{%hackmd ` to notes.
    fn accept(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else { return };
        let applied = completions::apply(&mut self.doc, menu.chosen(), &*self.host);
        self.changed(w, cx);
        if applied.reopen {
            self.menu = Menu::open(&self.doc.text, self.doc.cursor(), true, &*self.host);
        }
    }

    fn click_option(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.menu {
            menu.selected = index;
            self.accept(w, cx);
        }
    }

    /// The menu, hung under the start of the word it completes. It shows a window of rows around
    /// the pick.
    fn render_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        const ROWS: usize = 8;
        let menu = self.menu.as_ref()?;
        let (caret, row_height) = self.caret_position(menu.anchor())?;
        let first = menu.selected.saturating_sub(ROWS - 1).min(menu.items.len().saturating_sub(ROWS));
        let rows = menu.items.iter().enumerate().skip(first).take(ROWS).map(|(i, item)| {
            let c = &item.completion;
            div()
                .id(i)
                .flex()
                .gap(px(16.))
                .justify_between()
                .px(px(8.))
                .py(px(2.))
                .rounded(px(4.))
                .when(i == menu.selected, |row| row.bg(Theme::selection()))
                .child(SharedString::from(c.display_label.clone().unwrap_or_else(|| c.label.clone())))
                .child(div().text_color(Theme::muted()).child(SharedString::from(c.detail.clone())))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |editor, _, w, cx| {
                        cx.stop_propagation();
                        editor.click_option(i, w, cx);
                    }),
                )
        });
        Some(deferred(
            anchored().position(point(caret.x, caret.y + row_height)).snap_to_window().child(
                div()
                    .id("completions")
                    .occlude()
                    .min_w(px(200.))
                    .max_w(px(420.))
                    .p(px(4.))
                    .bg(Theme::background())
                    .border_1()
                    .border_color(Theme::quote_bar())
                    .rounded(px(6.))
                    .shadow_md()
                    .font_family(Theme::sans())
                    .text_size(px(14.))
                    .text_color(Theme::text())
                    .cursor(CursorStyle::Arrow)
                    .children(rows),
            ),
        ))
    }

    /// Move the cursor one visual row up (-1) or down (1), keeping its x.
    fn vertical(&mut self, dir: i32, extend: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(layout) = self.layout.clone() else { return };
        let Some((caret, line_height)) = layout.caret(self.doc.cursor()) else { return };
        let x = *self.goal_x.get_or_insert(caret.x);
        let y = if dir < 0 { caret.y - px(1.) } else { caret.y + line_height + px(1.) };
        let target = if y < layout.bounds.top() {
            0
        } else if y > layout.bounds.bottom() {
            self.doc.text.len()
        } else {
            layout.offset_at(point(x, y))
        };
        self.doc.move_to(target, extend);
        self.moved(w, cx);
    }

    // Mouse.

    fn mouse_down(&mut self, e: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        w.focus(&self.focus_handle, cx);
        let Some(layout) = self.layout.clone() else { return };
        self.selecting = true;
        self.goal_x = None;
        self.doc.move_to(layout.offset_at(e.position), e.modifiers.shift);
        self.moved(w, cx);
    }
    fn mouse_move(&mut self, e: &MouseMoveEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.selecting
            && let Some(layout) = self.layout.clone()
        {
            self.doc.move_to(layout.offset_at(e.position), true);
            self.moved(w, cx);
        }
    }
    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }

    /// Where the cursor for source `offset` was last drawn: top-left and row height.
    pub fn caret_position(&self, offset: usize) -> Option<(Point<Pixels>, Pixels)> {
        self.layout.as_ref()?.caret(offset)
    }

    /// Where the table cell holding source offset `offset` was last drawn, while its table shows
    /// as a grid.
    pub fn table_cell_bounds(&self, offset: usize) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        layout.lines.iter().filter_map(|l| l.widget.as_ref()).find_map(|w| match &w.kind {
            WidgetKind::Table(Some(grid)) => grid
                .cells
                .iter()
                .flatten()
                .find(|c| c.source.start <= offset && offset <= c.source.end)
                .map(|c| c.bounds),
            _ => None,
        })
    }

    /// The source offset a click at window position `p` would put the cursor at.
    pub fn offset_at(&self, p: Point<Pixels>) -> Option<usize> {
        Some(self.layout.as_ref()?.offset_at(p))
    }

    /// The picture for a rich block, rendered on first use.
    fn picture(&self, kind: RichKind, source: &str, width: Pixels) -> Result<Picture, String> {
        let key = (kind, source.to_string(), f32::from(width) as u32);
        self.pictures
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| rich::render(kind, source, f32::from(width)))
            .clone()
    }

    fn title(&self) -> String {
        let name =
            self.path.as_ref().and_then(|p| p.file_name()).map_or("Untitled".into(), |n| n.to_string_lossy());
        format!("{}{name}", if self.dirty { "• " } else { "" })
    }
}

/// What an editor tells its owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorEvent {
    /// The text changed.
    Changed,
    /// Save was pressed in an editor with no file of its own.
    Save,
}

impl gpui::EventEmitter<EditorEvent> for Editor {}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A lone editor names its window; in the workbench the workbench does.
        if self.path.is_some() {
            window.set_window_title(&self.title());
        }
        div()
            .id("editor")
            .key_context("Editor")
            .track_focus(&self.focus_handle)
            .size_full()
            .overflow_y_scroll()
            .bg(Theme::background())
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::tab))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::show_completions))
            .on_action(cx.listener(Self::close_completions))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .child(
                div()
                    .max_w(px(760.))
                    .mx_auto()
                    .px(px(40.))
                    .py(px(32.))
                    .child(EditorElement { editor: cx.entity() }),
            )
            .children(self.render_menu(cx))
    }
}

// Input method support. The platform speaks UTF-16 offsets into the whole document.
impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.doc.from_utf16(range.start)..self.doc.from_utf16(range.end);
        actual.replace(self.doc.to_utf16(range.start)..self.doc.to_utf16(range.end));
        Some(self.doc.text[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let s = &self.doc.selection;
        Some(UTF16Selection {
            range: self.doc.to_utf16(s.start)..self.doc.to_utf16(s.end),
            reversed: self.doc.reversed,
        })
    }

    fn set_selected_text_range(&mut self, range: Range<usize>, w: &mut Window, cx: &mut Context<Self>) {
        self.doc.selection = self.doc.from_utf16(range.start)..self.doc.from_utf16(range.end);
        self.doc.reversed = false;
        self.moved(w, cx);
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.doc.to_utf16(self.doc.text.len()))
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.doc.marked.as_ref().map(|r| self.doc.to_utf16(r.start)..self.doc.to_utf16(r.end))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.doc.marked = None;
        cx.notify();
    }

    /// Commit text: typing, or the end of an IME composition.
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.input_range(range);
        // Keys typed at the selection pair brackets; an IME commit is inserted as composed.
        let typed = self.doc.marked.is_none() && range == self.doc.selection;
        self.doc.selection = range;
        if typed {
            self.doc.type_text(text)
        } else {
            self.doc.insert(text)
        }
        let menu = self.menu.take();
        self.changed(w, cx);
        let (text, pos, host) = (&self.doc.text, self.doc.cursor(), &*self.host);
        self.menu = match menu {
            Some(menu) => menu.refresh(text, pos, host),
            None => Menu::open(text, pos, false, host),
        };
    }

    /// IME composition in progress: replace and keep the new text marked (underlined).
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.input_range(range);
        self.doc.selection = range.clone();
        self.doc.insert(text);
        if !text.is_empty() {
            self.doc.marked = Some(range.start..range.start + text.len());
        }
        if let Some(sel) = selected {
            let base = self.doc.to_utf16(range.start);
            let len = text.encode_utf16().count();
            let a = self.doc.from_utf16(base + sel.start.min(len));
            let b = self.doc.from_utf16(base + sel.end.min(len));
            self.doc.selection = a..b;
        }
        self.changed(w, cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let (p, line_height) = layout.caret(self.doc.from_utf16(range.start))?;
        Some(Bounds::new(p, size(px(2.), line_height)))
    }

    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let offset = self.layout.as_ref()?.offset_at(p);
        Some(self.doc.to_utf16(offset))
    }
}

impl Editor {
    /// The source range an input method event applies to: the one given, else the composition,
    /// else the selection.
    fn input_range(&self, utf16: Option<Range<usize>>) -> Range<usize> {
        utf16
            .map(|r| self.doc.from_utf16(r.start)..self.doc.from_utf16(r.end))
            .or(self.doc.marked.clone())
            .unwrap_or(self.doc.selection.clone())
    }
}

// Layout.

/// One source line, laid out.
struct LaidLine {
    /// Absolute byte range of the line in the source.
    source: Range<usize>,
    display: DisplayLine,
    /// The shaped text; `None` for lines out of view, which only have a position.
    text: Option<WrappedLine>,
    origin: Point<Pixels>,
    line_height: Pixels,
    height: Pixels,
    /// The picture of the rich block ending on this line.
    widget: Option<Widget>,
}

/// A rich block's picture, drawn under the block's last line.
struct Widget {
    kind: WidgetKind,
    bounds: Bounds<Pixels>,
    /// Where a click on the widget puts the cursor, unless it lands on a table cell: the block's
    /// first line, revealing its source.
    block_start: usize,
}

enum WidgetKind {
    Picture(Result<Picture, String>),
    /// `None` while out of view: it takes its estimated height and is not shaped.
    Table(Option<table::Grid>),
}

impl LaidLine {
    fn bottom(&self) -> Pixels {
        self.widget.as_ref().map_or(self.origin.y + self.height, |w| w.bounds.bottom())
    }
}

pub struct Layout {
    bounds: Bounds<Pixels>,
    lines: Vec<LaidLine>,
}

impl Layout {
    /// Where source line `n` starts. There is a `LaidLine` for every source line.
    fn line_start(&self, n: u32) -> usize {
        self.lines.get(n as usize).map_or(usize::MAX, |l| l.source.start)
    }

    /// The line holding source offset `offset`.
    fn line_at(&self, offset: usize) -> Option<&LaidLine> {
        let n = self.lines.partition_point(|l| l.source.end < offset);
        self.lines.get(n).filter(|l| l.source.start <= offset)
    }

    /// The top-left of the cursor at `offset`, and the height of its row.
    fn caret(&self, offset: usize) -> Option<(Point<Pixels>, Pixels)> {
        let line = self.line_at(offset)?;
        let text = line.text.as_ref()?;
        let d = line.display.to_display(offset - line.source.start);
        let p = if line.display.text.is_empty() {
            Point::default()
        } else {
            text.position_for_index(d, line.line_height)?
        };
        Some((line.origin + p, line.line_height))
    }

    /// The source offset nearest to a window position.
    fn offset_at(&self, p: Point<Pixels>) -> usize {
        let n = self.lines.partition_point(|l| l.bottom() <= p.y).min(self.lines.len().saturating_sub(1));
        let Some(line) = self.lines.get(n) else { return 0 };
        if let Some(widget) = &line.widget
            && p.y >= line.origin.y + line.height
        {
            return match &widget.kind {
                WidgetKind::Table(Some(grid)) => grid.offset_at(p).unwrap_or(widget.block_start),
                _ => widget.block_start,
            };
        }
        let Some(text) = &line.text else { return line.source.start };
        let local = p - line.origin;
        let d = if line.display.text.is_empty() {
            0
        } else {
            text.closest_index_for_position(local, line.line_height).unwrap_or_else(|i| i)
        };
        line.source.start + line.display.to_source(d)
    }
}

/// Lay out every source line at `width`, stacked from `origin`. Lines that overlap `visible` (a
/// range of window y) and the cursor's line are shaped; the rest only get a position.
fn lay_out(
    editor: &Editor,
    origin: Point<Pixels>,
    width: Pixels,
    visible: Range<Pixels>,
    window: &mut Window,
) -> Vec<LaidLine> {
    let mut heights = editor.heights.borrow_mut();
    if heights.width != width || heights.by_key.len() > 4 * editor.analysis.lines.len() + 64 {
        *heights = Heights { width, by_key: HashMap::new() };
    }
    let text = &editor.doc.text;
    let cursor = editor.doc.cursor();
    let line_ranges = markdown::line_ranges(text);
    // For each line, the rich block it belongs to, if any.
    let mut block_of = vec![None; line_ranges.len()];
    for (i, block) in editor.analysis.blocks.iter().enumerate() {
        for slot in &mut block_of[block.lines.clone()] {
            *slot = Some(i);
        }
    }
    // And the table.
    let mut table_of = vec![None; line_ranges.len()];
    for (i, table) in editor.analysis.tables.iter().enumerate() {
        for slot in &mut table_of[table.lines.clone()] {
            *slot = Some(i);
        }
    }
    let cursor_line = line_ranges.partition_point(|r| r.end < cursor);

    let mut y = origin.y;
    let mut lines = Vec::new();
    for (n, source) in line_ranges.iter().cloned().enumerate() {
        let info = editor.analysis.lines.get(n).copied().unwrap_or_default();
        let active = n == cursor_line;
        // Lines drawn as their source: the cursor's, and the markers of a panel it is in.
        let source_shown = info.shows_source(n, cursor_line);
        // A table shows as a grid unless the cursor is inside it. Its lines take no height; the
        // grid hangs under the last one.
        if let Some(t) =
            table_of[n].map(|i| &editor.analysis.tables[i]).filter(|t| !t.lines.contains(&cursor_line))
        {
            let line_origin = point(origin.x, y);
            let widget = (n + 1 == t.lines.end).then(|| {
                let top = y + px(8.);
                let source = &text[line_ranges[t.lines.start].start..line_ranges[t.lines.end - 1].end];
                let key = Heights::key(source, info, false);
                let estimate = heights.by_key.get(&key).copied().unwrap_or_else(|| table::estimate_height(t));
                let grid = (top + estimate > visible.start && top < visible.end)
                    .then(|| table::lay_out(t, text, point(origin.x, top), width, window));
                let height = grid.as_ref().map_or(estimate, |g| g.bounds.size.height);
                heights.by_key.insert(key, height);
                Widget {
                    kind: WidgetKind::Table(grid),
                    bounds: Bounds::new(point(origin.x, top), size(width, height)),
                    block_start: line_ranges[t.lines.start].start,
                }
            });
            if let Some(w) = &widget {
                y = w.bounds.bottom() + px(8.);
            }
            lines.push(LaidLine {
                source,
                display: DisplayLine { info, ..Default::default() },
                text: None,
                origin: line_origin,
                line_height: px(0.),
                height: px(0.),
                widget,
            });
            continue;
        }
        let block = block_of[n].map(|i| &editor.analysis.blocks[i]);
        // A rich block shows its picture instead of its source unless the cursor is inside it.
        let hidden = block.is_some_and(|b| !b.lines.contains(&cursor_line));
        let widget = block.filter(|b| n + 1 == b.lines.end).map(|b| {
            let picture = editor.picture(b.kind, &b.source, width);
            let size = match &picture {
                Ok(p) => size(px(p.width), px(p.height)),
                Err(_) => size(width, px(Theme::BASE * 1.6)),
            };
            // Math is centred, as display math is; diagrams start at the left.
            let x = if b.kind == RichKind::Math { origin.x + (width - size.width) / 2. } else { origin.x };
            (picture, size, x, line_ranges[b.lines.start].start)
        });
        if hidden {
            // An empty line at the top of where the picture goes.
            let line_origin = point(origin.x, y);
            let widget = widget.map(|(picture, size, x, block_start)| {
                let bounds = Bounds::new(point(x, y + px(8.)), size);
                Widget { kind: WidgetKind::Picture(picture), bounds, block_start }
            });
            if let Some(w) = &widget {
                y = w.bounds.bottom() + px(8.);
            }
            lines.push(LaidLine {
                source,
                display: DisplayLine { info, ..Default::default() },
                text: None,
                origin: line_origin,
                line_height: px(0.),
                height: px(0.),
                widget,
            });
            continue;
        }

        let font_size = px(Theme::font_size(info.block));
        let line_height = font_size * 1.6;
        if matches!(info.block, Block::Heading(_)) && n > 0 {
            y += font_size * 0.5; // space above headings
        }
        let indent = px(Theme::QUOTE_INDENT) * info.quote_depth as f32;
        let key = Heights::key(&text[source.clone()], info, source_shown);
        let estimate = heights.by_key.get(&key).copied().unwrap_or(line_height);
        if !active && (y + estimate <= visible.start || y >= visible.end) {
            let line_origin = point(origin.x + indent, y);
            y += estimate;
            let widget = widget.map(|(picture, size, x, block_start)| {
                let bounds = Bounds::new(point(x, y + px(8.)), size);
                y = bounds.bottom() + px(8.);
                Widget { kind: WidgetKind::Picture(picture), bounds, block_start }
            });
            lines.push(LaidLine {
                source,
                display: DisplayLine { info, ..Default::default() },
                text: None,
                origin: line_origin,
                line_height,
                height: estimate,
                widget,
            });
            continue;
        }

        let display = DisplayLine::build(text, n, source.clone(), &editor.analysis, source_shown);
        let marked = if active {
            editor.doc.marked.clone().map(|m| m.start - source.start..m.end - source.start)
        } else {
            None
        };
        let runs = text_runs(&display, info.block, marked);
        let shaped = window
            .text_system()
            .shape_text(
                SharedString::from(display.text.clone()),
                font_size,
                &runs,
                Some(width - indent),
                None,
            )
            .ok()
            .and_then(|mut v| if v.is_empty() { None } else { Some(v.remove(0)) })
            .unwrap_or_default();
        let height = if display.text.is_empty() { line_height } else { shaped.size(line_height).height };
        heights.by_key.insert(key, height);
        let line_origin = point(origin.x + indent, y);
        y += height;
        // While the block is edited, its picture previews under the source.
        let widget = widget.map(|(picture, size, x, block_start)| {
            let bounds = Bounds::new(point(x, y + px(8.)), size);
            y = bounds.bottom() + px(8.);
            Widget { kind: WidgetKind::Picture(picture), bounds, block_start }
        });
        lines.push(LaidLine {
            source,
            display,
            text: Some(shaped),
            origin: line_origin,
            line_height,
            height,
            widget,
        });
    }
    lines
}

/// GPUI text runs for a display line. `marked` (the IME composition, in display offsets on the
/// active line) is underlined.
fn text_runs(display: &DisplayLine, block: Block, marked: Option<Range<usize>>) -> Vec<TextRun> {
    let mut runs = Vec::new();
    let mut at = 0;
    for &(len, style) in &display.runs {
        // Split at the marked range's ends so it can be underlined on its own.
        let mut cuts = vec![at, at + len];
        if let Some(m) = &marked {
            cuts.extend([m.start, m.end].into_iter().filter(|c| *c > at && *c < at + len));
        }
        cuts.sort_unstable();
        for pair in cuts.windows(2) {
            let mut run = text_run(style, block, pair[1] - pair[0]);
            if marked.as_ref().is_some_and(|m| m.start <= pair[0] && pair[1] <= m.end) {
                run.underline =
                    Some(UnderlineStyle { thickness: px(1.), color: Some(Theme::text()), wavy: false });
            }
            runs.push(run);
        }
        at += len;
    }
    runs
}

fn text_run(style: RunStyle, block: Block, len: usize) -> TextRun {
    let code = style.code || matches!(block, Block::Code | Block::Fence);
    let mut f: Font = font(if code { Theme::mono() } else { Theme::sans() });
    if code {
        // Code shows what was typed: `-->` stays three characters, not an arrow ligature.
        f.features = gpui::FontFeatures::disable_ligatures();
    }
    if style.strong || matches!(block, Block::Heading(_)) {
        f.weight = FontWeight::BOLD;
    }
    if style.emphasis {
        f.style = FontStyle::Italic;
    }
    let color = if style.spoiler {
        // Text and background alike: blacked out.
        Theme::text()
    } else if style.syntax || style.muted || block == Block::Fence {
        Theme::muted()
    } else if style.link || style.marker {
        Theme::accent()
    } else {
        Theme::text()
    };
    TextRun {
        len,
        font: f,
        color,
        background_color: if style.spoiler {
            Some(Theme::text())
        } else if style.highlight {
            Some(Theme::highlight())
        } else {
            (style.code && block != Block::Code).then(Theme::code_background)
        },
        underline: (style.link || style.underline).then(|| UnderlineStyle {
            thickness: px(1.),
            color: Some(if style.link || style.marker { Theme::accent() } else { Theme::text() }),
            wavy: false,
        }),
        strikethrough: style
            .strikethrough
            .then(|| StrikethroughStyle { thickness: px(1.), color: Some(Theme::text()) }),
    }
}

// The element.

struct EditorElement {
    editor: Entity<Editor>,
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = Rc<Layout>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let editor = self.editor.clone();
        // The height depends on how lines wrap at the width we are given.
        let id = window.request_measured_layout(style, move |known, available, window, cx| {
            let width = known.width.unwrap_or(match available.width {
                gpui::AvailableSpace::Definite(w) => w,
                _ => px(800.),
            });
            // Nothing is in view yet: this only needs the total height.
            let lines = lay_out(editor.read(cx), Point::default(), width, px(0.)..px(0.), window);
            let height = lines.last().map_or(px(0.), LaidLine::bottom);
            size(width, height)
        });
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Rc<Layout> {
        let view = window.content_mask().bounds;
        let visible = view.top()..view.bottom();
        let lines = lay_out(self.editor.read(cx), bounds.origin, bounds.size.width, visible, window);
        Rc::new(Layout { bounds, lines })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        layout: &mut Rc<Layout>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let editor = self.editor.read(cx);
        let focus = editor.focus_handle.clone();
        let selection = editor.doc.selection.clone();
        let cursor = editor.doc.cursor();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.editor.clone()), cx);

        // Only what is in view is painted.
        let view = window.content_mask().bounds;
        let in_view: Vec<&LaidLine> =
            layout.lines.iter().filter(|l| l.bottom() > view.top() && l.origin.y < view.bottom()).collect();

        // Block backgrounds: code blocks, containers, quote bars and alert edges.
        for (i, line) in in_view.iter().copied().enumerate() {
            let info = line.display.info;
            let row = Bounds::new(point(bounds.left(), line.origin.y), size(bounds.size.width, line.height));
            if matches!(info.block, Block::Code | Block::Fence) {
                window.paint_quad(fill(row.extend_x(px(8.)), Theme::code_background()));
            }
            let panel = info.panel;
            if let Some(p) = panel.filter(|p| p.kind == BlockKind::Container) {
                // Rounded at the panel's ends. Inside it, a row reaches down to the next line, so
                // no seam shows between rows.
                let first = line.source.start == layout.line_start(p.first);
                let last = line.source.start == layout.line_start(p.last);
                let next_top = in_view.get(i + 1).filter(|_| !last).map_or(row.bottom(), |l| l.origin.y);
                let row = Bounds::from_corners(row.origin, point(row.right(), next_top.max(row.bottom())));
                let r = px(6.);
                let corners = gpui::Corners {
                    top_left: if first { r } else { px(0.) },
                    top_right: if first { r } else { px(0.) },
                    bottom_left: if last { r } else { px(0.) },
                    bottom_right: if last { r } else { px(0.) },
                };
                window.paint_quad(
                    fill(row.extend_x(px(12.)), Theme::container_tint(p.variant)).corner_radii(corners),
                );
            }
            for depth in 0..info.quote_depth {
                let x = bounds.left() + px(Theme::QUOTE_INDENT) * depth as f32;
                // An alert's edge replaces its quote bar, as on hackmd.io.
                let (width, color) = match panel {
                    Some(p) if depth == 0 && p.kind == BlockKind::Alert => {
                        (px(4.), Theme::alert_bar(p.variant))
                    }
                    _ => (px(3.), Theme::quote_bar()),
                };
                window
                    .paint_quad(fill(Bounds::new(point(x, line.origin.y), size(width, line.height)), color));
            }
        }

        // Selection: one rectangle per visual row it covers.
        if !selection.is_empty() {
            for line in in_view.iter().copied().filter(|l| {
                l.text.is_some() && l.source.start <= selection.end && selection.start <= l.source.end
            }) {
                let a = selection.start.max(line.source.start);
                let b = selection.end.min(line.source.end);
                let (Some((pa, lh)), Some((pb, _))) = (layout.caret(a), layout.caret(b)) else { continue };
                let right = if selection.end > line.source.end { bounds.right() } else { pb.x };
                let mut y = pa.y;
                while y <= pb.y {
                    let x0 = if y == pa.y { pa.x } else { line.origin.x };
                    let x1 = if y == pb.y { right } else { bounds.right() };
                    window.paint_quad(fill(
                        Bounds::from_corners(point(x0, y), point(x1.max(x0 + px(4.)), y + lh)),
                        Theme::selection(),
                    ));
                    y += lh;
                }
            }
        }

        for line in &in_view {
            if let Some(text) = &line.text {
                let _ =
                    text.paint_background(line.origin, line.line_height, TextAlign::Left, None, window, cx);
                let _ = text.paint(line.origin, line.line_height, TextAlign::Left, None, window, cx);
            }
        }

        for widget in in_view.iter().filter_map(|l| l.widget.as_ref()) {
            paint_widget(widget, window, cx);
        }

        if focus.is_focused(window)
            && let Some((p, lh)) = layout.caret(cursor)
        {
            window.paint_quad(fill(Bounds::new(p, size(px(2.), lh)), Theme::accent()));
        }

        let layout = layout.clone();
        self.editor.update(cx, |editor, _| editor.layout = Some(layout));
    }
}

/// Draw a rich block's picture, or its error message in red.
fn paint_widget(widget: &Widget, window: &mut Window, cx: &mut App) {
    let picture = match &widget.kind {
        WidgetKind::Picture(picture) => picture,
        WidgetKind::Table(grid) => {
            if let Some(grid) = grid {
                grid.paint(window, cx);
            }
            return;
        }
    };
    match picture {
        Ok(picture) => {
            let corners = gpui::Corners::default();
            let _ =
                window.paint_image(widget.bounds, widget.bounds, corners, picture.image.clone(), 0, false);
        }
        Err(message) => {
            let run = TextRun { color: Theme::error(), ..text_run(RunStyle::default(), Block::Paragraph, 0) };
            let text = SharedString::from(format!("Cannot draw this block: {message}"));
            let run = TextRun { len: text.len(), ..run };
            let line = window.text_system().shape_line(text, px(Theme::BASE * 0.875), &[run], None);
            let _ = line.paint(
                widget.bounds.origin,
                widget.bounds.size.height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    }
}

trait ExtendX {
    fn extend_x(self, by: Pixels) -> Self;
}

impl ExtendX for Bounds<Pixels> {
    /// Grow left and right by `by`, so code blocks get a little padding.
    fn extend_x(mut self, by: Pixels) -> Self {
        self.origin.x -= by;
        self.size.width += by * 2.;
        self
    }
}
