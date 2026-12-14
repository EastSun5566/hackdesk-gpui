//! The app's small set of building blocks, so every view draws buttons, inputs, rows and
//! dialogs the same way. Each is a plain function that returns a styled `div`, coloured from
//! the theme (see [`crate::theme`]); callers add children and handlers as usual:
//!
//! ```ignore
//! ui::button("save", "Save", ButtonKind::Primary, cx)
//!     .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.save(cx)))
//! ```

use crate::text_field::TextField;
use crate::theme::{ActiveTheme, Theme};
use gpui::{
    AnyElement, App, Div, ElementId, Entity, IntoElement, MouseButton, MouseDownEvent, SharedString,
    Stateful, Window, deferred, div, prelude::*, px,
};

/// How much a button stands out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    /// Outlined, for most actions.
    Default,
    /// Filled, for the action a dialog is for.
    Primary,
    /// Filled red, for an action that removes something.
    Danger,
}

pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: ButtonKind,
    cx: &App,
) -> Stateful<Div> {
    let colors = cx.colors();
    let base = div()
        .id(id)
        .px(px(10.))
        .py(px(4.))
        .border_1()
        .rounded(px(Theme::RADIUS))
        .text_size(px(13.))
        .child(label.into());
    match kind {
        ButtonKind::Default => {
            let hover = colors.background_hover;
            base.border_color(colors.border_default).hover(move |b| b.bg(hover))
        }
        ButtonKind::Primary => base
            .bg(colors.primary_solid)
            .border_color(colors.primary_solid)
            .text_color(colors.primary_solid_foreground),
        ButtonKind::Danger => base
            .bg(colors.destructive_default)
            .border_color(colors.destructive_default)
            .text_color(colors.primary_solid_foreground),
    }
}

/// A one-line text box with its frame.
pub fn input(field: Entity<TextField>, cx: &App) -> Div {
    div()
        .px(px(10.))
        .py(px(6.))
        .border_1()
        .border_color(cx.colors().border_default)
        .rounded(px(Theme::RADIUS))
        .bg(cx.colors().background_default)
        .child(field)
}

/// A row in a list, a menu or the sidebar: padded, highlighted under the pointer, and marked when
/// `selected`.
pub fn list_item(id: impl Into<ElementId>, selected: bool, cx: &App) -> Stateful<Div> {
    let colors = cx.colors();
    let hover = colors.background_hover;
    div()
        .id(id)
        .px(px(8.))
        .py(px(4.))
        .rounded(px(4.))
        .hover(move |d| d.bg(hover))
        .when(selected, |d| d.bg(colors.background_selected))
}

/// A choice among several, drawn as a radio button and its label.
pub fn radio(id: impl Into<ElementId>, label: &'static str, checked: bool, cx: &App) -> Stateful<Div> {
    list_item(id, false, cx)
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(10.))
        .py(px(5.))
        .rounded(px(Theme::RADIUS))
        .child(div().w(px(16.)).child(if checked { "●" } else { "○" }))
        .child(label)
}

/// A titled group of settings or fields.
pub fn section(title: &'static str, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(div().pb(px(4.)).text_size(px(13.)).text_color(cx.colors().text_subtle).child(title))
}

/// A label on the left and its control on the right.
pub fn row(label: &'static str, control: impl IntoElement) -> Div {
    div().flex().items_center().gap(px(16.)).child(div().w(px(120.)).child(label)).child(control)
}

/// Secondary text.
pub fn subtle(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_color(cx.colors().text_subtle).child(text.into())
}

/// The surface of a dialog or a palette: raised, bordered and rounded. Clicks on it stay on it,
/// so they do not reach the backdrop of an [`overlay`].
pub fn panel(id: impl Into<ElementId>, cx: &App) -> Stateful<Div> {
    let colors = cx.colors();
    div()
        .id(id)
        .bg(colors.background_default)
        .border_1()
        .border_color(colors.border_default)
        .rounded(px(Theme::RADIUS_LARGE))
        .shadow_lg()
        .text_size(px(Theme::UI_TEXT))
        .text_color(colors.text_default)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// Shows `child` above everything, near the top or in the middle, over a dimmed backdrop.
/// Clicking the backdrop runs `dismiss`.
pub fn overlay(
    child: impl IntoElement,
    near_top: bool,
    dismiss: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    deferred(
        div()
            .absolute()
            .size_full()
            .flex()
            .justify_center()
            .when(near_top, |d| d.items_start().pt(px(80.)))
            .when(!near_top, |d| d.items_center())
            .bg(cx.colors().background_overlay)
            .child(child)
            .on_mouse_down(MouseButton::Left, dismiss),
    )
    .with_priority(1)
    .into_any_element()
}
