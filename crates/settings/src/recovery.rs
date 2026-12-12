//! What happens at startup when the settings file is damaged. Ported from HackDesk's
//! `electron/src/main/settings-recovery.ts`.
//!
//! The user sees a dialog and chooses: try again (after fixing the file), reveal the file, back
//! it up and reset, or quit. The file changes only after an explicitly confirmed reset.
//!
//! The dialogs are plain data, so the app shows them however it likes, and tests can answer them.

use crate::store::{Problem, ProblemKind, StoreError};
use std::path::{Path, PathBuf};

/// A message box: the app shows it and returns the index of the chosen button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dialog {
    pub kind: DialogKind,
    pub title: &'static str,
    pub message: &'static str,
    pub detail: String,
    pub buttons: &'static [&'static str],
    /// The button chosen by Return.
    pub default: usize,
    /// The button chosen by Escape or closing the dialog.
    pub cancel: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogKind {
    Error,
    Warning,
    Info,
}

/// What recovery needs from the app.
pub trait Recovery {
    /// The settings file's problem, if it has one (see [`Store::inspect`](crate::Store::inspect)).
    fn inspect(&mut self) -> Option<Problem>;
    /// See [`Store::reset_damaged`](crate::Store::reset_damaged).
    fn reset(&mut self) -> Result<Option<PathBuf>, StoreError>;
    /// Shows the file in the system file manager.
    fn reveal(&mut self, path: &Path);
    fn show(&mut self, dialog: &Dialog) -> usize;
}

pub const TRY_AGAIN: usize = 0;
pub const REVEAL: usize = 1;
pub const RESET: usize = 2;
pub const QUIT: usize = 3;
/// In the confirmation dialog.
pub const CONFIRM: usize = 0;
pub const CANCEL: usize = 1;

const TITLE: &str = "HackDesk Settings";

/// Returns true once settings can be read, or false when the user chose to quit.
pub fn ensure_readable(app: &mut impl Recovery) -> bool {
    loop {
        let Some(problem) = app.inspect() else { return true };
        match app.show(&problem_dialog(&problem)) {
            TRY_AGAIN => {}
            REVEAL => app.reveal(&problem.path),
            RESET => {
                if app.show(&confirm_dialog(&problem)) != CONFIRM {
                    continue;
                }
                match app.reset() {
                    Ok(Some(backup)) => _ = app.show(&reset_done_dialog(&backup)),
                    Ok(None) => {}
                    Err(error) => _ = app.show(&reset_failed_dialog(&error)),
                }
            }
            _ => return false,
        }
    }
}

pub fn problem_dialog(problem: &Problem) -> Dialog {
    let description = match problem.kind {
        ProblemKind::Invalid => format!("The settings file is not valid ({}).", problem.message),
        ProblemKind::Unreadable => format!("The settings file could not be read ({}).", problem.message),
    };
    Dialog {
        kind: DialogKind::Error,
        title: TITLE,
        message: "HackDesk could not load its settings.",
        detail: format!(
            "{description}\n\n{}\n\nFix the file and choose Try Again, or back it up and reset. \
             Revealing the file or quitting does not change it.",
            problem.path.display(),
        ),
        buttons: &["Try Again", "Reveal Settings File", "Back Up and Reset…", "Quit"],
        default: TRY_AGAIN,
        cancel: QUIT,
    }
}

pub fn confirm_dialog(problem: &Problem) -> Dialog {
    Dialog {
        kind: DialogKind::Warning,
        title: "Reset HackDesk Settings",
        message: "Back up and reset settings?",
        detail: format!(
            "The damaged file will be renamed and kept next to the new one:\n{}\n\nHackDesk then \
             starts with default settings. Connect HackMD and open your Local Vault again afterwards.",
            problem.path.display(),
        ),
        buttons: &["Back Up and Reset", "Cancel"],
        default: CANCEL,
        cancel: CANCEL,
    }
}

fn reset_done_dialog(backup: &Path) -> Dialog {
    Dialog {
        kind: DialogKind::Info,
        title: TITLE,
        message: "Settings were reset.",
        detail: format!("The damaged file was saved as:\n{}", backup.display()),
        buttons: &["Continue"],
        default: 0,
        cancel: 0,
    }
}

fn reset_failed_dialog(error: &StoreError) -> Dialog {
    Dialog {
        kind: DialogKind::Error,
        title: TITLE,
        message: "Settings could not be reset.",
        detail: error.to_string(),
        buttons: &["OK"],
        default: 0,
        cancel: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::io;

    fn problem() -> Problem {
        Problem {
            kind: ProblemKind::Invalid,
            message: "Invalid JSON format".into(),
            path: "/home/me/.hackdesk/settings.json".into(),
        }
    }

    /// Answers dialogs in order (then Quit), and reports `inspections` in order, repeating the
    /// last one.
    struct Fake {
        answers: VecDeque<usize>,
        inspections: VecDeque<Option<Problem>>,
        reset_error: Option<StoreError>,
        shown: Vec<Dialog>,
        revealed: Vec<PathBuf>,
        resets: usize,
    }

    fn fake(answers: &[usize], inspections: &[Option<Problem>]) -> Fake {
        Fake {
            answers: answers.iter().copied().collect(),
            inspections: inspections.iter().cloned().collect(),
            reset_error: None,
            shown: Vec::new(),
            revealed: Vec::new(),
            resets: 0,
        }
    }

    impl Recovery for Fake {
        fn inspect(&mut self) -> Option<Problem> {
            if self.inspections.len() > 1 {
                self.inspections.pop_front().flatten()
            } else {
                self.inspections[0].clone()
            }
        }
        fn reset(&mut self) -> Result<Option<PathBuf>, StoreError> {
            self.resets += 1;
            match self.reset_error.take() {
                Some(e) => Err(e),
                None => Ok(Some(format!("{}.damaged-1", problem().path.display()).into())),
            }
        }
        fn reveal(&mut self, path: &Path) {
            self.revealed.push(path.to_path_buf());
        }
        fn show(&mut self, dialog: &Dialog) -> usize {
            self.shown.push(dialog.clone());
            self.answers.pop_front().unwrap_or(QUIT)
        }
    }

    // settings-recovery.test.ts: "starts without a dialog when settings are readable"
    #[test]
    fn readable_settings_start_without_a_dialog() {
        let mut app = fake(&[], &[None]);
        assert!(ensure_readable(&mut app));
        assert!(app.shown.is_empty());
    }

    // settings-recovery.test.ts: "explains the problem with the file path and quits without changing it"
    #[test]
    fn the_problem_names_the_file_and_quitting_changes_nothing() {
        let mut app = fake(&[QUIT], &[Some(problem())]);
        assert!(!ensure_readable(&mut app));
        let dialog = &app.shown[0];
        assert!(dialog.detail.contains("/home/me/.hackdesk/settings.json"));
        assert_eq!(dialog.buttons, ["Try Again", "Reveal Settings File", "Back Up and Reset…", "Quit"]);
        assert_eq!(dialog.cancel, QUIT);
        assert_eq!(app.resets, 0);
    }

    // settings-recovery.test.ts: "reveals the file and continues once the user fixed it and tries again"
    #[test]
    fn reveal_then_try_again_after_a_fix() {
        let mut app = fake(&[REVEAL, TRY_AGAIN], &[Some(problem()), Some(problem()), None]);
        assert!(ensure_readable(&mut app));
        assert_eq!(app.revealed, [problem().path]);
        assert_eq!(app.resets, 0);
    }

    // settings-recovery.test.ts: "resets only after explicit confirmation and reports the backup path"
    #[test]
    fn reset_needs_confirmation_and_reports_the_backup() {
        let mut app = fake(&[RESET, CANCEL, RESET, CONFIRM, 0], &[Some(problem()), Some(problem()), None]);
        assert!(ensure_readable(&mut app));
        assert_eq!(app.resets, 1);
        let confirm = app.shown.iter().find(|d| d.message == "Back up and reset settings?").unwrap();
        assert_eq!((confirm.default, confirm.cancel), (CANCEL, CANCEL));
        assert!(app.shown.last().unwrap().detail.contains("settings.json.damaged-1"));
    }

    // settings-recovery.test.ts: "shows a failed reset and offers recovery again"
    #[test]
    fn a_failed_reset_is_shown_and_recovery_is_offered_again() {
        let mut app = fake(&[RESET, CONFIRM, 0, QUIT], &[Some(problem())]);
        app.reset_error = Some(StoreError::Io(io::Error::other("EACCES: permission denied")));
        assert!(!ensure_readable(&mut app));
        let failed = app.shown.iter().find(|d| d.message == "Settings could not be reset.").unwrap();
        assert_eq!(failed.detail, "EACCES: permission denied");
        assert_eq!(app.shown.len(), 4);
    }
}
