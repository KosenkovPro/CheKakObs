use super::*;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

// Retain the selected view while the card leaves the viewport, without
// retaining any row data or allowing an index to follow a reordered file.
#[derive(Clone)]
pub(super) struct Choice {
    pub(super) object: CardObject,
    pub(super) path: String,
    pub(super) revision: String,
    pub(super) index: usize,
    pub(super) offset: Offset,
}

impl Choice {
    pub(super) fn matches(&self, sample: &Sample) -> bool {
        sample.index == Some(self.index)
            && sample.path == self.path
            && sample.revision == self.revision
    }
}

impl Dataset {
    pub(super) fn adjacent_view(&self, forward: bool) -> Option<usize> {
        let count = self.views.len();
        // An unresolved fragment has no active slot. Slot zero is still
        // selectable, including when it is the only supported view.
        (0..count)
            .map(|step| match (self.index, forward) {
                (None, true) => step,
                (None, false) => count - 1 - step,
                (Some(i), true) => (i + step + 1) % count,
                (Some(i), false) => (i + count - 1 - step) % count,
            })
            .find(|&i| Some(i) != self.index && self.views[i].1)
    }
}

impl Desk {
    pub(in crate::board) fn canvas_base_view(
        &mut self,
        a: &Value,
        cx: &mut Context<Self>,
    ) -> Reply {
        mcp_session::check_parameters(
            a,
            &[
                "sampleId",
                "viewIndex",
                "rowStart",
                "columnStart",
                "linkRow",
                "linkColumn",
                "linkStart",
                "nextLinkStart",
                "imageRow",
                "imageColumn",
                "imageStart",
                "nextImageStart",
                "openCover",
                "coverPath",
                "inspectOnly",
            ],
        )?;
        let sample = a["sampleId"].as_u64().ok_or("Missing sampleId")?;
        let index = a["viewIndex"]
            .as_u64()
            .filter(|n| *n < 128)
            .ok_or("Missing viewIndex")? as usize;
        let view = self
            .board
            .as_ref()
            .filter(|v| a["revision"] == v.data.file_revision() && a["path"] == v.path)
            .ok_or("Refresh Canvas and sample")?;
        if !self.workspace.bases || !view.mcp_idle() {
            return Err("Canvas busy or Bases disabled");
        }
        let paging = a.get("rowStart").is_some() || a.get("columnStart").is_some();
        let links = ["linkRow", "linkColumn", "linkStart", "nextLinkStart"];
        let images = ["imageRow", "imageColumn", "imageStart", "nextImageStart"];
        let supplied = |keys: &[&str]| keys.iter().any(|key| a.get(*key).is_some());
        let image_page = supplied(&images);
        let remote = supplied(&["openCover", "coverPath", "inspectOnly"]);
        if image_page || supplied(&links) || remote {
            if paging
                || (image_page && supplied(&links))
                || (remote && (image_page || supplied(&links)))
            {
                return Err("Turn a single link, image or sample page per request");
            }
            let keys = if image_page { images } else { links };
            let number = |key: &str| {
                a[key]
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or("Supply cell row, column, current and next page starts")
            };
            let row = number(if remote { "openCover" } else { keys[0] })?;
            if !self.workspace.canvas
                || view.cards_pending()
                || view.base_rows_pending()
                || view.external.is_some()
                || view.pending.is_some()
                || view.stale_sources(&self.v)
                || !matches!(
                    self.v
                        .board_if_changed(&view.path, view.data.file_revision()),
                    Ok(None)
                )
                || view.checked_row(&self.v, sample, row).is_none()
            {
                return Err("Refresh Canvas and sample");
            }
            let wanted = view.requested_bases();
            let current = wanted
                .iter()
                .filter_map(|obj| view.sample(obj))
                .find(|s| s.id == sample && s.index == Some(index))
                .ok_or("Check visible sampleId and viewIndex")?;
            if remote {
                let url = a["coverPath"].as_str().ok_or("Missing coverPath")?;
                let visible = current.remote_for(row, Part::Cover) == Some(url)
                    || current.cells.get(row).is_some_and(|cells| {
                        cells.iter().enumerate().any(|(col, cell)| {
                            cell.image_range()
                                .any(|i| current.remote_for(row, Part::Image(col, i)) == Some(url))
                        })
                    });
                if !visible {
                    return Err("Supply an exact visible remote cover or gallery URL");
                }
                match a.get("inspectOnly") {
                    Some(Value::Bool(true)) => (),
                    Some(Value::Bool(false)) | None => self.request_remote_cover(url, cx)?,
                    _ => return Err("inspectOnly must be boolean"),
                }
                return Ok(
                    json!({"sampleId":sample,"viewIndex":index,"cacheState":self.pictures.remote_covers.state(url)}),
                );
            }
            let col = number(keys[1])?;
            let from = number(keys[2])?;
            let to = number(keys[3])?;
            let cell = current
                .cells
                .get(row)
                .and_then(|r| r.get(col))
                .ok_or("Check visible cell row and column")?;
            if image_page {
                if !current.turn_images(row, col, from, to) {
                    return Err("Check current imageStart and requested page boundary");
                }
            } else if !cell.turn(from, to) {
                return Err("Check current linkStart and requested page boundary");
            }
            cx.notify();
            return Ok(
                json!({"pending":false,"sampleId":sample,"viewIndex":index,"cellStyle":cell.report(row,col)}),
            );
        }
        let offset = if paging {
            let number = |key: &str| {
                a[key]
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or("Supply rowStart and columnStart")
            };
            Some(Offset {
                row: number("rowStart")?,
                column: number("columnStart")?,
            })
        } else {
            None
        };
        self.switch_canvas_base(sample, index, offset, cx)?;
        Ok(json!({"pending":true,"sampleId":sample,"viewIndex":index}))
    }

    // Only the visible sample changes. Neither the Markdown anchor nor the
    // order of views in the definition should change on a preview click.
    fn switch_canvas_base(
        &mut self,
        id: u64,
        index: usize,
        page: Option<Offset>,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let v = self.board.as_mut().ok_or("Focus Canvas")?;
        if !self.workspace.canvas
            || !self.workspace.bases
            || v.cards_pending()
            || v.base_rows_pending()
            || v.external.is_some()
            || v.pending.is_some()
        {
            return Err("Refresh Canvas when ready");
        }
        let (slot, old) = v
            .base_tiles
            .values
            .iter()
            .enumerate()
            .find_map(|(i, r)| {
                r.as_ref()
                    .ok()
                    .filter(|s| s.id == id)
                    .map(|s| (i, s.clone()))
            })
            .ok_or("Stale sampleId")?;
        let object = v
            .base_tiles
            .wanted
            .get(slot)
            .cloned()
            .ok_or("Missing source")?;
        if let Some(offset) = page {
            if Some(index) != old.index
                || offset == old.offset
                || !offset.valid(old.total, old.columns)
            {
                return Err("Choose a different valid page of the same view");
            }
        } else if Some(index) == old.index {
            return Err("Choose a different view or supply rowStart and columnStart");
        }
        if !old
            .views
            .get(index)
            .is_some_and(|(_, available)| *available)
            || !v.requested_bases().contains(&object)
            || v.stale_sources(&self.v)
            || !v.base_tiles.source.ptr_eq(&Arc::downgrade(&self.v))
        {
            return Err("Choose a different available view on the current sample");
        }
        let tree = self.v.clone();
        let path = v.path.clone();
        let revision = v.data.file_revision().to_owned();
        let tiles = &mut v.base_tiles;
        tiles.busy = true;
        tiles.switch_error = None;
        let writes = tiles.writes.clone();
        let identity = Arc::downgrade(&tiles.generation);
        cx.spawn(async move |this, cx| {
            let cancel = identity.clone();
            let next = cx
                .background_executor()
                .spawn(async move {
                    if !tree.board_revision_matches(&path, &revision) || old.changed(&tree) {
                        return Err("Источник базы изменился".to_owned());
                    }
                    let cancelled = || cancel.strong_count() == 0;
                    let loaded = if let Some(offset) = page {
                        if old.watch.changed(&tree, cancelled) || cancelled() {
                            return Err("Данные базы изменились. Обновите холст".to_owned());
                        }
                        Sample::project(old.data.clone(), offset)
                    } else {
                        Sample::load(
                            &tree,
                            &object,
                            Some((index, &old.path, &old.revision)),
                            Offset::default(),
                            cancelled,
                        )?
                    };
                    if loaded.index != Some(index)
                        || loaded.path != old.path
                        || loaded.revision != old.revision
                        || loaded.changed(&tree)
                        || !tree.board_revision_matches(&path, &revision)
                    {
                        return Err("Представления базы изменились".to_owned());
                    }
                    Ok(loaded)
                })
                .await;
            let _ = this.update(cx, |desk, cx| {
                let current = Arc::downgrade(&desk.v);
                if let Some(view) = desk
                    .watched_boards()
                    .find(|v| identity.ptr_eq(&Arc::downgrade(&v.base_tiles.generation)))
                {
                    let tiles = &mut view.base_tiles;
                    tiles.busy = false;
                    if tiles.source.ptr_eq(&current)
                        && Arc::ptr_eq(&writes, &tiles.writes)
                        && tiles
                            .values
                            .get(slot)
                            .is_some_and(|entry| entry.as_ref().is_ok_and(|s| s.id == id))
                    {
                        match next {
                            Ok(sample) => {
                                let object = tiles.wanted[slot].clone();
                                tiles.choices.retain(|entry| entry.object != object);
                                if tiles.choices.len() >= 32 {
                                    tiles.choices.remove(0);
                                }
                                tiles.choices.push(Choice {
                                    object,
                                    path: sample.path.clone(),
                                    revision: sample.revision.clone(),
                                    index,
                                    offset: sample.offset,
                                });
                                tiles.values[slot] = Ok(sample);
                            }
                            Err(message) => tiles.switch_error = Some((id, compact(&message))),
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
        Ok(())
    }

    pub(super) fn sample_pager(
        &self,
        sample: &Sample,
        (node, block, slot): (&str, usize, usize),
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.appearance.language;
        let id = sample.id;
        let Some(index) = sample.index else {
            return div();
        };
        let mut bar = div().flex().flex_none().items_center().min_w_0().px_1();
        for (vertical, start, size, total, prev, next) in [
            (true, sample.offset.row, ROWS, sample.total, "↑", "↓"),
            (false, sample.offset.column, COLS, sample.columns, "←", "→"),
        ] {
            if total <= size {
                continue;
            }
            let mut axis = div().flex().items_center().flex_1().min_w_0();
            for forward in [false, true] {
                if forward {
                    axis = axis.child(div().flex_1().min_w_0().truncate().text_center().child(
                        format!("{}–{} / {}", start + 1, (start + size).min(total), total),
                    ));
                }
                let target = if forward {
                    Some(start + size).filter(|n| *n < total)
                } else {
                    start.checked_sub(size)
                };
                let arrow = if forward { next } else { prev };
                let Some(target) = target else {
                    axis = axis.child(div().flex_none().px_1().opacity(0.35).child(arrow));
                    continue;
                };
                let mut offset = sample.offset;
                if vertical {
                    offset.row = target;
                } else {
                    offset.column = target;
                }
                let title = match (vertical, forward) {
                    (true, false) => lang.text("Предыдущие строки", "Previous rows"),
                    (true, true) => lang.text("Следующие строки", "Next rows"),
                    (false, false) => lang.text("Предыдущие столбцы", "Previous columns"),
                    (false, true) => lang.text("Следующие столбцы", "Next columns"),
                };
                axis = axis.child(
                    div()
                        .flex_none()
                        .px_1()
                        .cursor_pointer()
                        .hover(|d| d.bg(rgba(0x88888838)))
                        .child(arrow)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(move |s, _, _, cx| {
                                cx.stop_propagation();
                                if s.switch_canvas_base(id, index, Some(offset), cx).is_err() {
                                    s.status = lang
                                        .text(
                                            "Дождитесь обновления базы",
                                            "Wait for the base to refresh",
                                        )
                                        .into();
                                    cx.notify();
                                }
                            }),
                        )
                        .id(SharedString::from(format!(
                            "base-page-{node}-{block}-{slot}-{id}-{vertical}-{forward}"
                        )))
                        .role(Role::Button)
                        .aria_label(title)
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(title).build(w, cx)
                        }),
                );
            }
            bar = bar.child(axis);
        }
        bar
    }

    pub(super) fn sample_header(
        &self,
        sample: &Sample,
        summary: String,
        (node, block, slot): (&str, usize, usize),
        cx: &Context<Self>,
    ) -> Div {
        let id = sample.id;
        let lang = self.appearance.language;
        let mut header = div()
            .flex()
            .min_w_0()
            .items_center()
            .px_1()
            .child(div().min_w_0().flex_1().truncate().child(summary));
        let mut previous = None;
        for forward in [false, true] {
            let Some(index) = sample.adjacent_view(forward) else {
                continue;
            };
            if previous == Some(index) && sample.index.is_none() {
                continue;
            }
            previous = Some(index);
            let title = format!(
                "{} · #{} {}",
                lang.text("Представление", "View"),
                index + 1,
                sample.views[index].0
            );
            header = header.child(
                div()
                    .flex_none()
                    .px_1()
                    .cursor_pointer()
                    .hover(|d| d.bg(rgba(0x88888838)))
                    .child(if forward { "›" } else { "‹" })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |s, _, _, cx| {
                            cx.stop_propagation();
                            if s.switch_canvas_base(id, index, None, cx).is_err() {
                                s.status = lang
                                    .text(
                                        "Дождитесь обновления базы",
                                        "Wait for the base to refresh",
                                    )
                                    .into();
                                cx.notify();
                            }
                        }),
                    )
                    .id(SharedString::from(format!(
                        "base-view-{node}-{block}-{slot}-{id}-{forward}"
                    )))
                    .role(Role::Button)
                    .aria_label(title.clone())
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(title.clone()).build(w, cx)
                    }),
            );
        }
        header
    }
}
