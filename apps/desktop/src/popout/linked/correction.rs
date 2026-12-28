use super::*;
use gpui_component::{
    input::{self, Rope},
    native_menu::NativeMenu,
};
use ropey::extra::esoterica::ropes_are_instances;
use std::{ops::Range, sync::Arc};

#[derive(PartialEq)]
struct Choice {
    editor: EntityId,
    source: Rope,
    range: Range<usize>,
    replacement: SharedString,
}

#[derive(gpui::Action, Clone, PartialEq, Default)]
#[action(no_json, no_register)]
pub(crate) struct Correction(Option<Arc<Choice>>);

struct Writer {
    id: EntityId,
    revision: String,
    path: String,
}

impl Correction {
    pub(crate) fn append(
        mut menu: NativeMenu,
        editor: &Entity<EditorState>,
        lang: vault::UiLanguage,
        cx: &App,
    ) -> NativeMenu {
        let field = editor.read(cx);
        if field.is_composing() || field.context_menu_capabilities().is_masked() {
            return menu;
        }
        let Some(item) = field.context_menu_misspelling(cx) else {
            return menu;
        };
        menu = menu.separator();
        for replacement in item.guesses {
            let action = Self(Some(Arc::new(Choice {
                editor: editor.entity_id(),
                source: field.committed_text().clone(),
                range: item.range.clone(),
                replacement: replacement.clone(),
            })));
            menu = menu.menu(replacement, Box::new(action));
        }
        menu.menu(
            format!(
                "{} · {}",
                lang.text("Добавить в словарь", "Add to dictionary"),
                item.word
            ),
            Box::new(input::LearnSpelling),
        )
    }


}

impl Choice {
    fn valid(&self, d: &Desk, tab: &Tab, cx: &App) -> bool {
        let state = tab.e.read(cx);
        d.workspace.spellcheck
            && !d.mcp_dialog_open()
            && !d.jump_busy(cx)
            && !tab.opening
            && tab.conflict.is_none()
            && !tab.picture_paste.pending()
            && !d
                .pending_save
                .as_ref()
                .is_some_and(|p| p.contains(tab.e.entity_id()))
            && state.is_editable()
            && !state.is_composing()
            && state.committed_text() == &self.source
            && state.checked_spelling().is_some()
            && state
                .misspelling_at(self.range.start, cx)
                .is_some_and(|m| m.range == self.range && m.guesses.contains(&self.replacement))
            && !d.v.changed(&tab.n.path, &tab.n.rev)
    }

    fn capture(
        &self,
        d: &Desk,
        tab: &Tab,
        editor: &Entity<EditorState>,
        cx: &App,
    ) -> Option<Writer> {
        (editor.entity_id() == self.editor
            && ropes_are_instances(editor.read(cx).committed_text(), &self.source)
            && self.valid(d, tab, cx))
        .then(|| Writer {
            id: tab.e.entity_id(),
            path: tab.n.path.clone(),
            revision: tab.n.rev.clone(),
        })
    }

    fn linked(&self, d: &Desk, link: &Linked, cx: &App) -> Option<Writer> {
        let (_, editor) = d.linked_input(link, cx).ok()?;
        self.capture(d, d.link_source(link.source)?, &editor, cx)
    }

    fn apply(
        &self,
        d: &Desk,
        writer: Writer,
        window: Option<AnyWindowHandle>,
        w: &mut Window,
        cx: &mut App,
    ) -> bool {
        let tab = match window {
            Some(h) => d.window_tab(h),
            None if !d.special_view() && !d.preview() && d.graph.is_none() => d.tabs.get(d.active),
            _ => None,
        };
        let Some(tab) = tab else { return false };
        if tab.e.entity_id() != writer.id
            || tab.popout != window
            || tab.n.path != writer.path
            || tab.n.rev != writer.revision
            || !self.valid(d, tab, cx)
        {
            return false;
        }
        let word = self.source.slice(self.range.clone()).to_string();
        crate::spelling::correct(
            d,
            &tab.e,
            self.range.clone(),
            &word,
            &self.replacement,
            w,
            cx,
        )
        .is_ok()
    }
}

impl Desk {
    pub(crate) fn correct_pane_word(
        &mut self,
        target: PaneTarget,
        action: &Correction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(choice) = &action.0 else { return };
        let writer = if let Some(link) = self.pane_link(target) {
            let Some(writer) = choice.linked(self, link, cx) else {
                return;
            };
            if !self.try_edit_main_link(target, w, cx) {
                return;
            }
            writer
        } else {
            let Ok((tab, pane)) = self.split_note(target, cx) else {
                return;
            };
            if pane.state.reading || tab.popout.is_some() {
                return;
            }
            let Some(writer) = choice.capture(self, tab, &pane.mirror, cx) else {
                return;
            };
            if !target.focus(self, w, cx) {
                return;
            }
            writer
        };
        if !choice.apply(self, writer, None, w, cx) {
            self.status = self
                .appearance
                .language
                .text(
                    "Обновите подсказки правописания",
                    "Refresh spelling suggestions",
                )
                .into();
        }
        cx.notify();
    }
}

impl Popout {
    pub(super) fn correct_linked_word(
        &mut self,
        action: &Correction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(i), Some(choice)) = (self.blank.active, &action.0) else {
            return;
        };
        if !self.can_transfer(cx) || self.search.input.read(cx).is_composing() {
            return;
        }
        let h = w.window_handle();
        let Ok(Some((writer, lang))) = self.desk.read_with(cx, |d, cx| {
            let link = d.linked_tab(h, i)?;
            Some((choice.linked(d, &link, cx)?, d.appearance.language))
        }) else {
            return;
        };
        if !self.promote_link_for_action(i, writer.id, w, cx) {
            return;
        }
        if !self
            .desk
            .update(cx, |d, cx| choice.apply(d, writer, Some(h), w, cx))
            .unwrap_or(false)
        {
            self.format_error = Some(
                lang.text(
                    "Обновите подсказки правописания",
                    "Refresh spelling suggestions",
                )
                .into(),
            );
        }
        cx.notify();
    }
}
