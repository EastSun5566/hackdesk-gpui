//! Code fence info strings and the languages they name.
//!
//! Ported from HackDesk's `hackmd-code-languages.ts`. The language list is CodeMirror's, so a
//! fence gets the same label it gets in HackDesk.

use super::languages_table::LANGUAGES;

/// A language a code block can be written in.
#[derive(Debug, PartialEq, Eq)]
pub struct Language {
    /// The name a code block shows, like `JavaScript`.
    pub name: &'static str,
    /// Lowercase names a fence may use, like `js` and `node`. The last one is the name.
    pub aliases: &'static [&'static str],
    /// File extensions, without the dot.
    pub extensions: &'static [&'static str],
}

/// How a fence numbers its lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Numbering {
    /// `=` starts at 1, `=N` at N.
    Start(u64),
    /// `=+` continues from the previous numbered block.
    Continue,
}

/// A fence's info string split into its parts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FenceInfo {
    /// Lowercase, without HackMD's options. Empty for plain text.
    pub language: String,
    pub numbering: Option<Numbering>,
    /// A trailing `!` wraps long lines.
    pub wrap: bool,
}

/// Splits a fence info string into its language and HackMD's options, which are appended to the
/// language itself: `=` numbers lines from 1, `=N` from N, `=+` continues the previous numbered
/// block, and a trailing `!` wraps long lines (`js=`, `js=101`, `js=+`, `js!`). Numbering and
/// wrapping together (`js=!`) are accepted too.
///
/// ```
/// use hackdesk_markdown::code::{Numbering, parse_fence_info};
/// let info = parse_fence_info("js=101 {title=\"x\"}");
/// assert_eq!((info.language.as_str(), info.numbering), ("js", Some(Numbering::Start(101))));
/// ```
pub fn parse_fence_info(info: &str) -> FenceInfo {
    let mut word = info.split_whitespace().next().unwrap_or("");
    let wrap = word.ends_with('!');
    if wrap {
        word = &word[..word.len() - 1];
    }
    let mut numbering = None;
    // The last `=` starts the option when all that follows it is digits or a single `+`.
    if let Some(at) = word.rfind('=') {
        let option = &word[at + 1..];
        let parsed = match option {
            "" => Some(Numbering::Start(1)),
            "+" => Some(Numbering::Continue),
            digits if digits.bytes().all(|b| b.is_ascii_digit()) => digits.parse().ok().map(Numbering::Start),
            _ => None,
        };
        if parsed.is_some() {
            numbering = parsed;
            word = &word[..at];
        }
    }
    FenceInfo { language: word.to_lowercase(), numbering, wrap }
}

/// The language a name means, as CodeMirror's `matchLanguageName` finds it with `fuzzy` on: first
/// an exact name or alias, then the first language with a name or alias inside it (`x-go-y` finds Go).
/// Aliases of one or two letters only count there between non-word characters.
pub fn find_language(name: &str) -> Option<&'static Language> {
    let name = name.to_lowercase();
    if let Some(exact) = LANGUAGES.iter().find(|l| l.aliases.contains(&name.as_str())) {
        return Some(exact);
    }
    // JavaScript tests `/\w/` against `undefined` past either end of the name, which matches the
    // text "undefined"; so the ends count as word characters here too.
    let word_at = |at: Option<usize>| {
        at.and_then(|i| name.as_bytes().get(i)).is_none_or(|b| b.is_ascii_alphanumeric() || *b == b'_')
    };
    LANGUAGES.iter().find(|l| {
        l.aliases.iter().any(|alias| {
            name.find(alias).is_some_and(|found| {
                alias.len() > 2 || (!word_at(found.checked_sub(1)) && !word_at(Some(found + alias.len())))
            })
        })
    })
}

/// The language a fence names, ignoring HackMD's options; `None` for plain text or a name no
/// language has.
pub fn fence_language(info: &str) -> Option<&'static Language> {
    let FenceInfo { language, .. } = parse_fence_info(info);
    if language.is_empty() { None } else { find_language(&language) }
}

/// The label a code block shows: the language's name, else what the fence says.
pub fn fence_label(info: &str) -> String {
    let FenceInfo { language, .. } = parse_fence_info(info);
    match find_language(&language) {
        Some(found) if !language.is_empty() => found.name.to_owned(),
        _ => language,
    }
}
