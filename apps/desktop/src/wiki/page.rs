use super::*;
use std::ops::Range;

pub(super) fn capacity(w: &Window) -> usize {
    let rows = ((f32::from(w.viewport_size().height) - 54.) / 49.).floor() as usize;
    rows.clamp(1, PAGE)
}

impl Popup {
    pub(super) fn enter_in_editor(&self) -> bool {
        self.query.is_tag()
            && self.at == self.query.range.end
            && self.list.choices.get(self.selected).is_some_and(|choice| {
                self.source
                    .slice(self.query.range.clone())
                    .to_string()
                    .to_lowercase()
                    == choice.link.to_lowercase()
            })
    }

    pub(super) fn highlight(&mut self, index: usize) {
        self.navigated = true;
        self.wheel = 0.;
        if self.selected != index {
            self.selected = index;
            self.stamp = Arc::new(());
            self.serial = next_serial();
        }
    }

    pub(super) fn visible(&self, page: usize) -> Range<usize> {
        let start = self.selected / page * page;
        start..(start + page).min(self.list.choices.len())
    }

    pub(super) fn turn(&mut self, forward: bool, page: usize) -> bool {
        let visible = self.visible(page);
        if (forward && visible.end >= self.list.choices.len()) || (!forward && visible.start == 0) {
            return false;
        }
        let index = if forward {
            (self.selected + page).min(self.list.choices.len() - 1)
        } else {
            self.selected - page
        };
        self.highlight(index);
        true
    }
}

pub(crate) enum Motion {
    Page(bool),
    Wheel(f32),
}

impl Desk {
    pub(crate) fn scroll_wiki(
        &mut self,
        motion: Motion,
        stamp: &Arc<()>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = self.wiki_owner(w);
        if !self
            .wiki
            .popup_in(owner)
            .is_some_and(|p| Arc::ptr_eq(&p.stamp, stamp) && p.current(self, w, cx))
        {
            return;
        }
        let Some(p) = self.wiki.slot(owner).as_mut() else {
            return;
        };
        let forward = match motion {
            Motion::Page(forward) => forward,
            Motion::Wheel(delta) => {
                if p.wheel.signum() != delta.signum() {
                    p.wheel = 0.;
                }
                p.wheel += delta;
                if p.wheel.abs() < 48. {
                    return;
                }
                p.wheel < 0.
            }
        };
        p.wheel = 0.;
        if p.turn(forward, capacity(w)) {
            cx.notify();
        }
    }
}

pub(super) struct Caption {
    pub detail: String,
    pub title_marks: Vec<Range<usize>>,
    pub detail_marks: Vec<Range<usize>>,
}
impl Caption {
    pub fn new(c: &vault::suggest::Choice, q: &Query, lang: vault::UiLanguage) -> Self {
        let mut detail = if let Some(count) = c.tag_count {
            super::tag_detail(
                lang,
                count,
                c.tag_draft_count,
                c.tag_canvas_count,
                c.tag_canvas_draft_count,
            )
        } else {
            c.path.clone()
        };
        if c.base_view().is_some() {
            detail = format!(
                "{} · {detail}",
                lang.text("Представление базы", "Base view")
            );
        }
        if c.needs_id() {
            detail = format!(
                "{} · {detail}",
                lang.text("Добавить ID блока", "Add block ID")
            );
        }
        if let Some(rows) = &c.target_rows {
            let first = rows.start + 1;
            let lines = if first == rows.end {
                first.to_string()
            } else {
                format!("{first}–{}", rows.end)
            };
            detail = format!("{} {lines} · {detail}", lang.text("Стр.", "Ln"));
        }
        if c.draft_alias() || c.draft_fragment() {
            detail = format!("{} · {detail}", lang.text("Черновик", "Draft"));
        }
        let term = q.search_term().to_lowercase();
        let title_marks = if c.target_rows.is_some()
            && c.link
                .split_once('#')
                .is_some_and(|(_, part)| part.starts_with('^'))
        {
            vault::suggest::block_hit(&c.label, &vault::suggest::block_query(&term))
                .into_iter()
                .collect()
        } else {
            picker::literal_ranges(&c.label, &term)
        };
        let mut detail_marks = vec![];
        if c.tag_count.is_none() && !q.searches_fragments() {
            let prefix = detail.len() - c.path.len();
            detail_marks = picker::literal_ranges(&c.path, &term)
                .into_iter()
                .map(|r| prefix + r.start..prefix + r.end)
                .collect();
        }
        if c.excluded {
            detail.push_str(lang.text(" · исключено", " · excluded"));
        }
        Self {
            detail,
            title_marks,
            detail_marks,
        }
    }
    pub fn ranges(&self) -> serde_json::Value {
        let pairs =
            |marks: &[Range<usize>]| marks.iter().map(|r| [r.start, r.end]).collect::<Vec<_>>();
        serde_json::json!({"labelRanges":pairs(&self.title_marks),"detailRanges":pairs(&self.detail_marks)})
    }
}
