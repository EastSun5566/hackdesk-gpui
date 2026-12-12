//! Repository chores. Run with `cargo xtask <command>`.
//!
//! - `ledger <hackdesk-dir>`: list every HackDesk test in `migration/tests.csv`, grouped by the
//!   areas in `migration/areas.txt`, and refresh the summary table in `MIGRATION.md`.

mod ledger;

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["ledger", hackdesk] => ledger::run(&PathBuf::from(hackdesk), &repo_root()),
        _ => Err("usage: cargo xtask ledger <path to a HackDesk checkout>".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

/// The directory that holds this repository's `Cargo.toml` (xtask lives one level below it).
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask is inside the repository").to_path_buf()
}
