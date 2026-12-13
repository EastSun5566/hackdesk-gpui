// Ported from HackDesk's `hfm-recognizers.test.ts`. Class names there are `MarkKind` and
// `LineKind` values here, and offsets are byte offsets.

use super::*;

fn kinds(text: &str) -> Vec<LineKind> {
    line_decorations(text).kinds
}

/// Each mark as "<marked text> <kind>".
fn marked(text: &str) -> Vec<String> {
    line_decorations(text).marks.iter().map(|m| format!("{} {:?}", &text[m.range.clone()], m.kind)).collect()
}

fn marked_as(text: &str, kind: MarkKind) -> Vec<&str> {
    line_decorations(text).marks.into_iter().filter(|m| m.kind == kind).map(|m| &text[m.range]).collect()
}

// hfm-recognizers.test.ts: "recognizes HackMD image size syntax without unsafe URL schemes"
#[test]
fn recognizes_hackmd_image_size_syntax_without_unsafe_url_schemes() {
    assert_eq!(
        parse_markdown_image("![Alt](https://example.com/a.png =320x180)"),
        Some(Image {
            alt: "Alt".into(),
            src: "https://example.com/a.png".into(),
            title: None,
            width: Some(ImageSize { value: 320.0, unit: SizeUnit::Px }),
            height: Some(ImageSize { value: 180.0, unit: SizeUnit::Px }),
        })
    );
    assert_eq!(parse_markdown_image("![bad](javascript:alert(1))"), None);
    assert_eq!(parse_markdown_image("![bad](data:image/png;base64,abc)"), None);
    let image = parse_markdown_image(r#"![Alt](<圖 my image.png> "Title" =320x180)"#).unwrap();
    assert_eq!(image.src, "圖 my image.png");
    assert_eq!(image.title.as_deref(), Some("Title"));
    assert_eq!(image.width.map(|w| w.value), Some(320.0));
    assert_eq!(image.height.map(|h| h.value), Some(180.0));
}

// hfm-recognizers.test.ts: "recognizes every HackMD rich fence and external provider as low-noise source styling"
#[test]
fn recognizes_every_rich_fence_and_external_provider() {
    for language in ["sequence", "flow", "graphviz", "mermaid", "abc", "plantuml", "vega", "fretboard"] {
        assert!(
            kinds(&format!("```{language} {{title=\"demo\"}}")).contains(&LineKind::RichFence(language)),
            "{language}"
        );
    }
    for (line, provider) in [
        ("{%vimeo 124148255 %}", "vimeo"),
        ("{%gist schacon/4277 %}", "gist"),
        ("{%slideshare deck %}", "slideshare"),
        ("{%speakerdeck deck %}", "speakerdeck"),
        ("{%pdf https://hackmd.io/pdf-sample.pdf %}", "pdf"),
        ("{%figma https://figma.com/file/example %}", "figma"),
    ] {
        assert!(kinds(line).contains(&LineKind::External(provider)), "{line}");
    }
    assert!(!kinds("```javascript=101 [102-103]").iter().any(|k| matches!(k, LineKind::RichFence(_))));
    assert!(kinds("$$").contains(&LineKind::MathBlock));
}

// hfm-recognizers.test.ts: "recognizes HFM line classes for alerts, containers, TOC, metadata, tables, and fences"
#[test]
fn recognizes_line_kinds_for_alerts_containers_toc_metadata_tables_and_fences() {
    assert!(kinds("> [!warning]").contains(&LineKind::Alert("warning")));
    assert!(kinds(":::danger").contains(&LineKind::Container("danger")));
    assert!(kinds("[TOC]").contains(&LineKind::Toc));
    assert!(kinds("[name=Michael] [time=Today]").contains(&LineKind::BlockquoteMeta));
    assert!(kinds("> [name=Michael] [time=Today] [color=#907bf7]").contains(&LineKind::BlockquoteMeta));
    assert!(kinds("| A | B |").contains(&LineKind::TableLine));
    assert!(!kinds("---").contains(&LineKind::TableLine));
    assert!(kinds("```javascript=101 [102-103]").contains(&LineKind::CodeFenceOptions));
    assert!(kinds("```mermaid").contains(&LineKind::RichFence("mermaid")));
}

// hfm-recognizers.test.ts: "recognizes editable block ranges for containers and alerts"
#[test]
fn recognizes_editable_block_ranges_for_containers_and_alerts() {
    let lines = [
        "Intro",
        ":::info",
        ":bulb: Free users can upload images.",
        ":::",
        "",
        "> [!warning]",
        "> Pay attention.",
        "Done",
    ];
    assert_eq!(
        block_ranges(&lines),
        vec![
            BlockRange {
                kind: BlockKind::Container,
                variant: "info",
                start_line: 2,
                end_line: 4,
                opener_line: 2,
                opener: 0..7,
                closer: Some(Closer { line: 4, range: 0..3 }),
                title: None,
            },
            BlockRange {
                kind: BlockKind::Alert,
                variant: "warning",
                start_line: 6,
                end_line: 7,
                opener_line: 6,
                opener: 2..12,
                closer: None,
                title: None,
            },
        ]
    );
}

// hfm-recognizers.test.ts: "recognizes only the alert types hackmd.io renders, and an alert title after the marker"
#[test]
fn recognizes_only_the_alert_types_hackmd_renders_and_an_alert_title() {
    let alerts = |line: &str| -> Vec<String> {
        block_ranges(&[line, "> Body"]).iter().map(|b| format!("{:?}:{}", b.kind, b.variant)).collect()
    };
    assert_eq!(alerts("> [!NOTE]"), ["Alert:note"]);
    assert_eq!(alerts("   > [!Caution]"), ["Alert:caution"]);
    for line in ["> [!danger]", "> [!todo]", "    > [!NOTE]", "> Text [!NOTE]"] {
        assert_eq!(alerts(line), Vec::<String>::new(), "{line}");
    }
    assert!(!kinds("> [!todo]").iter().any(|k| matches!(k, LineKind::Alert(_))));

    let tip = &block_ranges(&["> [!TIP]  Ship on Fridays  "])[0];
    assert_eq!(tip.opener.end, 8);
    assert_eq!(tip.title, Some(10..25));
    assert_eq!(block_ranges(&["> [!TIP]   "])[0].title, None);
}

// hfm-recognizers.test.ts: "recognizes table blocks, and leaves metadata lines to the tags inside them"
#[test]
fn recognizes_table_blocks_and_leaves_metadata_lines_to_their_tags() {
    let lines = [
        "Intro",
        "| Option | Description |",
        "| :----- | ----------: |",
        "| data | path |",
        "",
        "> [name=Michael] [time=Today] [color=#907bf7]",
        "> Quote body.",
    ];
    let blocks = block_ranges(&lines);
    assert_eq!(blocks.len(), 1);
    let table = &blocks[0];
    assert_eq!((table.kind, table.variant), (BlockKind::Table, "table"));
    assert_eq!((table.start_line, table.end_line, table.opener_line), (2, 4, 2));
}

// hfm-recognizers.test.ts: "finds [name=], [time=] and [color=] tags anywhere on a line, as hackmd.io reads them"
#[test]
fn finds_name_time_and_color_tags_anywhere_on_a_line() {
    let tags = |text: &str| -> Vec<String> {
        find_metadata_tags(text)
            .iter()
            .map(|t| format!("{:?}={}@{}-{}", t.name, t.value, t.range.start, t.range.end))
            .collect()
    };
    assert_eq!(
        tags("> [name=Michael] [time=Today] [color=#907bf7]"),
        ["Name=Michael@2-16", "Time=Today@17-29", "Color=#907bf7@30-45"]
    );
    assert_eq!(tags("- Ship it [name=Ada Lovelace] today"), ["Name=Ada Lovelace@10-29"]);
    assert_eq!(tags("> [color=Teal] [color=#abc]"), ["Color=Teal@2-14", "Color=#abc@15-27"]);
    // Not colours, empty, escaped, in code, or not a tag name.
    assert!(tags("> [color=#12] [color=notacolor] [color=url(x)]").is_empty());
    assert!(tags(r"> [name=] [name= ] \[name=Ada] `[name=Ada]` [title=Ada]").is_empty());
}

// hfm-recognizers.test.ts: "recognizes HFM inline marks as source offsets"
#[test]
fn recognizes_inline_marks_as_source_offsets() {
    let marks = line_decorations(
        r#"{漢字|かんじ} ==mark== ++insert++ H ~2~ O x^2^ :smile: $x+1$ ^[inline footnote] [ref][id] ![img][id] https://hackmd.io <i class="fa fa-pencil"></i>"#,
    )
    .marks;
    for kind in [
        MarkKind::Ruby,
        MarkKind::Mark,
        MarkKind::Insert,
        MarkKind::Subscript,
        MarkKind::Superscript,
        MarkKind::Emoji,
        MarkKind::InlineMath,
        MarkKind::InlineFootnote,
        MarkKind::ReferenceLink,
        MarkKind::Autolink,
        MarkKind::RawHtml,
    ] {
        assert!(marks.iter().any(|m| m.kind == kind), "{kind:?}");
    }
    assert!(marks.iter().all(|m| m.range.end > m.range.start));
}

// hfm-recognizers.test.ts: "leaves typographer text alone, since HackMD renders it with typographer off"
#[test]
fn leaves_typographer_text_alone() {
    assert!(line_decorations(r#"(tm) -- "quote" ..."#).marks.is_empty());
}

// hfm-recognizers.test.ts: "keeps sub and sup marks apart from strikethrough, footnotes and spaces"
#[test]
fn keeps_sub_and_sup_apart_from_strikethrough_footnotes_and_spaces() {
    assert!(marked("~~strike~~").is_empty());
    assert_eq!(marked("H~2~O and ~~gone~~"), ["~2~ Subscript"]);
    assert_eq!(marked("see [^1] and [^2]"), ["[^1] FootnoteRef", "[^2] FootnoteRef"]);
    assert_eq!(marked("x^2^ but not ^a b^"), ["^2^ Superscript"]);
    assert_eq!(marked("`==code==` ==real=="), ["==real== Mark"]);
}

// hfm-recognizers.test.ts: "hides the delimiters of HackMD marks away from the cursor"
#[test]
fn hides_the_delimiters_of_hackmd_marks() {
    let line = "a ==mark== ++ins++ H~2~O x^2^";
    let hidden: Vec<&str> = line_decorations(line).hidden.into_iter().map(|h| &line[h.range]).collect();
    assert_eq!(hidden, ["==", "==", "++", "++", "~", "~", "^", "^"]);
}

// hfm-recognizers.test.ts: "recognizes CSV and spoiler metadata as editable source marks"
#[test]
fn recognizes_csv_and_spoiler_metadata_as_source_marks() {
    let line = r#"```csvpreview {header="true" delimiter="."}"#;
    assert_eq!(marked_as(line, MarkKind::FenceMeta), [r#" {header="true" delimiter="."}"#]);
    assert!(!marked_as(r#":::spoiler {state="open"} Details"#, MarkKind::ContainerMeta).is_empty());
}

// hfm-recognizers.test.ts: "reads containers as hackmd.io does: a case-sensitive name that is the first word"
#[test]
fn reads_containers_by_a_case_sensitive_first_word() {
    let variant = |line: &str| block_ranges(&[line, "Body", ":::"]).first().map(|b| b.variant);
    assert_eq!(variant(":::info"), Some("info"));
    assert_eq!(variant(":::warning Read this first"), Some("warning"));
    assert_eq!(variant("  ::: spoiler"), Some("spoiler"));
    for line in [":::INFO", ":::info-box", ":::spoilers", "    :::info"] {
        assert_eq!(variant(line), None, "{line}");
    }
}

// hfm-recognizers.test.ts: "closes a container only with a ::: line of its own, and otherwise runs to the end"
#[test]
fn closes_a_container_only_with_a_closer_line() {
    let closed = &block_ranges(&[":::info", "See below:::", "Body", "  :::", "After"])[0];
    assert_eq!(closed.end_line, 4);
    assert_eq!(closed.closer, Some(Closer { line: 4, range: 2..5 }));
    let open = &block_ranges(&[":::warning", "Body", "More"])[0];
    assert_eq!((open.start_line, open.end_line, open.closer.clone()), (1, 3, None));
}

// hfm-recognizers.test.ts: "reads a spoiler opener into its summary and attributes"
#[test]
fn reads_a_spoiler_opener_into_its_summary_and_attributes() {
    let read = |text: &str| {
        parse_spoiler_opener(text).map(|o| {
            let slice = |r: Option<std::ops::Range<usize>>| r.map(|r| text[r].to_owned());
            (o.open, slice(o.params), slice(o.summary))
        })
    };
    let some = |s: &str| Some(s.to_owned());
    assert_eq!(read(":::spoiler"), Some((false, None, None)));
    assert_eq!(read(":::spoiler Click to expand  "), Some((false, None, some("Click to expand"))));
    assert_eq!(
        read(r#":::spoiler {state="open"} Open by default"#),
        Some((true, some(r#"{state="open"}"#), some("Open by default")))
    );
    assert_eq!(read(":::spoiler Summary {state=open}"), Some((true, some("{state=open}"), some("Summary"))));
    assert_eq!(read(r#":::spoiler {state="closed"}"#), Some((false, some(r#"{state="closed"}"#), None)));
    assert_eq!(read(":::spoilers"), None);
    // Only the attributes are metadata; the summary is content.
    let metadata: Vec<_> = line_decorations(r#":::spoiler {state="open"} Details"#)
        .marks
        .into_iter()
        .filter(|m| m.kind == MarkKind::ContainerMeta)
        .collect();
    assert_eq!(metadata, [InlineMark::new(MarkKind::ContainerMeta, 11..25)]);
}

// hfm-recognizers.test.ts: "marks ||inline spoilers|| from the first || to the last, and hides their bars"
#[test]
fn marks_inline_spoilers_from_the_first_bars_to_the_last() {
    assert_eq!(marked_as("Ends ||with a twist|| here", MarkKind::InlineSpoiler), ["||with a twist||"]);
    assert_eq!(marked_as("||a|| and ||b||", MarkKind::InlineSpoiler), ["||a|| and ||b||"]);
    assert_eq!(line_decorations("See ||it||").hidden, [Hidden::new(4..6), Hidden::new(8..10)]);
    for text in ["No ||close", "|||| empty", "Code `||a||` only", r"Escaped \||a||", "| a || b |"] {
        assert!(marked_as(text, MarkKind::InlineSpoiler).is_empty(), "{text}");
    }
}

// hfm-recognizers.test.ts: "marks only shortcodes that name an emoji"
#[test]
fn marks_only_shortcodes_that_name_an_emoji() {
    assert_eq!(marked_as(":smile: at 10:30:45 is :not_an_emoji:", MarkKind::Emoji), [":smile:"]);
}

// hfm-recognizers.test.ts: "leaves metadata lines to the tag widgets instead of hiding the whole line"
#[test]
fn leaves_metadata_lines_to_the_tag_widgets() {
    assert!(line_decorations("> [name=Michael] [time=Today]").hidden.is_empty());
}

// Added in the port: mutation checks found these rules untested.

#[test]
fn leaves_empty_table_cells_alone() {
    assert!(marked_as("| a || b || c |", MarkKind::InlineSpoiler).is_empty());
}

#[test]
fn recognizes_wrapping_and_highlighted_line_fence_options() {
    assert!(kinds("```js!").contains(&LineKind::CodeFenceOptions));
    assert!(kinds("```js [1-2]").contains(&LineKind::CodeFenceOptions));
    assert!(!kinds("```js").contains(&LineKind::CodeFenceOptions));
}

#[test]
fn sorts_hidden_delimiters_by_position() {
    let line = "||a|| ==b==";
    let hidden: Vec<_> = line_decorations(line).hidden.into_iter().map(|h| h.range.start).collect();
    assert_eq!(hidden, [0, 3, 6, 9]);
}
