//! A headless GPUI app with real text shaping and, where available, a GPU renderer.

use gpui::{AppContext, Focusable, HeadlessAppContext, WindowHandle, px, size};
use hackdesk_gpui::editor::{Editor, bind_keys};
use hackdesk_gpui::workbench::{self, Workbench};
use std::sync::Arc;

pub fn text_system() -> Arc<dyn gpui::PlatformTextSystem> {
    #[cfg(target_os = "linux")]
    return Arc::new(gpui_renderer_wgpu::CosmicTextSystem::new("Inter"));
    #[cfg(not(target_os = "linux"))]
    return gpui_platform::current_platform(true).text_system();
}

/// Open `text` in an editor window with the cursor at `cursor`, and draw it.
#[allow(dead_code, reason = "each test binary compiles this module; not all of them use it")]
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
pub fn redraw<V: 'static>(cx: &mut HeadlessAppContext, window: WindowHandle<V>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, _| window.refresh()).unwrap();
    cx.run_until_parked();
}

/// Press keys, separated by spaces, as the keyboard would: `"enter"`, `"ctrl-space"`, `"a"`.
/// A key with no binding types its character.
#[allow(dead_code, reason = "each test binary compiles this module; not all of them press keys")]
pub fn press<V: 'static>(cx: &mut HeadlessAppContext, window: WindowHandle<V>, keys: &'static str) {
    for key in keys.split(' ') {
        let Ok(keystroke) = gpui::Keystroke::parse(key) else { panic!("not a key: {key}") };
        cx.update_window(window.into(), |_, window, cx| window.dispatch_keystroke(keystroke, cx)).unwrap();
        redraw(cx, window);
    }
}

/// Open a workbench over the folder `root`, and draw it. Its settings are read from `root` too,
/// and are the defaults unless a test saves them.
#[allow(dead_code, reason = "each test binary compiles this module; not all of them use it")]
pub fn open_workbench(root: &std::path::Path) -> (HeadlessAppContext, WindowHandle<Workbench>) {
    open_workbench_with(root, Some(root))
}

/// Open a workbench with the settings in `home`, over `folder` if given, and draw it.
#[allow(dead_code, reason = "each test binary compiles this module; not all of them use it")]
pub fn open_workbench_with(
    home: &std::path::Path,
    folder: Option<&std::path::Path>,
) -> (HeadlessAppContext, WindowHandle<Workbench>) {
    let mut cx = HeadlessAppContext::with_platform(
        text_system(),
        Arc::new(()),
        gpui_platform::current_headless_renderer,
    );
    cx.update(|app| {
        bind_keys(app);
        workbench::bind_keys(app);
        hackdesk_gpui::palette::bind_keys(app);
        hackdesk_gpui::settings_dialog::bind_keys(app);
        hackdesk_gpui::dialog::bind_keys(app);
    });
    let (home, folder) = (home.to_path_buf(), folder.map(|f| f.to_path_buf()));
    let window = cx
        .open_window(size(px(1100.), px(800.)), |window, cx| {
            let workbench = cx.new(|cx| Workbench::new(&home, folder, cx));
            window.focus(&workbench.focus_handle(cx), cx);
            workbench
        })
        .unwrap();
    redraw(&mut cx, window);
    (cx, window)
}
