//! Not in the TS: the search rule of the lists that have one (`/`): every word of the query, lowercased, appears in
//! what is searched, in any order. The sidebar's search and the task move menu follow the same rule.

use crate::jsstr::{js_split_whitespace, js_to_lower};

/// A query's words, lowercased (none for a blank query: everything matches).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Terms(Vec<String>);

/// The empty query.
static NONE: Terms = Terms(Vec::new());

impl Terms {
    /// No query: everything matches.
    pub fn none() -> &'static Terms {
        &NONE
    }

    pub fn new(query: &str) -> Self {
        let lowered = js_to_lower(query);
        Terms(js_split_whitespace(&lowered).into_iter().map(str::to_owned).collect())
    }

    /// No words: nothing is filtered.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Every word appears in one of `fields` (together: words may match different fields).
    pub fn matches(&self, fields: &[&str]) -> bool {
        if self.0.is_empty() {
            return true;
        }
        let haystack = js_to_lower(&fields.join("\n"));
        self.0.iter().all(|term| haystack.contains(term.as_str()))
    }

    /// Some word appears in `text` (a note's line worth showing under a match).
    pub fn any_in(&self, text: &str) -> bool {
        let lowered = js_to_lower(text);
        self.0.iter().any(|term| lowered.contains(term.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_word_must_appear_in_any_field_case_insensitively() {
        let terms = Terms::new("  Auth  TOKEN ");
        assert!(terms.matches(&["Rework auth", "token storage"]));
        assert!(terms.matches(&["src/auth/token.rs"]));
        assert!(!terms.matches(&["Rework auth"]));
        assert!(Terms::new("").matches(&["anything"]) && Terms::new(" \t").is_empty());
        assert!(Terms::new("ÉCOLE").matches(&["l'école"]));
        assert!(terms.any_in("the TOKEN") && !terms.any_in("nothing here"));
    }
}
