use super::*;

impl View {
    pub(in crate::bases) fn row_search_state(&self) -> Option<serde_json::Value> {
        let edit = self.edit.as_ref()?;
        let field = edit.input.entity_id();
        let found = edit.rows.as_ref()?;
        let table = self.data.as_ref()?.as_ref().ok()?.table.as_ref().ok()?;
        let index = found.indices.get(edit.choice).copied();
        let column = index.and_then(|i| found.columns(table, i).get(found.match_index).copied());
        let hits = index
            .zip(column)
            .map(|(i, c)| found.occurrences(table, i, c))
            .unwrap_or_default();
        let occurrence = hits.get(found.occurrence);
        let matched = occurrence.and_then(|span| {
            table
                .rows
                .get(index?)?
                .cells
                .get(column?)?
                .get(span.clone())
        });
        let filter = (found.query.chars().count() <= 256).then_some(&found.query);
        Some(
            serde_json::json!({"filter":filter,"filterTruncated":filter.is_none(),"filterError":found.parsed.issue.map(find::Issue::code),
            "id":crate::mcp_session::digest_hex(&format!("{field:?}/{}",found.query)),
            "total":found.indices.len(),"index":index,"column":column,
            "occurrenceCount":hits.len(),"occurrence":occurrence.map(|_|found.occurrence),
            "cellBytes":index.zip(column).and_then(|(i,c)|table.rows.get(i)?.cells.get(c).map(String::len)),
            "previewPage":found.preview_page,
            "matched":matched.filter(|s| s.len() <= 1024),
            "matchedTruncated":matched.is_some_and(|s| s.len() > 1024),
            "startByte":occurrence.map(|r|r.start),"endByte":occurrence.map(|r|r.end),
            "copyFormats":if !self.checking && self.external.is_none() && !self.source && !found.indices.is_empty() && found.parsed.issue.is_none() {
                &["copyResultsTsv","copyResultsMarkdown"][..]
            } else { &[][..] },
            "propertyPresent":index.zip(column).and_then(|(i,c)|table.rows.get(i)?.property_present(c))}),
        )
    }

    pub(in crate::bases) fn choosing_inline_view(&self) -> bool {
        self.edit
            .as_ref()
            .is_some_and(|e| e.inline_focus.is_some() && e.view_filter.is_some())
    }

    pub(in crate::bases) fn inline_search_focused(&self, w: &Window) -> bool {
        self.edit
            .as_ref()
            .and_then(|e| e.inline_focus.as_ref())
            .is_some_and(|(focus, _)| focus.is_focused(w))
    }

    pub(in crate::bases) fn inline_search_id(&self) -> Option<EntityId> {
        let edit = self.edit.as_ref()?;
        edit.inline_focus.as_ref()?;
        Some(edit.input.entity_id())
    }
}

impl Desk {
    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(in crate::bases) fn pick_row_result(
        &mut self,
        field: EntityId,
        index: usize,
        column: Option<usize>,
        occurrence: Option<usize>,
        commit: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let view = self.search_session(field).ok_or("Search closed")?;
        let edit = view.edit.as_mut().ok_or("Search closed")?;
        let found = edit.rows.as_mut().ok_or("Search closed")?;
        if view.external.is_some()
            || edit.input.read(cx).is_composing()
            || edit.input.read(cx).value().as_ref() != found.query
        {
            return Err("Search changed or composing");
        }
        let choice = found
            .indices
            .binary_search(&index)
            .map_err(|_| "Row does not match the current search")?;
        let table = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .and_then(|d| d.table.as_ref().ok())
            .ok_or("Table unavailable")?;
        let ordinal = match column {
            Some(col) => found
                .columns(table, index)
                .iter()
                .position(|&i| i == col)
                .ok_or("Choose a matching table cell")?,
            None => 0,
        };
        if let Some(n) = occurrence {
            let col = column
                .filter(|_| !commit)
                .ok_or("Use occurrence with focusResult and a column")?;
            if n >= found.occurrences(table, index, col).len() {
                return Err("Unknown cell occurrence");
            }
        }
        if commit {
            self.choose_row(field, index, column, w, cx);
            if self.search_session(field).is_some() {
                return Err("Could not reveal this result");
            }
        } else {
            edit.choice = choice;
            found.preview_page = None;
            found.match_index = ordinal;
            found.occurrence = occurrence.unwrap_or(0);
            edit.scroll.scroll_to_item(choice % PAGE);
            edit.input.focus_handle(cx).focus(w, cx);
            cx.notify();
        }
        Ok(())
    }

    pub(in crate::bases) fn open_inline_search(
        &mut self,
        at: (Host, usize),
        generation: &std::sync::Weak<()>,
        query: &str,
        views: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let lang = self.appearance.language;
        let view = self
            .panel_mut(Some(at), generation)
            .ok_or("Block changed")?;
        if view.inline_search_id().is_some() {
            if view.choosing_inline_view() != views {
                return Err("Close the current search first");
            }
            return view.update_search_filter(query, w, cx);
        }
        if !view.mcp_idle() || view.checking || view.interrupted_range || (!views && view.source) {
            return Err("Show an idle Base view first");
        }
        let doc = view
            .data
            .as_ref()
            .and_then(|v| v.as_ref().ok())
            .filter(|doc| {
                if views {
                    !doc.views.is_empty()
                } else {
                    doc.table.is_ok()
                }
            })
            .ok_or("Table unavailable")?;
        let rows = (!views).then(|| Found::new(doc, query));
        let back = w.focused(cx);
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .default_value(query.to_owned())
                .placeholder(if views {
                    lang.text("Поиск представлений", "Search views")
                } else {
                    lang.text(
                        "Поиск по пути, группе и значениям ячеек",
                        "Search paths, groups and cell values",
                    )
                })
        });
        let watch = cx.subscribe(
            &input,
            |desk, field, event: &gpui_component::input::InputEvent, cx| {
                if matches!(event, gpui_component::input::InputEvent::Change)
                    && let Some(view) = desk.search_session(field.entity_id())
                    && let Some(Ok(doc)) = &view.data
                    && let Some(edit) = &mut view.edit
                {
                    let value = field.read(cx).value();
                    if edit.view_filter.is_some() {
                        if edit.view_filter.as_ref() == Some(&value) {
                            return;
                        }
                        edit.view_filter = Some(value.clone());
                    } else {
                        if edit.row_query_matches(&value) {
                            return;
                        }
                        edit.rows = Some(Found::new(doc, &value));
                    }
                    edit.choice = if edit.view_filter.is_some() && value.trim().is_empty() {
                        view.index
                    } else {
                        0
                    };
                    edit.scroll.scroll_to_item(edit.choice);
                    cx.notify();
                }
            },
        );
        let focus = input.focus_handle(cx);
        input.update(cx, |field, cx| field.focus(w, cx));
        let choice = if views && query.trim().is_empty() {
            view.index
        } else {
            0
        };
        let scroll = ScrollHandle::default();
        scroll.scroll_to_item(choice);
        view.edit = Some(Edit {
            rows,
            inline_focus: Some((focus, back)),
            inline_at: Some(at),
            input,
            search: true,
            view_filter: views.then(|| query.to_owned().into()),
            _watch: Some(watch),
            choice,
            scroll,
            history: None,
            moving: None,
            columns: None,
            titles: None,
            descending: None,
            filters: None,
            formula: None,
            grouping: None,
            appearance: None,
            width: None,
            summaries: None,
            preview: None,
            adding: None,
            plan: None,
            stage: Arc::new(()),
            submitted: None,
            scan: Arc::new(()),
            links: None,
            move_links: None,
            loading: false,
            reviewed: false,
            error: None,
        });
        cx.notify();
        Ok(())
    }

    pub(in crate::bases) fn close_inline_search(
        &mut self,
        field: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.search_session(field) else {
            return false;
        };
        let Some(edit) = view.edit.as_ref() else {
            return false;
        };
        let Some((_, back)) = &edit.inline_focus else {
            return false;
        };
        if edit.composing(cx) {
            return false;
        }
        if let Some(back) = back {
            back.focus(w, cx)
        } else {
            w.blur(cx)
        }
        view.edit = None;
        cx.notify();
        true
    }

    pub(in crate::bases) fn inline_search_panel(
        &self,
        view: &View,
        at: Option<(Host, usize)>,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let id = view.inline_search_id()?;
        let edit = view.edit.as_ref()?;
        let at = at?;
        let views = edit.view_filter.is_some();
        let input = edit.input.clone();
        let body = div().flex().flex_col().size_full().min_w_0().gap_1().p_2();
        let panel = if views {
            self.base_search_form(body, view, edit, Some(at), cx)
        } else {
            self.row_search_form(body, view, edit, edit.rows.as_ref()?, cx)
        };
        Some(
            panel.capture_key_down(cx.listener(move |desk, e: &KeyDownEvent, w, cx| {
                if !input.focus_handle(cx).is_focused(w) || input.read(cx).is_composing() {
                    return;
                }
                if e.keystroke.key == "escape" {
                    w.prevent_default();
                    cx.stop_propagation();
                    if !e.is_held {
                        desk.close_inline_search(id, w, cx);
                    }
                } else if views {
                    desk.base_search_key(Some(at), id, e, w, cx);
                } else {
                    desk.row_search_key(id, e, w, cx);
                }
            })),
        )
    }
}
