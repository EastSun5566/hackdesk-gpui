//! A small modal dialog: a title, a description, an optional text box, and Cancel beside one
//! action button. The workbench uses it to rename a note and to confirm moving one to the trash.
//!
//! Enter runs the action and Escape cancels, as in HackDesk's dialogs. The dialog only reports
//! the choice ([`DialogEvent`]); the workbench does the work.

use crate::editor::Theme;
use crate::text_field::TextField;
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, KeyBinding, MouseButton, Render,
    SharedString, Window, actions, div, prelude::*, px, rgb,
};

actions!(dialog, [Confirm, Cancel]);

/// The dialog's key bindings.
pub fn bind_keys(cx: &mut App) {
    let context = Some("Dialog");
    cx.bind_keys([KeyBinding::new("enter", Confirm, context), KeyBinding::new("escape", Cancel, context)]);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogEvent {
    /// The action was chosen, with the text box's text (empty without one).
    Confirmed(String),
    Cancelled,
}

pub struct Dialog {
    focus_handle: FocusHandle,
    title: SharedString,
    description: SharedString,
    /// The text box, for a dialog that asks for text.
    field: Option<Entity<TextField>>,
    /// What the action applies to, such as a note's title, shown in a box.
    detail: Option<SharedString>,
    action: SharedString,
    /// The action destroys something, so its button is red.
    destructive: bool,
}

impl EventEmitter<DialogEvent> for Dialog {}

impl Dialog {
    /// A dialog that asks for text, starting from `text`.
    pub fn prompt(
        title: impl Into<SharedString>,
        description: impl Into<SharedString>,
        text: &str,
        action: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| TextField::new(text, "", cx));
        Self {
            focus_handle: cx.focus_handle(),
            title: title.into(),
            description: description.into(),
            field: Some(field),
            detail: None,
            action: action.into(),
            destructive: false,
        }
    }

    /// A dialog that asks to confirm an action that destroys `detail`.
    pub fn confirm(
        title: impl Into<SharedString>,
        description: impl Into<SharedString>,
        detail: impl Into<SharedString>,
        action: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            title: title.into(),
            description: description.into(),
            field: None,
            detail: Some(detail.into()),
            action: action.into(),
            destructive: true,
        }
    }

    /// The text box's text; empty without one.
    pub fn text(&self, cx: &App) -> String {
        self.field.as_ref().map(|f| f.read(cx).text().to_owned()).unwrap_or_default()
    }

    pub fn confirm_now(&mut self, cx: &mut Context<Self>) {
        let text = self.field.as_ref().map(|f| f.read(cx).text().to_owned()).unwrap_or_default();
        cx.emit(DialogEvent::Confirmed(text));
    }

    fn on_confirm(&mut self, _: &Confirm, _: &mut Window, cx: &mut Context<Self>) {
        self.confirm_now(cx);
    }

    fn on_cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DialogEvent::Cancelled);
    }
}

fn button(id: &'static str, label: SharedString) -> gpui::Stateful<gpui::Div> {
    div().id(id).px(px(12.)).py(px(5.)).rounded(px(6.)).border_1().text_size(px(13.)).child(label)
}

impl Focusable for Dialog {
    /// The text box's, if there is one, so typing goes to it.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.field {
            Some(field) => field.focus_handle(cx),
            None => self.focus_handle.clone(),
        }
    }
}

impl Render for Dialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let action = button("dialog-action", self.action.clone())
            .when(self.destructive, |b| {
                b.bg(Theme::error()).border_color(Theme::error()).text_color(rgb(0xffffff))
            })
            .when(!self.destructive, |b| {
                b.bg(Theme::text()).border_color(Theme::text()).text_color(rgb(0xffffff))
            })
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.confirm_now(cx)));
        let cancel = button("dialog-cancel", "Cancel".into())
            .border_color(Theme::quote_bar())
            .hover(|b| b.bg(rgb(0xeceef1)))
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.emit(DialogEvent::Cancelled)));
        div()
            .id("dialog")
            .key_context("Dialog")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_confirm))
            .on_action(cx.listener(Self::on_cancel))
            .w(px(420.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(20.))
            .bg(Theme::background())
            .border_1()
            .border_color(Theme::quote_bar())
            .rounded(px(10.))
            .shadow_lg()
            .text_size(px(14.))
            .text_color(Theme::text())
            .child(div().text_size(px(17.)).child(self.title.clone()))
            .child(div().text_color(Theme::muted()).child(self.description.clone()))
            .children(self.detail.clone().map(|detail| {
                div()
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(Theme::quote_bar())
                    .bg(rgb(0xf6f7f9))
                    .truncate()
                    .child(detail)
            }))
            .children(self.field.clone().map(|field| {
                div()
                    .px(px(10.))
                    .py(px(6.))
                    .border_1()
                    .border_color(Theme::quote_bar())
                    .rounded(px(6.))
                    .child(field)
            }))
            .child(div().flex().justify_end().gap(px(8.)).child(cancel).child(action))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    }
}
