use serde_json::{Value, json};

const PAGE_STEP: usize = 8;

pub(crate) fn group_rows(g: &vault::SearchGroup, closed: bool) -> usize {
    if closed { 1 } else { g.lines.len().max(1) }
}

// A folded group or a path-only match contributes one keyboard stop.
// An expanded group contributes only its loaded excerpts, not its heading.
pub(crate) struct Navigation<'a> {
    count: usize,
    selected: Option<usize>,
    group: Option<&'a vault::SearchGroup>,
    hit: Option<usize>,
    previous: Option<usize>,
    next: Option<usize>,
}

impl<'a> Navigation<'a> {
    pub fn new(
        results: &'a vault::Results,
        selected: Option<usize>,
        closed: impl Fn(&str) -> bool,
    ) -> Self {
        let mut nav = Self {
            count: 0,
            selected: None,
            group: None,
            hit: None,
            previous: None,
            next: None,
        };
        let mut previous = None;
        for g in &results.groups {
            let folded = closed(&g.path);
            let start = nav.count;
            nav.count += group_rows(g, folded);
            if let Some(i) = selected.filter(|i| (start..nav.count).contains(i)) {
                nav.selected = Some(i);
                nav.group = Some(g);
                nav.hit = (!folded && !g.lines.is_empty()).then(|| g.line_offset + (i - start));
                nav.previous = previous;
                nav.next = Some(nav.count);
            }
            previous = Some(start);
        }
        nav.next = nav.next.filter(|i| *i < nav.count);
        nav
    }

    pub fn destination(&self, direction: &str) -> Option<usize> {
        let last = self.count.checked_sub(1)?;
        let current = self.selected.unwrap_or(0);
        Some(match direction {
            "first" => 0,
            "last" => last,
            "up" => current.saturating_sub(1),
            "down" => self.selected.map_or(0, |i| (i + 1).min(last)),
            "pageUp" => current.saturating_sub(PAGE_STEP),
            "pageDown" => self.selected.map_or(0, |i| (i + PAGE_STEP).min(last)),
            "previousFile" => self.previous.unwrap_or(current),
            "nextFile" => self.next.unwrap_or(current),
            _ => return None,
        })
    }

    pub fn keyboard(&self, key: &str, ctrl: bool, shift: bool) -> Option<usize> {
        self.destination(match (key, ctrl, shift) {
            ("up", true, true) => "first",
            ("down", true, true) => "last",
            ("up", true, false) => "previousFile",
            ("down", true, false) => "nextFile",
            ("up", _, _) => "up",
            ("down", _, _) => "down",
            ("pageup", false, _) => "pageUp",
            ("pagedown", false, _) => "pageDown",
            _ => return None,
        })
    }

    pub fn describe(&self) -> Value {
        json!({
            "count":self.count, "cursor":self.selected, "pageStep":PAGE_STEP,
            "path":self.group.map(|g| &g.path), "hit":self.hit,
            "previousFile":self.previous, "nextFile":self.next
        })
    }
}
