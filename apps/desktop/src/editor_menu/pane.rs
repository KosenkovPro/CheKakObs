use super::*;
use ropey::extra::esoterica::ropes_are_instances;

#[derive(Clone, Copy, PartialEq)]
enum Operation {
    Cut,
    Copy,
    Paste,
    Markdown(hotkeys::Command),
}

#[derive(PartialEq)]
struct Origin {
    mirror: EntityId,
    target: Arc<Target>,
    path: String,
    revision: String,
    linked: bool,
}

#[derive(gpui::Action, Clone, PartialEq, Default)]
#[action(no_json, no_register)]
pub(crate) struct PaneCommand(Option<(Arc<Origin>, Operation)>);

pub(crate) fn pane_menu(
    desk: WeakEntity<Desk>,
    target: PaneTarget,
    id: EntityId,
) -> impl Fn(NativeMenu, &mut Window, &mut App) -> NativeMenu {
    move |menu, _, cx| {
        let Some(parent) = desk.upgrade() else {
            return menu;
        };
        let d = parent.read(cx);
        let Ok((tab, pane)) = d.split_note(target, cx) else {
            return menu;
        };
        if pane.state.reading || pane.mirror.entity_id() != id {
            return menu;
        }
        let menu =
            popout::linked::Correction::append(menu, &pane.mirror, d.appearance.language, cx);
        if tab.popout.is_some() || !d.split_edit_available(tab, cx) {
            return input::default_context_menu(
                menu,
                pane.mirror.read(cx).context_menu_capabilities(),
            );
        }
        commands(menu, d, tab, &pane.mirror, false, cx)
    }
}

pub(super) fn commands(
    mut menu: NativeMenu,
    d: &Desk,
    tab: &Tab,
    editor: &Entity<EditorState>,
    linked: bool,
    cx: &App,
) -> NativeMenu {
    let field = editor.read(cx);
    let lang = d.appearance.language;
    let caps = field.context_menu_capabilities();
    if caps.is_masked() || field.is_composing() {
        return menu;
    }
    let origin = Arc::new(Origin {
        mirror: editor.entity_id(),
        target: snapshot(d, tab, field, cx),
        path: tab.n.path.clone(),
        revision: tab.n.rev.clone(),
        linked,
    });
    let action = |op| Box::new(PaneCommand(Some((origin.clone(), op))));
    let lines = !caps.has_selection();
    menu = menu.menu_with_disabled(
        if lines {
            lang.text("Вырезать строку", "Cut line")
        } else {
            lang.text("Вырезать", "Cut")
        },
        !lines && !caps.is_copyable(),
        action(Operation::Cut),
    );
    if !linked {
        menu = menu.menu_with_disabled(
            if lines {
                lang.text("Копировать строку", "Copy line")
            } else {
                lang.text("Копировать", "Copy")
            },
            !lines && !caps.is_copyable(),
            action(Operation::Copy),
        );
    }
    menu = menu.menu(lang.text("Вставить", "Paste"), action(Operation::Paste));
    markdown_menu(menu, d, tab, field, &origin.target, !linked, |command| {
        action(Operation::Markdown(command))
    })
}

impl Origin {
    fn valid(&self, d: &Desk, t: &Tab, editor: &Entity<EditorState>, cx: &App) -> bool {
        let state = editor.read(cx);
        t.e.entity_id() == self.target.id
            && self.path == t.n.path
            && self.revision == t.n.rev
            && !state.is_composing()
            && state.selections() == self.target.selections
            && state.committed_text() == &self.target.source
            && d.split_edit_available(t, cx)
            && !d.v.changed(&t.n.path, &t.n.rev)
    }
}

impl PaneCommand {
    pub(crate) fn current(
        &self,
        d: &Desk,
        tab: &Tab,
        mirror: &Entity<EditorState>,
        linked: bool,
        cx: &App,
    ) -> bool {
        let Some((origin, _)) = &self.0 else {
            return false;
        };
        origin.linked == linked
            && origin.mirror == mirror.entity_id()
            && ropes_are_instances(mirror.read(cx).committed_text(), &origin.target.source)
            && origin.valid(d, tab, mirror, cx)
    }

    pub(crate) fn apply(
        &self,
        d: &mut Desk,
        detached: bool,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> vault::Result<()> {
        let stale = d.appearance.language.text(
            "Заметка изменилась. Откройте меню заново",
            "Note changed. Reopen the menu",
        );
        let (origin, op) = self.0.as_ref().ok_or(stale)?;
        let tab = if detached {
            d.window_tab(w.window_handle())
        } else if !d.preview() && !d.special_view() && d.graph.is_none() {
            d.tabs.get(d.active).filter(|t| t.popout.is_none())
        } else {
            None
        }
        .ok_or(stale)?;
        if !origin.valid(d, tab, &tab.e, cx) {
            return Err(stale.into());
        }
        let editor = tab.e.clone();
        editor.update(cx, |e, cx| e.focus(w, cx));
        if !editor.read(cx).focus_handle(cx).is_focused(w)
            || editor.read(cx).selections() != origin.target.selections
        {
            return Err(stale.into());
        }
        // The mirror is no longer the event target. Run clipboard fallbacks
        // synchronously on the verified writer instead of queueing a key.
        match op {
            Operation::Markdown(command) => {
                let action = Run(Some((origin.target.clone(), *command)));
                d.run_editor_menu(editor.entity_id(), &action, w, cx)?;
            }
            Operation::Cut | Operation::Copy => {
                let cut = *op == Operation::Cut;
                let key = if cut {
                    formatting::RangeKey::Cut
                } else {
                    formatting::RangeKey::Copy
                };
                if !d.range_key(key, detached, w, cx)? {
                    editor.update(cx, |e, cx| {
                        if cut {
                            e.cut(&input::Cut, w, cx)
                        } else {
                            e.copy(&input::Copy, w, cx)
                        }
                    });
                }
            }
            Operation::Paste => {
                if !d.try_note_paste(detached, w, cx)? {
                    editor.update(cx, |e, cx| e.paste(&input::Paste, w, cx));
                }
            }
        }
        Ok(())
    }
}

impl Desk {
    pub(crate) fn run_pane_menu(
        &mut self,
        target: PaneTarget,
        action: &PaneCommand,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if cx.has_active_drag() {
            return;
        }
        if let Some(link) = self.pane_link(target) {
            let Some(tab) = self.link_source(link.source) else {
                return;
            };
            let Ok((_, editor)) = self.linked_input(link, cx) else {
                return;
            };
            if !action.current(self, tab, &editor, true, cx)
                || !self.try_edit_main_link(target, w, cx)
            {
                return;
            }
        } else {
            let Ok((tab, pane)) = self.split_note(target, cx) else {
                return;
            };
            if pane.state.reading
                || tab.popout.is_some()
                || !action.current(self, tab, &pane.mirror, false, cx)
                || !target.focus(self, w, cx)
            {
                return;
            }
        }
        if let Err(message) = action.apply(self, false, w, cx) {
            self.status = message;
        }
        cx.notify();
    }
}
