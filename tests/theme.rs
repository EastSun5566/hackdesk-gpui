//! The theme: views read colours from the `Theme` global, or light colours without one.

mod common;

use gpui::{HeadlessAppContext, hsla};
use hackdesk_rs::theme::{ActiveTheme, Colors, Theme};

fn app() -> HeadlessAppContext {
    HeadlessAppContext::with_platform(
        common::text_system(),
        std::sync::Arc::new(()),
        gpui_platform::current_headless_renderer,
    )
}

#[test]
fn colours_are_light_without_a_theme() {
    let mut cx = app();
    let light = Colors::light();
    cx.update(|cx| assert_eq!(cx.colors().text_default, light.text_default));
}

#[test]
fn colours_follow_the_theme_global() {
    let mut cx = app();
    let mut colors = Colors::light();
    colors.text_default = hsla(0., 0., 1., 1.);
    cx.update(|cx| {
        cx.set_global(Theme { colors });
        assert_eq!(cx.colors().text_default, hsla(0., 0., 1., 1.));
    });
}
