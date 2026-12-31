use super::*;

pub(super) struct Press {
    row: usize,
    yaml: bool,
    closed: bool,
    nested: bool,
    point: Point<Pixels>,
}

impl Cache {
    // The writer and the linked editor have different ropes. refresh() compares
    // contents once and binds the rendered mirror to the writer's model.
    fn with_projection<T>(
        &self,
        state: &EditorState,
        cx: &App,
        f: impl FnOnce(&Snapshot, &[Range<usize>]) -> Option<T>,
    ) -> Option<T> {
        let rendered = self.last.as_ref()?;
        let active = rendered.active.as_deref()?;
        if state.is_composing() || !ropes_are_instances(state.text(), &rendered.mirror) {
            return None;
        }
        let owner = self.source.model.upgrade()?;
        let model = owner.try_borrow().ok()?;
        let snapshot = model.as_ref()?;
        let writer = self.source.writer.upgrade()?;
        let original = writer.read(cx);
        if !snapshot.projected
            || original.is_composing()
            || !rendered.model.ptr_eq(&Arc::downgrade(&snapshot.code))
            || !ropes_are_instances(original.text(), &snapshot.source)
        {
            return None;
        }
        f(snapshot, active)
    }

    fn arrow(&self, state: &EditorState, pos: Point<Pixels>, cx: &App) -> Option<(usize, bool)> {
        if self.pending.is_some()
            || self.last.as_ref()?.folded != state.display_map().folded_ranges()
        {
            return None;
        }
        self.with_projection(state, cx, |s, active| {
            let (row, yaml) = s.mirror_arrow(state, pos, &self.media, active)?;
            if yaml && self.hidden {
                return None;
            }
            Some((row, yaml))
        })
    }

    fn hover(&mut self, field: &Entity<EditorState>, point: Option<Point<Pixels>>, cx: &mut App) {
        if point.is_none() {
            self.pressed = None;
        }
        let next = point
            .filter(|_| colors::get(self.source.light, "--list-marker-color-hover").is_some())
            .and_then(|pos| {
                self.with_projection(field.read(cx), cx, |s, active| {
                    s.list_at_view(field.read(cx), pos, active)
                })
            });
        if next != self.hovered_list {
            self.hovered_list = next;
            field.update(cx, |_, cx| cx.notify());
        }
    }
}

impl LinkedStyles {
    pub(crate) fn fold_pointer(
        &self,
        body: Stateful<Div>,
        editor: WeakEntity<EditorState>,
        owner: WeakEntity<Desk>,
    ) -> Stateful<Div> {
        let hover = {
            let cache = Rc::downgrade(&self.cache);
            let editor = editor.clone();
            move |pos: Option<Point<Pixels>>, cx: &mut App| {
                if let (Some(cache), Some(field)) = (cache.upgrade(), editor.upgrade()) {
                    cache.borrow_mut().hover(&field, pos, cx);
                }
            }
        };
        let leave = hover.clone();
        let press = Rc::downgrade(&self.cache);
        let release = press.clone();
        let down = editor.clone();
        body.on_hover(move |over, _, cx| {
            if !over {
                leave(None, cx);
            }
        })
        .on_mouse_move(move |ev, _, cx| hover(Some(ev.position), cx))
        .capture_any_mouse_down(move |ev, w, cx| {
            let (Some(cache), Some(editor)) = (press.upgrade(), down.upgrade()) else {
                return;
            };
            let mut cache = cache.borrow_mut();
            cache.pressed = None;
            if ev.button != MouseButton::Left
                || ev.click_count != 1
                || cx.has_active_drag()
                || ev.modifiers
                    != (Modifiers {
                        shift: ev.modifiers.shift,
                        ..Default::default()
                    })
            {
                return;
            }
            let state = editor.read(cx);
            let Some((row, yaml)) = cache.arrow(state, ev.position, cx) else {
                return;
            };
            if yaml && ev.modifiers.shift {
                return;
            }
            cache.pressed = Some(Press {
                row,
                yaml,
                closed: state.display_map().is_folded_at(row),
                nested: ev.modifiers.shift,
                point: ev.position,
            });
            cx.stop_propagation();
            w.prevent_default();
        })
        .capture_any_mouse_up(move |ev, w, cx| {
            let (Some(cache), Some(editor)) = (release.upgrade(), editor.upgrade()) else {
                return;
            };
            let mut cache = cache.borrow_mut();
            let Some(press) = cache.pressed.take() else {
                return;
            };
            cx.stop_propagation();
            w.prevent_default();
            if ev.button != MouseButton::Left
                || cx.has_active_drag()
                || ev.modifiers
                    != (Modifiers {
                        shift: press.nested,
                        ..Default::default()
                    })
                || (press.point.x - ev.position.x).abs() > px(3.)
                || (press.point.y - ev.position.y).abs() > px(3.)
            {
                return;
            }
            let state = editor.read(cx);
            if cache.arrow(state, ev.position, cx) != Some((press.row, press.yaml))
                || state.display_map().is_folded_at(press.row) != press.closed
            {
                return;
            }
            let yaml_end = cache.yaml.get();
            let form = cache.form(state);
            drop(cache);
            let Ok(Some(properties)) = owner.read_with(cx, |d, _| {
                (d.live_for(editor.entity_id())
                    && !d.mcp_dialog_open()
                    && d.mirror_for(&editor).is_some()
                    && !d.restoring_editor_folds(&editor))
                .then_some(d.workspace.properties)
            }) else {
                return;
            };
            if press.yaml && press.closed && properties {
                if let Some(form) = form {
                    form.set_open(&editor, form.media.property_rows.get() == 0, cx);
                }
            } else {
                editor.update(cx, |state, cx| {
                    crate::folding::set_current(
                        state,
                        press.row,
                        !press.closed,
                        press.nested,
                        yaml_end,
                        cx,
                    );
                });
            }
            w.refresh();
        })
    }
}
