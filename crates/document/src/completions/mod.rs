//! Suggestions while typing HackMD syntax: emoji, code languages, containers, alerts, embeds,
//! `[name=]` tags, slide attributes, front matter, tags and note links.
//!
//! Ported from HackDesk's `hackmd-completions`. A source reads the text before the cursor and
//! answers with a list, or `None` to stay quiet. Each option knows how to apply itself, and it
//! reads the document when it is chosen, so typing on while the list is open still works.
//!
//! ```
//! use hackdesk_document::Document;
//! use hackdesk_document::completions::{Context, NoHost, apply, complete};
//! let mut doc = Document::new(":::wa");
//! doc.selection = 5..5;
//! let found = complete(&Context { text: &doc.text, pos: 5, explicit: true }, &NoHost).unwrap();
//! let warning = found.matching(&doc.text, 5).into_iter().find(|s| s.completion.label == "warning").unwrap();
//! apply(&mut doc, &warning, &NoHost);
//! assert_eq!(doc.text, ":::warning\n\n:::");
//! ```

mod context;
mod front_matter;
mod note_links;
mod syntax;

use crate::{Document, EditKind};
use std::ops::Range;

pub use note_links::{Paste, paste_formats};
pub use syntax::{LocalTime, format_metadata_time};

/// Where completion was asked for.
#[derive(Clone, Copy, Debug)]
pub struct Context<'a> {
    pub text: &'a str,
    /// The cursor, as a byte offset.
    pub pos: usize,
    /// Asked for with a shortcut rather than by typing. Some sources wait for a letter otherwise.
    pub explicit: bool,
}

/// A note the editor can link to or embed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteCandidate {
    pub title: String,
    /// Shown beside the title, like `@me/beta` or `gamma.md`.
    pub detail: String,
    /// What a Markdown link to it points at.
    pub link: String,
    /// What `{%hackmd %}` needs to embed it; `None` when HackMD cannot embed it.
    pub embed_ref: Option<String>,
}

/// What the suggestions read from the rest of the app.
pub trait Host {
    fn candidates(&self) -> Vec<NoteCandidate> {
        Vec::new()
    }
    /// The workspace's tags.
    fn tags(&self) -> Vec<String> {
        Vec::new()
    }
    /// The signed-in user's name, for `[name=]`.
    fn user_name(&self) -> Option<String> {
        None
    }
    /// The local time, for `[time=]`.
    fn now(&self) -> LocalTime {
        LocalTime { year: 1970, month: 1, day: 1, hour: 0, minute: 0 }
    }
}

/// A host with nothing to offer, as in a Local Vault with no tags.
pub struct NoHost;
impl Host for NoHost {}

/// One suggestion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    pub label: String,
    /// Shown instead of the label, when it differs: `!Note` for `Note`.
    pub display_label: Option<String>,
    pub detail: String,
    /// Raises an option among equally good matches, to keep a listed order.
    pub boost: i32,
    pub(crate) action: Action,
}

impl Completion {
    fn new(label: impl Into<String>, detail: impl Into<String>, action: Action) -> Self {
        Completion { label: label.into(), display_label: None, detail: detail.into(), boost: 0, action }
    }
}

/// A source's answer.
#[derive(Clone, Debug)]
pub struct CompletionList {
    /// Where the typed word starts; options replace from here to the cursor.
    pub from: usize,
    /// Replaces up to here instead of the cursor.
    pub to: Option<usize>,
    pub options: Vec<Completion>,
    /// Whether the editor filters the options by what is typed. Sources that search for
    /// themselves turn it off.
    pub filter: bool,
    /// Whether the list still applies after more typing, given the text from `from` to the cursor.
    pub valid_for: fn(&str) -> bool,
}

impl CompletionList {
    /// Whether the list still fits after typing up to `pos`.
    pub fn still_valid(&self, text: &str, pos: usize) -> bool {
        pos >= self.from && text.get(self.from..pos).is_some_and(self.valid_for)
    }
}

/// The lists of every source that answered. The editor shows their options as one list.
#[derive(Clone, Debug)]
pub struct Suggestions {
    pub lists: Vec<CompletionList>,
}

/// An option the editor shows, with the range it replaces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub completion: Completion,
    pub from: usize,
    pub to: Option<usize>,
}

impl Suggestions {
    /// The options that match what is typed, best first. A list that no longer fits the typing
    /// drops out; options from lists that search for themselves keep their order.
    pub fn matching(&self, text: &str, pos: usize) -> Vec<Suggestion> {
        let mut ranked: Vec<(u8, Suggestion)> = Vec::new();
        for list in self.lists.iter().filter(|l| l.still_valid(text, pos)) {
            let typed = &text[list.from..pos];
            for option in &list.options {
                let rank = if list.filter { match_rank(&option.label, typed) } else { Some(0) };
                if let Some(rank) = rank {
                    ranked.push((
                        rank,
                        Suggestion { completion: option.clone(), from: list.from, to: list.to },
                    ));
                }
            }
        }
        // Stable, so unfiltered lists keep their own order among equal ranks.
        ranked.sort_by(|(ra, a), (rb, b)| {
            ra.cmp(rb).then(b.completion.boost.cmp(&a.completion.boost)).then_with(|| {
                if self.lists.iter().all(|l| l.filter) {
                    a.completion.label.cmp(&b.completion.label)
                } else {
                    std::cmp::Ordering::Equal
                }
            })
        });
        ranked.into_iter().map(|(_, s)| s).collect()
    }

    /// Whether any list still fits after typing up to `pos`.
    pub fn still_valid(&self, text: &str, pos: usize) -> bool {
        self.lists.iter().any(|l| l.still_valid(text, pos))
    }
}

/// How well `label` matches `typed`, lower is better; `None` for no match. A prefix beats a
/// substring, which beats the letters in order.
fn match_rank(label: &str, typed: &str) -> Option<u8> {
    if typed.is_empty() {
        return Some(0);
    }
    if label.starts_with(typed) {
        return Some(0);
    }
    let (label, typed) = (label.to_lowercase(), typed.to_lowercase());
    if label.starts_with(&typed) {
        Some(1)
    } else if label.contains(&typed) {
        Some(2)
    } else {
        let mut letters = label.chars();
        typed.chars().all(|c| letters.any(|l| l == c)).then_some(3)
    }
}

/// Every source's answer, in HackDesk's order: note links, HackMD syntax, then front matter.
/// `None` when no source has anything to offer.
pub fn complete(context: &Context, host: &dyn Host) -> Option<Suggestions> {
    let lists: Vec<_> = note_links::sources(context, host)
        .into_iter()
        .chain(syntax::sources(context, host))
        .chain(front_matter::sources(context, host))
        .flatten()
        .collect();
    (!lists.is_empty()).then_some(Suggestions { lists })
}

/// What choosing an option does, worked out from the document when it is chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    /// Replace the typed word.
    Replace(String),
    /// A code language or container name after ``` or `:::`.
    Block {
        name: String,
        marker: String,
        indent: String,
        code: bool,
    },
    Embed(&'static str),
    Alert {
        name: &'static str,
        bang: &'static str,
    },
    Metadata(Metadata),
    SlideTarget(&'static str),
    SlideAttribute(&'static str),
    FrontMatterKey {
        key: &'static str,
        reopen: bool,
    },
    FrontMatterValue(String),
    Tag(String),
    NoteLink(String),
    NoteEmbed(String),
    PasteFormat(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Metadata {
    Toc,
    Name(Option<String>),
    Time,
    Color,
}

/// What the editor should do after an option is applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Applied {
    /// Open the list again: the option leads to more suggestions, like `{%hackmd ` to notes.
    pub reopen: bool,
}

/// An edit and where the cursor goes after it.
pub(crate) struct Edit {
    range: Range<usize>,
    insert: String,
    cursor: usize,
}

/// Applies a suggestion at the document's cursor as one undo step.
pub fn apply(doc: &mut Document, suggestion: &Suggestion, host: &dyn Host) -> Applied {
    let to = suggestion.to.unwrap_or_else(|| doc.cursor());
    let (edit, reopen) = suggestion.completion.action.edit(&doc.text, suggestion.from, to, host);
    doc.replace(edit.range, &edit.insert, EditKind::Other);
    doc.selection = edit.cursor..edit.cursor;
    Applied { reopen }
}

#[cfg(test)]
mod tests;
