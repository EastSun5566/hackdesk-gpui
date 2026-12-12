//! Spike: a web view inside a GPUI window, for what stays web (reveal.js slides).
//!
//! The top bar is drawn by GPUI; the rest of the window is a native web view (WKWebView on
//! macOS, WebView2 on Windows, WebKitGTK on Linux) made by `wry` as a child of the GPUI window.
//! It follows the window's size. Arrow keys inside the web view change slides, to show that its
//! JavaScript runs and it gets keyboard focus.
//!
//! `cargo run --example webview`. On Linux this needs X11 (not Wayland), as RSCode's does.

use gpui::{
    App, AppContext, Bounds, Context, IntoElement, ParentElement, Render, Styled, Window, WindowBounds,
    WindowOptions, div, px, rgb, size,
};
use std::time::Duration;
use wry::dpi::{LogicalPosition, LogicalSize};

const BAR: f32 = 40.;

const SLIDES: &str = r#"<!doctype html><meta charset="utf-8">
<style>
  html, body { margin: 0; height: 100%; font: 32px system-ui, sans-serif; background: #1f2328; color: #fff; }
  section { display: none; height: 100%; align-items: center; justify-content: center; flex-direction: column; }
  section.on { display: flex; animation: in .3s ease-out; }
  @keyframes in { from { opacity: 0; transform: translateX(40px); } }
  small { font-size: 16px; opacity: .6; }
</style>
<section class="on"><h1>HackDesk slides</h1><small>← → to move · rendered by the system web view</small></section>
<section><h1>第二頁</h1><p>中文、emoji 🙂、CSS 動畫</p></section>
<section><h1>Done</h1><p id="ua"></p></section>
<script>
  const s = [...document.querySelectorAll('section')]; let i = 0;
  const go = d => { s[i].classList.remove('on'); i = (i + d + s.length) % s.length; s[i].classList.add('on'); };
  addEventListener('keydown', e => { if (e.key === 'ArrowRight') go(1); if (e.key === 'ArrowLeft') go(-1); });
  document.getElementById('ua').textContent = navigator.userAgent.slice(0, 60);
</script>"#;

struct Slides {
    webview: Option<wry::WebView>,
}

impl Render for Slides {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let bounds = wry::Rect {
            position: LogicalPosition::new(0., f64::from(BAR)).into(),
            size: LogicalSize::new(f64::from(viewport.width), f64::from(viewport.height - px(BAR))).into(),
        };
        match &self.webview {
            // Follow the window's size.
            Some(webview) => webview.set_bounds(bounds).expect("resize web view"),
            None => {
                let webview = wry::WebViewBuilder::new()
                    .with_html(SLIDES)
                    .with_bounds(bounds)
                    .build_as_child(&ParentWindow::of(window))
                    .expect("web view as a child of the GPUI window");
                self.webview = Some(webview);
            }
        }
        div().size_full().bg(rgb(0xf6f8fa)).child(
            div().h(px(BAR)).px_4().flex().items_center().child("GPUI top bar · the web view fills the rest"),
        )
    }
}

/// The GPUI window as a parent for `wry`. On X11, GPUI hands out an XCB handle while wry takes
/// Xlib; both name the same X window, so the id is passed on as an Xlib handle.
struct ParentWindow(raw_window_handle::RawWindowHandle);

impl ParentWindow {
    fn of(window: &Window) -> Self {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle, XlibWindowHandle};
        let raw = HasWindowHandle::window_handle(window).expect("GPUI window handle").as_raw();
        Self(match raw {
            RawWindowHandle::Xcb(xcb) => {
                RawWindowHandle::Xlib(XlibWindowHandle::new(u32::from(xcb.window).into()))
            }
            other => other,
        })
    }
}

impl raw_window_handle::HasWindowHandle for ParentWindow {
    fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        // SAFETY: the handle comes from a live GPUI window, which outlives the web view built here.
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(self.0) })
    }
}

fn main() {
    #[cfg(target_os = "linux")]
    gtk::init().expect("GTK for WebKitGTK");

    gpui_platform::application().run(|cx: &mut App| {
        // WebKitGTK runs on GTK's loop; give it a turn every frame on GPUI's main thread.
        #[cfg(target_os = "linux")]
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(16)).await;
                while gtk::events_pending() {
                    gtk::main_iteration_do(false);
                }
            }
        })
        .detach();
        #[cfg(not(target_os = "linux"))]
        let _ = Duration::ZERO;

        let bounds = Bounds::centered(None, size(px(960.), px(600.)), cx);
        let options =
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        cx.open_window(options, |_, cx| cx.new(|_| Slides { webview: None })).detach();
        cx.activate(true);
    });
}
