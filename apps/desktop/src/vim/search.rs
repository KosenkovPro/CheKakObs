//! Repeat literal editor searches and Vim word searches without opening the
//! find bar or mutating its query, selected range or replacement scope.
use super::*;
use gpui_component::input::SearchMatcher;

#[derive(Clone)]
pub(super) struct Word {
    pub query: Arc<str>,
    pub backward: bool,
    pub activation: u64,
}

impl State {
    pub(super) fn search(
        &mut self,
        s: &Source,
        key: char,
        count: usize,
        op: Option<char>,
    ) -> Action {
        let field = s.0;
        let head = self
            .visual
            .map_or_else(|| field.cursor().max(s.first()), |(_, head, _)| head);
        let activation = field.search_activation_revision();
        let initial = matches!(key, '*' | '#');
        let mut origin = head;
        let fresh = if initial {
            let end = s.end(s.row(head));
            while origin < end && s.class(origin) != 1 {
                origin = s.step(origin, true);
            }
            let Some(word) = s.word_object(origin, false, 1, false) else {
                return Action::None;
            };
            if word.len() > 4096 {
                return Action::None;
            }
            origin = word.start;
            Some(Word {
                query: s.rope().slice(word).to_string().into(),
                backward: key == '#',
                activation,
            })
        } else {
            None
        };
        let word = fresh.as_ref().or_else(|| {
            self.word_search
                .as_ref()
                .filter(|w| w.activation == activation)
        });
        let session = field.search_session();
        let backward = word.is_some_and(|w| w.backward) ^ (key == 'N');
        let ranges = if word.is_none() && field.search_text_is_current() {
            session.matcher.matched_ranges()
        } else {
            let (query, ignore_case, whole) = if let Some(word) = word {
                (word.query.as_ref(), false, true)
            } else {
                // Stale selection scopes must not silently expand to the full note.
                if session.query.is_empty()
                    || session.matcher.body_only()
                    || session.matcher.selection_scope().is_some()
                {
                    return Action::None;
                }
                (
                    session.query.as_str(),
                    session.case_insensitive,
                    session.is_whole_word(),
                )
            };
            let mut matcher = SearchMatcher::new();
            matcher.set_whole_word(whole);
            matcher.update_query(query, ignore_case);
            matcher.update(s.rope());
            matcher.matched_ranges()
        };
        let visible = &ranges[ranges.partition_point(|r| r.start < s.first())..];
        if visible.is_empty() {
            return Action::None;
        }
        let (index, wrapped) = if backward {
            let before = visible.partition_point(|r| r.start < origin);
            (
                (before + visible.len() - count % visible.len()) % visible.len(),
                count > before,
            )
        } else {
            let next = visible.partition_point(|r| r.start <= origin);
            (
                (next + count - 1) % visible.len(),
                next + count > visible.len(),
            )
        };
        let target = visible[index].start;
        if s.step(s.step(target, true), false) != target {
            return Action::None;
        }
        if op.is_some() && (wrapped || target == head) {
            return Action::None;
        }
        if let Some(word) = fresh {
            self.word_search = Some(word);
        }
        if let Some(op) = op {
            return self.operate(s, op, head.min(target)..head.max(target), false);
        }
        if let Some((anchor, _, lines)) = self.visual {
            self.select(s, anchor, target, lines)
        } else {
            cursor(target)
        }
    }
}
