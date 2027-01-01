use super::*;
use std::ops::Range;

pub(crate) fn part_range(
    note: &vault::Footnote,
    part: &str,
    occurrence: Option<usize>,
) -> Option<Range<usize>> {
    match (part, occurrence) {
        ("body", None) if !note.missing_definition => Some(note.body.clone()),
        ("label", None) => note.label.clone(),
        ("reference", Some(j)) => Some(note.uses.get(j)?.1.clone()),
        ("definition", None) if !note.inline && !note.missing_definition => {
            let begin = note.label.as_ref()?.start.checked_sub(2)?;
            Some(begin..note.body.end)
        }
        ("marker", None) if note.inline => Some(note.uses.first()?.1.clone()),
        ("marker", None) => {
            // The label excludes the opening [^ and closing ]. This also
            // works for unused definitions and the first unresolved use.
            let label = note.label.as_ref()?;
            Some(label.start.checked_sub(2)?..label.end.checked_add(1)?)
        }
        _ => None,
    }
}

impl Desk {
    pub(crate) fn copy_footnote_range(
        &mut self,
        text: &Rope,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let value = text
            .try_slice(range)
            .map_err(|_| "Footnote changed")?
            .to_string();
        if value.is_empty() || value.contains('\0') {
            return Err("Cannot copy an empty footnote or text containing NUL");
        }
        self.search_panel.match_copy = None;
        cx.write_to_clipboard(ClipboardItem::new_string(value));
        Ok(serde_json::json!({"state":"copied"}))
    }
}

// Both the popup and the MCP description use the same commands and ranges.
enum Choice {
    Go,
    EditUse(usize),
    Use(usize),
    Duplicate(Option<usize>),
    Place(SearchPlace, Option<usize>),
    Copy(&'static str, Option<usize>),
    Separator,
}

struct Item {
    label: &'static str,
    choice: Choice,
    action: Option<Action>,
}

fn items(note: &vault::Footnote, occurrence: Option<usize>, lang: vault::UiLanguage) -> Vec<Item> {
    use Choice::*;
    let (row, span) = occurrence.map_or((note.row, note.body.clone()), |j| note.uses[j].clone());
    let mut items = Vec::new();
    let mut add = |label, choice, action| {
        items.push(Item {
            label,
            choice,
            action,
        })
    };
    if let Some(j) = occurrence {
        add(
            lang.text("Перейти к упоминанию", "Go to reference"),
            Use(j),
            Some(Action::Jump(row, span.clone(), false)),
        );
        if !note.missing_definition {
            add(
                lang.text("Перейти к тексту сноски", "Go to footnote text"),
                Go,
                Some(Action::Jump(note.row, note.body.clone(), true)),
            );
        }
    }
    let edit = if occurrence.is_some() || note.missing_definition {
        lang.text("Редактировать упоминание", "Edit reference")
    } else {
        lang.text("Редактировать сноску", "Edit footnote")
    };
    add(
        edit,
        occurrence.map_or(Go, EditUse),
        Some(Action::Jump(row, span.clone(), true)),
    );
    add(
        lang.text("Открыть в новой вкладке", "Open in new tab"),
        Duplicate(occurrence),
        Some(Action::Duplicate(row, span.clone())),
    );
    for (place, title) in [
        (
            SearchPlace::Split { down: false },
            lang.text("Открыть справа", "Open to the right"),
        ),
        (
            SearchPlace::Split { down: true },
            lang.text("Открыть снизу", "Open below"),
        ),
        (
            SearchPlace::Window,
            lang.text("Открыть в новом окне", "Open in new window"),
        ),
    ] {
        add(
            title,
            Place(place, occurrence),
            Some(Action::Place(row, span.clone(), place)),
        );
    }
    add("", Separator, None);
    let primary = if occurrence.is_some() {
        (
            "reference",
            occurrence,
            lang.text("Скопировать упоминание", "Copy reference"),
        )
    } else {
        (
            "marker",
            None,
            lang.text("Скопировать маркер сноски", "Copy footnote marker"),
        )
    };
    for (part, at, label) in [
        primary,
        (
            "label",
            None,
            lang.text("Скопировать имя сноски", "Copy footnote label"),
        ),
        (
            "body",
            None,
            lang.text("Скопировать текст сноски", "Copy footnote text"),
        ),
        (
            "definition",
            None,
            lang.text("Скопировать определение целиком", "Copy full definition"),
        ),
    ] {
        if let Some(range) = part_range(note, part, at).filter(|r| !r.is_empty()) {
            add(label, Copy(part, at), Some(Action::Copy(range)));
        }
    }
    items
}

pub(crate) fn describe_menu(
    note: &vault::Footnote,
    index: usize,
    occurrence: Option<usize>,
    lang: vault::UiLanguage,
) -> Vec<serde_json::Value> {
    use serde_json::json;
    items(note, occurrence, lang)
        .into_iter()
        .map(|item| {
            let (op, at, part) = match item.choice {
                Choice::Go => ("go", None, None),
                Choice::Use(j) => ("go", Some(j), None),
                Choice::EditUse(j) => ("editUse", Some(j), None),
                Choice::Duplicate(at) => ("duplicate", at, None),
                Choice::Place(place, at) => {
                    (crate::sidebar::link_menu::source_operation(place), at, None)
                }
                Choice::Copy(part, at) => ("copyResult", at, Some(part)),
                Choice::Separator => return json!({"kind":"separator"}),
            };
            let mut control = json!({"operation":op, "index":index, "panel":"footnotes"});
            if let Some(j) = at {
                control["occurrence"] = json!(j);
            }
            if let Some(part) = part {
                control["part"] = json!(part);
            }
            json!({"kind":"item","label":item.label,"control":control})
        })
        .collect()
}

pub(super) fn bind(
    button: Stateful<Div>,
    note: &vault::Footnote,
    occurrence: Option<usize>,
    lang: vault::UiLanguage,
    invoke: impl Fn(&mut Desk, Action, &mut Window, &mut Context<Desk>) + Clone + 'static,
    cx: &Context<Desk>,
) -> AnyElement {
    let desk = cx.weak_entity();
    let entries = items(note, occurrence, lang);
    button
        .context_menu(move |mut menu, _, _| {
            for entry in &entries {
                let Some(action) = entry.action.clone() else {
                    menu = menu.separator();
                    continue;
                };
                let invoke = invoke.clone();
                let desk = desk.clone();
                menu = menu.item(PopupMenuItem::new(entry.label).on_click(move |_, w, cx| {
                    let _ = desk.update(cx, |d, cx| invoke(d, action.clone(), w, cx));
                }));
            }
            menu
        })
        .into_any_element()
}
