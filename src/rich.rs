//! Rich blocks drawn as pictures: Mermaid diagrams and display math.
//!
//! Both are rendered natively, without a web view:
//!
//! - Mermaid: [pele-rs](https://github.com/nexmoe/pele-rs), a Rust port of Obsidian's Pele, the
//!   same renderer HackDesk uses in JavaScript. With a `Palette` it writes plain colours instead
//!   of CSS variables, so resvg can draw the SVG.
//! - Math: [katex-native](https://crates.io/crates/katex-native) lays out katex-rs (KaTeX in
//!   Rust) with KaTeX's own fonts and rasterizes it with resvg.
//!
//! The result is a `Picture`: pixels for GPUI and the size to draw them at. Pictures are drawn at
//! `SCALE` times their size so they stay sharp on high-density screens.

pub use crate::markdown::RichKind as Kind;
use gpui::RenderImage;
use image::{Frame, RgbaImage};
use resvg::{tiny_skia, usvg};
use std::sync::{Arc, OnceLock};

/// Device pixels per logical pixel for pictures.
const SCALE: f32 = 2.;
/// Display math font size in logical pixels.
const MATH_PX: f32 = 20.;

/// A rendered block: pixels and the logical size to draw them at.
#[derive(Clone)]
pub struct Picture {
    pub image: Arc<RenderImage>,
    pub width: f32,
    pub height: f32,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({}x{})", self.width, self.height)
    }
}

/// Render `source` (the text inside the fence or `$$`), in light or `dark` colours. The error is
/// a message to show the user.
pub fn render(kind: Kind, source: &str, max_width: f32, dark: bool) -> Result<Picture, String> {
    match kind {
        Kind::Mermaid => mermaid(source, max_width, dark),
        Kind::Math => math(source, dark),
    }
}

fn mermaid(source: &str, max_width: f32, dark: bool) -> Result<Picture, String> {
    let options = pele_rs::RenderOptions {
        palette: Some(if dark { pele_rs::Palette::dark() } else { pele_rs::Palette::light() }),
        max_width: Some(f64::from(max_width)),
        ..Default::default()
    };
    let rendered = pele_rs::render(source, &options).map_err(|e| e.to_string())?;
    let tree = usvg::Tree::from_str(&rendered.svg, svg_options()).map_err(|e| e.to_string())?;
    let size = tree.size();
    // Never wider than the column: scale the diagram down to fit.
    let fit = (max_width / size.width()).min(1.);
    let (width, height) = (size.width() * fit, size.height() * fit);
    let mut pixmap = tiny_skia::Pixmap::new((width * SCALE).ceil() as u32, (height * SCALE).ceil() as u32)
        .ok_or("empty diagram")?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(fit * SCALE, fit * SCALE), &mut pixmap.as_mut());
    // tiny-skia keeps premultiplied alpha; GPUI wants it straight.
    let rgba = pixmap.pixels().iter().flat_map(|p| {
        let c = p.demultiply();
        [c.red(), c.green(), c.blue(), c.alpha()]
    });
    Ok(Picture { image: to_render_image(pixmap.width(), pixmap.height(), rgba.collect()), width, height })
}

fn math(tex: &str, dark: bool) -> Result<Picture, String> {
    static CONTEXT: OnceLock<katex_native::katex::KatexContext> = OnceLock::new();
    let context = CONTEXT.get_or_init(Default::default);
    let layout = katex_native::layout(context, tex, true).map_err(|e| e.to_string())?;
    // The theme's text colour.
    let color = if dark {
        katex_native::Color { r: 0xd4, g: 0xd4, b: 0xd8, a: 0xff }
    } else {
        katex_native::Color { r: 0x24, g: 0x29, b: 0x2f, a: 0xff }
    };
    let raster =
        katex_native::raster::rasterize(&layout, f64::from(MATH_PX * SCALE), color).ok_or("empty formula")?;
    let (width, height) = (raster.width as f32 / SCALE, raster.height as f32 / SCALE);
    Ok(Picture { image: to_render_image(raster.width, raster.height, raster.rgba), width, height })
}

/// resvg options with the system's fonts, loaded once.
fn svg_options() -> &'static usvg::Options<'static> {
    static OPTIONS: OnceLock<usvg::Options<'static>> = OnceLock::new();
    OPTIONS.get_or_init(|| {
        let mut options = usvg::Options::default();
        options.fontdb_mut().load_system_fonts();
        options
    })
}

/// Straight RGBA pixels to the BGRA image GPUI draws.
fn to_render_image(width: u32, height: u32, mut rgba: Vec<u8>) -> Arc<RenderImage> {
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let buffer = RgbaImage::from_raw(width, height, rgba).expect("width × height × 4 bytes");
    Arc::new(RenderImage::new([Frame::new(buffer)]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mermaid_flowchart_renders() {
        let picture =
            render(Kind::Mermaid, "graph LR\n  A[開始] --> B{OK?}\n  B -->|yes| C[Done]", 600., false)
                .unwrap();
        assert!(picture.width > 100. && picture.width <= 600., "{picture:?}");
        assert!(picture.height > 20.);
    }

    #[test]
    fn wide_diagrams_are_scaled_to_fit() {
        let wide = (0..20).map(|i| format!("N{i} --> N{}", i + 1)).collect::<Vec<_>>().join("\n");
        let picture = render(Kind::Mermaid, &format!("graph LR\n{wide}"), 300., false).unwrap();
        assert!(picture.width <= 300.);
    }

    #[test]
    fn invalid_mermaid_is_an_error_message() {
        assert!(render(Kind::Mermaid, "not a diagram", 600., false).is_err());
    }

    #[test]
    fn math_renders() {
        let picture = render(Kind::Math, r"\int_0^1 x^2\,dx = \frac{1}{3}", 600., false).unwrap();
        assert!(picture.width > 50. && picture.height > 20., "{picture:?}");
    }
}
