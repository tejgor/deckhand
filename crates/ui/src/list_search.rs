//! Not in the TS: the `/` search of a list screen (the Tasks board and its Notes view, the Git tab's changes, the
//! worktrees). `/` starts typing; while typing, keys are text, ↑/↓ (Ctrl+P/N, Ctrl+K/J) move the selection, Enter keeps
//! the query and Esc clears it. Matching is [`deckhand_core::search::Terms`].

use deckhand_core::display::strip_terminal_controls;
use deckhand_core::jsstr::js_slice;
use deckhand_core::key::Input;
use deckhand_core::search::Terms;

/// The longest query, in UTF-16 units (as the move menu's).
pub const MAX_QUERY: i64 = 64;

/// A list's search: the query, and whether it is being typed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListSearch {
    pub query: String,
    pub typing: bool,
}

/// What a key did while typing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchKey {
    /// Move the selection among the matches.
    Up,
    Down,
    /// The query changed (or was cleared): select a match.
    Changed,
    /// Enter: the query is kept.
    Kept,
    /// Nothing (a key that types nothing).
    Ignored,
}

impl ListSearch {
    /// Typing, or a query kept: the list is filtered (or about to be), and the search line shows.
    pub fn active(&self) -> bool {
        self.typing || !self.query.is_empty()
    }

    /// The query's words.
    pub fn terms(&self) -> Terms {
        Terms::new(&self.query)
    }

    /// `/`: start typing (to a kept query, editing it).
    pub fn start(&mut self) {
        self.typing = true;
    }

    pub fn clear(&mut self) {
        self.query.clear();
        self.typing = false;
    }

    /// A key while typing.
    pub fn type_key(&mut self, input: &Input) -> SearchKey {
        let key = &input.key;
        let (up, down) = crate::app::modes::typing_moves(input);
        if up {
            return SearchKey::Up;
        }
        if down {
            return SearchKey::Down;
        }
        if key.escape {
            self.clear();
            return SearchKey::Changed;
        }
        if key.return_ {
            self.typing = false;
            return SearchKey::Kept;
        }
        if key.backspace || key.delete {
            if self.query.is_empty() {
                return SearchKey::Ignored;
            }
            // The whole character goes, not half of an emoji.
            self.query.pop();
            return SearchKey::Changed;
        }
        if key.ctrl || key.meta {
            return SearchKey::Ignored;
        }
        let typed = strip_terminal_controls(&input.input);
        if typed.is_empty() {
            return SearchKey::Ignored;
        }
        let query = js_slice(&format!("{}{typed}", self.query), 0, Some(MAX_QUERY));
        if query == self.query {
            return SearchKey::Ignored;
        }
        self.query = query;
        SearchKey::Changed
    }

    /// The search line's text: `search: auth▏` while typing, `search: auth` once kept, else empty.
    pub fn label(&self) -> String {
        if self.typing {
            format!("search: {}▏", self.query)
        } else if self.query.is_empty() {
            String::new()
        } else {
            format!("search: {}", self.query)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deckhand_core::key::Key;

    fn pressed(set: impl FnOnce(&mut Key)) -> Input {
        let mut key = Key::NONE;
        set(&mut key);
        Input::key("", key)
    }

    #[test]
    fn typing_edits_the_query_enter_keeps_it_and_esc_clears_it() {
        let mut search = ListSearch::default();
        assert!(!search.active());
        search.start();
        assert!(search.active() && search.label() == "search: ▏");
        assert_eq!(search.type_key(&Input::text("au")), SearchKey::Changed);
        assert_eq!(search.type_key(&Input::text("x\u{1b}[31m")), SearchKey::Changed);
        assert_eq!(search.query, "aux");
        assert_eq!(
            search.type_key(&pressed(|key| key.backspace = true)),
            SearchKey::Changed
        );
        assert_eq!(search.type_key(&pressed(|key| key.down_arrow = true)), SearchKey::Down);
        assert_eq!(
            search.type_key(&Input::key(
                "p",
                Key {
                    ctrl: true,
                    ..Key::NONE
                }
            )),
            SearchKey::Up
        );
        assert_eq!(
            search.type_key(&Input::key(
                "a",
                Key {
                    ctrl: true,
                    ..Key::NONE
                }
            )),
            SearchKey::Ignored
        );
        assert_eq!(search.type_key(&pressed(|key| key.return_ = true)), SearchKey::Kept);
        assert_eq!(
            (search.query.as_str(), search.typing, search.label().as_str()),
            ("au", false, "search: au")
        );
        search.start();
        assert_eq!(search.type_key(&pressed(|key| key.escape = true)), SearchKey::Changed);
        assert_eq!(search, ListSearch::default());
    }

    #[test]
    fn the_query_stops_at_64_units() {
        let mut search = ListSearch {
            typing: true,
            ..ListSearch::default()
        };
        search.type_key(&Input::text("a".repeat(70)));
        assert_eq!(search.query.len(), 64);
        assert_eq!(search.type_key(&Input::text("b")), SearchKey::Ignored);
    }
}
