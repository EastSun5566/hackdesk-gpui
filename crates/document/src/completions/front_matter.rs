//! Suggestions for YAML front matter and tag lines. Ported from HackDesk's
//! `hackmd-completions/front-matter.ts`.

use super::context::{around, in_code_block, in_front_matter, is_word, line, take_while};
use super::{Action, Completion, CompletionList, Context, Edit, Host};
use regex::Regex;
use std::sync::LazyLock;

// Front matter keys hackmd.io still reads, plus `type`, which HackDesk reads to offer Present.
const KEYS: [(&str, &str); 11] = [
    ("title", "Title instead of the first heading"),
    ("description", "Description for sharing"),
    ("image", "Image URL for link previews"),
    ("tags", "Comma-separated tags"),
    ("type", "slide to present the note"),
    ("breaks", "Whether single line breaks show"),
    ("lang", "Language code, such as en or zh-TW"),
    ("dir", "Text direction"),
    ("robots", "Search engine indexing"),
    ("GA", "Google Analytics ID"),
    ("slideOptions", "reveal.js options for slides"),
];

const SLIDE_OPTION_KEYS: [(&str, &str); 2] = [("theme", "Slide theme"), ("transition", "Slide transition")];

/// The reveal.js themes slides can use.
pub const SLIDE_THEMES: [&str; 14] = [
    "black",
    "white",
    "league",
    "beige",
    "sky",
    "night",
    "serif",
    "simple",
    "solarized",
    "blood",
    "moon",
    "dracula",
    "black-contrast",
    "white-contrast",
];

fn values(key: &str) -> Option<&'static [&'static str]> {
    Some(match key {
        "type" => &["slide"],
        "breaks" => &["true", "false"],
        "dir" => &["ltr", "rtl"],
        "robots" => &["noindex, nofollow", "index, follow"],
        _ => return None,
    })
}

fn slide_option_values(key: &str) -> Option<&'static [&'static str]> {
    Some(match key {
        "theme" => &SLIDE_THEMES,
        "transition" => &["none", "fade", "slide", "convex", "concave", "zoom"],
        _ => return None,
    })
}

/// Tags offered before anything is typed.
const MAX_UNTYPED_TAGS: usize = 10;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

fn value_char(c: char) -> bool {
    is_word(c) || c == ',' || c == ' ' || c == '-'
}

pub(super) fn sources(context: &Context, host: &dyn Host) -> [Option<CompletionList>; 2] {
    [front_matter(context), tags(context, host)]
}

/// Whether an indented front matter line sits under `slideOptions:`.
fn under_slide_options(text: &str, number: usize) -> bool {
    (2..number)
        .rev()
        .filter_map(|n| line(text, n))
        .find(|l| l.starts_with(|c: char| !c.is_whitespace()))
        .is_some_and(|l| l.strip_prefix("slideOptions:").is_some_and(|rest| rest.trim().is_empty()))
}

fn key_options(keys: &[(&'static str, &str)], has_values: fn(&str) -> bool) -> Vec<Completion> {
    keys.iter()
        .map(|(key, detail)| {
            let reopen = *key == "slideOptions" || has_values(key);
            Completion::new(*key, *detail, Action::FrontMatterKey { key, reopen })
        })
        .collect()
}

/// Keys at the start of a front matter line, keys under `slideOptions`, and values from a fixed set.
fn front_matter(context: &Context) -> Option<CompletionList> {
    static KEY: LazyLock<Regex> = LazyLock::new(|| regex(r"^(\s*)([A-Za-z0-9_]*)$"));
    static VALUE: LazyLock<Regex> = LazyLock::new(|| regex(r"^(\s*)([A-Za-z0-9_]+):\s*([A-Za-z0-9_, -]*)$"));
    if !in_front_matter(context.text, context.pos) {
        return None;
    }
    let line = around(context.text, context.pos);
    if line.number == 1 {
        return None;
    }
    if let Some(found) = KEY.captures(line.before) {
        if found[2].is_empty() && !context.explicit {
            return None;
        }
        let nested = !found[1].is_empty();
        if nested && !under_slide_options(context.text, line.number) {
            return None;
        }
        let options = if nested {
            key_options(&SLIDE_OPTION_KEYS, |k| slide_option_values(k).is_some())
        } else {
            key_options(&KEYS, |k| values(k).is_some() || k == "tags")
        };
        let valid_for = |t: &str| t.chars().all(is_word);
        return Some(CompletionList {
            from: context.pos - found[2].len(),
            to: None,
            options,
            filter: true,
            valid_for,
        });
    }
    let found = VALUE.captures(line.before)?;
    let list = if found[1].is_empty() {
        values(&found[2])
    } else if under_slide_options(context.text, line.number) {
        slide_option_values(&found[2])
    } else {
        None
    }?;
    let options =
        list.iter().map(|v| Completion::new(*v, "", Action::FrontMatterValue(v.to_string()))).collect();
    let valid_for = |t: &str| t.chars().all(value_char);
    Some(CompletionList { from: context.pos - found[3].len(), to: None, options, filter: true, valid_for })
}

/// The workspace's tags that match what is typed and are not on the line yet.
fn tag_options(
    host: &dyn Host,
    typed: &str,
    existing: &[&str],
    format: impl Fn(&str) -> String,
) -> Vec<Completion> {
    let query = typed.trim().to_lowercase();
    let tags: Vec<String> = host
        .tags()
        .into_iter()
        .filter(|t| !existing.contains(&t.as_str()) && t.to_lowercase().contains(&query))
        .collect();
    let limit = if query.is_empty() { MAX_UNTYPED_TAGS } else { usize::MAX };
    tags.iter().take(limit).map(|t| Completion::new(t.as_str(), "", Action::Tag(format(t)))).collect()
}

/// `tags: a, b` in front matter, and the ``###### tags: `a` `b` `` line, offer the workspace's tags.
fn tags(context: &Context, host: &dyn Host) -> Option<CompletionList> {
    static FRONT_MATTER_TAGS: LazyLock<Regex> = LazyLock::new(|| regex(r"^tags:\s*(.*)$"));
    static TAGS_LINE: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^#{6}\s+tags:\s*((?:`[^`]*`\s*)*)(`?)([^`\s]*)$"));
    static BACKTICKED: LazyLock<Regex> = LazyLock::new(|| regex(r"`([^`]+)`"));
    let before = around(context.text, context.pos).before;
    let (from, options) = if in_front_matter(context.text, context.pos) {
        let found = FRONT_MATTER_TAGS.captures(before)?;
        let parts: Vec<&str> = found.get(1)?.as_str().split(',').collect();
        let (last, earlier) = parts.split_last()?;
        let typed = last.trim_start();
        let existing: Vec<&str> = earlier.iter().map(|p| p.trim()).collect();
        (context.pos - typed.len(), tag_options(host, typed, &existing, str::to_owned))
    } else {
        let found = TAGS_LINE.captures(before)?;
        // Tags are typed inside backticks, so only a code block keeps them quiet.
        if in_code_block(context.text, context.pos) {
            return None;
        }
        let existing: Vec<&str> =
            BACKTICKED.captures_iter(&found[1]).filter_map(|c| c.get(1)).map(|m| m.as_str()).collect();
        let options = tag_options(host, &found[3], &existing, |t| format!("`{t}`"));
        (context.pos - found[3].len() - found[2].len(), options)
    };
    if options.is_empty() {
        return None;
    }
    Some(CompletionList { from, to: None, options, filter: false, valid_for: |_| true })
}

pub(super) fn edit(action: &Action, text: &str, from: usize, to: usize) -> (Edit, bool) {
    let at = around(text, to);
    match action {
        Action::FrontMatterKey { key, reopen } => {
            let mut word = take_while(at.after, is_word).len();
            word += usize::from(at.after[word..].starts_with(':'));
            word += at.after[word..].len() - at.after[word..].trim_start().len();
            let insert = if *key == "slideOptions" {
                let indent = take_while(at.text, char::is_whitespace);
                format!("{key}:\n{indent}  ")
            } else {
                format!("{key}: ")
            };
            let cursor = from + insert.len();
            (Edit { range: from..to + word, insert, cursor }, *reopen)
        }
        Action::FrontMatterValue(value) => {
            // Match the unquoted value grammar, leaving comments alone.
            let current = take_while(&text[from..at.end], value_char).trim_end();
            let end = from + current.len();
            // A `#` right after a value is literal text, not a comment, so keep a space before it.
            let insert = if current.is_empty() && text[end..].starts_with('#') {
                format!("{value} ")
            } else {
                value.clone()
            };
            (Edit { range: from..end, insert, cursor: from + value.len() }, false)
        }
        Action::Tag(insert) => {
            // closeBrackets may have typed the closing backtick.
            let end = to + usize::from(insert.ends_with('`') && at.after.starts_with('`'));
            (Edit { range: from..end, insert: insert.clone(), cursor: from + insert.len() }, false)
        }
        _ => unreachable!("not a front matter action"),
    }
}
