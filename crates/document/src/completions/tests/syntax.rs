// Ported from HackDesk's `hackmd-completions/syntax.test.ts`.

use super::*;

fn host() -> TestHost {
    TestHost::default()
}

// syntax.test.ts: "emoji completions > lists emoji after a colon and two characters, and completes the shortcode"
#[test]
fn lists_emoji_after_a_colon_and_two_characters() {
    let mut doc = setup("Great :smi", None);
    assert!(labels(&doc, &host()).contains(&":smile:".to_owned()));
    choose(&mut doc, ":smile:", &host());
    assert_eq!(doc.text, "Great :smile:");
}

// syntax.test.ts: "emoji completions > stays quiet for times, web addresses, labels, one character, code and front matter"
#[test]
fn emoji_stay_quiet_for_times_addresses_labels_code_and_front_matter() {
    for doc in [
        "At 10:30",
        "http://exam",
        "時間:10",
        "note:ab",
        "Hi :s",
        "Use `:smi|`",
        "---\ntitle: x :smi|\n---",
        "```\n:smi",
    ] {
        assert!(!offers_while_typing(doc), "{doc}");
    }
    assert!(offers_while_typing("(:smi"));
}

// syntax.test.ts: "code block completions > lists languages and diagrams, and closes a new block around an empty line"
#[test]
fn lists_languages_and_closes_a_new_code_block() {
    let mut doc = setup("Intro\n\n```mer", None);
    assert!(labels(&doc, &host()).contains(&"mermaid".to_owned()));
    choose(&mut doc, "mermaid", &host());
    assert_eq!(doc.text, "Intro\n\n```mermaid\n\n```");
    assert_eq!(cursor_line(&doc), 4);

    let mut typescript = setup("```typ", None);
    choose(&mut typescript, "typescript", &host());
    assert_eq!(typescript.text, "```typescript\n\n```");
}

// syntax.test.ts: "code block completions > replaces fence characters closeBrackets typed after the cursor"
#[test]
fn replaces_fence_characters_typed_after_the_cursor() {
    let mut doc = setup("```mer```", Some(6));
    choose(&mut doc, "mermaid", &host());
    assert_eq!(doc.text, "```mermaid\n\n```");
}

// syntax.test.ts: "code block completions > only changes the language of an existing block"
#[test]
fn only_changes_the_language_of_an_existing_block() {
    let mut doc = setup("```py\nprint(1)\n```", Some(5));
    choose(&mut doc, "python", &host());
    assert_eq!(doc.text, "```python\nprint(1)\n```");
}

// syntax.test.ts: "code block completions > preserves the existing $name when choosing a language"
#[test]
fn preserves_an_existing_block_when_choosing_a_language() {
    for (name, before, after) in [
        ("blank first content line", "```py\n\nprint(1)\n```", "```python\n\nprint(1)\n```"),
        ("empty closed block", "```py\n\n```", "```python\n\n```"),
        ("long tilde fence", "~~~~py\n\nprint(1)\n~~~~", "~~~~python\n\nprint(1)\n~~~~"),
        ("unfinished block with content", "```py\n\n\nprint(1)", "```python\n\n\nprint(1)"),
    ] {
        let mut doc = setup(before, Some(before.find("py").unwrap() + 2));
        choose(&mut doc, "python", &host());
        assert_eq!(doc.text, after, "{name}");
        assert_eq!(cursor_line(&doc), 1, "{name}");
        doc.undo();
        assert_eq!(doc.text, before, "{name}");
        doc.redo();
        assert_eq!(doc.text, after, "{name}");
    }
}

// syntax.test.ts: "code block completions > stays quiet in indented literal code while allowing indented Markdown fences"
#[test]
fn stays_quiet_in_indented_code_but_allows_indented_fences() {
    for doc in ["Text\n\n    ```py", "    ~~~py", "\t```py"] {
        assert!(!offers_while_typing(doc), "{doc:?}");
    }
    let mut doc = setup("   ```py", None);
    choose(&mut doc, "python", &host());
    assert_eq!(doc.text, "   ```python\n   \n   ```");
}

// syntax.test.ts: "code block completions > stays quiet on a closing fence, and until a letter is typed"
#[test]
fn stays_quiet_on_a_closing_fence_and_until_a_letter_is_typed() {
    assert!(!offers_while_typing("```js\ncode\n```"));
    assert!(!offers_while_typing("Text\n\n```"));
    assert!(offers_while_typing("Text\n\n```j"));
}

// syntax.test.ts: "container completions > lists container styles and closes a new container"
#[test]
fn lists_container_styles_and_closes_a_new_container() {
    let mut doc = setup(":::wa", None);
    assert_eq!(labels(&doc, &host()), ["warning"]);
    choose(&mut doc, "warning", &host());
    assert_eq!(doc.text, ":::warning\n\n:::");
    assert_eq!(cursor_line(&doc), 2);
}

// syntax.test.ts: "container completions > lists container styles on a bare ::: that opens a container"
#[test]
fn lists_container_styles_on_a_bare_opener() {
    assert!(offers_while_typing(":::"));
    assert!(offers_while_typing("Intro\n\n:::"));
    // After a closed container, a new ::: opens the next one.
    assert!(offers_while_typing(":::info\nText\n:::\n\n:::"));
    let mut doc = setup("Intro\n\n:::", None);
    assert_eq!(labels(&doc, &host()), ["info", "success", "warning", "danger", "spoiler"]);
    choose(&mut doc, "success", &host());
    assert_eq!(doc.text, "Intro\n\n:::success\n\n:::");
}

// syntax.test.ts: "container completions > stays quiet on a closing ::: and inside code"
#[test]
fn stays_quiet_on_a_closing_container_and_inside_code() {
    assert!(!offers_while_typing(":::info\nText\n:::"));
    assert!(!offers_while_typing("```\n:::in"));
}

// syntax.test.ts: "typing on while the list is open > completes from where the typing ended, for every kind of suggestion"
#[test]
fn completes_from_where_typing_ended_for_every_kind() {
    for (marked, more, label, result) in [
        (":::wa", "rn", "warning", ":::warning\n\n:::"),
        ("```mer", "ma", "mermaid", "```mermaid\n\n```"),
        ("{%yo", "ut", "youtube", "{%youtube  %}"),
        ("> [!wa", "rn", "Warning", "> [!WARNING]\n> "),
        ("[t", "o", "TOC", "[TOC]"),
        ("<!-- .sl", "id", "slide:", "<!-- .slide:  -->"),
        ("---\nty|\n---", "p", "type", "---\ntype: \n---"),
    ] {
        let mut doc = setup(&marked.replace('|', ""), marked.find('|'));
        type_on_then_choose(&mut doc, more, label, &host());
        assert_eq!(doc.text, result, "{marked}");
    }
}

// syntax.test.ts: "alert completions > lists the five alert types in a blockquote and starts the alert text"
#[test]
fn lists_the_five_alert_types_and_starts_the_alert_text() {
    let mut doc = setup("> [!", None);
    let mut names = labels(&doc, &host());
    names.sort();
    assert_eq!(names, ["Caution", "Important", "Note", "Tip", "Warning"]);
    choose(&mut doc, "Tip", &host());
    assert_eq!(doc.text, "> [!TIP]\n> ");
    assert_eq!(cursor_line(&doc), 2);
}

// syntax.test.ts: "alert completions > takes the bracket closeBrackets added, and stays quiet outside a blockquote"
#[test]
fn takes_the_typed_bracket_and_stays_quiet_outside_a_blockquote() {
    let mut doc = setup("> [!no]", Some(6));
    choose(&mut doc, "Note", &host());
    assert_eq!(doc.text, "> [!NOTE]\n> ");
    assert!(!offers_while_typing("Text [!no"));
    // Only `[!` right after `>` starts an alert.
    assert!(!offers_while_typing("> Ship it [!no"));
    assert!(!offers_while_typing("> - [!no"));
}

// syntax.test.ts: "alert completions > describes each type, and offers them from a bracket and a letter too"
#[test]
fn describes_each_alert_type_and_offers_them_from_a_bracket_and_a_letter() {
    let mut doc = setup("> [im", None);
    let found = open(&doc, &host()).unwrap();
    let important = found
        .matching(&doc.text, doc.cursor())
        .into_iter()
        .map(|s| s.completion)
        .find(|o| o.label == "Important")
        .unwrap();
    assert_eq!(important.display_label.as_deref(), Some("!Important"));
    assert!(important.detail.chars().any(char::is_alphanumeric));
    choose(&mut doc, "Important", &host());
    assert_eq!(doc.text, "> [!IMPORTANT]\n> ");
    // `[` alone could be a link or a tag, so the list waits for a letter.
    assert!(!offers_while_typing("> ["));
}

// syntax.test.ts: "alert completions > offers alerts only on the first line of a blockquote, where hackmd.io reads them"
#[test]
fn offers_alerts_only_on_the_first_line_of_a_blockquote() {
    assert!(offers_while_typing("Para\n> [!no"));
    assert!(!offers_while_typing("> Text\n> [!no"));
    assert!(!offers_while_typing("> Text\n>\n> [!no"));
}

// syntax.test.ts: "metadata completions > offers [TOC] at the start of a line only"
#[test]
fn offers_toc_at_the_start_of_a_line_only() {
    let mut doc = setup("[to]", Some(3));
    assert_eq!(labels(&doc, &host()), ["TOC"]);
    choose(&mut doc, "TOC", &host());
    assert_eq!(doc.text, "[TOC]");
    assert!(!offers_while_typing("See [to"));
}

// syntax.test.ts: "metadata completions > offers name, time and color in a blockquote or list item, filling the signed-in name"
#[test]
fn offers_name_time_and_color_in_a_quote_or_list_item() {
    let ada = TestHost { user: Some("Ada".into()), ..TestHost::default() };
    let mut doc = setup("> Ship it [na", None);
    choose(&mut doc, "name=", &ada);
    assert_eq!(doc.text, "> Ship it [name=Ada]");

    let mut nameless = setup("- [na", None);
    choose(&mut nameless, "name=", &host());
    assert_eq!(nameless.text, "- [name=]");
    assert_eq!(nameless.cursor(), "- [name=".len());

    let mut time = setup("> [ti", None);
    choose(&mut time, "time=", &host());
    assert_eq!(time.text, "> [time=Thu, Oct 29, 2026 7:41 PM]");

    let mut color = setup("* [co", None);
    choose(&mut color, "color=", &host());
    let value = color.text.strip_prefix("* [color=#").and_then(|v| v.strip_suffix(']')).unwrap();
    assert!(
        value.len() == 6 && value.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "{}",
        color.text
    );
}

// syntax.test.ts: "metadata completions > writes times the way hackmd.io does"
#[test]
fn writes_times_the_way_hackmd_does() {
    let time =
        |year, month, day, hour, minute| format_metadata_time(LocalTime { year, month, day, hour, minute });
    assert_eq!(time(2026, 10, 29, 19, 41), "Thu, Oct 29, 2026 7:41 PM");
    assert_eq!(time(2026, 1, 4, 0, 5), "Sun, Jan 4, 2026 12:05 AM");
}

// syntax.test.ts: "metadata completions > leaves links in ordinary text alone"
#[test]
fn leaves_links_in_ordinary_text_alone() {
    assert!(!offers_while_typing("Read [na"));
    assert!(!offers_while_typing("[Plan"));
    assert!(!offers_while_typing("> ["));
}

// syntax.test.ts: "slide attribute completions > lists slide and element, then the attributes for each"
#[test]
fn lists_slide_and_element_then_their_attributes() {
    let mut doc = setup("<!-- .", None);
    let mut targets = labels(&doc, &host());
    targets.sort();
    assert_eq!(targets, ["element:", "slide:"]);
    assert!(choose(&mut doc, "element:", &host()).reopen);
    assert_eq!(doc.text, "<!-- .element:  -->");
    assert!(labels(&doc, &host()).contains(&r#"class="fragment""#.to_owned()));
    choose(&mut doc, r#"class="fragment""#, &host());
    assert_eq!(doc.text, r#"<!-- .element: class="fragment" -->"#);
}

// syntax.test.ts: "slide attribute completions > leaves the cursor inside an empty attribute value"
#[test]
fn leaves_the_cursor_inside_an_empty_attribute_value() {
    let mut doc = setup("<!-- .slide: data-bac -->", Some("<!-- .slide: data-bac".len()));
    choose(&mut doc, "data-background-color", &host());
    assert_eq!(show(&doc), r#"<!-- .slide: data-background-color="|" -->"#);
}

// syntax.test.ts: "embed completions > lists embeds after {% and completes one with its closing marks"
#[test]
fn lists_embeds_and_completes_one_with_its_closing_marks() {
    let mut doc = setup("{%you}", Some(5));
    assert_eq!(labels(&doc, &host()), ["youtube"]);
    choose(&mut doc, "youtube", &host());
    assert_eq!(show(&doc), "{%youtube | %}");
}

// syntax.test.ts: "embed completions > offers the notes to embed right after choosing hackmd"
#[test]
fn offers_notes_to_embed_right_after_choosing_hackmd() {
    let mut doc = setup("{%hack", None);
    assert!(choose(&mut doc, "hackmd", &host()).reopen);
    assert_eq!(doc.text, "{%hackmd  %}");
    assert_eq!(labels(&doc, &host()), ["Beta plan"]);
}

// syntax.test.ts: "embed completions > lists embeds only at the start of a line"
#[test]
fn lists_embeds_only_at_the_start_of_a_line() {
    assert!(offers_while_typing("{%"));
    assert!(!offers_while_typing("See {%you"));
}

// Added in the port: a list drops out once the typing no longer fits it.
#[test]
fn drops_a_list_that_no_longer_fits_the_typing() {
    let mut doc = setup("<!-- .element: ", None);
    let found = open(&doc, &host()).unwrap();
    // A quote ends an attribute name, though `class="fragment"` starts with this text.
    doc.insert("class=\"");
    assert!(!found.still_valid(&doc.text, doc.cursor()));
    assert!(found.matching(&doc.text, doc.cursor()).is_empty());
}
