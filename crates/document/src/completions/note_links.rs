//! HackMD's ways of linking notes: `[text](` searches notes, `{%hackmd ` lists notes to embed,
//! and a pasted URL offers its formats. Ported from HackDesk's `hackmd-completions/note-links.ts`.

use super::context::{around, in_code_or_front_matter};
use super::{Action, Completion, CompletionList, Context, Edit, Host, NoteCandidate};
use regex::Regex;
use std::ops::Range;
use std::sync::LazyLock;

const MAX_OPTIONS: usize = 20;

pub(super) fn sources(context: &Context, host: &dyn Host) -> [Option<CompletionList>; 2] {
    [link(context, host), embed(context, host)]
}

fn matching(candidates: Vec<NoteCandidate>, term: &str) -> Vec<NoteCandidate> {
    let query = term.trim().to_lowercase();
    candidates
        .into_iter()
        .filter(|c| {
            query.is_empty()
                || c.title.to_lowercase().contains(&query)
                || c.detail.to_lowercase().contains(&query)
        })
        .take(MAX_OPTIONS)
        .collect()
}

fn searched(from: usize, options: Vec<Completion>) -> Option<CompletionList> {
    (!options.is_empty()).then_some(CompletionList {
        from,
        to: None,
        options,
        filter: false,
        valid_for: |_| true,
    })
}

/// `[text](` searches notes by what is typed in the parentheses, or by the link text.
fn link(context: &Context, host: &dyn Host) -> Option<CompletionList> {
    static LINK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[([^\]]+)\]\(([^)\s]*)$").expect("a valid pattern"));
    static SCHEME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^[a-z][a-z0-9+.-]*:").expect("a valid pattern"));
    let before = around(context.text, context.pos).before;
    // An image's `![` is not a link: try each later `[` until one is not after `!`.
    let mut start = 0;
    let found = loop {
        let found = LINK.captures_at(before, start)?;
        let at = found.get(0)?.start();
        if !before[..at].ends_with('!') {
            break found;
        }
        start = at + 1;
    };
    if in_code_or_front_matter(context.text, context.pos) {
        return None;
    }
    let typed = &found[2];
    // A web address is being typed, not a note.
    if SCHEME.is_match(typed) {
        return None;
    }
    let term = if typed.is_empty() { &found[1] } else { typed };
    let options = matching(host.candidates(), term)
        .into_iter()
        .map(|c| Completion::new(c.title, c.detail, Action::NoteLink(c.link)))
        .collect();
    searched(context.pos - typed.len(), options)
}

/// `{%hackmd ` lists the notes HackMD can embed, by the reference it understands.
fn embed(context: &Context, host: &dyn Host) -> Option<CompletionList> {
    static EMBED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s*\{%hackmd\s+([^\s%]*)$").expect("a valid pattern"));
    let typed = EMBED.captures(around(context.text, context.pos).before)?.get(1)?.as_str();
    let embeddable = host.candidates().into_iter().filter(|c| c.embed_ref.is_some()).collect();
    let options = matching(embeddable, typed)
        .into_iter()
        .map(|c| {
            let reference = c.embed_ref.unwrap_or_default();
            Completion::new(c.title, reference.clone(), Action::NoteEmbed(reference))
        })
        .collect();
    searched(context.pos - typed.len(), options)
}

pub(super) fn edit(action: &Action, text: &str, from: usize, to: usize) -> (Edit, bool) {
    match action {
        Action::NoteLink(link) => {
            let insert = if text[to..].starts_with(')') { link.clone() } else { format!("{link})") };
            (Edit { range: from..to, insert, cursor: from + link.len() + 1 }, false)
        }
        Action::NoteEmbed(reference) => {
            let rest = &text[to..around(text, to).end];
            let closed = rest.trim_start().starts_with("%}");
            let insert = if closed { reference.clone() } else { format!("{reference} %}}") };
            let cursor = from + insert.len();
            (Edit { range: from..to, insert, cursor }, false)
        }
        _ => unreachable!("not a note link action"),
    }
}

/// A URL just pasted at `range`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paste {
    pub url: String,
    pub range: Range<usize>,
}

impl Paste {
    /// The URL in pasted text, when the paste is a single web address.
    pub fn url_in(clipboard: &str) -> Option<&str> {
        let url = clipboard.trim();
        let lower = url.to_ascii_lowercase();
        let rest = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://"))?;
        (!rest.is_empty() && !url.contains(char::is_whitespace)).then_some(url)
    }
}

/// Right after a URL is pasted: keep it, make it a Reference `[title](url)`, or a Preview card.
/// `title` is the page's title, when the app could read it. The editor offers this only for a
/// moment after the paste, and only while the URL is still there.
pub fn paste_formats(text: &str, paste: &Paste, title: Option<&str>) -> Option<super::Suggestions> {
    if text.get(paste.range.clone()) != Some(paste.url.as_str()) {
        return None;
    }
    let title = title.unwrap_or("Link");
    let escaped = title.replace('[', "\\[").replace(']', "\\]");
    let url = &paste.url;
    let options = vec![
        Completion::new("URL", "Keep the address", Action::PasteFormat(url.clone())),
        Completion::new(
            "Reference",
            format!("[{title}](…)"),
            Action::PasteFormat(format!("[{escaped}]({url})")),
        ),
        Completion::new("Preview", "{%preview %} card", Action::PasteFormat(format!("{{%preview {url} %}}"))),
    ];
    let list = CompletionList {
        from: paste.range.start,
        to: Some(paste.range.end),
        options,
        filter: false,
        valid_for: |_| true,
    };
    Some(super::Suggestions { lists: vec![list] })
}
