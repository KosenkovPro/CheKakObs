use super::*;
use crate::{
    menu::{ContextMenuExt, PopupMenuItem},
    tooltip::Tooltip,
};
use gpui::{AnyElement, Role, StatefulInteractiveElement as _};
use std::rc::Rc;

#[derive(Clone, Copy)]
enum Action {
    Reveal,
    Jump(usize),
    Select(bool),
}

#[derive(Clone)]
struct Results {
    revision: u64,
    hits: Rc<Vec<Range<usize>>>,
    current: Option<usize>,
}

impl<M: crate::input::overlay::OverlayMode> SearchPanel<M> {
    fn apply_counter(
        &self,
        results: &Results,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.search_input.read(cx).is_composing() || self.replace_input.read(cx).is_composing() {
            return;
        }
        let _ = self.editor.update(cx, |field, cx| {
            let session = field.search_session();
            if !session.open
                || field.is_composing()
                || field.search_activation_revision() != results.revision
                || session.matcher.current() != results.current
                || !Rc::ptr_eq(&session.matcher.matched_ranges(), &results.hits)
                || !field.search_text_is_current()
            {
                return;
            }
            match action {
                Action::Reveal => field.reveal_current_search_match(cx),
                Action::Jump(i) => field.reveal_search_from(results.hits[i].start, cx),
                Action::Select(all) => {
                    field.select_search_matches(all, &results.hits, w, cx);
                }
            }
        });
    }

    pub(super) fn match_counter(&self, cx: &mut Context<Self>) -> AnyElement {
        let matcher = &self.session.matcher;
        let label = Label::new(matcher.label()).text_left().min_w_16();
        if matcher.is_empty() || !self.session.open {
            return label
                .text_color(cx.theme().muted_foreground)
                .into_any_element();
        }
        let Ok((revision, single, all)) = self.editor.read_with(cx, |field, _| {
            (
                field.search_activation_revision(),
                field.search_selection_available(false),
                field.search_selection_available(true),
            )
        }) else {
            return label.into_any_element();
        };
        let results = Results {
            revision,
            hits: matcher.matched_ranges(),
            current: matcher.current(),
        };
        let click = results.clone();
        let host = cx.weak_entity();
        let hint = format!("{} · {}", t!("Input.Reveal Match"), matcher.label());
        let n = matcher.len();
        div()
            .id("match-counter")
            .role(Role::Button)
            .aria_label(hint.clone())
            .rounded_md()
            .cursor_pointer()
            .hover(|d| d.bg(cx.theme().muted))
            .child(label)
            .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
            .on_click(cx.listener(move |panel, _, w, cx| {
                panel.apply_counter(&click, Action::Reveal, w, cx)
            }))
            .context_menu(move |mut menu, _, _| {
                for (title, action, enabled) in [
                    (
                        format!("{} · 1", t!("Input.First Match")),
                        Action::Jump(0),
                        true,
                    ),
                    (
                        format!("{} · {n}", t!("Input.Last Match")),
                        Action::Jump(n - 1),
                        true,
                    ),
                    (
                        t!("Input.Select Current Match").into_owned(),
                        Action::Select(false),
                        single,
                    ),
                    (
                        t!("Input.Select All Matches").into_owned(),
                        Action::Select(true),
                        all,
                    ),
                ] {
                    let host = host.clone();
                    let results = results.clone();
                    menu = menu.item(PopupMenuItem::new(title).disabled(!enabled).on_click(
                        move |_, w, cx| {
                            let _ = host.update(cx, |panel, cx| {
                                panel.apply_counter(&results, action, w, cx)
                            });
                        },
                    ));
                }
                menu
            })
            .into_any_element()
    }
}
