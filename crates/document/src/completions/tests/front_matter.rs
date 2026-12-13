// Ported from HackDesk's `hackmd-completions/front-matter.test.ts`.

use super::*;

fn host() -> TestHost {
    TestHost::default()
}

fn at_bar(marked: &str) -> Document {
    setup(&marked.replacen('|', "", 1), marked.find('|'))
}

// front-matter.test.ts: "front matter completions > lists keys at the start of a front matter line, then the values of a key that has them"
#[test]
fn lists_keys_then_the_values_of_a_key_that_has_them() {
    let mut doc = at_bar("---\nty|\n---");
    assert!(labels(&doc, &host()).contains(&"type".to_owned()));
    assert!(choose(&mut doc, "type", &host()).reopen);
    assert_eq!(doc.text, "---\ntype: \n---");
    assert_eq!(labels(&doc, &host()), ["slide"]);
    choose(&mut doc, "slide", &host());
    assert_eq!(doc.text, "---\ntype: slide\n---");
}

// front-matter.test.ts: "front matter completions > nests slide options and lists the built-in themes and transitions"
#[test]
fn nests_slide_options_and_lists_themes_and_transitions() {
    let mut doc = at_bar("---\nslideO|\n---");
    choose(&mut doc, "slideOptions", &host());
    assert_eq!(doc.text, "---\nslideOptions:\n  \n---");
    assert_eq!(labels(&doc, &host()), ["theme", "transition"]);
    choose(&mut doc, "theme", &host());
    assert!(labels(&doc, &host()).contains(&"solarized".to_owned()));
    choose(&mut doc, "solarized", &host());
    assert_eq!(doc.text, "---\nslideOptions:\n  theme: solarized\n---");

    let mut transition = at_bar("---\nslideOptions:\n  transition: fa|\n---");
    choose(&mut transition, "fade", &host());
    assert_eq!(transition.text, "---\nslideOptions:\n  transition: fade\n---");
}

// front-matter.test.ts: "front matter completions > preserves trailing text when completing %s"
#[test]
fn preserves_trailing_text_when_completing_a_value() {
    for (marked, value, completed) in [
        ("breaks: tr|ue # keep this explanation", "true", "breaks: true # keep this explanation"),
        ("breaks: tr|  # 中文註解", "true", "breaks: true  # 中文註解"),
        ("breaks: | # keep the comment", "false", "breaks: false # keep the comment"),
        ("breaks: |# keep the comment", "false", "breaks: false # keep the comment"),
        ("breaks: tr|# literal hash", "true", "breaks: true# literal hash"),
        (
            "slideOptions:\n  theme: so|larized\t# theme",
            "solarized",
            "slideOptions:\n  theme: solarized\t# theme",
        ),
        ("slideOptions:\n  transition: fa| # slow", "fade", "slideOptions:\n  transition: fade # slow"),
        ("robots: no|index, nofollow # privacy", "noindex, nofollow", "robots: noindex, nofollow # privacy"),
    ] {
        let before = format!("---\n{}\n---", marked.replacen('|', "", 1));
        let mut doc = setup(&before, Some(marked.find('|').unwrap() + "---\n".len()));
        choose(&mut doc, value, &host());
        let after = format!("---\n{completed}\n---");
        assert_eq!(doc.text, after, "{marked}");
        assert_eq!(&doc.text[doc.cursor() - value.len()..doc.cursor()], value, "{marked}");
        doc.undo();
        assert_eq!(doc.text, before, "{marked}");
        doc.redo();
        assert_eq!(doc.text, after, "{marked}");
    }
}

// front-matter.test.ts: "front matter completions > stays quiet outside front matter, under other keys, and until a letter is typed"
#[test]
fn stays_quiet_outside_front_matter_under_other_keys_and_until_a_letter() {
    assert!(!offers_while_typing("Intro\nty"));
    assert!(!offers_while_typing("---\ntitle: x\n  th|\n---"));
    assert!(!offers_while_typing("---\n|\n---"));
    assert!(offers_while_typing("---\nti|\n---"));
    assert!(!offers_while_typing("---\nbreaks: \"tr| # quoted\"\n---"));
    assert!(!offers_while_typing("---\nbreaks: true # tr|\n---"));
}

// front-matter.test.ts: "tag completions > offers workspace tags after tags: and each comma, leaving out tags already there"
#[test]
fn offers_workspace_tags_after_tags_and_each_comma() {
    let mut doc = at_bar("---\ntags: design, |\n---");
    assert_eq!(labels(&doc, &host()), ["planning", "release"]);
    choose(&mut doc, "release", &host());
    assert_eq!(doc.text, "---\ntags: design, release\n---");
    assert_eq!(labels(&at_bar("---\ntags: pla|\n---"), &host()), ["planning"]);
}

// front-matter.test.ts: "tag completions > fills backticked tags on a ###### tags: line"
#[test]
fn fills_backticked_tags_on_a_tags_line() {
    let mut doc = setup("###### tags: `design` re", None);
    assert_eq!(labels(&doc, &host()), ["release"]);
    choose(&mut doc, "release", &host());
    assert_eq!(doc.text, "###### tags: `design` `release`");

    // closeBrackets typed the closing backtick.
    let mut quoted = at_bar("###### tags: `pl|`");
    choose(&mut quoted, "planning", &host());
    assert_eq!(quoted.text, "###### tags: `planning`");
}

// front-matter.test.ts: "tag completions > opens no list without workspace tags, as in a Local Vault"
#[test]
fn opens_no_list_without_workspace_tags() {
    let doc = at_bar("---\ntags: |\n---");
    assert!(open(&doc, &NoHost).is_none());
}

// Added in the port: front matter ends at its closing line.
#[test]
fn stays_quiet_after_the_front_matter() {
    assert!(!offers_while_typing("---\na: 1\n---\nty"));
}
