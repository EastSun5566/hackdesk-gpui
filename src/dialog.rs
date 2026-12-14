//! A small modal dialog: a title, a description, an optional text box, and Cancel beside one
//! action button. The workbench uses it to rename a note and to confirm moving one to the trash.
//!
//! Enter runs the action and Escape cancels, as in HackDesk's dialogs. The dialog only reports
//! the choice ([`DialogEvent`]); the workbench does the work.

use crate::text_field::TextField;
use crate::theme::{ActiveTheme, Theme};
use crate::ui::{self, ButtonKind};
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, KeyBinding, MouseButton, Render,
    SharedString, Window, actions, div, prelude::*, px,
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
        let kind = if self.destructive { ButtonKind::Danger } else { ButtonKind::Primary };
        let action = ui::button("dialog-action", self.action.clone(), kind, cx)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.confirm_now(cx)));
        let cancel = ui::button("dialog-cancel", "Cancel", ButtonKind::Default, cx)
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.emit(DialogEvent::Cancelled)));
        let detail = self.detail.clone().map(|detail| {
            div()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(Theme::RADIUS))
                .border_1()
                .border_color(cx.colors().border_default)
                .bg(cx.colors().background_muted)
                .truncate()
                .child(detail)
        });
        let field = self.field.clone().map(|field| ui::input(field, cx));
        ui::panel("dialog", cx)
            .key_context("Dialog")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_confirm))
            .on_action(cx.listener(Self::on_cancel))
            .w(px(420.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(20.))
            .child(div().text_size(px(17.)).child(self.title.clone()))
            .child(ui::subtle(self.description.clone(), cx))
            .children(detail)
            .children(field)
            .child(div().flex().justify_end().gap(px(8.)).child(cancel).child(action))
    }
}
