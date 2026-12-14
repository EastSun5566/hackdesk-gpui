//! The theme: views read colours from the `Theme` global, or light colours without one.

mod common;

use gpui::{HeadlessAppContext, WindowAppearance, hsla};
use hackdesk_rs::settings::ThemeMode;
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

#[test]
fn the_mode_picks_light_or_dark() {
    use WindowAppearance::*;
    assert!(Colors::for_mode(ThemeMode::Dark, Light).dark);
    assert!(!Colors::for_mode(ThemeMode::Light, Dark).dark);
    assert!(Colors::for_mode(ThemeMode::System, Dark).dark);
    assert!(Colors::for_mode(ThemeMode::System, VibrantDark).dark);
    assert!(!Colors::for_mode(ThemeMode::System, VibrantLight).dark);
}

#[test]
fn dark_colours_differ_from_light_ones() {
    let (light, dark) = (Colors::light(), Colors::dark());
    assert!(dark.background_default.l < light.background_default.l);
    assert!(dark.text_default.l > dark.background_default.l);
}
