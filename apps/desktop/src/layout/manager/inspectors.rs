use super::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Owner {
    Main,
    Editor(usize),
    Blank(usize),
}

#[derive(PartialEq)]
pub(super) struct Inspector {
    owner: Owner,
    section: &'static str,
    state: Value,
    label: String,
    changed: Vec<String>,
}

fn tab(key: &str, l: vault::UiLanguage) -> &'static str {
    match key {
        "properties" => l.text("Свойства", "Properties"),
        "catalog" => l.text("Все свойства", "All properties"),
        "outline" => l.text("Структура", "Outline"),
        "backlinks" => l.text("Обратные ссылки", "Backlinks"),
        "mentions" => l.text("Без ссылки", "Unlinked mentions"),
        "outgoing" => l.text("Исходящие ссылки", "Outgoing links"),
        "tags" => l.text("Теги", "Tags"),
        "footnotes" => l.text("Сноски", "Footnotes"),
        "history" => l.text("История версий", "Version history"),
        "search" => l.text("Поиск", "Search"),
        "files" => l.text("Проводник", "Files"),
        "bookmarks" => l.text("Закладки", "Bookmarks"),
        "navigation" => l.text("Навигация", "Navigation"),
        "panel" => l.text("Инспектор", "Inspector"),
        _ => l.text("По умолчанию", "Default"),
    }
}

fn order(count: bool, reverse: bool, l: vault::UiLanguage) -> &'static str {
    match (count, reverse) {
        (false, false) => l.text("Имя ↑", "Name ↑"),
        (false, true) => l.text("Имя ↓", "Name ↓"),
        (true, false) => l.text("Частота ↓", "Frequency ↓"),
        (true, true) => l.text("Частота ↑", "Frequency ↑"),
    }
}

impl Inspector {
    pub(super) fn record(&self) -> Value {
        let (window, leader, blank) = match self.owner {
            Owner::Main => ("main", None, None),
            Owner::Editor(i) => ("editor", Some(i), None),
            Owner::Blank(i) => ("blank", None, Some(i)),
        };
        json!({"kind":"inspector","window":window,"leaderTab":leader,"blankWindow":blank,
            "section":self.section,"state":self.state,"changedFields":self.changed})
    }

    pub(super) fn caption(&self, l: vault::UiLanguage) -> String {
        let window = match self.owner {
            Owner::Main => l.text("Главное окно", "Main window").to_owned(),
            Owner::Editor(i) => format!("{} {i}", l.text("Окно вкладки", "Tab window")),
            Owner::Blank(i) => format!("{} {i}", l.text("Пустое окно", "Blank window")),
        };
        format!("{window} · {} · {}", tab(self.section, l), self.label)
    }
}

fn preview_text(s: &str) -> String {
    let mut chars = s.chars();
    let mut text = chars.by_ref().take(80).collect::<String>();
    if chars.next().is_some() {
        text.push('…');
    }
    text
}

fn explorer(
    owner: Owner,
    file_order: Option<vault::TreeOrder>,
    follow_file: Option<bool>,
    l: vault::UiLanguage,
) -> Option<Inspector> {
    let mut labels = Vec::new();
    if let Some(order) = file_order {
        labels.push(order.label_in(l));
    }
    if let Some(follow) = follow_file {
        labels.push(if follow {
            l.text("Автопоказ включён", "Auto-reveal on")
        } else {
            l.text("Автопоказ выключен", "Auto-reveal off")
        });
    }
    (!labels.is_empty()).then(|| Inspector {
        owner,
        section: "files",
        state: json!({"order":file_order,"followActive":follow_file}),
        label: labels.join(" · "),
        changed: Vec::new(),
    })
}

fn search_display(
    owner: Owner,
    display: vault::LayoutSearch,
    l: vault::UiLanguage,
) -> Option<Inspector> {
    if display.inherited() {
        return None;
    }
    let mut labels = Vec::new();
    if let Some(order) = display.order {
        labels.push(order.label_in(l).to_owned());
    }
    for (name, value) in [
        (l.text("Объяснение", "Explain"), display.explain),
        (l.text("Сворачивание", "Collapse"), display.collapsed),
        (l.text("Контекст", "Extra context"), display.extended),
    ] {
        if let Some(enabled) = value {
            labels.push(format!(
                "{} {}",
                name,
                if enabled {
                    l.text("вкл.", "on")
                } else {
                    l.text("выкл.", "off")
                }
            ));
        }
    }
    Some(Inspector {
        owner,
        section: "search",
        state: json!(display),
        label: labels.join(" · "),
        changed: Vec::new(),
    })
}

pub(super) fn rows(data: &Layout, l: vault::UiLanguage) -> Vec<Inspector> {
    let mut out = Vec::new();
    let main = &data.main_panel;
    out.extend(search_display(Owner::Main, main.search_display, l));
    out.extend(explorer(Owner::Main, main.file_order, main.follow_file, l));
    let navigation = data
        .window_searches
        .iter()
        .map(|(&i, nav)| (Owner::Editor(i + 1), nav))
        .chain(
            data.blank_windows
                .iter()
                .enumerate()
                .filter_map(|(i, w)| Some((Owner::Blank(i + 1), w.search.as_ref()?))),
        );
    for (owner, nav) in navigation {
        out.extend(search_display(owner, nav.search_display, l));
        out.extend(explorer(owner, nav.file_order, nav.follow_file, l));
        let active = nav.navigation_key();
        if active.is_none() && nav.width.is_none() {
            continue;
        }
        let visible = nav.files_visible || nav.bookmarks_visible || nav.visible;
        let mut label = tab(active.unwrap_or_default(), l).to_owned();
        if !visible {
            label.push_str(l.text(" · скрыта", " · hidden"));
        }
        if let Some(px) = nav.width {
            label.push_str(&format!(" · {px} px"));
        }
        out.push(Inspector {
            owner,
            section: "navigation",
            state: json!({"active":active,"visible":visible,"width":nav.width}),
            label,
            changed: Vec::new(),
        });
    }
    let windows = std::iter::once((Owner::Main, None))
        .chain(
            data.window_panels
                .iter()
                .map(|(&i, p)| (Owner::Editor(i + 1), Some(p))),
        )
        .chain(
            data.blank_windows
                .iter()
                .enumerate()
                .filter_map(|(i, w)| Some((Owner::Blank(i + 1), Some(w.panel.as_ref()?)))),
        );
    for (owner, p) in windows {
        let mut push = |section, state, label| {
            out.push(Inspector {
                owner,
                section,
                state,
                label,
                changed: Vec::new(),
            })
        };
        let active = p.map_or(data.right_tab, |p| Some(p.kind));
        let companion = p.map_or(main.companion, |p| p.companion);
        let visible = p.map_or(data.right, |p| p.visible);
        let width = p.map_or(Some(data.widths[1]), |p| p.width);
        let percent = p.map_or(data.navigation_percent, |p| p.navigation_percent);
        let pin = p.and_then(|p| p.target(p.kind)).map(String::as_str);
        let docked = p.map(|p| &p.docked);
        let title = |t| tab(json!(t).as_str().unwrap_or_default(), l);
        let mut label = title(active).to_owned();
        if let Some(other) = companion {
            label.push_str(&format!(" + {}", title(Some(other))));
        }
        if !visible {
            label.push_str(l.text(" · скрыт", " · hidden"));
        }
        if let Some(px) = width {
            label.push_str(&format!(" · {px} px"));
        }
        if let Some(ratio) = percent {
            label.push_str(&format!(" · {ratio}%"));
        }
        if let Some(keys) = docked {
            for key in keys {
                label.push_str(&format!(" · {}", tab(key, l)));
            }
        }
        if let Some(path) = pin {
            label.push_str(&format!(" · 📌 {}", preview_text(path)));
        }
        push(
            "panel",
            json!({"active":active,"companion":companion,"visible":visible,"width":width,
            "navigationPercent":percent,"pin":pin,"pins":p.map(|p| &p.pins),"docked":docked}),
            label,
        );

        let (catalog, count, reverse, query, position) = match p {
            Some(p) => (
                p.catalog_active,
                p.catalog_by_count,
                p.catalog_reverse,
                &p.catalog_filter,
                &p.catalog_position,
            ),
            None => (
                main.catalog_active,
                main.catalog_by_count,
                main.catalog_reverse,
                &main.catalog_filter,
                &main.catalog_position,
            ),
        };
        let mut label = order(count, reverse, l).to_owned();
        if catalog {
            label.push_str(l.text(" · выбран", " · selected"));
        }
        if !query.is_empty() {
            label.push_str(&format!(" · «{}»", preview_text(query)));
        }
        if let Some(pos) = position {
            label.push_str(&format!(
                " · {} {} · {} px",
                l.text("Начало", "Start"),
                pos.page_start + 1,
                pos.scroll_y
            ));
            if pos.selected.is_some() || pos.unused.is_some() {
                label.push_str(l.text(" · выделение", " · selection"));
            }
            if pos.expanded.is_some() {
                label.push_str(l.text(" · раскрыто", " · expanded"));
            }
        }
        push(
            "catalog",
            json!({"active":catalog,"order":if count{"count"}else{"name"},
            "reverse":reverse,"query":query,"position":position}),
            label,
        );

        let tags = p.map_or(&main.tags, |p| &p.tags);
        if let Some(t) = tags {
            let mode = if t.tree {
                l.text("Дерево", "Tree")
            } else {
                l.text("Список", "List")
            };
            let mut label = format!(
                "{mode} · {} · {} {} · {} {}",
                order(t.frequency, t.reverse, l),
                l.text("Лимит", "Limit"),
                t.limit,
                l.text("Свёрнуто", "Collapsed"),
                t.collapsed.len()
            );
            if let Some(f) = &t.filtered {
                label.push_str(&format!(" · «{}»", preview_text(&f.query)));
            }
            if let Some(pos) = t
                .filtered
                .as_ref()
                .and_then(|f| f.position.as_ref())
                .or(t.position.as_ref())
            {
                if let Some(tag) = &pos.cursor {
                    label.push_str(&format!(" · {}", preview_text(tag)));
                }
                label.push_str(&format!(" · {} px", pos.scroll_y));
            }
            push("tags", json!(t), label);
        }
        let (back, show_back, opts, mentions, show_mentions, mopts) = match p {
            Some(p) => (
                &p.backlinks,
                p.show_filter,
                &p.backlink_options,
                &p.mention_filter,
                p.show_mention_filter,
                &p.mention_options,
            ),
            None => (
                &main.backlinks,
                main.show_filter,
                &main.backlink_options,
                &main.mention_filter,
                main.show_mention_filter,
                &main.mention_options,
            ),
        };
        let linked_pin = p.map_or(data.link_pin.as_ref(), |p| {
            p.target(vault::RightTab::Backlinks)
        });
        for (section, filter, shown, options) in [
            ("backlinks", back, show_back, Some(opts)),
            ("mentions", mentions, show_mentions, mopts.as_ref()),
        ] {
            let mut label = if shown {
                l.text("Фильтр открыт", "Filter visible")
            } else {
                l.text("Фильтр скрыт", "Filter hidden")
            }
            .to_owned();
            if !filter.is_empty() {
                label.push_str(&format!(" · «{}»", preview_text(filter)));
            }
            if let Some(o) = options {
                label.push_str(&format!(" · {}", o.order.label_in(l)));
                if o.expanded {
                    label.push_str(l.text(" · контекст", " · context"));
                }
                if o.collapsed {
                    label.push_str(l.text(" · свёрнуто", " · collapsed"));
                }
                for (i, folded) in o.folded.iter().enumerate() {
                    if *folded {
                        label.push_str(&format!(" · {} {} ▸", l.text("Раздел", "Section"), i + 1));
                    }
                }
            }
            if let Some(path) = linked_pin {
                label.push_str(&format!(" · 📌 {}", preview_text(path)));
            }
            push(
                section,
                json!({"query":filter,"showFilter":shown,"options":options,"pin":linked_pin}),
                label,
            );
        }
        let (folded, position, suggestion) = match p {
            Some(p) => (
                p.outgoing_folded,
                &p.outgoing_position,
                &p.suggestion_position,
            ),
            None => (
                main.outgoing_folded,
                &main.outgoing_position,
                &main.suggestion_position,
            ),
        };
        let query = p.map_or(&main.outgoing, |p| &p.filters[1]);
        let mut label = if folded {
            l.text("Свёрнуто", "Collapsed")
        } else {
            l.text("Раскрыто", "Expanded")
        }
        .to_owned();
        if !query.is_empty() {
            label.push_str(&format!(" · «{}»", preview_text(query)));
        }
        if let Some(pos) = position {
            label.push_str(&format!(
                " · {} {} · {} px",
                l.text("Начало", "Start"),
                pos.start + 1,
                pos.scroll_y
            ));
        }
        if let Some(s) = suggestion {
            label.push_str(if s.folded {
                l.text(" · Подсказки ▸", " · Suggestions ▸")
            } else {
                l.text(" · Подсказки ▾", " · Suggestions ▾")
            });
        }
        let outgoing_pin = p.map_or(data.outgoing_target(), |p| {
            p.target(vault::RightTab::Outgoing)
        });
        if let Some(path) = outgoing_pin {
            label.push_str(&format!(" · 📌 {}", preview_text(path)));
        }
        push(
            "outgoing",
            json!({"query":query,"folded":folded,"position":position,"suggestion":suggestion,"pin":outgoing_pin}),
            label,
        );
        for (section, kind, i, main_filter, main_pin) in [
            (
                "properties",
                vault::RightTab::Properties,
                3,
                main.properties.as_str(),
                &data.property_pin,
            ),
            (
                "footnotes",
                vault::RightTab::Footnotes,
                2,
                main.footnotes.as_str(),
                &data.footnote_pin,
            ),
            (
                "outline",
                vault::RightTab::Outline,
                0,
                "",
                &data.outline_pin,
            ),
        ] {
            let filter = p.map_or(main_filter, |p| p.filters[i].as_str());
            let pin = p.map_or(main_pin.as_ref(), |p| p.target(kind));
            let outline = p
                .filter(|_| section == "outline")
                .and_then(|p| p.outline.as_ref());
            if filter.is_empty() && pin.is_none() && outline.is_none() {
                continue;
            }
            let mut label = String::new();
            if !filter.is_empty() {
                label.push_str(&format!("«{}» ", preview_text(filter)));
            }
            if let Some(path) = pin {
                label.push_str(&format!("📌 {}", preview_text(path)));
            }
            if let Some(o) = outline {
                label.push_str(&format!(
                    "{} · {} {} · {} px",
                    preview_text(&o.path),
                    l.text("Свёрнуто", "Collapsed"),
                    o.folded.len(),
                    o.scroll_y
                ));
                if o.follow_paused {
                    label.push_str(l.text(" · слежение приостановлено", " · following paused"));
                }
            }
            push(
                section,
                json!({"query":filter,"pin":pin,"outline":outline}),
                label,
            );
        }
    }
    out
}

pub(super) fn differences(
    before: &Layout,
    after: &Layout,
    l: vault::UiLanguage,
) -> Vec<preview::Change> {
    let mut old = rows(before, l)
        .into_iter()
        .map(|r| ((r.owner, r.section), r))
        .collect::<BTreeMap<_, _>>();
    let mut changes = Vec::new();
    let mut emit = |added, state| {
        changes.push(preview::Change::Inspector {
            added,
            state: Box::new(state),
        })
    };
    for mut row in rows(after, l) {
        if let Some(mut prev) = old.remove(&(row.owner, row.section)) {
            if prev == row {
                continue;
            }
            // Some saved choices are opaque anchors, or differ beyond the visible preview.
            let fields = |value: &Value| {
                value
                    .as_object()
                    .map(|obj| obj.keys().cloned().collect::<Vec<_>>())
                    .unwrap_or_default()
            };
            row.changed = fields(&prev.state)
                .into_iter()
                .chain(fields(&row.state))
                .filter(|key| prev.state.get(key) != row.state.get(key))
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect();
            prev.changed = row.changed.clone();
            if prev.label == row.label {
                let names = row
                    .changed
                    .iter()
                    .map(|k| match k.as_str() {
                        "position" => l.text("позиция и выделение", "position and selection"),
                        "suggestion" => l.text("подсказки", "suggestions"),
                        "query" | "filtered" => l.text("фильтр", "filter"),
                        "pin" => l.text("закрепление", "pin"),
                        "collapsed" => l.text("свёрнутые теги", "collapsed tags"),
                        "controls_scroll_y" => l.text("прокрутка панели", "panel scroll"),
                        "outline" => l.text("состояние структуры", "outline state"),
                        "options" => l.text("параметры списка", "list options"),
                        _ => l.text("настройки панели", "panel settings"),
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                row.label = format!(
                    "{} · {names} · {}",
                    l.text("Изменено", "Changed"),
                    row.label
                );
            }
            emit(false, prev);
        }
        emit(true, row);
    }
    for prev in old.into_values() {
        emit(false, prev);
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inspector_diff_keeps_complete_filters_and_detects_reverse_sort() {
        let lang = vault::UiLanguage::En;
        let mut old = Layout::default();
        old.main_panel.catalog_filter = "я".repeat(90);
        let mut new = old.clone();
        assert!(differences(&old, &new, lang).is_empty());
        new.main_panel.catalog_filter.push('x');
        let delta = differences(&old, &new, lang);
        assert_eq!(delta.len(), 2);
        let preview::Change::Inspector { added: true, state } = &delta[1] else {
            panic!()
        };
        assert_eq!(
            state.record()["state"]["query"],
            new.main_panel.catalog_filter
        );
        assert_eq!(state.record()["changedFields"], json!(["query"]));
        assert!(state.caption(lang).contains("Changed"));
        new.main_panel.catalog_reverse = true;
        let changes = differences(&old, &new, lang);
        let preview::Change::Inspector { added: true, state } = &changes[1] else {
            panic!()
        };
        assert_eq!(state.record()["changedFields"], json!(["query", "reverse"]));
        assert_eq!(state.record()["window"], "main");
    }
}
