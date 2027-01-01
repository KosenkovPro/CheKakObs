use super::*;

pub(crate) struct Cursor {
    pub focus: FocusHandle,
    pub selected: Option<MarkItem>,
}

pub(crate) enum Step {
    Select(Option<usize>),
    Focus,
    Scroll(Pixels),
    Fold(MarkItem),
    Open(MarkItem),
    Copy(usize),
    Transfer(MoveKey),
    Reveal(MarkItem),
    Edit(MarkItem),
    Exit,
}

pub(crate) enum MoveKey {
    PickUp(usize),
    Place(MarkItem, bool),
    Root,
    Cancel,
    Ignore,
}

impl Cursor {
    pub fn new(focus: FocusHandle) -> Self {
        Self {
            focus,
            selected: None,
        }
    }

    fn fingerprint(item: &MarkItem) -> String {
        crate::mcp_session::digest_hex(&serde_json::to_string(item).expect("serializable bookmark"))
    }

    pub fn snapshot(
        &self,
        scroll: &UniformListScrollHandle,
        d: &Desk,
    ) -> Option<vault::BookmarkPosition> {
        let y = f32::from(-scroll.0.borrow().base_handle.offset().y)
            .clamp(0., vault::OutlineState::MAX_SCROLL as f32);
        if self.selected.is_none() && y == 0. {
            return None;
        }
        let rows = d.visible_marks();
        let selected = self
            .position(&rows)
            .map(|i| Self::fingerprint(&rows.rows[i].1.item));
        let offset = y / crate::tree_style::Style::new(d).row_height;
        let top = rows
            .rows
            .get(offset as usize)
            .map(|(_, row)| Self::fingerprint(&row.item));
        let fraction = if top.is_some() {
            (offset.fract() * 1000.) as u16
        } else {
            0
        };
        (selected.is_some() || y > 0.).then_some(vault::BookmarkPosition {
            selected,
            top,
            fraction,
            scroll_y: y.round() as u32,
        })
    }

    pub fn restored(
        saved: Option<&vault::BookmarkPosition>,
        d: &Desk,
    ) -> (Option<MarkItem>, UniformListScrollHandle) {
        let scroll = UniformListScrollHandle::default();
        let Some(saved) = saved else {
            return (None, scroll);
        };
        let rows = d.visible_marks();
        let mut selected = None;
        let mut anchor = None;
        for (i, (_, row)) in rows.rows.iter().enumerate() {
            let key = Self::fingerprint(&row.item);
            if saved.selected.as_ref() == Some(&key) {
                selected = Some(row.item.clone());
            }
            if saved.top.as_ref() == Some(&key) {
                anchor = Some(i);
            }
            if (selected.is_some() || saved.selected.is_none())
                && (anchor.is_some() || saved.top.is_none())
            {
                break;
            }
        }
        // Keep a deliberate wheel scroll independent of the keyboard cursor.
        let height = crate::tree_style::Style::new(d).row_height;
        let y = anchor
            .map_or(saved.scroll_y as f32, |i| {
                (i as f32 + f32::from(saved.fraction) / 1000.) * height
            })
            .min(rows.rows.len().saturating_sub(1) as f32 * height)
            .min(vault::OutlineState::MAX_SCROLL as f32);
        scroll
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.), -px(y)));
        (selected, scroll)
    }

    pub fn page(&self, scroll: &UniformListScrollHandle, desk: &Desk) -> usize {
        crate::tree_selection::page_step(scroll, crate::tree_style::Style::new(desk).row_height)
    }

    fn position(&self, rows: &Rows) -> Option<usize> {
        let key = self.selected.as_ref()?;
        rows.rows.iter().position(|(_, r)| &r.item == key)
    }

    pub fn absolute(&self, rows: &Rows) -> Option<usize> {
        self.position(rows).map(|pos| rows.rows[pos].0)
    }

    pub fn select(&mut self, pos: Option<usize>, rows: &Rows, scroll: &UniformListScrollHandle) {
        self.selected = pos.and_then(|i| {
            let item = &rows.rows.get(i)?.1.item;
            scroll.scroll_to_item(i, ScrollStrategy::Nearest);
            Some(item.clone())
        });
    }

    pub fn navigate(&self, rows: &Rows, direction: &str, page: usize) -> Option<Step> {
        let last = rows.rows.len().checked_sub(1)?;
        let current = self.position(rows);
        let at = current.unwrap_or(0);
        let row = &rows.rows[at].1;
        let pos = match direction {
            "first" => 0,
            "last" => last,
            "up" => at.saturating_sub(1),
            "down" if current.is_none() => 0,
            "down" => (at + 1).min(last),
            "pageUp" => at.saturating_sub(page),
            "pageDown" => (at + page).min(last),
            "left" | "right" if current.is_none() => 0,
            "left" | "right" if row.item.group() && row.folded == (direction == "right") => {
                return Some(Step::Fold(row.item.clone()));
            }
            "left" => rows.rows[..at]
                .iter()
                .rposition(|(_, r)| r.depth < row.depth)
                .unwrap_or(at),
            "right"
                if rows
                    .rows
                    .get(at + 1)
                    .is_some_and(|(_, r)| r.depth > row.depth) =>
            {
                at + 1
            }
            "right" => at,
            _ => return None,
        };
        Some(Step::Select(Some(pos)))
    }

    pub fn describe(
        &self,
        rows: &Rows,
        scroll: &UniformListScrollHandle,
        d: &Desk,
        w: &Window,
        view: &serde_json::Value,
    ) -> serde_json::Value {
        let index = self.absolute(rows);
        let page = self.page(scroll, d);
        let focused = self.focus.is_focused(w);
        let handle = scroll.0.borrow().base_handle.clone();
        let scroll_y = f32::from(-handle.offset().y);
        let max_scroll_y = f32::from(handle.max_offset().y);
        let height = crate::tree_style::Style::new(d).row_height;
        let range = crate::tree_selection::viewport_range(scroll, height, rows.rows.len())
            .map(|[first, last]| [rows.rows[first].0, rows.rows[last].0]);
        let token = crate::mcp_session::digest_hex(
            &serde_json::json!([
                "bookmark-navigation/v3",
                range,
                format!("{:?}", w.window_handle().window_id()),
                view,
                rows.stamp(),
                index,
                page,
                focused,
                scroll_y,
                max_scroll_y
            ])
            .to_string(),
        );
        serde_json::json!({"cursor":index,"viewportRange":range,"focused":focused,"pageStep":page,
            "scrollY":scroll_y,"maxScrollY":max_scroll_y,"token":token})
    }

    pub fn command(
        &self,
        rows: &Rows,
        scroll: &UniformListScrollHandle,
        d: &Desk,
        a: &serde_json::Value,
        w: &Window,
    ) -> Result<Step, &'static str> {
        if d.mark_edit.is_some()
            || a.get("path").is_some()
            || a["navigationToken"] != self.describe(rows, scroll, d, w, &a["view"])["token"]
        {
            return Err("Refresh bookmark navigation for the selected window");
        }
        let op = a["operation"].as_str().unwrap_or("");
        crate::mcp_session::check_parameters(
            a,
            match op {
                "navigate" => &["view", "direction", "navigationToken"],
                "select" => &["view", "index", "navigationToken"],
                "clearSelection" | "focus" | "returnFocus" => &["view", "navigationToken"],
                "scroll" => &["view", "navigationToken", "pixels"],
                _ => return Err("Unknown navigation operation"),
            },
        )?;
        match op {
            "focus" => Ok(Step::Focus),
            "returnFocus" if self.focus.is_focused(w) => Ok(Step::Exit),
            "returnFocus" => Err("Focus the bookmarks panel first"),
            "scroll" => {
                let pixels = a["pixels"].as_u64().ok_or("Missing scroll position")?;
                let max = scroll.0.borrow().base_handle.max_offset().y;
                Ok(Step::Scroll(px(pixels as f32).min(max)))
            }
            "navigate" => self
                .navigate(
                    rows,
                    a["direction"].as_str().unwrap_or(""),
                    self.page(scroll, d),
                )
                .ok_or("Unavailable direction or empty bookmarks"),
            "select" => {
                let index = a["index"].as_u64().ok_or("Missing bookmark index")? as usize;
                let pos = rows
                    .rows
                    .binary_search_by_key(&index, |(i, _)| *i)
                    .map_err(|_| "Select a visible bookmark")?;
                Ok(Step::Select(Some(pos)))
            }
            _ => Ok(Step::Select(None)),
        }
    }

    pub fn key(&self, rows: &Rows, e: &KeyDownEvent, page: usize, desk: &Desk) -> Option<Step> {
        if let Some(dir) = outline::direction(e, true) {
            return self.navigate(rows, dir, page);
        }
        let m = e.keystroke.modifiers;
        let key = e.keystroke.key.as_str();
        let shortcut = crate::hotkeys::chord(&e.keystroke);
        let chord = shortcut.as_deref();
        if chord == Some("Ctrl+X") {
            let pos = self.position(rows).filter(|_| !e.is_held);
            return Some(Step::Transfer(pos.map_or(MoveKey::Ignore, MoveKey::PickUp)));
        }
        if (matches!(chord, Some("Ctrl+V" | "Ctrl+Shift+V")) || key == "escape" && !m.modified())
            && desk
                .mark_transfer
                .as_ref()
                .is_some_and(|s| desk.valid_mark_drag(s))
        {
            return Some(Step::Transfer(if e.is_held {
                MoveKey::Ignore
            } else if key == "escape" {
                MoveKey::Cancel
            } else if let Some(pos) = self.position(rows) {
                let item = &rows.rows[pos].1.item;
                MoveKey::Place(item.clone(), item.group() && !m.shift)
            } else if self.selected.is_none() && !m.shift {
                MoveKey::Root
            } else {
                MoveKey::Ignore
            }));
        }
        if e.keystroke.key == "enter"
            && m.shift
            && !m.control
            && !m.platform
            && !m.alt
            && !e.is_held
        {
            let item = &rows.rows[self.position(rows)?].1.item;
            return reveal::path(item).map(|_| Step::Reveal(item.clone()));
        }
        if e.is_held
            || (m.platform && !cfg!(target_os = "macos"))
            || (m.alt || m.shift) && !(key == "enter" && crate::hotkeys::primary(m))
        {
            return None;
        }
        match e.keystroke.key.as_str() {
            _ if chord == Some("Ctrl+C") => Some(Step::Copy(self.position(rows)?)),
            "f2" if !m.control && !m.platform => {
                Some(Step::Edit(rows.rows[self.position(rows)?].1.item.clone()))
            }
            "escape" if self.position(rows).is_some() => Some(Step::Select(None)),
            "escape" => Some(Step::Exit),
            "enter" => {
                let item = rows.rows[self.position(rows)?].1.item.clone();
                Some(if item.group() {
                    Step::Fold(item)
                } else {
                    Step::Open(item)
                })
            }
            _ => None,
        }
    }
}

impl Desk {
    pub(crate) fn pick_up_mark(
        &mut self,
        snapshot: &std::rc::Rc<Rows>,
        row: &vault::MarkRow,
        cx: &mut Context<Self>,
    ) -> bool {
        let label = if !row.title.is_empty() {
            row.title.clone()
        } else {
            match &row.item {
                MarkItem::Target(m) => target_label(m, self.appearance.language),
                MarkItem::File(p) => p.clone(),
                _ => return false,
            }
        };
        let drag = mark_edit::Drag {
            snapshot: std::rc::Rc::downgrade(snapshot),
            item: row.item.clone(),
            label,
        };
        if !self.valid_mark_drag(&drag) {
            return false;
        }
        self.mark_transfer = Some(std::rc::Rc::new(drag));
        cx.notify();
        true
    }

    pub(crate) fn transfer_mark_key(
        &mut self,
        rows: &std::rc::Rc<Rows>,
        key: MoveKey,
        cx: &mut Context<Self>,
    ) {
        if !rows.current(self) {
            return;
        }
        match key {
            MoveKey::PickUp(pos) => {
                if let Some((_, row)) = rows.rows.get(pos) {
                    self.pick_up_mark(rows, row, cx);
                }
            }
            MoveKey::Cancel => {
                self.mark_transfer = None;
                cx.notify();
            }
            MoveKey::Place(dest, inside) => {
                if let Some(source) = self.mark_transfer.clone()
                    && source.item != dest
                {
                    self.finish_mark_transfer(&source, Some(dest), inside, cx);
                }
            }
            MoveKey::Root => {
                if let Some(source) = self.mark_transfer.clone() {
                    self.finish_mark_transfer(&source, None, false, cx);
                }
            }
            MoveKey::Ignore => {}
        }
    }

    pub(crate) fn marks_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.left || !self.bookmarks || !self.mark_cursor.focus.is_focused(w) {
            return false;
        }
        let rows = self.visible_marks();
        let step = self.mark_cursor.key(
            &rows,
            e,
            self.mark_cursor.page(&self.mark_scroll, self),
            self,
        );
        if step.is_none() && !matches!(e.keystroke.key.as_str(), "enter" | "escape") {
            return false;
        }
        cx.stop_propagation();
        w.prevent_default();
        if self.jump_busy(cx)
            || self.mark_edit.is_some()
            || cx.has_active_drag()
            || !self.workspace.bookmarks_enabled
        {
            return true;
        }
        match step {
            Some(Step::Select(pos)) => self.mark_cursor.select(pos, &rows, &self.mark_scroll),
            Some(Step::Reveal(item)) => {
                if let Some(path) = reveal::available(self, &item) {
                    self.reveal_tree_path(path.to_owned(), w, cx);
                }
            }
            Some(Step::Transfer(key)) => self.transfer_mark_key(&rows, key, cx),
            Some(Step::Copy(pos)) => {
                let row = &rows.rows[pos].1;
                clipboard::copy_default(row, self.appearance.language, cx);
            }
            Some(Step::Edit(item)) => self.change_mark(Action::Rename(item), w, cx),
            Some(Step::Fold(item)) => self.organize_marks(MarkChange::Fold(item), cx),
            Some(Step::Open(item)) => self.open_mark_item(
                item,
                crate::search_panel::SearchOpen::from_modifiers(e.keystroke.modifiers),
                w,
                cx,
            ),
            Some(Step::Exit) => self.focus_document(w, cx),
            _ => {}
        }
        cx.notify();
        true
    }
}
