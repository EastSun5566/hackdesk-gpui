// Ported from HackDesk's `hfm-images.test.ts`. The Rust `Image` has no line positions, so the
// test of an indented image's range checks that it still parses.

use super::*;

fn px(value: f64) -> Option<ImageSize> {
    Some(ImageSize { value, unit: SizeUnit::Px })
}

fn percent(value: f64) -> Option<ImageSize> {
    Some(ImageSize { value, unit: SizeUnit::Percent })
}

fn size(line: &str) -> (Option<ImageSize>, Option<ImageSize>) {
    let image = parse_markdown_image(line).expect(line);
    (image.width, image.height)
}

// hfm-images.test.ts: "parseMarkdownImage > follows the HackMD image size grammar"
#[test]
fn follows_the_hackmd_image_size_grammar() {
    assert_eq!(size("![a](a.png =200x)"), (px(200.0), None));
    assert_eq!(size("![a](a.png =x90)"), (None, px(90.0)));
    assert_eq!(size("![a](a.png =50%x)"), (percent(50.0), None));
    assert_eq!(size("![a](a.png =200x100)"), (px(200.0), px(100.0)));
    assert_eq!(size("![a](a.png =x)"), (None, None));
    assert_eq!(parse_markdown_image("![a](a.png =x)").unwrap().src, "a.png");
}

// hfm-images.test.ts: "parseMarkdownImage > rejects size forms HackMD does not render as images"
#[test]
fn rejects_size_forms_hackmd_does_not_render() {
    // No `x`, a unit, or the size before the title all break the image on HackMD.
    assert_eq!(parse_markdown_image("![a](a.png =200)"), None);
    assert_eq!(parse_markdown_image("![a](a.png =200pxx)"), None);
    assert_eq!(parse_markdown_image(r#"![a](a.png =200x "Title")"#), None);
    // Without a space before `=`, the size is part of the URL, as it is on HackMD.
    let image = parse_markdown_image("![a](a.png=200x)").unwrap();
    assert_eq!((image.src.as_str(), image.width), ("a.png=200x", None));
}

// hfm-images.test.ts: "parseMarkdownImage > reads titles in every CommonMark quote style"
#[test]
fn reads_titles_in_every_commonmark_quote_style() {
    let title = |line: &str| parse_markdown_image(line).and_then(|i| i.title);
    assert_eq!(title(r#"![a](a.png "Double")"#).as_deref(), Some("Double"));
    assert_eq!(title("![a](a.png 'Single')").as_deref(), Some("Single"));
    assert_eq!(title("![a](a.png (Paren))").as_deref(), Some("Paren"));
    let escaped = parse_markdown_image(r#"![a](a.png "Say \"hi\"" =10x)"#).unwrap();
    assert_eq!((escaped.title.as_deref(), escaped.width), (Some(r#"Say "hi""#), px(10.0)));
}

// hfm-images.test.ts: "parseMarkdownImage > keeps balanced parentheses in the source and unescapes alt text"
#[test]
fn keeps_balanced_parentheses_and_unescapes_alt_text() {
    let image = parse_markdown_image(r"![a \] b](https://en.wikipedia.org/wiki/Foo_(bar).png)").unwrap();
    assert_eq!(image.alt, "a ] b");
    assert_eq!(image.src, "https://en.wikipedia.org/wiki/Foo_(bar).png");
}

// hfm-images.test.ts: "parseMarkdownImage > reports the line range of an indented image"
#[test]
fn reads_an_indented_image() {
    assert_eq!(parse_markdown_image("  ![a](a.png)").map(|i| i.src).as_deref(), Some("a.png"));
}

// hfm-images.test.ts: "parseImageSize > accepts positive pixel and percentage sizes only"
#[test]
fn accepts_positive_pixel_and_percentage_sizes_only() {
    assert_eq!(parse_image_size("120"), px(120.0));
    assert_eq!(parse_image_size("120px"), px(120.0));
    assert_eq!(parse_image_size("33.5%"), percent(33.5));
    for value in ["0", "5%0", "", "1em"] {
        assert_eq!(parse_image_size(value), None, "{value}");
    }
}

// hfm-images.test.ts: "getImageCaption > prefers the title, then descriptive alt text"
#[test]
fn prefers_the_title_then_descriptive_alt_text() {
    assert_eq!(image_caption("A mountain", Some("Caption")), "Caption");
    assert_eq!(image_caption("A mountain at dusk", None), "A mountain at dusk");
}

// hfm-images.test.ts: "getImageCaption > skips the alt text uploads and pastes leave behind"
#[test]
fn skips_the_alt_text_uploads_and_pastes_leave_behind() {
    for alt in
        ["image", "Image", "screenshot", "IMG_0042.JPG", "photo 2024.png", "Uploading image 1a2b3c4d...", ""]
    {
        assert_eq!(image_caption(alt, None), "", "{alt}");
    }
}

// hfm-images.test.ts: "unsafe image sources > rejects script and local schemes even when split by tabs, line breaks or leading controls"
#[test]
fn rejects_script_and_local_schemes_even_when_split() {
    for src in [
        "javascript:alert(1)",
        "jav\tascript:alert(1)",
        "java\nscript:x",
        "\u{1} data:image/png;base64,AA",
        "FILE:///etc/passwd",
    ] {
        assert_eq!(parse_html_image(&format!(r#"<img src="{src}">"#)), None, "{src:?}");
    }
    assert_eq!(parse_markdown_image("![x](<jav\tascript:alert(1)>)"), None);
}

// hfm-images.test.ts: "unsafe image sources > keeps ordinary web and relative sources"
#[test]
fn keeps_ordinary_web_and_relative_sources() {
    let src = |image: Option<Image>| image.map(|i| i.src);
    assert_eq!(
        src(parse_html_image(r#"<img src="https://example.com/a.png">"#)).as_deref(),
        Some("https://example.com/a.png")
    );
    assert_eq!(
        src(parse_markdown_image("![x](images/javascript.png)")).as_deref(),
        Some("images/javascript.png")
    );
}
