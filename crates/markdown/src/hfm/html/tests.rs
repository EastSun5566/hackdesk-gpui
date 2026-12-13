// Ported from HackDesk's `inline-html.test.ts`.

use super::*;
use crate::hfm::{SizeUnit, parse_html_image, parse_image_line};

struct Rendered {
    hidden: Vec<String>,
    marks: Vec<(String, MarkKind)>,
}

fn render(line: &str) -> Rendered {
    let InlineHtml { hidden, marks } = inline_html(line, &[]);
    Rendered {
        hidden: hidden
            .iter()
            .map(|h| match h.widget {
                Some(widget) => format!("{} ({widget:?})", &line[h.range.clone()]),
                None => line[h.range.clone()].to_owned(),
            })
            .collect(),
        marks: marks.iter().map(|m| (line[m.range.clone()].to_owned(), m.kind)).collect(),
    }
}

// inline-html.test.ts: "getInlineHtmlDecorations > formats the contents of allowlisted tags and hides the tags"
#[test]
fn formats_the_contents_of_allowlisted_tags_and_hides_the_tags() {
    let rendered = render("Press <kbd>Cmd</kbd>, H<sub>2</sub>O, <mark>hi</mark>");
    assert_eq!(rendered.hidden, ["<kbd>", "</kbd>", "<sub>", "</sub>", "<mark>", "</mark>"]);
    assert_eq!(
        rendered.marks,
        [("Cmd".into(), MarkKind::HtmlKbd), ("2".into(), MarkKind::Subscript), ("hi".into(), MarkKind::Mark)]
    );
    assert!(inline_html("<kbd>Cmd</kbd>", &[]).marks.iter().all(|m| m.style.is_none() && m.title.is_none()));
}

// inline-html.test.ts: "getInlineHtmlDecorations > pairs nested tags and leaves unclosed or unknown tags as source"
#[test]
fn pairs_nested_tags_and_leaves_unclosed_or_unknown_tags_as_source() {
    let texts: Vec<String> =
        render("<b>bold <i>both</i></b> <b>open <foo>x</foo>").marks.into_iter().map(|m| m.0).collect();
    assert_eq!(texts, ["both", "bold <i>both</i>"]);
    let script = render("<script>alert(1)</script>");
    assert!(script.hidden.is_empty() && script.marks.is_empty());
}

// inline-html.test.ts: "getInlineHtmlDecorations > keeps only safe colours from style and a title on abbr"
#[test]
fn keeps_only_safe_colours_from_style_and_a_title_on_abbr() {
    let marks = inline_html(
        r#"<span style="color: #d14; position: fixed" onclick="x()">a</span><abbr title="Hyper Text" class="x">HT</abbr>"#,
        &[],
    )
    .marks;
    let attributes: Vec<_> = marks.iter().map(|m| (m.style.as_deref(), m.title.as_deref())).collect();
    assert_eq!(attributes, [(Some("color: #d14"), None), (None, Some("Hyper Text"))]);
}

// inline-html.test.ts: "getInlineHtmlDecorations > marks line breaks and summary disclosures, and hides structural tags on their own line"
#[test]
fn marks_line_breaks_and_disclosures_and_hides_structural_tags_on_their_own_line() {
    assert_eq!(render("a<br>b<br/>c").hidden, ["<br> (LineBreak)", "<br/> (LineBreak)"]);
    assert_eq!(render("<summary>More</summary>").hidden, ["<summary> (Disclosure)", "</summary>"]);
    assert_eq!(render("<details>").hidden, ["<details>"]);
    assert!(render("text <details>").hidden.is_empty());
}

// inline-html.test.ts: "getInlineHtmlDecorations > ignores tags inside code spans"
#[test]
fn ignores_tags_inside_code_spans() {
    let line = "`<kbd>x</kbd>` <kbd>y</kbd>";
    #[allow(clippy::single_range_in_vec_init, reason = "one code span, not the numbers 0 to 13")]
    let marks = inline_html(line, &[0..14]).marks;
    assert_eq!(marks.iter().map(|m| &line[m.range.clone()]).collect::<Vec<_>>(), ["y"]);
}

// inline-html.test.ts: "getSafeStyle > passes plain colour values and drops everything else"
#[test]
fn passes_plain_colour_values_and_drops_everything_else() {
    assert_eq!(
        safe_style("color: red; background: rgb(1, 2, 3)"),
        "color: red; background-color: rgb(1, 2, 3)"
    );
    assert_eq!(safe_style("color: url(javascript:x); background-color: expression(alert(1))"), "");
    assert_eq!(safe_style("display: none; font-size: 99px"), "");
    assert_eq!(safe_style("color: #12345678"), "color: #12345678");
}

// inline-html.test.ts: "parseHtmlImage > reads the attributes HackMD keeps on an image"
#[test]
fn reads_the_attributes_hackmd_keeps_on_an_image() {
    let image =
        parse_html_image(r#"<img src="a b.png" width="160" height=90 alt='Alt &amp; more' onerror="x()">"#)
            .unwrap();
    assert_eq!((image.src.as_str(), image.alt.as_str()), ("a b.png", "Alt & more"));
    assert_eq!(image.width.map(|w| (w.value, w.unit)), Some((160.0, SizeUnit::Px)));
    assert_eq!(image.height.map(|h| (h.value, h.unit)), Some((90.0, SizeUnit::Px)));
    let percent = parse_html_image(r#"<img src="a.png" width="50%" />"#).unwrap();
    assert_eq!(percent.width.map(|w| (w.value, w.unit)), Some((50.0, SizeUnit::Percent)));
}

// inline-html.test.ts: "parseHtmlImage > rejects unsafe sources and lines with more than the image"
#[test]
fn rejects_unsafe_sources_and_lines_with_more_than_the_image() {
    assert_eq!(parse_html_image(r#"<img src="javascript:alert(1)">"#), None);
    assert_eq!(parse_html_image(r#"<img alt="no source">"#), None);
    assert_eq!(parse_html_image(r#"see <img src="a.png">"#), None);
    assert_eq!(parse_image_line(r#"<img src="a.png">"#).map(|i| i.src).as_deref(), Some("a.png"));
}
