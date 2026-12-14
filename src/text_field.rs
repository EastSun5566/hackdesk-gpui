//! A one-line text box, as the palette's search box and the settings' fields use it.
//!
//! It reads key presses: printable keys type at the end, Backspace deletes the last character.
//! It has no IME, cursor movement or selection yet. Each change emits [`TextFieldEvent::Changed`];
//! the keys a field leaves alone (Enter, Escape, arrows) go on to the view around it.

use crate::theme::ActiveTheme;
use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, IntoElement, KeyDownEvent, MouseButton, Render,
    SharedString, Window, div, prelude::*, px,
};

pub struct TextField {
    focus_handle: FocusHandle,
    text: String,
    placeholder: SharedString,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextFieldEvent {
    Changed,
}

impl EventEmitter<TextFieldEvent> for TextField {}

impl TextField {
    pub fn new(
        text: impl Into<String>,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self { focus_handle: cx.focus_handle(), text: text.into(), placeholder: placeholder.into() }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>) {
        self.placeholder = placeholder.into();
    }

    /// Replaces the text, as a reset does. Emits no event.
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.text = text.into();
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let m = keystroke.modifiers;
        if m.control || m.platform || m.alt || m.function {
            return;
        }
        if keystroke.key == "backspace" {
            if self.text.pop().is_none() {
                return cx.stop_propagation();
            }
        } else if let Some(text) = keystroke.key_char.as_deref().filter(|t| !t.chars().any(char::is_control))
        {
            self.text.push_str(text);
        } else {
            return;
        }
        cx.stop_propagation();
        cx.emit(TextFieldEvent::Changed);
        cx.notify();
    }
}

impl Focusable for TextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(window);
        let caret = cx.colors().text_default;
        let content = if self.text.is_empty() {
            div().text_color(cx.colors().text_subtle).child(self.placeholder.clone())
        } else {
            div().child(SharedString::from(self.text.clone()))
        };
        div()
            .id("text-field")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| window.focus(&this.focus_handle, cx)),
            )
            .flex()
            .items_center()
            .min_w_0()
            .child(content)
            .when(focused, |d| d.child(div().w(px(1.5)).h(px(18.)).bg(caret)))
    }
}
