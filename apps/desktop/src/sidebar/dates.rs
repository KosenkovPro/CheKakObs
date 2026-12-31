use super::*;

#[derive(Default)]
pub(crate) struct HistoryDates {
    pub rows: Vec<vault::SnapshotDay>,
    pub open: bool,
}

impl HistoryDates {
    pub(crate) fn load(
        v: &Vault,
        path: &str,
        query: vault::HistoryQuery,
        cancelled: impl Fn() -> bool,
    ) -> vault::Result<(Vec<Snapshot>, bool, Self)> {
        let (items, pending) = v.history_state(path, query, &cancelled)?;
        let mut dates = Self::default();
        if query == vault::HistoryQuery::All {
            dates.rows = Snapshot::local_days(&items, cancelled)?;
        }
        Ok((items, pending, dates))
    }
}
impl Desk {
    pub(crate) fn history_day(&mut self, index: Option<usize>) -> bool {
        let dates = &mut self.sidebar.history_dates;
        if self.sidebar.history_request.is_some()
            || self.sidebar.cleanup.is_some()
            || self.review.is_some()
            || dates.rows.len() < 2
        {
            return false;
        }
        if let Some(index) = index {
            let Some(day) = dates.rows.get(index).filter(|_| dates.open) else {
                return false;
            };
            self.sidebar
                .history_scroll
                .scroll_to_item(day.first, ScrollStrategy::Top);
            self.sidebar
                .date_scroll
                .scroll_to_item(index, ScrollStrategy::Nearest);
        }
        dates.open = !dates.open;
        true
    }

    pub(super) fn date_button(
        &self,
        index: Option<usize>,
        label: String,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let stamp = Arc::downgrade(&self.sidebar.history_stamp);
        let open = self.sidebar.history_dates.open;
        let hover = self.selected();
        div()
            .id(("history-date", index.map_or(0, |i| i + 1)))
            .h(px(32.))
            .flex()
            .items_center()
            .rounded_md()
            .px_2()
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .when(index.is_some(), |d| d.w_full())
            .child(label)
            .on_click(cx.listener(move |s, _, _, cx| {
                cx.stop_propagation();
                if stamp.ptr_eq(&Arc::downgrade(&s.sidebar.history_stamp))
                    && open == s.sidebar.history_dates.open
                    && s.history_day(index)
                {
                    cx.notify();
                }
            }))
    }

    pub(super) fn history_dates_view(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let lang = self.appearance.language;
        let dates = &self.sidebar.history_dates;
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.date_button(
                None,
                lang.text("← К версиям", "← Back to versions").into(),
                cx,
            ))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .text_sm()
                    .child(lang.text("Перейти к дате · местное время", "Go to date · Local time")),
            )
            .child(
                uniform_list(
                    "history-days",
                    dates.rows.len(),
                    cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter_map(|i| {
                                let day = s.sidebar.history_dates.rows.get(i)?;
                                Some(s.date_button(
                                    Some(i),
                                    format!(
                                        "{}  ·  {} {}",
                                        day.date,
                                        lang.text("версий", "versions"),
                                        day.count
                                    ),
                                    cx,
                                ))
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.sidebar.date_scroll)
                .flex_1()
                .min_h_0()
                .w_full(),
            )
    }
}
