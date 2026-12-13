//! A headless GPUI app with real text shaping and, where available, a GPU renderer.

use gpui::{AppContext, Focusable, HeadlessAppContext, WindowHandle, px, size};
use hackdesk_gpui::editor::{Editor, bind_keys};
use std::sync::Arc;

pub fn text_system() -> Arc<dyn gpui::PlatformTextSystem> {
    #[cfg(target_os = "linux")]
    return Arc::new(gpui_renderer_wgpu::CosmicTextSystem::new("Inter"));
    #[cfg(not(target_os = "linux"))]
    return gpui_platform::current_platform(true).text_system();
}

/// Open `text` in an editor window with the cursor at `cursor`, and draw it.
pub fn open(text: &str, cursor: usize) -> (HeadlessAppContext, WindowHandle<Editor>) {
    let mut cx = HeadlessAppContext::with_platform(
        text_system(),
        Arc::new(()),
        gpui_platform::current_headless_renderer,
    );
    cx.update(bind_keys);
    let text = text.to_string();
    let window = cx
        .open_window(size(px(900.), px(1500.)), |window, cx| {
            let editor = cx.new(|cx| Editor::new(text, None, cx));
            editor.update(cx, |e, _| e.doc.move_to(cursor, false));
            window.focus(&editor.focus_handle(cx), cx);
            editor
        })
        .unwrap();
    redraw(&mut cx, window);
    (cx, window)
}

/// Draw again, so the frame reflects the latest state.
pub fn redraw(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, _| window.refresh()).unwrap();
    cx.run_until_parked();
}

/// Press keys, separated by spaces, as the keyboard would: `"enter"`, `"ctrl-space"`, `"a"`.
/// A key with no binding types its character.
#[allow(dead_code, reason = "each test binary compiles this module; not all of them press keys")]
pub fn press(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>, keys: &'static str) {
    for key in keys.split(' ') {
        let Ok(keystroke) = gpui::Keystroke::parse(key) else { panic!("not a key: {key}") };
        cx.update_window(window.into(), |_, window, cx| window.dispatch_keystroke(keystroke, cx)).unwrap();
        redraw(cx, window);
    }
}
