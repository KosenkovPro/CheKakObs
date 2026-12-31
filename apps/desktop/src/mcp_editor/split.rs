use super::*;

// A split edit uses the original pane identity both before and after the
// switch. Recompute the digest from the writer, including the actual group,
// revision, UTF-8 bytes and ordered selections. Never mint a replacement token.
#[derive(Clone, Copy)]
pub(super) enum BufferView {
    Current,
    Split(PaneTarget),
    Before(PaneTarget),
    After {
        editor: EntityId,
        linked: bool,
        active_origin: bool,
        opposite_corner: bool,
        selection_epoch: u64,
    },
}

impl Desk {
    pub(super) fn table_media_for(
        &self,
        tab: &Tab,
        editor: &Entity<EditorState>,
        target: Option<PaneTarget>,
    ) -> Option<std::rc::Rc<live_media::Media>> {
        if let Some(pane) = target
            .and_then(|p| p.pane(self))
            .filter(|p| p.mirror == *editor)
        {
            Some(pane.live.1.clone())
        } else if editor != &tab.e {
            self.mirror_for(editor).and_then(|link| link.table_media())
        } else {
            Some(tab.live.1.clone())
        }
    }

    pub(crate) fn split_edit_available(&self, tab: &Tab, cx: &App) -> bool {
        !self.mcp_dialog_open()
            && !self.jump_busy(cx)
            && !tab.opening
            && tab.conflict.is_none()
            && !tab.picture_paste.pending()
            && tab.e.read(cx).is_editable()
            && !tab.e.read(cx).is_composing()
            && !self
                .pending_save
                .as_ref()
                .is_some_and(|p| p.contains(tab.e.entity_id()))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Keep layout inputs separate from the state of the rendered view"
    )]
    pub(super) fn activation_options(
        &self,
        reply: &mut Value,
        tab: &Tab,
        editor: &Entity<EditorState>,
        name: &str,
        args: &Value,
        linked: bool,
        cx: &App,
    ) {
        let available = (linked || tab.popout.is_none())
            && self.split_edit_available(tab, cx)
            && !cx.has_active_drag();
        reply["canActivate"] = json!(available);
        if available && name == "desktop_editor" && args["offset"].as_u64().unwrap_or(0) == 0 {
            let state = editor.read(cx);
            let callouts = editor_menu::callouts(state);
            let menu = editor_menu::groups(
                self.appearance.language,
                state,
                tab.live.in_cell(state),
                callouts.is_some(),
                self.history_pairs(tab, cx),
                &self.workspace,
            )
            .map(|(title, ids)| {
                let ids = ids
                    .iter()
                    .copied()
                    .filter(|id| !matches!(*id, "undo-selection" | "redo-selection"))
                    .collect::<Vec<_>>();
                json!({"title":title,"ids":ids})
            })
            .collect();
            reply["activationMenu"] = Value::Array(menu);
            reply["callouts"] = json!(callouts);
        }
    }

    fn ready_for_activation(&self, tab: &Tab, cx: &App) -> bool {
        self.split_edit_available(tab, cx)
            && !cx.has_active_drag()
            && !self.v.changed(&tab.n.path, &tab.n.rev)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    fn prepare_activation(
        &self,
        target: PaneTarget,
        tab: &Tab,
        editor: &Entity<EditorState>,
        transfer: bool,
        name: &str,
        args: &Value,
        w: &mut Window,
        cx: &mut App,
    ) -> Result<Activation, &'static str> {
        match name {
            "desktop_edit" | "desktop_edit_selections" | "desktop_drop_text" => {}
            "desktop_editor_command" | "desktop_undo" | "desktop_redo" => {}
            "desktop_insert_table" if args.get("cancel").is_none() => {}
            "desktop_type_marker" | "desktop_open_slash" => {}
            "desktop_spelling_control" if args["operation"] == "correct" => {}
            "desktop_table_control"
                if matches!(
                    args["operation"].as_str(),
                    Some(
                        "tab"
                            | "cut"
                            | "clear"
                            | "paste"
                            | "pasteText"
                            | "pasteHtml"
                            | "moveRow"
                            | "moveColumn"
                            | "command"
                            | "appendRows"
                            | "appendColumns"
                    )
                ) => {}
            _ => return Err("This operation does not support activate"),
        }
        if !self.ready_for_activation(tab, cx) {
            return Err(STALE);
        }
        let mut request = args.clone();
        request.as_object_mut().ok_or(STALE)?.remove("activate");
        self.mcp_buffer_for(
            tab,
            editor,
            name,
            &request,
            None,
            None,
            BufferView::Before(target),
            w,
            cx,
        )?;
        if name == "desktop_editor_command" {
            let state = editor.read(cx);
            if matches!(
                args["id"].as_str(),
                Some("undo-selection" | "redo-selection")
            ) {
                return Err("Selection history belongs to this view. Omit activate");
            }
            if !editor_menu::groups(
                self.appearance.language,
                state,
                tab.live.in_cell(state),
                editor_menu::callouts(state).is_some(),
                self.history_pairs(tab, cx),
                &self.workspace,
            )
            .any(|(_, ids)| ids.iter().any(|id| args["id"] == *id))
            {
                return Err("Choose a command from desktop_editor.activationMenu");
            }
        }
        Ok(Activation {
            writer: tab.e.entity_id(),
            request,
            after: BufferView::After {
                editor: editor.entity_id(),
                linked: transfer,
                selection_epoch: editor.read(cx).selection_epoch(),
                active_origin: target == PaneTarget::Active,
                opposite_corner: name == "desktop_table_control"
                    && self
                        .table_media_for(tab, editor, Some(target))
                        .is_some_and(|media| {
                            let state = editor.read(cx);
                            media.table_anchor.right(state) != state.is_selection_reversed()
                        }),
            },
        })
    }

    pub(super) fn activate_split_edit(
        &mut self,
        target: PaneTarget,
        name: &str,
        args: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let linked = self.pane_link(target);
        let (tab, editor) = if let Some(link) = linked {
            let (_, editor) = self.linked_input(link, cx).map_err(|_| STALE)?;
            (self.link_source(link.source).ok_or(STALE)?, editor)
        } else {
            let (tab, pane) = self.split_note(target, cx)?;
            if pane.state.reading || tab.popout.is_some() {
                return Err("Switch to edit mode in the source window first");
            }
            (tab, pane.mirror.clone())
        };
        let transfer = linked.is_some();
        let activation =
            self.prepare_activation(target, tab, &editor, transfer, name, args, w, cx)?;
        let activated = if transfer {
            self.try_edit_main_link(target, w, cx)
        } else {
            target.focus(self, w, cx)
        };
        if !activated
            || self.graph.is_some()
            || self.special_view()
            || self.preview()
            || self.selected_link(false).is_some()
        {
            return Err(STALE);
        }
        let (reply, slash) = self.finish_activation(activation, name, None, w, cx)?;
        if let Some(slash) = slash {
            self.dismiss_hover(cx);
            self.start_picker(picker::Mode::Slash(slash), w, cx);
        }
        Ok(reply)
    }

    fn finish_activation(
        &mut self,
        activation: Activation,
        name: &str,
        window: Option<AnyWindowHandle>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(Value, Option<slash::Target>), &'static str> {
        let Activation {
            writer,
            request,
            after,
        } = activation;
        let tab = match window {
            Some(h) => self.window_tab(h),
            None => self.tabs.get(self.active),
        }
        .ok_or(STALE)?;
        if tab.e.entity_id() != writer
            || tab.popout != window
            || !self.ready_for_activation(tab, cx)
            || table_size::Picker::current(tab, w, cx).is_some()
        {
            return Err(STALE);
        }
        let mut picker = None;
        let mut reply = if name == "desktop_open_slash" {
            self.mcp_buffer_for(tab, &tab.e, name, &request, None, None, after, w, cx)?;
            tab.e.update(cx, |field, cx| field.focus(w, cx));
            let slash = self.inspect_slash(tab, w, cx)?;
            picker = Some(slash);
            json!({"opened":true,"slash":true})
        } else if matches!(name, "desktop_undo" | "desktop_redo") {
            self.mcp_history(writer, name == "desktop_undo", &request, after, w, cx)?
        } else if name == "desktop_editor_command" {
            self.mcp_editor_command(writer, &request, after, w, cx)?
        } else {
            self.mcp_buffer_for(tab, &tab.e, name, &request, None, None, after, w, cx)?
        };
        reply["activated"] = json!(true);
        reply["transferred"] = json!(matches!(after, BufferView::After { linked: true, .. }));
        Ok((reply, picker))
    }

    // edit_linked borrows the owner through the main window. Neither the
    // popout nor Desk can be held across the other entity's update.
    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(crate) fn edit_window_link(
        owner: &WeakEntity<Desk>,
        id: EntityId,
        slot: usize,
        name: &str,
        args: &Value,
        current: impl Fn(&Desk) -> bool,
        w: &mut Window,
        cx: &mut App,
    ) -> Reply {
        let handle = w.window_handle();
        let pop = Root::read(w, cx)
            .view()
            .clone()
            .downcast::<popout::Popout>()
            .map_err(|_| STALE)?;
        let activation = owner
            .update(cx, |d, cx| {
                if !current(d) || !popout::selected_link_editor(d, w, cx, slot) {
                    return Err(STALE);
                }
                let link = d
                    .linked_tab(handle, slot)
                    .filter(|l| l.source == id)
                    .ok_or(STALE)?;
                let (_, editor) = d.linked_input(&link, cx).map_err(|_| STALE)?;
                let tab = d.link_source(id).ok_or(STALE)?;
                d.prepare_activation(PaneTarget::Active, tab, &editor, true, name, args, w, cx)
            })
            .map_err(|_| STALE)??;
        if !owner.read_with(cx, |d, _| current(d)).unwrap_or(false)
            || !pop.update(cx, |p, cx| p.promote_link_for_action(slot, id, w, cx))
        {
            return Err(STALE);
        }
        let (reply, slash) = owner
            .update(cx, |d, cx| {
                if !current(d) || !popout::selected_editor(d, w, cx, id) {
                    return Err(STALE);
                }
                d.finish_activation(activation, name, Some(handle), w, cx)
            })
            .map_err(|_| STALE)??;
        if let Some(slash) = slash {
            pop.update(cx, |p, cx| p.show_slash(id, slash, w, cx));
        }
        Ok(reply)
    }
}

const STALE: &str = "Editor changed or unavailable. Refresh desktop_views and desktop_editor.";

struct Activation {
    writer: EntityId,
    request: Value,
    after: BufferView,
}
