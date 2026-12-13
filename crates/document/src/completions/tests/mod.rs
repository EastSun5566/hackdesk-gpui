//! Tests ported from HackDesk's `hackmd-completions` tests, with a harness like its
//! `test-utils.ts`: the editor's list, filter and apply, without a window.

mod front_matter;
mod note_links;
mod syntax;

use super::*;

/// A workspace like HackDesk's tests use.
pub(super) struct TestHost {
    pub user: Option<String>,
    pub tags: Vec<String>,
    pub candidates: Vec<NoteCandidate>,
}

impl Default for TestHost {
    fn default() -> Self {
        TestHost {
            user: None,
            tags: ["design", "planning", "release"].map(String::from).to_vec(),
            candidates: vec![NoteCandidate {
                title: "Beta plan".into(),
                detail: "@me/beta".into(),
                link: "https://hackmd.io/@me/beta".into(),
                embed_ref: Some("@me/beta".into()),
            }],
        }
    }
}

impl Host for TestHost {
    fn candidates(&self) -> Vec<NoteCandidate> {
        self.candidates.clone()
    }
    fn tags(&self) -> Vec<String> {
        self.tags.clone()
    }
    fn user_name(&self) -> Option<String> {
        self.user.clone()
    }
    fn now(&self) -> LocalTime {
        LocalTime { year: 2026, month: 10, day: 29, hour: 19, minute: 41 }
    }
}

/// A document with the cursor at `cursor`, or at the end.
pub(super) fn setup(text: &str, cursor: Option<usize>) -> Document {
    let mut doc = Document::new(text);
    let at = cursor.unwrap_or(text.len());
    doc.selection = at..at;
    doc
}

/// The list asked for with a shortcut, as `startCompletion` does.
pub(super) fn open(doc: &Document, host: &dyn Host) -> Option<Suggestions> {
    complete(&Context { text: &doc.text, pos: doc.cursor(), explicit: true }, host)
}

/// The labels the list shows, best first.
pub(super) fn labels(doc: &Document, host: &dyn Host) -> Vec<String> {
    open(doc, host)
        .map(|s| s.matching(&doc.text, doc.cursor()).into_iter().map(|s| s.completion.label).collect())
        .unwrap_or_default()
}

fn accept(doc: &mut Document, found: &Suggestions, label: &str, host: &dyn Host) -> Applied {
    let options = found.matching(&doc.text, doc.cursor());
    let option = options
        .iter()
        .find(|s| s.completion.label == label)
        .unwrap_or_else(|| panic!("no {label:?} in {options:?}"));
    apply(doc, option, host)
}

pub(super) fn choose(doc: &mut Document, label: &str, host: &dyn Host) -> Applied {
    let list = open(doc, host).unwrap_or_else(|| panic!("no list for {:?}", doc.text));
    accept(doc, &list, label, host)
}

/// Opens the list, types `more` while it stays open (the list is kept), then chooses `label`.
pub(super) fn type_on_then_choose(doc: &mut Document, more: &str, label: &str, host: &dyn Host) {
    let list = open(doc, host).expect("a list");
    doc.insert(more);
    assert!(list.still_valid(&doc.text, doc.cursor()), "the list no longer fits {:?}", doc.text);
    accept(doc, &list, label, host);
}

/// Whether any source answers while typing (not asked for) at `|`, or at the end.
pub(super) fn offers_while_typing(marked: &str) -> bool {
    let cursor = marked.find('|').unwrap_or(marked.len() - marked.matches('|').count());
    let text = marked.replacen('|', "", 1);
    complete(&Context { text: &text, pos: cursor, explicit: false }, &TestHost::default()).is_some()
}

pub(super) fn cursor_line(doc: &Document) -> usize {
    doc.text[..doc.cursor()].matches('\n').count() + 1
}

/// `text` with `|` at the cursor.
pub(super) fn show(doc: &Document) -> String {
    format!("{}|{}", &doc.text[..doc.cursor()], &doc.text[doc.cursor()..])
}
