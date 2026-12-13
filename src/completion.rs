//! The completion menu's state: the suggestions shown and the one picked. No GUI.
//!
//! It follows CodeMirror's autocompletion, which HackDesk uses:
//! - Typing asks every source. The menu opens when any option matches.
//! - While the typed word still fits the lists (`valid_for`), more typing only filters them.
//!   Once it does not, the sources are asked again.
//! - Up and Down move the pick, Enter applies it, Escape closes the menu.
//!
//! ```
//! use hackdesk_gpui::completion::Menu;
//! use hackdesk_gpui::document::completions::NoHost;
//! let menu = Menu::open(":::wa", 5, false, &NoHost).unwrap();
//! assert_eq!(menu.chosen().completion.label, "warning");
//! ```

use crate::document::completions::{Context, Host, Suggestion, Suggestions, complete};

pub struct Menu {
    suggestions: Suggestions,
    /// Asked for with a shortcut. Asking again keeps it, as CodeMirror does.
    explicit: bool,
    /// The options that match the typing, best first.
    pub items: Vec<Suggestion>,
    pub selected: usize,
}

impl Menu {
    /// Asks every source at `pos`. `None` when no option matches.
    pub fn open(text: &str, pos: usize, explicit: bool, host: &dyn Host) -> Option<Menu> {
        let suggestions = complete(&Context { text, pos, explicit }, host)?;
        Menu { suggestions, explicit, items: Vec::new(), selected: 0 }.filter(text, pos)
    }

    /// After typing or deleting at `pos`: filter again while the lists still fit, else ask again.
    pub fn refresh(self, text: &str, pos: usize, host: &dyn Host) -> Option<Menu> {
        if self.suggestions.still_valid(text, pos) {
            self.filter(text, pos)
        } else {
            Menu::open(text, pos, self.explicit, host)
        }
    }

    /// Keeps the picked option when it still matches; otherwise picks the best one.
    fn filter(mut self, text: &str, pos: usize) -> Option<Menu> {
        let items = self.suggestions.matching(text, pos);
        let picked = self.items.get(self.selected).map(|s| &s.completion);
        self.selected = picked.and_then(|p| items.iter().position(|s| &s.completion == p)).unwrap_or(0);
        self.items = items;
        (!self.items.is_empty()).then_some(self)
    }

    /// Moves the pick by `step`, wrapping around at either end.
    pub fn select(&mut self, step: isize) {
        let len = self.items.len() as isize;
        self.selected = (self.selected as isize + step).rem_euclid(len) as usize;
    }

    pub fn chosen(&self) -> &Suggestion {
        &self.items[self.selected]
    }

    /// Where the menu hangs from: the start of the typed word, which does not move while typing.
    pub fn anchor(&self) -> usize {
        self.items.iter().map(|s| s.from).min().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::completions::NoHost;

    fn labels(menu: &Menu) -> Vec<&str> {
        menu.items.iter().map(|s| s.completion.label.as_str()).collect()
    }

    #[test]
    fn typing_filters_and_keeps_the_pick() {
        let mut menu = Menu::open(":::", 3, false, &NoHost).unwrap();
        menu.select(1);
        let picked = menu.chosen().completion.label.clone();
        let menu = menu.refresh(":::", 3, &NoHost).unwrap();
        assert_eq!(menu.chosen().completion.label, picked);
        let menu = menu.refresh(":::sp", 5, &NoHost).unwrap();
        assert_eq!(labels(&menu), ["spoiler"]);
        assert_eq!(menu.selected, 0);
    }

    #[test]
    fn a_word_that_no_longer_fits_asks_again_or_closes() {
        let menu = Menu::open(":::wa", 5, false, &NoHost).unwrap();
        assert!(menu.refresh(":::wa ", 6, &NoHost).is_none());
        let menu = Menu::open(":::wa", 5, false, &NoHost).unwrap();
        assert!(menu.refresh(":::wazz", 7, &NoHost).is_none());
    }

    #[test]
    fn select_wraps_around() {
        let mut menu = Menu::open(":::", 3, false, &NoHost).unwrap();
        let last = menu.items.len() - 1;
        menu.select(-1);
        assert_eq!(menu.selected, last);
        menu.select(1);
        assert_eq!(menu.selected, 0);
    }

    #[test]
    fn anchor_is_where_the_word_starts() {
        let menu = Menu::open("hi :smi", 7, false, &NoHost).unwrap();
        assert_eq!(menu.anchor(), 3);
    }
}
