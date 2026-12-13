// Ported from HackDesk's `hackmd-code-languages.test.ts` and `code-fences.test.ts`.

use super::*;

fn info(language: &str, numbering: Option<Numbering>, wrap: bool) -> FenceInfo {
    FenceInfo { language: language.into(), numbering, wrap }
}

// hackmd-code-languages.test.ts: "parseCodeFenceInfo > separates the language from HackMD line-number and wrap options"
#[test]
fn separates_the_language_from_line_number_and_wrap_options() {
    assert_eq!(parse_fence_info("js"), info("js", None, false));
    assert_eq!(parse_fence_info("js="), info("js", Some(Numbering::Start(1)), false));
    assert_eq!(parse_fence_info("js=101"), info("js", Some(Numbering::Start(101)), false));
    assert_eq!(parse_fence_info("Python=+"), info("python", Some(Numbering::Continue), false));
    assert_eq!(parse_fence_info("bash!"), info("bash", None, true));
    assert_eq!(parse_fence_info(r#"js=! {title="x"}"#), info("js", Some(Numbering::Start(1)), true));
    assert_eq!(parse_fence_info("="), info("", Some(Numbering::Start(1)), false));
    assert_eq!(parse_fence_info(""), info("", None, false));
}

// hackmd-code-languages.test.ts: "resolveCodeLanguage > finds languages by name or alias, ignoring HackMD options"
#[test]
fn finds_languages_by_name_or_alias_ignoring_options() {
    let name = |info: &str| fence_language(info).map(|l| l.name);
    assert_eq!(name("js="), Some("JavaScript"));
    assert_eq!(name("python=+"), Some("Python"));
    assert_eq!(name("sh!"), Some("Shell"));
    assert_eq!(name("tsx"), Some("TSX"));
    assert_eq!(name("mermaid"), None);
    assert_eq!(name(""), None);
}

// hackmd-code-languages.test.ts: "resolveCodeLanguage > labels blocks with the registry name, or the fence text when unknown"
#[test]
fn labels_blocks_with_the_language_name_or_the_fence_text() {
    assert_eq!(fence_label("js=101"), "JavaScript");
    assert_eq!(fence_label("mermaid"), "mermaid");
    assert_eq!(fence_label(""), "");
}

// Added in the port: CodeMirror's fuzzy match, which finds a name inside a longer one.
#[test]
fn finds_a_language_named_inside_a_longer_name() {
    // CodeMirror gives Java here too: languages are tried in order, and Java comes first.
    assert_eq!(find_language("javascript-jsx").map(|l| l.name), Some("Java"));
    // Short aliases count only between non-word characters, and never at either end.
    assert_eq!(find_language("x-go-y").map(|l| l.name), Some("Go"));
    assert_eq!(find_language("go-y").map(|l| l.name), None);
    assert_eq!(find_language("cargo").map(|l| l.name), None);
}

fn fences(text: &str) -> Vec<CodeFence> {
    code_fences(text).into_values().collect()
}

// code-fences.test.ts: "getCodeFences > labels fences by language and finds their closing line"
#[test]
fn labels_fences_by_language_and_finds_their_closing_line() {
    assert_eq!(
        fences("```js\na\n```\n\n```\nplain"),
        [
            CodeFence {
                start_line: 1,
                end_line: 3,
                closed: true,
                label: "JavaScript".into(),
                numbering: None
            },
            CodeFence { start_line: 5, end_line: 6, closed: false, label: String::new(), numbering: None },
        ]
    );
}

// code-fences.test.ts: "getCodeFences > numbers lines like HackMD, continuing =+ from the previous numbered fence"
#[test]
fn numbers_lines_like_hackmd_continuing_from_the_previous_numbered_fence() {
    let mut lines =
        vec!["```js=", "a", "b", "```", "```py", "c", "```", "```py=+", "d", "e", "```", "```txt=98"];
    lines.extend(["x"; 5]);
    lines.push("```");
    let numbering: Vec<_> = fences(&lines.join("\n")).into_iter().map(|f| f.numbering).collect();
    assert_eq!(
        numbering,
        [
            Some(LineNumbers { first: 1, width: 1 }),
            None,
            Some(LineNumbers { first: 3, width: 1 }),
            Some(LineNumbers { first: 98, width: 3 }),
        ]
    );
}

// code-fences.test.ts: "getCodeFences > gives each line its role in the panel"
#[test]
fn gives_each_line_its_role_in_the_panel() {
    let fence = &fences("```js=7\na\nb\n```")[0];
    let roles: Vec<_> = (1..=4).map(|line| fence.line_role(line)).collect();
    assert_eq!(
        roles,
        [
            LineRole::Header,
            LineRole::Content { last: false, number: Some(7) },
            LineRole::Content { last: false, number: Some(8) },
            LineRole::Footer,
        ]
    );
    // A lone opener is not its own closer.
    assert!(!fences("```")[0].closed);
    assert_eq!(code_fence_lines(code_fences("a\n```\nb\n```").values()), [2, 3, 4].into());
}
