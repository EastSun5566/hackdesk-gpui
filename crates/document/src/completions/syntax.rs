//! Suggestions for HackMD syntax. Ported from HackDesk's `hackmd-completions/syntax.ts`.

use super::context::{
    Code, around, code_at, in_code_or_front_matter, in_front_matter, is_word, line, take_while,
};
use super::{Action, Completion, CompletionList, Context, Host, Metadata};
use hackdesk_markdown::hfm::{BlockKind, RICH_FENCE_LANGUAGES, block_ranges};
use regex::Regex;
use std::sync::LazyLock;

// Languages HackMD highlights that people reach for most; any other name still works when typed.
const CODE_LANGUAGES: [&str; 38] = [
    "bash",
    "c",
    "cpp",
    "csharp",
    "css",
    "dart",
    "diff",
    "dockerfile",
    "elixir",
    "go",
    "graphql",
    "haskell",
    "html",
    "ini",
    "java",
    "javascript",
    "json",
    "kotlin",
    "latex",
    "lua",
    "makefile",
    "markdown",
    "php",
    "plaintext",
    "powershell",
    "python",
    "r",
    "ruby",
    "rust",
    "scala",
    "scss",
    "shell",
    "sql",
    "swift",
    "toml",
    "typescript",
    "xml",
    "yaml",
];

const CONTAINERS: [(&str, &str); 5] = [
    ("info", "Blue box"),
    ("success", "Green box"),
    ("warning", "Yellow box"),
    ("danger", "Red box"),
    ("spoiler", "Collapsed section"),
];

const EMBEDS: [(&str, &str); 9] = [
    ("youtube", "video ID"),
    ("vimeo", "video ID"),
    ("gist", "user/gist-id"),
    ("slideshare", "user/presentation"),
    ("speakerdeck", "user/presentation"),
    ("pdf", "PDF URL"),
    ("figma", "Figma URL"),
    ("hackmd", "note"),
    ("preview", "URL for a link card"),
];

const ALERTS: [(&str, &str); 5] = [
    ("Note", "Information worth knowing, even when skimming"),
    ("Tip", "Advice for doing something better or more easily"),
    ("Important", "Information needed to reach the goal"),
    ("Warning", "Urgent information that needs attention"),
    ("Caution", "Risks or bad outcomes of an action"),
];

const COLORS: [&str; 9] =
    ["#e8590c", "#f08c00", "#2f9e44", "#0ca678", "#1c7ed6", "#4263eb", "#7048e8", "#ae3ec9", "#e64980"];

const SLIDE_ATTRIBUTES: [(&str, &str); 6] = [
    ("data-background", r#"data-background="""#),
    ("data-background-color", r#"data-background-color="""#),
    ("data-background-image", r#"data-background-image="""#),
    ("data-transition", r#"data-transition="""#),
    ("class", r#"class="""#),
    ("id", r#"id="""#),
];

const ELEMENT_ATTRIBUTES: [(&str, &str); 3] = [
    (r#"class="fragment""#, r#"class="fragment""#),
    ("data-fragment-index", r#"data-fragment-index="""#),
    ("style", r#"style="""#),
];

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

fn all_letters(s: &str) -> bool {
    s.chars().all(|c| c.is_ascii_alphabetic())
}

fn all_word(s: &str) -> bool {
    s.chars().all(|c| is_word(c) || c == '+' || c == '-')
}

fn list(from: usize, options: Vec<Completion>, valid_for: fn(&str) -> bool) -> Option<CompletionList> {
    Some(CompletionList { from, to: None, options, filter: true, valid_for })
}

/// HackMD's syntax sources, in HackDesk's order.
pub(super) fn sources(context: &Context, host: &dyn Host) -> [Option<CompletionList>; 7] {
    [
        emoji(context),
        fence(context),
        container(context),
        embed_name(context),
        alert(context),
        metadata(context, host),
        slide_comment(context),
    ]
}

/// `:sm` lists emoji. The colon must not follow a letter, digit or another colon, so times
/// (10:30), web addresses and labels like "note:" stay quiet, and two characters are needed.
fn emoji(context: &Context) -> Option<CompletionList> {
    static SHORTCODE: LazyLock<Regex> =
        LazyLock::new(|| regex(r"(?:^|[^\p{L}\p{N}_:])(:[A-Za-z0-9_+-]{2,})$"));
    static OPTIONS: LazyLock<Vec<Completion>> = LazyLock::new(|| {
        emojis::iter()
            .flat_map(|e| {
                e.shortcodes().map(move |name| {
                    Completion::new(format!(":{name}:"), e.as_str(), Action::Replace(format!(":{name}:")))
                })
            })
            .collect()
    });
    let before = around(context.text, context.pos).before;
    let typed = SHORTCODE.captures(before)?.get(1)?.as_str();
    if in_code_or_front_matter(context.text, context.pos) {
        return None;
    }
    list(context.pos - typed.len(), OPTIONS.clone(), |t| t.starts_with(':') && all_word(&t[1..]))
}

/// Whether the fence line ending at `line_end` opens a code block rather than closing one or
/// sitting inside one.
fn opens_code_block(text: &str, line_start: usize, line_end: usize) -> bool {
    match code_at(text, line_end) {
        Some((range, Code::Fenced)) => range.start >= line_start,
        Some((_, Code::Indented)) => false,
        _ => true,
    }
}

/// A new block is being written when nothing follows on this line or the next.
fn writes_new_block(text: &str, pos: usize, after: &str) -> bool {
    if !after.trim().is_empty() {
        return false;
    }
    let number = around(text, pos).number;
    line(text, number + 1).is_none_or(|next| next.trim().is_empty())
}

/// An unfinished fence owns the text after it, so a new code block needs an empty tail.
fn writes_new_code_block(text: &str, pos: usize, after: &str) -> bool {
    writes_new_block(text, pos, after) && text[around(text, pos).end..].trim().is_empty()
}

/// Options for the word after ``` or `:::`, in their listed order when nothing is typed.
fn block_options(names: &[(&str, &str)], marker: &str, indent: &str, code: bool) -> Vec<Completion> {
    names
        .iter()
        .enumerate()
        .map(|(index, (name, detail))| Completion {
            boost: -(index as i32),
            ..Completion::new(
                *name,
                *detail,
                Action::Block { name: name.to_string(), marker: marker.into(), indent: indent.into(), code },
            )
        })
        .collect()
}

/// ```mer lists code and diagram languages, on the line that opens a code block.
fn fence(context: &Context) -> Option<CompletionList> {
    static FENCE: LazyLock<Regex> = LazyLock::new(|| regex(r"^(\s*)(`{3,}|~{3,})([A-Za-z0-9_+-]*)$"));
    let line = around(context.text, context.pos);
    let found = FENCE.captures(line.before)?;
    let typed = &found[3];
    // Without a letter typed, Enter after ``` must still start a new line.
    if typed.is_empty() && !context.explicit {
        return None;
    }
    if in_front_matter(context.text, context.pos) || !opens_code_block(context.text, line.start, line.end) {
        return None;
    }
    let languages: Vec<(&str, &str)> = RICH_FENCE_LANGUAGES
        .iter()
        .map(|name| (*name, "Diagram"))
        .chain(CODE_LANGUAGES.iter().map(|name| (*name, "Code")))
        .collect();
    list(context.pos - typed.len(), block_options(&languages, &found[2], &found[1], true), all_word)
}

/// `:::` and `:::wa` list container styles on a line that opens a container. A bare `:::` that
/// closes a container stays quiet, so Enter after it still starts a new line.
fn container(context: &Context) -> Option<CompletionList> {
    static CONTAINER: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)^(\s*):::\s*([a-z]*)$"));
    let line = around(context.text, context.pos);
    let found = CONTAINER.captures(line.before)?;
    if in_code_or_front_matter(context.text, context.pos) {
        return None;
    }
    let typed = &found[2];
    if typed.is_empty() && !context.explicit {
        let lines: Vec<&str> = context.text.split('\n').collect();
        let closes = block_ranges(&lines).iter().any(|b| {
            b.kind == BlockKind::Container && b.closer.as_ref().is_some_and(|c| c.line == line.number)
        });
        if closes {
            return None;
        }
    }
    list(context.pos - typed.len(), block_options(&CONTAINERS, ":::", &found[1], false), all_letters)
}

/// `{%` at the start of a line lists embeds.
fn embed_name(context: &Context) -> Option<CompletionList> {
    static EMBED: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)^\s*\{%([a-z]*)$"));
    let typed = EMBED.captures(around(context.text, context.pos).before)?.get(1)?.as_str();
    if in_code_or_front_matter(context.text, context.pos) {
        return None;
    }
    let options =
        EMBEDS.iter().map(|(name, detail)| Completion::new(*name, *detail, Action::Embed(name))).collect();
    list(context.pos - typed.len(), options, all_letters)
}

/// `[!`, or `[` and a letter, right after `>` lists alert types on the first line of a
/// blockquote, where hackmd.io reads them.
fn alert(context: &Context) -> Option<CompletionList> {
    static ALERT: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)^\s*>\s*\[(!?)([a-z]*)$"));
    let line = around(context.text, context.pos);
    let found = ALERT.captures(line.before)?;
    let (has_bang, typed) = (!found[1].is_empty(), &found[2]);
    if (!has_bang && typed.is_empty() && !context.explicit)
        || in_code_or_front_matter(context.text, context.pos)
    {
        return None;
    }
    if line.number > 1
        && super::context::line(context.text, line.number - 1)
            .is_some_and(|l| l.trim_start().starts_with('>'))
    {
        return None;
    }
    let bang = if has_bang { "" } else { "!" };
    let options = ALERTS
        .iter()
        .map(|(name, detail)| Completion {
            display_label: Some(format!("{bang}{name}")),
            ..Completion::new(*name, *detail, Action::Alert { name, bang })
        })
        .collect();
    list(context.pos - typed.len(), options, all_letters)
}

/// A local date and time, as the app reads it from the system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    /// 1 to 12.
    pub month: u32,
    pub day: u32,
    /// 0 to 23.
    pub hour: u32,
    pub minute: u32,
}

/// A time as hackmd.io writes it in `[time=]`, such as "Thu, Oct 29, 2026 7:41 PM".
pub fn format_metadata_time(time: LocalTime) -> String {
    const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] =
        ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    // Sakamoto's method for the day of the week.
    const OFFSETS: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let LocalTime { year, month, day, hour, minute } = time;
    let y = if month < 3 { year - 1 } else { year };
    let weekday = (y + y / 4 - y / 100 + y / 400 + OFFSETS[month as usize - 1] + day as i32).rem_euclid(7);
    let twelve = if hour % 12 == 0 { 12 } else { hour % 12 };
    let half = if hour < 12 { "AM" } else { "PM" };
    format!(
        "{}, {} {day}, {year} {twelve}:{minute:02} {half}",
        WEEKDAYS[weekday as usize],
        MONTHS[month as usize - 1]
    )
}

/// `[` and a letter offers `[TOC]` at the start of a line, and `[name=]`, `[time=]` and
/// `[color=]` in a blockquote or list item. Elsewhere `[` starts a link, so nothing is offered.
fn metadata(context: &Context, host: &dyn Host) -> Option<CompletionList> {
    static TAG: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)(^|\s)\[([a-z]*)$"));
    static QUOTE_OR_LIST: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s*(?:>|(?:[-+*]|\d+\.)\s)"));
    let before = around(context.text, context.pos).before;
    let found = TAG.captures(before)?;
    let typed = &found[2];
    if (typed.is_empty() && !context.explicit) || in_code_or_front_matter(context.text, context.pos) {
        return None;
    }
    let lead = &before[..found.get(1)?.end()];
    let name = host.user_name();
    let mut tags = Vec::new();
    if lead.trim().is_empty() {
        tags.push(("TOC", "Table of contents".to_owned(), Metadata::Toc));
    }
    if QUOTE_OR_LIST.is_match(lead) {
        tags.push(("name=", name.clone().unwrap_or_else(|| "Your name".into()), Metadata::Name(name)));
        tags.push(("time=", "Now".into(), Metadata::Time));
        tags.push(("color=", "Random color".into(), Metadata::Color));
    }
    let typed_lower = typed.to_lowercase();
    let options: Vec<_> = tags
        .into_iter()
        .filter(|(label, ..)| label.to_lowercase().starts_with(&typed_lower))
        .map(|(label, detail, tag)| Completion::new(label, detail, Action::Metadata(tag)))
        .collect();
    // Link text such as [Plan matches nothing here.
    if options.is_empty() {
        return None;
    }
    list(context.pos - typed.len(), options, all_letters)
}

/// `<!-- .` lists `slide:` and `element:`, then the attributes slides accept for each.
fn slide_comment(context: &Context) -> Option<CompletionList> {
    static TARGET: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)<!--\s*\.([a-z]*)$"));
    static ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| {
        regex(r#"(?i)<!--\s*\.(slide|element):(?:\s+[A-Za-z0-9_-]+(?:="[^"]*")?)*\s+([A-Za-z0-9_-]*)$"#)
    });
    if in_code_or_front_matter(context.text, context.pos) {
        return None;
    }
    let before = around(context.text, context.pos).before;
    if let Some(found) = TARGET.captures(before) {
        let options = ["slide", "element"]
            .into_iter()
            .map(|name| Completion::new(format!("{name}:"), "", Action::SlideTarget(name)))
            .collect();
        return list(context.pos - found[1].len(), options, all_letters);
    }
    let found = ATTRIBUTE.captures(before)?;
    let attributes: &[(&str, &str)] =
        if found[1].eq_ignore_ascii_case("slide") { &SLIDE_ATTRIBUTES } else { &ELEMENT_ATTRIBUTES };
    let options = attributes
        .iter()
        .map(|(label, insert)| Completion::new(*label, "", Action::SlideAttribute(insert)))
        .collect();
    list(context.pos - found[2].len(), options, |t| t.chars().all(|c| is_word(c) || c == '-'))
}

/// A random index below `n`, from the standard library's random hash keys.
fn random_below(n: usize) -> usize {
    use std::hash::{BuildHasher, RandomState};
    (RandomState::new().hash_one(0u8) % n as u64) as usize
}

impl Action {
    /// The edit this option makes when chosen between `from` and `to`, and whether the list
    /// should open again after it.
    pub(super) fn edit(&self, text: &str, from: usize, to: usize, host: &dyn Host) -> (super::Edit, bool) {
        let at = around(text, to);
        let edit = |range: std::ops::Range<usize>, insert: String, cursor: usize| super::Edit {
            range,
            insert,
            cursor,
        };
        let replace_word =
            |name: &str, word: &str| edit(from..to + word.len(), name.to_owned(), from + name.len());
        match self {
            Action::Replace(insert) | Action::PasteFormat(insert) => {
                (edit(from..to, insert.clone(), from + insert.len()), false)
            }
            Action::Block { name, marker, indent, code } => {
                // closeBrackets may have typed fence characters after the cursor.
                let rest = if !at.after.is_empty() && at.after.chars().all(|c| c == '`' || c == '~') {
                    ""
                } else {
                    at.after
                };
                let new = if *code {
                    writes_new_code_block(text, to, rest)
                } else {
                    writes_new_block(text, to, rest)
                };
                if !new {
                    let word = take_while(at.after, |c| is_word(c) || c == '+' || c == '-');
                    return (replace_word(name, word), false);
                }
                let insert = format!("{name}\n{indent}\n{indent}{marker}");
                (edit(from..at.end, insert, from + name.len() + 1 + indent.len()), false)
            }
            Action::Embed(name) => {
                static CLOSED: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s*%?\}?\s*$"));
                if !CLOSED.is_match(at.after) {
                    return (replace_word(name, take_while(at.after, |c| c.is_ascii_alphabetic())), false);
                }
                (edit(from..at.end, format!("{name}  %}}"), from + name.len() + 1), *name == "hackmd")
            }
            Action::Alert { name, bang } => {
                let word = take_while(at.after, |c| c.is_ascii_alphabetic());
                let end = to + word.len() + usize::from(at.after[word.len()..].starts_with(']'));
                let quote_len = at.text.len() - at.text.trim_start().len() + 1;
                let quote = format!("{} ", &at.text[..quote_len]);
                let next = if end == at.end { format!("\n{quote}") } else { String::new() };
                let insert = format!("{bang}{}]{next}", name.to_uppercase());
                let cursor = from + insert.len();
                (edit(from..end, insert, cursor), false)
            }
            Action::Metadata(tag) => {
                let value = match tag {
                    Metadata::Toc => "TOC".to_owned(),
                    Metadata::Name(name) => format!("name={}", name.as_deref().unwrap_or("")),
                    Metadata::Time => format!("time={}", format_metadata_time(host.now())),
                    Metadata::Color => format!("color={}", COLORS[random_below(COLORS.len())]),
                };
                // Without a name to fill in, the cursor waits after `name=`.
                let cursor = from + value.len() + usize::from(!value.ends_with('='));
                let end = to + usize::from(at.after.starts_with(']'));
                (edit(from..end, format!("{value}]"), cursor), false)
            }
            Action::SlideTarget(name) => {
                let mut word = take_while(at.after, |c| c.is_ascii_alphabetic()).len();
                word += usize::from(at.after[word..].starts_with(':'));
                let closed = at.after[word..].trim_start().starts_with("-->");
                let insert = format!("{name}: {}", if closed { "" } else { " -->" });
                (edit(from..to + word, insert, from + name.len() + 2), true)
            }
            Action::SlideAttribute(insert) => {
                let word = take_while(at.after, |c| is_word(c) || c == '-');
                // An empty value leaves the cursor between its quotes.
                let cursor = from + insert.len() - usize::from(insert.ends_with("\"\""));
                (edit(from..to + word.len(), insert.to_string(), cursor), false)
            }
            Action::FrontMatterKey { .. } | Action::FrontMatterValue(_) | Action::Tag(_) => {
                super::front_matter::edit(self, text, from, to)
            }
            Action::NoteLink(_) | Action::NoteEmbed(_) => super::note_links::edit(self, text, from, to),
        }
    }
}
