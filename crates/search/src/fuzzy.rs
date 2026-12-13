//! Ranks commands and notes for a typed query, as the command palette and quick open do.
//!
//! Ported from HackDesk's `src/lib/fuzzy-search.ts`. Literal matches come first: an exact title,
//! then a title that starts with the query, then one that contains it, then other fields that
//! contain it. Fuzzy matches follow, best first.
//!
//! HackDesk scores fuzzy matches with Fuse.js. Fuse finds the query inside a field with up to
//! `threshold × length` typos (its Bitap search), and scores a field `typos / length`. This module
//! computes the same thing with an edit distance, and combines the fields' scores as Fuse does.

use crate::highlight::find_match_ranges;

/// The text a search looks at for one item. Titles (`primary`) weigh twice as much as other
/// fields (`secondary`), such as keywords or descriptions.
#[derive(Clone, Debug, Default)]
pub struct SearchFields<'a> {
    pub primary: Vec<&'a str>,
    pub secondary: Vec<&'a str>,
}

/// Queries shorter than this match literally only.
const FUZZY_QUERY_MIN_LENGTH: usize = 2;
/// The share of a query's letters that may be wrong, as Fuse's `threshold`.
const THRESHOLD: f64 = 0.35;
/// Fuse's lowest score, given to an exact match.
const BEST_SCORE: f64 = 0.001;
/// Letters that start words, as "nn" for New Note, rank just behind literal matches.
const ACRONYM_SCORE: f64 = 0.05;
const PRIMARY_WEIGHT: f64 = 2.0 / 3.0;
const SECONDARY_WEIGHT: f64 = 1.0 / 3.0;

struct Record {
    primary: Vec<String>,
    secondary: Vec<String>,
}

/// A search over one fixed list of items. Build it once and call [`FuzzySearch::search`] for
/// each query.
pub struct FuzzySearch {
    records: Vec<Record>,
}

/// Searches `items` once. An empty query returns every item, in order.
pub fn fuzzy_search<'a, T>(
    items: &'a [T],
    query: &str,
    fields: impl Fn(&'a T) -> SearchFields<'a>,
) -> Vec<&'a T> {
    if normalize(query).is_empty() {
        return items.iter().collect();
    }
    let search = FuzzySearch::new(items.iter().map(fields));
    search.search(query).into_iter().map(|i| &items[i]).collect()
}

fn normalize(text: &str) -> String {
    text.trim().to_lowercase()
}

fn normalize_fields(fields: Vec<&str>) -> Vec<String> {
    fields.into_iter().filter(|f| !f.is_empty()).map(normalize).collect()
}

impl FuzzySearch {
    pub fn new<'a>(items: impl IntoIterator<Item = SearchFields<'a>>) -> Self {
        let records = items
            .into_iter()
            .map(|f| Record {
                primary: normalize_fields(f.primary),
                secondary: normalize_fields(f.secondary),
            })
            .collect();
        Self { records }
    }

    /// The indexes of the matching items, best first. An empty query returns every index.
    pub fn search(&self, query: &str) -> Vec<usize> {
        let query = normalize(query);
        if query.is_empty() {
            return (0..self.records.len()).collect();
        }
        let literal: Vec<Option<u8>> = self.records.iter().map(|r| literal_rank(r, &query)).collect();

        if query.chars().count() < FUZZY_QUERY_MIN_LENGTH || query.contains(' ') {
            let mut found: Vec<usize> = (0..self.records.len()).filter(|&i| literal[i].is_some()).collect();
            found.sort_by_key(|&i| literal[i]);
            return found;
        }

        let fuzzy: Vec<Option<f64>> = self
            .records
            .iter()
            .map(|record| {
                let score = fuse_score(record, &query);
                if has_acronym_match(record, &query) {
                    Some(score.unwrap_or(1.0).min(ACRONYM_SCORE))
                } else if score.is_none() && has_adjacent_transposition(record, &query) {
                    Some(THRESHOLD)
                } else {
                    score
                }
            })
            .collect();

        let mut found: Vec<usize> =
            (0..self.records.len()).filter(|&i| literal[i].is_some() || fuzzy[i].is_some()).collect();
        found.sort_by(|&a, &b| match (literal[a], literal[b]) {
            (Some(x), Some(y)) => x.cmp(&y).then(a.cmp(&b)),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => {
                let (x, y) = (fuzzy[a].unwrap_or(1.0), fuzzy[b].unwrap_or(1.0));
                x.total_cmp(&y).then(a.cmp(&b))
            }
        });
        found
    }
}

/// How well the query matches literally, lower is better; `None` when it does not.
fn literal_rank(record: &Record, query: &str) -> Option<u8> {
    let contains =
        |fields: &[String]| fields.iter().any(|f| f.contains(query)) || fields.join(" ").contains(query);
    if record.primary.iter().any(|f| f == query) {
        return Some(0);
    }
    if record.primary.iter().any(|f| f.starts_with(query)) {
        return Some(1);
    }
    if contains(&record.primary) {
        return Some(2);
    }
    if contains(&record.secondary) {
        return Some(3);
    }
    // Words of a title in any order: "tabs right" finds Close Tabs to Right. Only titles count, so
    // hidden ids and descriptions do not pull in loosely related notes.
    let title = record.primary.join(" ");
    let words: Vec<&str> = query.split_whitespace().collect();
    (words.len() > 1 && words.iter().all(|w| title.contains(w))).then_some(2)
}

fn has_acronym_match(record: &Record, query: &str) -> bool {
    record.primary.iter().any(|f| !find_match_ranges(f, query, true).is_empty())
}

/// Two letters next to each other swapped, as "vualt" for "vault".
fn is_adjacent_transposition(left: &[char], right: &[char]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mismatches: Vec<usize> = (0..left.len()).filter(|&i| left[i] != right[i]).take(3).collect();
    matches!(mismatches[..], [a, b] if b == a + 1 && left[a] == right[b] && left[b] == right[a])
}

fn has_adjacent_transposition(record: &Record, query: &str) -> bool {
    let query: Vec<char> = query.chars().collect();
    record
        .primary
        .iter()
        .chain(&record.secondary)
        .flat_map(|f| f.split(|c: char| c.is_whitespace() || "/_.:-".contains(c)))
        .filter(|w| !w.is_empty())
        .any(|w| is_adjacent_transposition(&w.chars().collect::<Vec<_>>(), &query))
}

/// Fuse's score for the record, lower is better; `None` when no field matches. Each matching
/// field multiplies in its own score, raised to its weight times its length norm.
fn fuse_score(record: &Record, query: &str) -> Option<f64> {
    let query: Vec<char> = query.chars().collect();
    let mut total = 1.0;
    let mut matched = false;
    let fields = record
        .primary
        .iter()
        .map(|f| (f, PRIMARY_WEIGHT))
        .chain(record.secondary.iter().map(|f| (f, SECONDARY_WEIGHT)));
    for (field, weight) in fields {
        if let Some(score) = field_score(field, &query) {
            matched = true;
            total *= score.powf(weight * field_norm(field));
        }
    }
    matched.then_some(total)
}

/// `typos / length` for the best place the query appears in the field, if within the threshold.
fn field_score(field: &str, query: &[char]) -> Option<f64> {
    let typos = substring_edit_distance(&field.chars().collect::<Vec<_>>(), query);
    let score = typos as f64 / query.len() as f64;
    (score <= THRESHOLD).then_some(score.max(BEST_SCORE))
}

/// Fuse's field-length norm: longer fields count less. `1 / √words`, to three decimals.
fn field_norm(field: &str) -> f64 {
    let words = field.split(' ').filter(|w| !w.is_empty()).count().max(1);
    (1000.0 / (words as f64).sqrt()).round() / 1000.0
}

/// The fewest letters to insert, delete or change so that `pattern` appears somewhere in `text`.
fn substring_edit_distance(text: &[char], pattern: &[char]) -> usize {
    // `row[j]`: the fewest edits to match the pattern so far, ending at text position j. Any
    // position may start a match, so the first row is all zeros.
    let mut row = vec![0; text.len() + 1];
    for (i, &p) in pattern.iter().enumerate() {
        let mut next = vec![i + 1; text.len() + 1];
        for (j, &t) in text.iter().enumerate() {
            let change = row[j] + usize::from(p != t);
            next[j + 1] = change.min(row[j + 1] + 1).min(next[j] + 1);
        }
        row = next;
    }
    row.into_iter().min().unwrap_or(pattern.len())
}

#[cfg(test)]
mod tests {
    //! Ported from HackDesk's `src/lib/fuzzy-search.test.ts`.

    use super::*;

    struct Item {
        label: &'static str,
        keywords: Vec<&'static str>,
    }

    fn item(label: &'static str) -> Item {
        Item { label, keywords: Vec::new() }
    }

    fn tagged(label: &'static str, keywords: &[&'static str]) -> Item {
        Item { label, keywords: keywords.to_vec() }
    }

    fn fields(item: &Item) -> SearchFields<'_> {
        SearchFields { primary: vec![item.label], secondary: item.keywords.clone() }
    }

    fn labels(items: &[Item], query: &str) -> Vec<&'static str> {
        fuzzy_search(items, query, fields).into_iter().map(|i| i.label).collect()
    }

    // fuzzy-search.test.ts: "keeps reusable searches equivalent across empty, literal and fuzzy queries"
    #[test]
    fn a_reused_search_matches_a_one_off_search() {
        let items = [item("Alpha"), item("Alpha Plan"), tagged("Other", &["alpha"]), item("Alpah Notes")];
        let search = FuzzySearch::new(items.iter().map(fields));
        for query in ["", "a", "alpha", "alpha plan", "alpah", "unrelated", "alpha"] {
            let reused: Vec<&str> = search.search(query).into_iter().map(|i| items[i].label).collect();
            assert_eq!(reused, labels(&items, query), "query {query:?}");
        }
        assert_eq!(search.search(""), [0, 1, 2, 3]);
    }

    // fuzzy-search.test.ts: "keeps exact, prefix, substring, and metadata matches ahead of fuzzy matches"
    #[test]
    fn literal_matches_come_before_fuzzy_matches() {
        let items = [
            item("Alpah Notes"),
            tagged("Other", &["alpha"]),
            item("Team Alpha Notes"),
            item("Alpha Plan"),
            item("Alpha"),
        ];
        assert_eq!(
            labels(&items, "alpha"),
            ["Alpha", "Alpha Plan", "Team Alpha Notes", "Other", "Alpah Notes"]
        );
    }

    // fuzzy-search.test.ts: "matches missing letters and adjacent transpositions"
    #[test]
    fn missing_letters_and_swapped_letters_match() {
        let items = [item("Open Settings"), tagged("Switch to Local Vault", &["vault"])];
        assert_eq!(labels(&items, "setings"), ["Open Settings"]);
        assert_eq!(labels(&items, "vualt"), ["Switch to Local Vault"]);
    }

    // fuzzy-search.test.ts: "does not fuzzy-match blank, one-character, or unrelated queries"
    #[test]
    fn blank_single_letter_and_unrelated_queries_do_not_fuzzy_match() {
        let items = [item("Settings"), item("Vault")];
        assert_eq!(labels(&items, ""), ["Settings", "Vault"]);
        assert_eq!(labels(&items, "s"), ["Settings"]);
        assert!(labels(&items, "x").is_empty());
        assert!(labels(&items, "unrelated").is_empty());
    }

    // fuzzy-search.test.ts: "keeps multi-word command searches literal to avoid noisy results"
    #[test]
    fn queries_with_spaces_match_literally() {
        let items = [item("New Note"), item("New Folder")];
        assert_eq!(labels(&items, "new note"), ["New Note"]);
    }

    // fuzzy-search.test.ts: "finds title words in any order, but not words spread into metadata"
    #[test]
    fn title_words_match_in_any_order_but_not_across_keywords() {
        let items = [item("Close Tabs to Right"), item("Close Other Tabs"), tagged("Notes", &["right"])];
        assert_eq!(labels(&items, "tabs right"), ["Close Tabs to Right"]);
        assert!(labels(&items, "notes right").is_empty());
    }

    // fuzzy-search.test.ts: "finds letters that start words"
    #[test]
    fn letters_that_start_words_match() {
        let items = [item("Nano"), item("New Note"), item("Close Tabs to Right")];
        assert_eq!(labels(&items, "nn"), ["New Note"]);
        assert_eq!(labels(&items, "ctr"), ["Close Tabs to Right"]);
    }

    #[test]
    fn edit_distance_finds_the_best_place_in_the_text() {
        let distance = |text: &str, pattern: &str| {
            substring_edit_distance(&text.chars().collect::<Vec<_>>(), &pattern.chars().collect::<Vec<_>>())
        };
        assert_eq!(distance("open settings", "settings"), 0);
        assert_eq!(distance("open settings", "setings"), 1);
        assert_eq!(distance("vault", "vualt"), 2);
        assert_eq!(distance("abc", "xyz"), 3);
    }
}
