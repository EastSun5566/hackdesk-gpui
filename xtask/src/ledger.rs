//! The migration ledger: every test in HackDesk, the area it belongs to, and whether its
//! behaviour has been ported.
//!
//! HackDesk's tests describe what the app does, so they are the checklist for feature parity.
//! `run` reads them from a HackDesk checkout and writes `migration/tests.csv`, one row per test:
//!
//! ```text
//! area,kind,file,test,status,note
//! editor-preview,unit,src/components/hackmd-live-preview/inline-math.test.ts,renders $x$,todo,
//! ```
//!
//! `status` and `note` are edited by hand (`todo`, `done` or `dropped`) and survive a rerun, as
//! long as the test stays in the same area.
//! A test's area comes from the first rule in `migration/areas.txt` whose pattern is part of the
//! test file's path. Every file must match a rule, so a new HackDesk test cannot go unnoticed.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

type Result<T> = std::result::Result<T, String>;

/// Where unit tests and end-to-end specs live in HackDesk, and how their files end.
const UNIT_DIRS: [&str; 3] = ["src", "electron/src", "scripts"];
const UNIT_SUFFIXES: [&str; 2] = [".test.ts", ".test.tsx"];
const E2E_DIR: &str = "electron/e2e";
const E2E_SUFFIX: &str = ".spec.ts";

const SUMMARY_START: &str = "<!-- ledger:start -->";
const SUMMARY_END: &str = "<!-- ledger:end -->";

pub fn run(hackdesk: &Path, repo: &Path) -> Result<()> {
    let rules = parse_rules(&read(&repo.join("migration/areas.txt"))?)?;
    let csv_path = repo.join("migration/tests.csv");
    let previous = match fs::read_to_string(&csv_path) {
        Ok(text) => parse_csv(&text)?,
        Err(_) => Vec::new(),
    };

    let mut rows = Vec::new();
    let mut unmatched = Vec::new();
    for (kind, file) in test_files(hackdesk)? {
        let Some(rule) = rules.iter().find(|r| r.patterns.iter().any(|p| file.contains(p.as_str()))) else {
            unmatched.push(file);
            continue;
        };
        for test in test_names(&read(&hackdesk.join(&file))?) {
            rows.push(Row {
                area: rule.area.clone(),
                kind: kind.to_string(),
                file: file.clone(),
                test,
                status: if rule.dropped.is_some() { "dropped" } else { "todo" }.to_string(),
                note: rule.dropped.clone().unwrap_or_default(),
            });
        }
    }
    if !unmatched.is_empty() {
        return Err(format!("no rule in migration/areas.txt matches:\n  {}", unmatched.join("\n  ")));
    }
    number_duplicates(&mut rows);
    keep_hand_edits(&mut rows, &previous);

    fs::write(&csv_path, write_csv(&rows)).map_err(|e| format!("{}: {e}", csv_path.display()))?;
    let migration = repo.join("MIGRATION.md");
    let summary = summary(&rows, &rules, &commit_of(hackdesk));
    fs::write(&migration, replace_summary(&read(&migration)?, &summary)?)
        .map_err(|e| format!("{}: {e}", migration.display()))?;
    println!("{} tests in {} areas -> {}", rows.len(), rules.len(), csv_path.display());
    Ok(())
}

/// A group of HackDesk test files. Tests in a `dropped` area need no port, for the given reason.
#[derive(Debug, PartialEq)]
struct Rule {
    area: String,
    dropped: Option<String>,
    patterns: Vec<String>,
}

/// Rules look like this; `#` starts a comment.
///
/// ```text
/// [editor-preview]
/// src/components/hackmd-live-preview/
///
/// [electron-ipc] dropped: one process in a native app
/// electron/src/main/ipc-
/// ```
fn parse_rules(text: &str) -> Result<Vec<Rule>> {
    let mut rules: Vec<Rule> = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            let (area, after) = rest.split_once(']').ok_or(format!("areas.txt:{}: missing ]", n + 1))?;
            let dropped = after.trim().strip_prefix("dropped:").map(|r| r.trim().to_string());
            rules.push(Rule { area: area.to_string(), dropped, patterns: Vec::new() });
        } else {
            let rule = rules.last_mut().ok_or(format!("areas.txt:{}: pattern before any [area]", n + 1))?;
            rule.patterns.push(line.to_string());
        }
    }
    Ok(rules)
}

/// `(kind, path relative to the checkout)` of every test file, sorted.
fn test_files(hackdesk: &Path) -> Result<Vec<(&'static str, String)>> {
    let mut files = Vec::new();
    for dir in UNIT_DIRS {
        for path in walk(&hackdesk.join(dir))? {
            if UNIT_SUFFIXES.iter().any(|s| path.to_string_lossy().ends_with(s)) {
                files.push(("unit", relative(hackdesk, &path)));
            }
        }
    }
    for path in walk(&hackdesk.join(E2E_DIR))? {
        if path.to_string_lossy().ends_with(E2E_SUFFIX) {
            files.push(("e2e", relative(hackdesk, &path)));
        }
    }
    if files.is_empty() {
        return Err(format!("no tests under {}: is it a HackDesk checkout?", hackdesk.display()));
    }
    files.sort();
    Ok(files)
}

fn walk(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let entries = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if entry.file_name() != "node_modules" {
                out.extend(walk(&path)?);
            }
        } else {
            out.push(path);
        }
    }
    Ok(out)
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

/// The full names of the tests in a Vitest or Playwright file: the enclosing `describe` titles
/// and the test's own title, joined with ` > `.
///
/// This reads the source line by line instead of running it, which is enough for HackDesk's
/// formatted code: a block's children are indented further than the block.
fn test_names(source: &str) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    let mut describes: Vec<(usize, String)> = Vec::new();
    let mut names = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        let Some((is_describe, rest)) = declaration(trimmed) else { continue };
        // A parameterised test (`it.each([` or `it.each([...])(`) may put its table or its title
        // on the lines that follow.
        let continues = rest.trim_end().ends_with(['[', '(']);
        let Some(title) = title(trimmed)
            .or_else(|| continues.then(|| title(&lines[i..lines.len().min(i + 40)].join("\n"))).flatten())
        else {
            continue;
        };
        describes.retain(|(d, _)| *d < indent);
        if is_describe {
            describes.push((indent, title));
        } else {
            let path: Vec<&str> = describes.iter().map(|(_, t)| t.as_str()).chain([title.as_str()]).collect();
            names.push(path.join(" > "));
        }
    }
    names
}

/// If `line` starts a `describe` or a test, whether it is a `describe`, and the text after the
/// keyword. `test.skip(condition)` and `test.setTimeout(...)` are not declarations.
fn declaration(line: &str) -> Option<(bool, &str)> {
    const DESCRIBES: [&str; 3] = ["describe(", "describe.", "test.describe"];
    const TESTS: [&str; 7] = ["it(", "it.each", "it.skip", "it.only", "it.runIf", "test(", "test.each"];
    if line.starts_with("test.describe.configure") {
        return None;
    }
    if let Some(k) = DESCRIBES.iter().find(|k| line.starts_with(*k)) {
        return Some((true, &line[k.len()..]));
    }
    TESTS.iter().find(|k| line.starts_with(*k)).map(|k| (false, &line[k.len()..]))
}

/// The title of a declaration: the string literal passed right after the keyword, as in
/// `it('title'`, or after a call, as in `it.each(cases)('title'`.
fn title(text: &str) -> Option<String> {
    let start = text.find('(')?;
    let after_keyword = &text[start + 1..];
    if let Some(t) = literal(after_keyword) {
        return Some(t);
    }
    text.match_indices(")(").find_map(|(i, _)| literal(&text[i + 2..]))
}

/// A string literal at the start of `text` (after whitespace), without its quotes.
fn literal(text: &str) -> Option<String> {
    let text = text.trim_start();
    let quote = text.chars().next().filter(|c| matches!(c, '\'' | '"' | '`'))?;
    let mut out = String::new();
    let mut chars = text[1..].chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.extend(chars.next()),
            c if c == quote => return Some(out),
            c => out.push(c),
        }
    }
    None
}

/// One test in the ledger.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    area: String,
    kind: String,
    file: String,
    test: String,
    status: String,
    note: String,
}

/// Two tests with the same name in one file get ` (2)`, ` (3)`… so each row has a unique key.
fn number_duplicates(rows: &mut [Row]) {
    let mut seen: HashMap<(String, String), usize> = HashMap::new();
    for row in rows {
        let count = seen.entry((row.file.clone(), row.test.clone())).or_insert(0);
        *count += 1;
        if *count > 1 {
            row.test = format!("{} ({count})", row.test);
        }
    }
}

/// Carry `status` and `note` over from the last run for tests that still exist in the same area.
/// A test that moved to another area starts from that area's default.
fn keep_hand_edits(rows: &mut [Row], previous: &[Row]) {
    let old: HashMap<(&str, &str), &Row> =
        previous.iter().map(|r| ((r.file.as_str(), r.test.as_str()), r)).collect();
    for row in rows {
        if let Some(old) = old.get(&(row.file.as_str(), row.test.as_str()))
            && old.area == row.area
        {
            row.status.clone_from(&old.status);
            row.note.clone_from(&old.note);
        }
    }
}

const HEADER: &str = "area,kind,file,test,status,note";

fn write_csv(rows: &[Row]) -> String {
    let mut out = format!("{HEADER}\n");
    for r in rows {
        let fields = [&r.area, &r.kind, &r.file, &r.test, &r.status, &r.note];
        let line: Vec<String> = fields.iter().map(|f| csv_field(f)).collect();
        out.push_str(&line.join(","));
        out.push('\n');
    }
    out
}

fn csv_field(field: &str) -> String {
    if field.contains([',', '"', '\n']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.into()
    }
}

fn parse_csv(text: &str) -> Result<Vec<Row>> {
    let mut records = Vec::new();
    let (mut record, mut field, mut quoted) = (Vec::new(), String::new(), false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            ('"', _) => quoted = !quoted,
            (',', false) => record.push(std::mem::take(&mut field)),
            ('\n', false) => {
                record.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut record));
            }
            (c, _) => field.push(c),
        }
    }
    let mut rows = Vec::new();
    for (n, rec) in records.into_iter().enumerate().skip(1) {
        let [area, kind, file, test, status, note]: [String; 6] =
            rec.try_into().map_err(|_| format!("tests.csv:{}: expected 6 fields", n + 1))?;
        rows.push(Row { area, kind, file, test, status, note });
    }
    Ok(rows)
}

/// The table in MIGRATION.md: per area, how many tests there are and how many are done.
fn summary(rows: &[Row], rules: &[Rule], commit: &str) -> String {
    #[derive(Default)]
    struct Count {
        e2e: usize,
        unit: usize,
        done: usize,
        dropped: usize,
    }
    let mut counts: BTreeMap<&str, Count> = BTreeMap::new();
    for r in rows {
        let c = counts.entry(r.area.as_str()).or_default();
        match r.kind.as_str() {
            "e2e" => c.e2e += 1,
            _ => c.unit += 1,
        }
        match r.status.as_str() {
            "done" => c.done += 1,
            "dropped" => c.dropped += 1,
            _ => {}
        }
    }
    let mut out = format!("From HackDesk `{commit}`.\n\n");
    out.push_str("| Area | E2E tests | Unit tests | Done | Dropped | To do |\n|---|--:|--:|--:|--:|--:|\n");
    let mut total = Count::default();
    for rule in rules {
        let Some(c) = counts.get(rule.area.as_str()) else { continue };
        let todo = c.e2e + c.unit - c.done - c.dropped;
        let _ =
            writeln!(out, "| {} | {} | {} | {} | {} | {todo} |", rule.area, c.e2e, c.unit, c.done, c.dropped);
        total.e2e += c.e2e;
        total.unit += c.unit;
        total.done += c.done;
        total.dropped += c.dropped;
    }
    let todo = total.e2e + total.unit - total.done - total.dropped;
    let _ = writeln!(
        out,
        "| **Total** | {} | {} | {} | {} | {todo} |",
        total.e2e, total.unit, total.done, total.dropped
    );
    out
}

fn replace_summary(document: &str, summary: &str) -> Result<String> {
    let (Some(start), Some(end)) = (document.find(SUMMARY_START), document.find(SUMMARY_END)) else {
        return Err(format!("MIGRATION.md needs {SUMMARY_START} and {SUMMARY_END}"));
    };
    let head = &document[..start + SUMMARY_START.len()];
    Ok(format!("{head}\n{summary}{}", &document[end..]))
}

/// The checkout's commit, so the ledger says which HackDesk it describes.
fn commit_of(hackdesk: &Path) -> String {
    Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .current_dir(hackdesk)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map_or("unknown".into(), |o| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn read(path: &Path) -> Result<String> {
    fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_include_enclosing_describes() {
        let source = "\
describe('tables', () => {
  it('aligns columns', () => {});
  describe('in quotes', () => {
    it(\"keeps the bar\", () => {});
  });
  it.each([1, 2])('handles %s', () => {});
});
test('top level', async () => {});
test.describe.configure({ mode: 'serial' });
test.skip(process.platform !== 'darwin', 'needs a Mac');
";
        assert_eq!(
            test_names(source),
            [
                "tables > aligns columns",
                "tables > in quotes > keeps the bar",
                "tables > handles %s",
                "top level"
            ]
        );
    }

    #[test]
    fn a_parameter_table_may_come_before_the_title() {
        let source = "\
it.each([
  ['a', 1],
  ['b', 2],
])('maps %s to %d', (k, v) => {});
describe.skipIf(process.platform === 'win32')('posix paths', () => {
  it('works', () => {});
});
it.each([null, { version: 2 }])(
  'rejects %j',
  () => {},
);
";
        assert_eq!(test_names(source), ["maps %s to %d", "posix paths > works", "rejects %j"]);
    }

    #[test]
    fn literals_keep_escaped_quotes() {
        assert_eq!(literal(r"'it\'s', () =>").as_deref(), Some("it's"));
        assert_eq!(literal("`${x} items`").as_deref(), Some("${x} items"));
    }

    #[test]
    fn csv_round_trips_commas_and_quotes() {
        let rows = vec![Row {
            area: "a".into(),
            kind: "unit".into(),
            file: "f.test.ts".into(),
            test: "says \"hi\", twice".into(),
            status: "todo".into(),
            note: String::new(),
        }];
        assert_eq!(parse_csv(&write_csv(&rows)).unwrap(), rows);
    }

    #[test]
    fn hand_edits_survive_a_rerun() {
        let row = |status: &str, note: &str| Row {
            area: "a".into(),
            kind: "unit".into(),
            file: "f".into(),
            test: "t".into(),
            status: status.into(),
            note: note.into(),
        };
        let mut rows = vec![row("todo", "")];
        keep_hand_edits(&mut rows, &[row("done", "in markdown.rs")]);
        assert_eq!(rows, [row("done", "in markdown.rs")]);

        let moved = Row { area: "b".into(), ..row("todo", "") };
        let mut rows = vec![moved.clone()];
        keep_hand_edits(&mut rows, &[row("done", "in markdown.rs")]);
        assert_eq!(rows, [moved]);
    }

    #[test]
    fn rules_read_areas_patterns_and_drop_reasons() {
        let rules =
            parse_rules("# comment\n[editor]\nsrc/editor/\n\n[ipc] dropped: one process\nipc-\n").unwrap();
        assert_eq!(
            rules,
            [
                Rule { area: "editor".into(), dropped: None, patterns: vec!["src/editor/".into()] },
                Rule {
                    area: "ipc".into(),
                    dropped: Some("one process".into()),
                    patterns: vec!["ipc-".into()]
                },
            ]
        );
    }
}
