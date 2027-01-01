use super::*;
use crate::{
    navigation::LinkOpen,
    search_panel::{SearchOpen, SearchPlace},
};

#[derive(Clone, Copy)]
pub(crate) enum Action {
    Follow(LinkOpen),
    Web(SearchOpen),
    Source(SearchOpen),
    Copy(&'static str),
}

pub(crate) fn source_operation(place: SearchPlace) -> &'static str {
    match place {
        SearchPlace::Split { down: false } => "sourceRight",
        SearchPlace::Split { down: true } => "sourceDown",
        SearchPlace::Window => "sourceWindow",
    }
}

pub(crate) fn source_place(operation: &str) -> Option<SearchPlace> {
    [
        SearchPlace::Split { down: false },
        SearchPlace::Split { down: true },
        SearchPlace::Window,
    ]
    .into_iter()
    .find(|&place| source_operation(place) == operation)
}

pub(crate) fn source_open(m: Modifiers) -> SearchOpen {
    if crate::hotkeys::primary(m) {
        SearchOpen::from_modifiers(m)
    } else {
        SearchOpen::Current
    }
}

pub(crate) fn internal_target(target: &str) -> bool {
    !vault::launch::is_uri(target) && vault::web::address(target).is_err()
}

impl Desk {
    pub(crate) fn outgoing_web_allowed(&self, target: &str) -> bool {
        self.workspace.web
            && self.enabled(&Cmd::Web)
            && vault::web::address(target).is_ok_and(|url| {
                vault::web::Filter::parse(&self.workspace.web_domains)
                    .is_ok_and(|filter| !filter.blocks(&url))
            })
    }
}

pub(crate) fn items(
    lang: vault::UiLanguage,
    internal: bool,
    web: bool,
    occurrence: bool,
) -> Vec<Option<(&'static str, Action)>> {
    let mut items = Vec::new();
    if occurrence {
        items.extend([
            Some((
                lang.text("Перейти к ссылке в тексте", "Go to link in source"),
                Action::Source(SearchOpen::Current),
            )),
            Some((
                lang.text("Показать в новой вкладке", "Show source in new tab"),
                Action::Source(SearchOpen::Duplicate),
            )),
            Some((
                lang.text("Показать источник справа", "Show source to the right"),
                Action::Source(SearchOpen::split(false)),
            )),
            Some((
                lang.text("Показать источник снизу", "Show source below"),
                Action::Source(SearchOpen::split(true)),
            )),
            Some((
                lang.text(
                    "Показать источник в новом окне",
                    "Show source in new window",
                ),
                Action::Source(SearchOpen::WINDOW),
            )),
            None,
        ]);
    }
    if web {
        items.extend([
            Some((
                lang.text(
                    "Открыть веб-страницу в новой вкладке",
                    "Open web page in new tab",
                ),
                Action::Web(SearchOpen::Duplicate),
            )),
            Some((
                lang.text("Открыть веб-страницу справа", "Open web page to the right"),
                Action::Web(SearchOpen::split(false)),
            )),
            Some((
                lang.text("Открыть веб-страницу снизу", "Open web page below"),
                Action::Web(SearchOpen::split(true)),
            )),
            Some((
                lang.text(
                    "Открыть веб-страницу в новом окне",
                    "Open web page in new window",
                ),
                Action::Web(SearchOpen::WINDOW),
            )),
            None,
        ]);
    } else if internal {
        items.extend([
            Some((
                lang.text("Открыть ссылку", "Open link"),
                Action::Follow(LinkOpen::Current),
            )),
            Some((
                lang.text("Открыть в новой вкладке", "Open in new tab"),
                Action::Follow(LinkOpen::Beside),
            )),
            Some((
                lang.text("Открыть справа", "Open to the right"),
                Action::Follow(LinkOpen::Split),
            )),
            Some((
                lang.text("Открыть снизу", "Open below"),
                Action::Follow(LinkOpen::Below),
            )),
            Some((
                lang.text("Открыть в новом окне", "Open in new window"),
                Action::Follow(LinkOpen::Window),
            )),
            None,
        ]);
    }
    items.push(Some((
        lang.text("Скопировать адрес ссылки", "Copy link target"),
        Action::Copy("target"),
    )));
    items.push(Some((
        lang.text("Скопировать подпись", "Copy link label"),
        Action::Copy("label"),
    )));
    if occurrence {
        items.push(Some((
            lang.text("Скопировать разметку ссылки", "Copy link markup"),
            Action::Copy("fullMatch"),
        )));
    }
    items
}

pub(crate) fn source_hint(button: Stateful<Div>, lang: vault::UiLanguage) -> Stateful<Div> {
    let hint = if cfg!(target_os = "macos") {
        lang.text(
            "Источник · ⌘ вкладка, ⌘⌥ справа, ⇧⌘⌥ снизу, ⇧⌘ окно",
            "Source · ⌘ tab, ⌘⌥ right, ⇧⌘⌥ below, ⇧⌘ window",
        )
    } else {
        lang.text(
            "Источник · Ctrl вкладка, Ctrl+Alt справа, Ctrl+Alt+Shift снизу, Ctrl+Shift окно",
            "Source · Ctrl tab, Ctrl+Alt right, Ctrl+Alt+Shift below, Ctrl+Shift window",
        )
    };
    button.tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint).build(w, cx))
}

// Suggestions have a resolved vault path and an unlinked span. Neither is
// Markdown link syntax, so don't offer copy-link or external-link commands.
pub(crate) fn suggestion_menu(
    button: Stateful<Div>,
    lang: vault::UiLanguage,
    source: bool,
    invoke: impl Fn(SearchOpen, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let invoke = std::rc::Rc::new(invoke);
    button
        .when(source, |b| source_hint(b, lang))
        .context_menu(move |mut menu, _, _| {
            for (label, action) in items(lang, !source, false, source).into_iter().flatten() {
                let (label, opening) = match action {
                    Action::Source(SearchOpen::Current) => (
                        lang.text("Перейти к упоминанию", "Go to mention"),
                        SearchOpen::Current,
                    ),
                    Action::Source(opening) => (label, opening),
                    Action::Follow(LinkOpen::Current) => (
                        lang.text("Открыть заметку", "Open note"),
                        SearchOpen::Current,
                    ),
                    Action::Follow(LinkOpen::Beside) => (label, SearchOpen::Duplicate),
                    Action::Follow(LinkOpen::Split) => (label, SearchOpen::split(false)),
                    Action::Follow(LinkOpen::Below) => (label, SearchOpen::split(true)),
                    Action::Follow(LinkOpen::Window) => (label, SearchOpen::WINDOW),
                    Action::Copy(_) | Action::Web(_) => continue,
                };
                let invoke = invoke.clone();
                menu = menu.item(
                    PopupMenuItem::new(label).on_click(move |_, w, cx| invoke(opening, w, cx)),
                );
            }
            menu
        })
        .into_any_element()
}

pub(crate) fn menu(
    button: Stateful<Div>,
    lang: vault::UiLanguage,
    link: &vault::Outgoing,
    source: (WeakEntity<Desk>, String),
    occurrence: bool,
    invoke: impl Fn(Action, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let internal = internal_target(&link.target);
    let invoke = std::rc::Rc::new(invoke);
    let target = link.target.clone();
    button
        .when(occurrence, |button| source_hint(button, lang))
        .context_menu(move |mut menu, _, cx| {
            let (places, web) = source
                .0
                .read_with(cx, |d, _| {
                    (
                        d.link_places(&source.1, &target),
                        d.outgoing_web_allowed(&target),
                    )
                })
                .unwrap_or_default();
            for entry in items(lang, internal, web, occurrence) {
                if let Some((label, action)) = entry {
                    if let Action::Follow(mode) = action
                        && !places.allows(mode)
                    {
                        continue;
                    }
                    let invoke = invoke.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label).on_click(move |_, w, cx| invoke(action, w, cx)),
                    );
                } else {
                    menu = menu.separator();
                }
            }
            menu
        })
        .into_any_element()
}

pub(crate) fn copy(
    link: &vault::Outgoing,
    text: &str,
    occurrence: Option<usize>,
    part: &str,
    cx: &mut App,
) -> Option<()> {
    let value = match part {
        "target" => &link.target[..],
        "label" => &link.label[..],
        "fullMatch" => link.spelling(text, occurrence?)?,
        _ => return None,
    };
    if value.is_empty() || value.contains('\0') {
        return None;
    }
    cx.write_to_clipboard(ClipboardItem::new_string(value.to_owned()));
    Some(())
}
