use super::*;
use crate::navigation::LinkOpen;

#[derive(Clone, Copy)]
pub(crate) enum Action {
    Follow(LinkOpen),
    Source(bool),
    Copy(&'static str),
}

pub(crate) fn internal_target(target: &str) -> bool {
    !vault::launch::is_uri(target) && vault::web::address(target).is_err()
}

pub(crate) fn items(
    lang: vault::UiLanguage,
    internal: bool,
    occurrence: bool,
) -> Vec<Option<(&'static str, Action)>> {
    let mut items = Vec::new();
    if occurrence {
        items.extend([
            Some((
                lang.text("Перейти к ссылке в тексте", "Go to link in source"),
                Action::Source(false),
            )),
            Some((
                lang.text("Показать в новой вкладке", "Show source in new tab"),
                Action::Source(true),
            )),
            None,
        ]);
    }
    if internal {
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
        .context_menu(move |mut menu, _, cx| {
            let places = source
                .0
                .read_with(cx, |d, _| d.link_places(&source.1, &target))
                .unwrap_or_default();
            for entry in items(lang, internal, occurrence) {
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
