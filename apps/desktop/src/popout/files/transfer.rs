use super::*;
use actions::Drag;
use gpui_component::menu::PopupMenu;
use tree_selection::TreeAim;

impl Desk {
    pub(crate) fn transfer_explorer(
        &mut self,
        drag: &Drag,
        from: AnyWindowHandle,
        target: AnyWindowHandle,
        screen: Point<Pixels>,
        main: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.has_window(from) || from == target {
            return;
        }
        let Ok(Some(paths)) = drag.view.read_with(cx, |p, _| {
            if !drag.matches_snapshot(p) || !p.files.fresh(self) {
                return None;
            }
            let selected = &p.files.selection.files;
            Some(if selected.contains(&drag.path) {
                selected.clone()
            } else {
                BTreeSet::from([drag.path.clone()])
            })
        }) else {
            return;
        };
        if self.receive_tree_drop(
            &paths,
            &drag.path,
            target,
            TreeAim::Pointer(screen),
            main,
            cx,
        ) {
            drag.clear_selection(cx);
        }
        cx.notify();
    }

    pub(crate) fn receive_tree_drop(
        &mut self,
        paths: &BTreeSet<String>,
        path: &str,
        target: AnyWindowHandle,
        aim: TreeAim,
        main: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.workspace.files_enabled
            || self.jump_busy(cx)
            || self.mcp_dialog_open()
            || !paths.contains(path)
            || paths.iter().any(|p| p.ends_with('/'))
        {
            return false;
        }
        let to_main = main.window_handle() == target;
        if matches!(aim, TreeAim::Editor)
            || (matches!(aim, TreeAim::Pointer(_))
                && (self.has_window(target) || (to_main && self.board.is_none())))
        {
            return self.send_explorer_notes(paths, path, target, main, cx);
        }
        if !self.workspace.canvas {
            return false;
        }
        let files = std::iter::once(path.to_owned())
            .chain(paths.iter().filter(|p| *p != path).cloned())
            .collect();
        if to_main {
            return self.preview_explorer_cards(files, aim, main, cx);
        }
        let Some((canvas, link)) = self
            .files_out
            .iter()
            .find(|(_, link)| link.window == target)
        else {
            return false;
        };
        if !self.v.is_board(canvas) {
            return false;
        }
        target
            .update(cx, |_, other, cx| {
                link.view.update(cx, |child, cx| {
                    if child.board.as_ref().is_none_or(|v| v.path != *canvas) {
                        return false;
                    }
                    child.preview_explorer_cards(files, aim, other, cx)
                })
            })
            .unwrap_or(false)
    }

    pub(crate) fn send_explorer_notes(
        &mut self,
        paths: &BTreeSet<String>,
        path: &str,
        target: AnyWindowHandle,
        main: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.workspace.files_enabled
            || self.jump_busy(cx)
            || self.mcp_dialog_open()
            || self.window_slides.contains_key(&target.window_id())
            || !self.guard_file_edit(cx)
        {
            return false;
        }
        if target != main.window_handle() {
            if !self.has_window(target)
                || !target
                    .update(cx, |_, other, cx| {
                        if other.has_active_dialog(cx) {
                            return false;
                        }
                        let Ok(view) = Root::read(other, cx).view().clone().downcast::<Popout>()
                        else {
                            return false;
                        };
                        let p = view.read(cx);
                        p.palette.is_none()
                            && p.field_sheet.is_none()
                            && p.link_choice.is_none()
                            && p.picture.is_none()
                            && p.blank.quick.is_none()
                            && !p.search.input.read(cx).is_composing()
                            && !p.blank.input.read(cx).is_composing()
                    })
                    .unwrap_or(false)
            {
                return false;
            }
        } else if main.has_active_dialog(cx) {
            return false;
        }
        self.deliver_tree_notes(paths, path, target, main, cx)
    }
}

impl Drag {
    fn clear_selection(&self, cx: &mut Context<Desk>) {
        let _ = self.view.update(cx, |p, cx| {
            if self.matches_snapshot(p) {
                p.files.selection = Default::default();
                p.files.selection_version += 1;
                cx.notify();
            }
        });
    }
}

impl Desk {
    pub(crate) fn explorer_delivery(
        &self,
        a: &Value,
        views: &mut tab_search::Views,
        main: AnyWindowHandle,
        from: AnyWindowHandle,
        rows: &[String],
        selected: &BTreeSet<String>,
    ) -> Result<(AnyWindowHandle, String, BTreeSet<String>), &'static str> {
        if !a.as_object().is_some_and(|obj| {
            obj.keys().all(|k| {
                matches!(
                    k.as_str(),
                    "token" | "operation" | "view" | "path" | "targetView" | "selection"
                )
            })
        }) {
            return Err("Unexpected send parameter");
        }
        let target = if a["targetView"] == "main" {
            main
        } else {
            views
                .resolve(self, &json!({"view":a["targetView"]}))?
                .editor_window()
                .ok_or("Choose another editor window or main")?
        };
        if target == from {
            return Err("Choose another window");
        }
        let path = a["path"]
            .as_str()
            .ok_or("Specify a visible Markdown note")?;
        if !rows.iter().any(|r| r == path) {
            return Err("Note hidden or absent");
        }
        let paths = if a["selection"] == true {
            if !selected.contains(path)
                || rows.iter().filter(|r| selected.contains(*r)).count() != selected.len()
            {
                return Err("Choose a visible selected note");
            }
            selected.clone()
        } else {
            BTreeSet::from([path.to_owned()])
        };
        if paths.iter().any(|p| !self.v.contains_note(p)) {
            return Err("Only Markdown notes can be sent to editors");
        }
        Ok((target, path.to_owned(), paths))
    }
}
impl Popout {
    pub(super) fn send_window_tree(
        &mut self,
        a: &Value,
        views: &mut tab_search::Views,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        self.check_file_input(w, cx)?;
        let parent = self.desk.upgrade().ok_or("Workspace closed")?;
        let d = parent.read(cx);
        let rows = self
            .files
            .rows
            .as_ref()
            .filter(|_| self.files.visible && self.files.fresh(d))
            .ok_or("Refresh the explorer")?;
        let owner = self.owner;
        let from = w.window_handle();
        let (target, path, paths) =
            d.explorer_delivery(a, views, owner, from, rows, &self.files.selection.files)?;
        let drag = Drag::new(self, &path, rows, cx);
        let count = paths.len();
        cx.defer(move |cx| {
            let _ = owner.update(cx, |_, main, cx| {
                parent.update(cx, |d, cx| {
                    if !d.has_window(from)
                        || !drag
                            .view
                            .read_with(cx, |p, _| drag.matches_snapshot(p) && p.files.fresh(d))
                            .unwrap_or(false)
                    {
                        return;
                    }
                    if d.send_explorer_notes(&paths, &path, target, main, cx) {
                        drag.clear_selection(cx)
                    }
                });
            });
        });
        Ok(json!({"state":"dispatched","count":count}))
    }
}

// Window menus also work on compositors that do not expose global pointer
// coordinates. Bind the choice to the actual window and canvas revision.
pub(crate) fn transfer_menu(
    menu: PopupMenu,
    desk: &WeakEntity<Desk>,
    path: &str,
    drag: Option<&Drag>,
    w: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(parent) = desk.upgrade() else {
        return menu;
    };
    let d = parent.read(cx);
    let from = w.window_handle();
    let (main, selected, rows) = if let Some(drag) = drag {
        let Some(view) = drag.view.upgrade() else {
            return menu;
        };
        let p = view.read(cx);
        if !drag.matches_snapshot(p) || !p.files.fresh(d) {
            return menu;
        }
        (p.owner, &p.files.selection.files, None)
    } else {
        (from, &d.selection.files, Some(Rc::downgrade(&d.paths)))
    };
    let paths = if selected.contains(path) {
        selected.clone()
    } else {
        BTreeSet::from([path.to_owned()])
    };
    if paths.iter().any(|p| p.ends_with('/')) {
        return menu;
    }
    let mut choices = Vec::new();
    if paths.iter().all(|p| d.v.contains_note(p)) {
        if main != from {
            choices.push(("Главное окно".to_owned(), main, TreeAim::Editor));
        }
        for (i, &target) in d.popouts.iter().enumerate() {
            if target == from || d.window_slides.contains_key(&target.window_id()) {
                continue;
            }
            let title = current(d, target).unwrap_or_else(|| "Новая вкладка".into());
            choices.push((
                format!("Окно {} · {}", i + 1, title),
                target,
                TreeAim::Editor,
            ));
        }
    }
    if d.workspace.canvas {
        let mut add = |target, window: &Desk| {
            if let Some(v) = window.board.as_ref()
                && !paths.contains(&v.path)
                && v.accepts_file_cards()
            {
                choices.push((
                    format!("Холст · {}", v.path),
                    target,
                    TreeAim::Canvas {
                        path: v.path.clone(),
                        revision: v.data.file_revision().to_owned(),
                    },
                ));
            }
        };
        add(main, d);
        for link in d.files_out.values() {
            add(link.window, link.view.read(cx));
        }
    }
    if choices.is_empty() {
        return menu;
    }
    let title = if paths.len() > 1 {
        format!("Отправить выбранные · {}", paths.len())
    } else {
        "Отправить в окно".to_owned()
    };
    let request = Rc::new(MenuTransfer {
        main,
        from,
        desk: desk.clone(),
        source: Arc::downgrade(&d.v),
        drag: drag.cloned(),
        rows,
        paths,
        path: path.into(),
    });
    menu.submenu(title, w, cx, move |mut sub, _, _| {
        sub = sub.max_h(px(420.)).scrollable(true);
        for (label, target, aim) in choices.iter().cloned() {
            let request = request.clone();
            sub = sub.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                let request = request.clone();
                let aim = aim.clone();
                cx.defer(move |cx| request.dispatch(target, aim, cx));
            }));
        }
        sub
    })
}

struct MenuTransfer {
    main: AnyWindowHandle,
    from: AnyWindowHandle,
    desk: WeakEntity<Desk>,
    source: std::sync::Weak<Vault>,
    drag: Option<Drag>,
    rows: Option<std::rc::Weak<Vec<String>>>,
    paths: BTreeSet<String>,
    path: String,
}
impl MenuTransfer {
    fn valid(&self, d: &Desk, w: &Window, cx: &App) -> bool {
        if !self.source.ptr_eq(&Arc::downgrade(&d.v)) {
            return false;
        }
        if let Some(drag) = &self.drag {
            return d.has_window(self.from)
                && drag.view.upgrade().is_some_and(|view| {
                    let p = view.read(cx);
                    drag.matches_snapshot(p) && p.files.fresh(d)
                });
        }
        self.rows
            .as_ref()
            .is_some_and(|r| r.ptr_eq(&Rc::downgrade(&d.paths)))
            && d.left
            && !d.bookmarks
            && !d.main_search_visible(w, cx)
            && d.term.is_empty()
            && if d.selection.files.contains(&self.path) {
                d.selection.files == self.paths
            } else {
                self.paths.len() == 1
            }
    }
    fn dispatch(&self, target: AnyWindowHandle, aim: TreeAim, cx: &mut App) {
        let _ = self.main.update(cx, |_, w, cx| {
            let _ = self.desk.update(cx, |d, cx| {
                if !self.valid(d, w, cx) {
                    return;
                }
                if d.receive_tree_drop(&self.paths, &self.path, target, aim, w, cx) {
                    if let Some(drag) = &self.drag {
                        drag.clear_selection(cx)
                    } else {
                        d.selection = Default::default();
                    }
                } else {
                    d.status =
                        "Не удалось передать файлы. Проверьте выбранные файлы и окно назначения"
                            .into();
                }
                cx.notify();
            });
        });
    }
}
