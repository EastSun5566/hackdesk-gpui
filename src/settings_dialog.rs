//! The settings dialog (Cmd-,): a list of pages on the left, the chosen page on the right.
//!
//! An outline of HackDesk's `SettingsDialog`. It lists all of HackDesk's pages; these work so far:
//! - General: the window title.
//! - Editor: the editor mode. It is saved, but the editor has only the standard mode yet.
//! - Appearance: the theme mode. It is saved, but the app has only the light theme yet.
//! - Vault: the Local Vault folders. Clicking one opens it; a folder can be added or forgotten.
//! - HackMD: where the API token came from and who it signs in (see [`crate::hackmd`]).
//!
//! As in HackDesk, each change saves at once; there is no Save button. The dialog does not save
//! itself: it emits [`SettingsDialogEvent::Update`], the workbench saves the change and hands the
//! saved settings back with [`SettingsDialog::set_settings`].

use crate::hackmd::TokenOrigin;
use crate::settings::{EditorMode, SafeSettings, ThemeMode, Update, VaultChange};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{ActiveTheme, Theme};
use crate::ui::{self, ButtonKind};
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, KeyBinding, MouseButton,
    PathPromptOptions, Render, SharedString, Subscription, Window, actions, div, prelude::*, px,
};

actions!(settings_dialog, [CloseSettings]);

/// The dialog's key bindings.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", CloseSettings, Some("SettingsDialog"))]);
}

/// A page of the dialog, in HackDesk's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    General,
    Editor,
    Shortcuts,
    Appearance,
    Vault,
    Hackmd,
    Ai,
    Dictation,
    Advanced,
}

impl Page {
    pub const ALL: [Page; 9] = [
        Page::General,
        Page::Editor,
        Page::Shortcuts,
        Page::Appearance,
        Page::Vault,
        Page::Hackmd,
        Page::Ai,
        Page::Dictation,
        Page::Advanced,
    ];

    /// The name in the page list.
    pub fn label(self) -> &'static str {
        match self {
            Page::General => "General",
            Page::Editor => "Editor",
            Page::Shortcuts => "Shortcuts",
            Page::Appearance => "Appearance",
            Page::Vault => "Vault",
            Page::Hackmd => "HackMD",
            Page::Ai => "AI (Experimental)",
            Page::Dictation => "Dictation (Experimental)",
            Page::Advanced => "Advanced",
        }
    }

    /// The page's heading, where it says more than the label.
    fn heading(self) -> &'static str {
        match self {
            Page::Vault => "Local Vault",
            page => page.label(),
        }
    }
}

const EDITOR_MODES: [(EditorMode, &str); 5] = [
    (EditorMode::Standard, "Standard"),
    (EditorMode::Emacs, "Emacs"),
    (EditorMode::Vim, "Vim"),
    (EditorMode::Helix, "Helix"),
    (EditorMode::Kakoune, "Kakoune (Experimental)"),
];

const THEME_MODES: [(ThemeMode, &str); 3] =
    [(ThemeMode::System, "System"), (ThemeMode::Light, "Light"), (ThemeMode::Dark, "Dark")];

/// What the dialog asks of the workbench.
#[derive(Clone, Debug)]
pub enum SettingsDialogEvent {
    /// Save this change.
    Update(Box<Update>),
    Close,
}

pub struct SettingsDialog {
    focus_handle: FocusHandle,
    pub page: Page,
    settings: SafeSettings,
    title: Entity<TextField>,
    _title_events: Subscription,
    hackmd: Option<HackmdAccount>,
}

/// What Settings › HackMD shows about the account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HackmdAccount {
    pub origin: TokenOrigin,
    /// The signed-in user's name and username, once read.
    pub user: Option<(String, String)>,
}

impl EventEmitter<SettingsDialogEvent> for SettingsDialog {}

impl SettingsDialog {
    pub fn new(settings: SafeSettings, cx: &mut Context<Self>) -> Self {
        let title = cx.new(|cx| TextField::new(settings.title.clone(), "HackDesk", cx));
        let title_events = cx.subscribe(&title, |this, title, TextFieldEvent::Changed, cx| {
            // An empty title is not saved, as in HackDesk; the saved one stays.
            let text = title.read(cx).text().trim().to_owned();
            if !text.is_empty() {
                this.save(Update { title: Some(text), ..Update::default() }, cx);
            }
        });
        Self {
            focus_handle: cx.focus_handle(),
            page: Page::General,
            settings,
            title,
            _title_events: title_events,
            hackmd: None,
        }
    }

    /// The settings as saved, after a change.
    pub fn set_settings(&mut self, settings: SafeSettings, cx: &mut Context<Self>) {
        self.settings = settings;
        cx.notify();
    }

    pub fn hackmd(&self) -> Option<&HackmdAccount> {
        self.hackmd.as_ref()
    }

    /// The HackMD account to show; `None` without a token.
    pub fn set_hackmd(&mut self, account: Option<HackmdAccount>, cx: &mut Context<Self>) {
        self.hackmd = account;
        cx.notify();
    }

    pub fn show(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        cx.notify();
    }

    /// The window title's text box.
    pub fn title_field(&self) -> &Entity<TextField> {
        &self.title
    }

    pub fn set_editor_mode(&mut self, mode: EditorMode, cx: &mut Context<Self>) {
        self.save(Update { editor: Some(crate::settings::Editor { mode }), ..Update::default() }, cx);
    }

    pub fn set_theme_mode(&mut self, theme: ThemeMode, cx: &mut Context<Self>) {
        let appearance = crate::settings::Appearance { theme, ..self.settings.appearance.clone() };
        self.save(Update { appearance: Some(appearance), ..Update::default() }, cx);
    }

    /// Adds a folder to the Local Vault list and opens it; a known folder is only opened.
    pub fn choose_folder(&mut self, path: &str, cx: &mut Context<Self>) {
        self.save(Update { vault: Some(VaultChange::Choose(path.to_owned())), ..Update::default() }, cx);
    }

    pub fn open_vault(&mut self, id: &str, cx: &mut Context<Self>) {
        self.save(Update { vault: Some(VaultChange::Activate(id.to_owned())), ..Update::default() }, cx);
    }

    pub fn forget_vault(&mut self, id: &str, cx: &mut Context<Self>) {
        self.save(Update { vault: Some(VaultChange::Remove(id.to_owned())), ..Update::default() }, cx);
    }

    fn save(&mut self, update: Update, cx: &mut Context<Self>) {
        cx.emit(SettingsDialogEvent::Update(Box::new(update)));
    }

    fn close(&mut self, _: &CloseSettings, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(SettingsDialogEvent::Close);
    }

    /// Asks the system for a folder to add.
    fn pick_folder(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open Folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(path) = paths.first().and_then(|p| p.to_str()).map(str::to_owned) else { return };
            this.update(cx, |this, cx| this.choose_folder(&path, cx)).ok();
        })
        .detach();
    }

    fn render_page(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        match self.page {
            Page::General => ui::section("Window", cx)
                .child(ui::row("Window title", ui::input(self.title.clone(), cx).flex_1()))
                .into_any_element(),
            Page::Editor => {
                let current = self.settings.editor.mode;
                let options = EDITOR_MODES.iter().enumerate().map(|(i, &(mode, label))| {
                    ui::radio(("editor-mode", i), label, mode == current, cx).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| this.set_editor_mode(mode, cx)),
                    )
                });
                ui::section("Mode", cx).children(options).into_any_element()
            }
            Page::Appearance => {
                let current = self.settings.appearance.theme;
                let options = THEME_MODES.iter().enumerate().map(|(i, &(mode, label))| {
                    ui::radio(("theme-mode", i), label, mode == current, cx).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| this.set_theme_mode(mode, cx)),
                    )
                });
                ui::section("Theme", cx).children(options).into_any_element()
            }
            Page::Vault => self.render_vaults(cx),
            Page::Hackmd => self.render_hackmd(cx),
            _ => ui::subtle("Not ported yet.", cx).into_any_element(),
        }
    }

    fn render_vaults(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let vaults = &self.settings.local_vault;
        let active = vaults.active_vault_id.as_deref();
        let rows = vaults.vaults.iter().enumerate().map(|(i, vault)| {
            let open = active == Some(vault.id.as_str());
            let (open_id, forget_id) = (vault.id.clone(), vault.id.clone());
            ui::list_item(("vault", i), open, cx)
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(10.))
                .py(px(6.))
                .rounded(px(Theme::RADIUS))
                .child(div().flex_1().min_w_0().truncate().child(SharedString::from(vault.path.clone())))
                .when(open, |d| d.child(ui::subtle("Open", cx).text_size(px(Theme::UI_TEXT_SMALL))))
                .child(ui::button(("forget", i), "Forget", ButtonKind::Default, cx).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.forget_vault(&forget_id, cx);
                    }),
                ))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| this.open_vault(&open_id, cx)),
                )
        });
        let empty = vaults.vaults.is_empty();
        ui::section("Folders", cx)
            .when(empty, |d| d.child(ui::subtle("No folders yet.", cx)))
            .children(rows)
            .child(
                div().pt(px(8.)).flex().child(
                    ui::button("add-folder", "Add Folder…", ButtonKind::Default, cx)
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.pick_folder(cx))),
                ),
            )
            .into_any_element()
    }
}

impl SettingsDialog {
    /// Where the token came from and who it signs in, or how to give one. Tokens are read, never
    /// saved, while HackDesk's own token needs the system keyring.
    fn render_hackmd(&self, cx: &App) -> gpui::AnyElement {
        let muted = |text: &'static str| ui::subtle(text, cx).text_size(px(13.));
        let account = match &self.hackmd {
            Some(account) => {
                let user = match &account.user {
                    Some((name, username)) => format!("{name} (@{username})"),
                    None => "Not signed in yet".into(),
                };
                ui::section("Account", cx)
                    .child(ui::row("Token from", SharedString::from(account.origin.label())))
                    .child(ui::row("Signed in as", SharedString::from(user)))
            }
            None => ui::section("Account", cx)
                .child("No HackMD API token found.")
                .child(muted("Set HACKMD_API_TOKEN, or sign in with hackmd-cli, then restart.")),
        };
        account.child(muted("This preview reads a token but does not save one.")).into_any_element()
    }
}

impl Focusable for SettingsDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SettingsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pages = Page::ALL.iter().enumerate().map(|(i, &page)| {
            ui::list_item(("page", i), page == self.page, cx)
                .px(px(10.))
                .py(px(5.))
                .rounded(px(Theme::RADIUS))
                .child(page.label())
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.show(page, cx)))
        });
        let colors = cx.colors().clone();
        ui::panel("settings", cx)
            .key_context("SettingsDialog")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::close))
            .w(px(760.))
            .h(px(520.))
            .flex()
            .child(
                div()
                    .w(px(200.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .p(px(8.))
                    .bg(colors.background_muted)
                    .border_r_1()
                    .border_color(colors.border_default)
                    .rounded_l(px(Theme::RADIUS_LARGE))
                    .children(pages),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .p(px(24.))
                    .child(div().text_size(px(20.)).child(self.page.heading()))
                    .child(self.render_page(cx)),
            )
    }
}
