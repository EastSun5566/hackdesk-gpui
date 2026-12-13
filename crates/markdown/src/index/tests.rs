// Ported from HackDesk's `hfm-document-index.test.ts` and `hfm-blocks.test.ts`. The image size
// tests check `image_box`, which replaces setting an `<img>` element's size.

use super::*;

fn large_markdown(line_count: usize) -> String {
    (0..line_count)
        .map(|i| {
            if i % 500 == 0 {
                format!("![image {i}](https://example.com/{i}.png)")
            } else {
                format!("line {i}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// hfm-document-index.test.ts: "indexes %i lines in one shared pass"
#[test]
fn indexes_large_notes_in_one_pass() {
    for line_count in [5_000, 20_000] {
        assert_eq!(DocumentIndex::new(&large_markdown(line_count)).images.len(), line_count / 500);
    }
}

// hfm-document-index.test.ts: "keeps image offsets across blank lines, Unicode and a trailing newline"
#[test]
fn keeps_image_offsets_across_blank_lines_unicode_and_a_trailing_newline() {
    let source = "中文🙂\n\n![first](https://example.com/1.png)\n\n![last](https://example.com/2.png)\n";
    let images = DocumentIndex::new(source).images;
    let ends: Vec<_> = images.iter().map(|i| (i.line, &source[..i.line_end])).collect();
    assert_eq!(ends.len(), 2);
    assert_eq!(ends[0].0, 3);
    assert!(ends[0].1.ends_with("1.png)"));
    assert_eq!(ends[1].0, 5);
    assert!(ends[1].1.ends_with("2.png)"));
}

// hfm-blocks.test.ts: "image figures > draws a figure for an image line but never inside code or front matter"
#[test]
fn draws_figures_for_image_lines_but_not_in_code_or_front_matter() {
    let text = [
        "---",
        "cover: ![meta](m.png)",
        "---",
        "![real](a.png)",
        "",
        "```md",
        "![example](b.png)",
        "```",
        "",
        "    ![indented](c.png)",
        "",
        "end",
    ]
    .join("\n");
    let figures: Vec<_> =
        image_figures(&text, &DocumentIndex::new(&text)).into_iter().map(|i| i.line).collect();
    assert_eq!(figures, [4]);
}

fn px(value: f64) -> Option<ImageSize> {
    Some(ImageSize { value, unit: SizeUnit::Px })
}

// hfm-blocks.test.ts: "applyImageSize > renders a given width as the image width, scaling small images up"
#[test]
fn draws_a_given_width_even_past_a_small_natural_size() {
    assert_eq!(image_box(px(200.0), None, Some((40.0, 20.0))), ImageBox { width: px(200.0), height: None });
}

// hfm-blocks.test.ts: "applyImageSize > supports percentage widths and pixel heights, and ignores percentage heights"
#[test]
fn supports_percentage_widths_and_pixel_heights_and_ignores_percentage_heights() {
    let percent = |value| Some(ImageSize { value, unit: SizeUnit::Percent });
    assert_eq!(
        image_box(percent(50.0), percent(20.0), None),
        ImageBox { width: percent(50.0), height: None }
    );
    assert_eq!(image_box(None, px(90.0), None), ImageBox { width: None, height: Some(90.0) });
}

// hfm-blocks.test.ts: "applyImageSize > reserves the cached natural size for unsized images"
#[test]
fn reserves_the_natural_size_for_unsized_images() {
    assert_eq!(
        image_box(None, None, Some((640.0, 360.0))),
        ImageBox { width: px(640.0), height: Some(360.0) }
    );
}

// Added in the port.
#[test]
fn finds_front_matter_and_code_lines() {
    assert_eq!(front_matter_lines("---\na: 1\n---\nBody"), Some(1..=3));
    assert_eq!(front_matter_lines("---\nno end"), None);
    assert_eq!(code_lines("a\n\n    code\n\n```\nx\n```"), [3, 5, 6, 7].into());
}

// initial-selection.test.ts: "initial cursor > starts after front matter so the metadata panel stays collapsed"
#[test]
fn starts_after_front_matter() {
    assert_eq!(initial_cursor("---\ntitle: A\n---\nBody"), "---\ntitle: A\n---\n".len());
    assert_eq!(initial_cursor("---\ntitle: A\n---"), "---\ntitle: A\n---".len());
    assert_eq!(initial_cursor("# No front matter\n---"), 0);
    assert_eq!(initial_cursor("---\nunclosed"), 0);
}
