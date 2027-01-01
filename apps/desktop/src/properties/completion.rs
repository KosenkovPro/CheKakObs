use super::*;
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, Weak},
};
use vault::suggest::{Cache, Query};

#[derive(Clone)]
pub(crate) struct Candidate {
    pub path: String,
    pub text: String,
    pub label: String,
    pub selected: bool,
    pub revision: Option<String>,
    pub(super) link_target: Option<Arc<vault::suggest::Choice>>,
    pub base_view: bool,
    pub tag_count: Option<usize>,
    pub tag_draft_count: usize,
    pub tag_canvas_count: usize,
    pub tag_canvas_draft_count: usize,
    pub value_count: Option<usize>,
    pub excluded: bool,
}

pub(crate) type Choices = Vec<Candidate>;

#[derive(Default)]
struct Results {
    rows: Choices,
    ready: bool,
    info: ValueInfo,
}

#[derive(Default, Clone, Copy)]
pub(crate) struct ValueInfo {
    pub skipped: usize,
    pub truncated: bool,
    pub unavailable: bool,
    pub pending: bool,
}

struct ValueCache {
    source_path: String,
    header_digest: String,
    key: String,
    excluded: String,
    catalog: Weak<yaml::Catalog>,
    entries: yaml::ValueSuggestions,
}

struct Job {
    generation: Weak<()>,
    input: EntityId,
    name: Option<Entity<InputState>>,
    key: String,
    inventory: Option<Weak<yaml::Catalog>>,
    text: String,
    format: vault::LinkFormat,
    excluded: String,
    vault: Weak<Vault>,
    result: Rc<RefCell<Results>>,
    _task: Task<()>,
    _alive: Arc<()>,
}

#[derive(Default)]
pub(crate) struct Completion {
    job: RefCell<Option<Job>>,
    values: Arc<std::sync::Mutex<Option<ValueCache>>>,
    catalog_status: std::cell::Cell<Option<ValueInfo>>,
    cache: RefCell<Cache>,
    highlighted_name: RefCell<Option<(String, String)>>,
}

impl Job {
    fn current(
        &self,
        v: &Arc<Vault>,
        format: vault::LinkFormat,
        excluded: &str,
        input: &Entity<InputState>,
        cx: &App,
    ) -> bool {
        self.generation.strong_count() > 0
            && self.input == input.entity_id()
            && self.name.as_ref().is_none_or(|name| {
                let name = name.read(cx);
                !name.is_composing() && name.value().trim() == self.key
            })
            && !input.read(cx).is_composing()
            && self.text == input.read(cx).value().as_ref()
            && self.format == format
            && self.excluded == excluded
            && self.vault.ptr_eq(&Arc::downgrade(v))
    }
}

impl Completion {
    pub(crate) fn highlight_name(
        &self,
        input: &Entity<InputState>,
        name: Option<String>,
        cx: &App,
    ) {
        self.highlighted_name
            .replace(name.map(|name| (input.read(cx).value().to_string(), name)));
    }

    pub(crate) fn selected_name(&self, input: &Entity<InputState>, cx: &App) -> Option<String> {
        self.highlighted_name
            .borrow()
            .as_ref()
            .filter(|(prefix, _)| input.read(cx).value().as_ref() == prefix)
            .map(|(_, name)| name.clone())
    }

    pub(crate) fn name_key(
        &self,
        desk: &Desk,
        existing: &std::collections::HashSet<String>,
        input: &Entity<InputState>,
        event: &KeyDownEvent,
        w: &Window,
        cx: &App,
    ) -> Option<Option<String>> {
        let key = event.keystroke.key.as_str();
        let state = input.read(cx);
        if event.keystroke.modifiers.modified()
            || state.is_composing()
            || !state.focus_handle(cx).is_focused(w)
            || !matches!(key, "up" | "down" | "enter" | "tab" | "escape")
        {
            return None;
        }
        let rows = desk.property_options(&state.value(), existing);
        if rows.is_empty() {
            return None;
        }
        let current = self
            .selected_name(input, cx)
            .and_then(|name| rows.iter().position(|(n, _)| *n == name));
        let next = match key {
            "up" => Some(current.filter(|i| *i > 0).unwrap_or(rows.len()) - 1),
            "down" => Some(current.map_or(0, |i| (i + 1) % rows.len())),
            "escape" if current.is_some() => None,
            "enter" | "tab" if current.is_some() => {
                return Some((!event.is_held).then(|| rows[current.unwrap()].0.clone()));
            }
            _ => return None,
        };
        self.highlight_name(input, next.map(|i| rows[i].0.clone()), cx);
        Some(None)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(crate) fn sync<T: 'static>(
        &self,
        v: Arc<Vault>,
        format: vault::LinkFormat,
        excluded: String,
        path: &str,
        snapshot: &Rope,
        key: &str,
        name: Option<&Entity<InputState>>,
        tag_cache: Cache,
        link_snapshots: impl FnOnce(&Query, &App) -> crate::wiki::LinkSnapshots,
        draft: &ListDraft,
        allow_values: bool,
        catalog: Option<Arc<yaml::Catalog>>,
        catalog_pending: bool,
        input: &Entity<InputState>,
        cx: &mut Context<T>,
    ) {
        let key = name.map_or_else(|| key.to_owned(), |n| n.read(cx).value().trim().to_owned());
        let tags = vault::tags::tag_key(&key);
        self.catalog_status.set(None);
        let mut job = self.job.borrow_mut();
        if job.as_ref().is_some_and(|j| {
            j.key == key
                && j.current(&v, format, &excluded, input, cx)
                && j.inventory.as_ref().is_none_or(|old| {
                    catalog
                        .as_ref()
                        .is_some_and(|c| old.ptr_eq(&Arc::downgrade(c)))
                })
        }) {
            return;
        }
        job.take();
        if input.read(cx).is_composing() || name.is_some_and(|n| n.read(cx).is_composing()) {
            return;
        }
        let text = input.read(cx).value();
        let query = if tags {
            Query::property_tag(&text)
        } else {
            Query::property(&text)
        };
        let inventory = if query.is_none() {
            if tags
                || !allow_values
                || key.is_empty()
                || text.starts_with("[[")
                || text.starts_with("![[")
            {
                return;
            }
            let Some(data) = &catalog else {
                self.catalog_status.set(Some(ValueInfo {
                    pending: catalog_pending,
                    unavailable: !catalog_pending,
                    ..Default::default()
                }));
                return;
            };
            let folded = key.to_lowercase();
            if data
                .keys
                .binary_search_by(|k| k.folded.cmp(&folded))
                .is_err()
            {
                return;
            }
            Some(Arc::downgrade(data))
        } else {
            None
        };
        let omitted: Arc<std::collections::BTreeSet<String>> = Arc::new(
            draft
                .items
                .iter()
                .map(|text| {
                    if tags {
                        text.trim().trim_start_matches('#').to_lowercase()
                    } else {
                        text.to_lowercase()
                    }
                })
                .collect(),
        );
        let values = self.values.clone();
        let value_key = key.clone();
        let prefix = text.to_string();
        let embed = text.starts_with('!');
        let from = path.to_owned();
        let vault = Arc::downgrade(&v);
        let rules_text = excluded.clone();
        let result = Rc::new(RefCell::new(Results::default()));
        let snapshot = snapshot.clone();
        let cache = if tags {
            tag_cache
        } else {
            self.cache.borrow().clone()
        };
        let mut targets = query
            .as_ref()
            .map(|q| link_snapshots(q, cx))
            .unwrap_or_default();
        let out = result.clone();
        let alive = Arc::new(());
        let flag = Arc::downgrade(&alive);
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(100))
                .await;
            let Some(query) = query else {
                let Some(catalog) = catalog else { return };
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let stopped = || flag.strong_count() == 0;
                        let mut cache = values.lock().unwrap();
                        if stopped() {
                            return None;
                        }
                        let header = yaml_prefix(&snapshot);
                        let header_digest = crate::mcp_session::digest_hex(&header);
                        if !cache.as_ref().is_some_and(|c| {
                            c.source_path == from
                                && c.header_digest == header_digest
                                && c.key == value_key
                                && c.excluded == rules_text
                                && c.catalog.ptr_eq(&Arc::downgrade(&catalog))
                        }) {
                            let rules = vault::Exclusions::parse(&rules_text).unwrap_or_default();
                            let entries = catalog.value_suggestions(
                                &v, &from, &value_key, &header, &rules, stopped,
                            )?;
                            *cache = Some(ValueCache {
                                source_path: from.clone(),
                                header_digest,
                                key: value_key,
                                excluded: rules_text,
                                catalog: Arc::downgrade(&catalog),
                                entries,
                            });
                        }
                        let entries = &cache.as_ref()?.entries;
                        let rows = entries
                            .matches(&prefix, &omitted, stopped)
                            .into_iter()
                            .map(|(text, count, excluded)| Candidate {
                                label: text.clone(),
                                text,
                                path: from.clone(),
                                revision: None,
                                link_target: None,
                                base_view: false,
                                selected: false,
                                excluded,
                                tag_count: None,
                                tag_draft_count: 0,
                                tag_canvas_count: 0,
                                tag_canvas_draft_count: 0,
                                value_count: Some(count),
                            })
                            .collect();
                        Some(Results {
                            rows,
                            ready: true,
                            info: ValueInfo {
                                skipped: entries.skipped,
                                truncated: entries.truncated,
                                ..Default::default()
                            },
                        })
                    })
                    .await;
                *out.borrow_mut() = result.unwrap_or(Results {
                    ready: true,
                    info: ValueInfo {
                        unavailable: true,
                        ..Default::default()
                    },
                    ..Default::default()
                });
                let _ = this.update(cx, |_, cx| cx.notify());
                return;
            };
            // File names can be shown before alias metadata is available.
            for (query, ready) in query
                .first_pass()
                .into_iter()
                .map(|q| (q, false))
                .chain(std::iter::once((query, true)))
            {
                let omitted = omitted.clone();
                let (v, from, cache, flag, rules_text, snapshot) = (
                    v.clone(),
                    from.clone(),
                    cache.clone(),
                    flag.clone(),
                    rules_text.clone(),
                    snapshot.clone(),
                );
                let overlays = if ready {
                    std::mem::take(&mut targets)
                } else {
                    Default::default()
                };
                let rows = cx
                    .background_executor()
                    .spawn(async move {
                        let cancelled = || flag.strong_count() == 0;
                        let rules = vault::Exclusions::parse(&rules_text).unwrap_or_default();
                        let draft = if !ready {
                            String::new()
                        } else if query.is_tag() || query.searches_fragments() {
                            snapshot.to_string()
                        } else {
                            yaml_prefix(&snapshot)
                        };
                        let mut seen = std::collections::HashSet::new();
                        let cache = overlays.apply(cache, &query, &flag);
                        cache
                            .property_choices(&v, &from, &draft, &query, &rules, cancelled)
                            .filter_map(|hit| {
                                if hit.path.len() > 4096 || hit.needs_id() {
                                    return None;
                                }
                                let mut text = hit.render(&v, &from, format).ok()?;
                                if embed {
                                    text.insert(0, '!');
                                }
                                if text.len() > 32000 || text.chars().any(char::is_control) {
                                    return None;
                                }
                                if query.is_tag() {
                                    text = vault::tags::property_tag("tags", &text)?.to_owned();
                                } else {
                                    let actual = v.property_link_text(&from, &text)?;
                                    if actual.path != hit.path
                                        || actual.kind == vault::FileKind::MissingNote
                                    {
                                        return None;
                                    }
                                }
                                if omitted.contains(&text.to_lowercase())
                                    || !seen.insert(text.clone())
                                {
                                    return None;
                                }
                                Some(Candidate {
                                    revision: hit.source_revision().map(str::to_owned),
                                    link_target: (hit.is_alias() || hit.note_fragment())
                                        .then(|| Arc::new(hit.clone())),
                                    base_view: hit.base_view().is_some(),
                                    tag_count: hit.tag_count,
                                    tag_draft_count: hit.tag_draft_count,
                                    tag_canvas_count: hit.tag_canvas_count,
                                    tag_canvas_draft_count: hit.tag_canvas_draft_count,
                                    value_count: None,
                                    excluded: hit.excluded,
                                    selected: false,
                                    label: hit.label,
                                    path: hit.path,
                                    text,
                                })
                            })
                            .take(6)
                            .collect::<Choices>()
                    })
                    .await;
                {
                    let mut results = out.borrow_mut();
                    let mut rows = rows;
                    // Alias results may reorder the list while the user is navigating.
                    if let Some(selected) = results.rows.iter().find(|r| r.selected) {
                        if let Some(row) = rows
                            .iter_mut()
                            .find(|r| r.text == selected.text && r.path == selected.path)
                        {
                            row.selected = true;
                        } else {
                            rows.truncate(5);
                            rows.push(selected.clone());
                        }
                    }
                    *results = Results {
                        rows,
                        ready,
                        ..Default::default()
                    };
                }
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        *job = Some(Job {
            generation: Arc::downgrade(&draft.generation),
            input: input.entity_id(),
            name: name.cloned(),
            key,
            inventory,
            text: text.to_string(),
            format,
            excluded,
            vault,
            result,
            _task: task,
            _alive: alive,
        });
    }

    pub(crate) fn value_info(&self) -> Option<ValueInfo> {
        if let Some(info) = self.catalog_status.get() {
            return Some(info);
        }
        let job = self.job.borrow();
        let j = job.as_ref()?;
        j.inventory.as_ref()?;
        let results = j.result.borrow();
        Some(ValueInfo {
            pending: !results.ready,
            ..results.info
        })
    }

    pub(crate) fn choices(
        &self,
        d: &Desk,
        input: &Entity<InputState>,
        cx: &App,
    ) -> Option<Choices> {
        self.rows(d, input, cx, true)
    }

    fn rows(
        &self,
        d: &Desk,
        input: &Entity<InputState>,
        cx: &App,
        final_only: bool,
    ) -> Option<Choices> {
        if self.catalog_status.get().is_some_and(|info| info.pending) {
            return None;
        }
        let job = self.job.borrow();
        if let Some(j) = job.as_ref().filter(|j| {
            j.current(
                &d.v,
                d.workspace.links,
                &d.workspace.search.excluded,
                input,
                cx,
            )
        }) {
            if j.inventory.as_ref().is_some_and(|old| {
                !d.sidebar
                    .catalog
                    .names(&d.v)
                    .is_some_and(|current| old.ptr_eq(&Arc::downgrade(current)))
            }) {
                return None;
            }
            let result = j.result.borrow();
            return (result.ready || !final_only).then(|| result.rows.clone());
        }
        // sync starts every eligible query before the MCP form is read.
        // An invalid tag prefix (including "[[") has no pending link search.
        Some(Vec::new())
    }

    pub(crate) fn highlight(&self, text: Option<&str>) {
        if let Some(j) = self.job.borrow().as_ref() {
            for row in &mut j.result.borrow_mut().rows {
                row.selected = Some(row.text.as_str()) == text;
            }
        }
    }

    // Some(None) consumes the key without replacing the input or saving.
    pub(crate) fn key(
        &self,
        d: &Desk,
        input: &Entity<InputState>,
        event: &KeyDownEvent,
        w: &Window,
        cx: &App,
    ) -> Option<Option<String>> {
        let key = event.keystroke.key.as_str();
        if event.keystroke.modifiers.modified()
            || !matches!(key, "up" | "down" | "enter" | "tab" | "escape")
            || !input.read(cx).focus_handle(cx).is_focused(w)
        {
            return None;
        }
        let rows = self.rows(d, input, cx, false)?;
        if rows.is_empty() {
            return None;
        }
        let index = rows.iter().position(|row| row.selected);
        let next = match key {
            "up" => Some(index.filter(|i| *i > 0).unwrap_or(rows.len()) - 1),
            "down" => Some(index.map_or(0, |i| (i + 1) % rows.len())),
            "escape" if index.is_some() => None,
            "enter" | "tab" if index.is_some() => {
                return Some((!event.is_held).then(|| rows[index.unwrap()].text.clone()));
            }
            _ => return None,
        };
        self.highlight(next.map(|i| rows[i].text.as_str()));
        Some(None)
    }

    pub(crate) fn accepts(
        &self,
        d: &Desk,
        input: &Entity<InputState>,
        text: &str,
        cx: &App,
    ) -> bool {
        let Some(row) = self
            .rows(d, input, cx, false)
            .and_then(|rows| rows.into_iter().find(|row| row.text == text))
        else {
            return false;
        };
        // The editor snapshot guards the current note. Named views depend
        // on the base definition, which uses a separate revision check.
        let stale = if row.base_view {
            row.revision
                .as_ref()
                .is_none_or(|rev| d.v.base_changed(&row.path, rev))
        } else {
            row.revision
                .as_ref()
                .is_some_and(|rev| d.v.changed(&row.path, rev))
        };
        if stale
            || row
                .link_target
                .as_ref()
                .is_some_and(|hit| d.confirm_wiki_target(hit, cx).is_none())
        {
            self.job.borrow_mut().take();
            self.cache.replace(Cache::default());
            return false;
        }
        true
    }

    pub(crate) fn buttons<T: 'static>(
        &self,
        d: &Desk,
        input: &Entity<InputState>,
        cx: &Context<T>,
        choose: fn(&mut T, &str, &mut Window, &mut Context<T>),
    ) -> Option<Div> {
        let lang = d.appearance.language;
        let mut panel = div().flex().flex_col().min_w_0().w_full().text_xs();
        let mut messages = Vec::new();
        if let Some(info) = self.value_info() {
            if info.pending {
                messages.push(lang.text("Поиск значений…", "Finding values…").to_owned());
            } else if info.unavailable {
                messages.push(
                    lang.text("Значения недоступны", "Values unavailable")
                        .to_owned(),
                );
            }
            if info.skipped > 0 {
                messages.push(format!(
                    "{} · {}",
                    lang.text("Пропущено файлов", "Files skipped"),
                    info.skipped
                ));
            }
            if info.truncated {
                messages.push(
                    lang.text("Список значений неполный", "Partial value list")
                        .to_owned(),
                );
            }
        }
        if !messages.is_empty() {
            panel = panel.child(div().text_color(d.muted_text()).child(messages.join(" · ")));
        }
        let choices = self.rows(d, input, cx, false).unwrap_or_default();
        if choices.is_empty() {
            return (!messages.is_empty()).then_some(panel);
        }
        let hover = d.selected();
        let job = self.job.borrow();
        let marker = Rc::downgrade(&job.as_ref()?.result);
        for (
            i,
            Candidate {
                path,
                text,
                label: caption,
                link_target,
                base_view,
                tag_count,
                tag_draft_count,
                tag_canvas_count,
                tag_canvas_draft_count,
                value_count,
                excluded,
                selected,
                ..
            },
        ) in choices.into_iter().enumerate()
        {
            let input = input.clone();
            let marker = marker.clone();
            let previous = input.read(cx).value();
            let label = if let Some(count) = tag_count.or(value_count) {
                let lang = d.appearance.language;
                let suffix = if excluded {
                    lang.text(" · исключено", " · excluded")
                } else {
                    ""
                };
                let detail = if tag_count.is_some() {
                    crate::wiki::tag_detail(
                        lang,
                        count,
                        tag_draft_count,
                        tag_canvas_count,
                        tag_canvas_draft_count,
                    )
                } else {
                    format!("{} {count}", lang.text("Заметок", "Notes"))
                };
                format!("{caption} · {detail}{suffix}")
            } else if base_view {
                format!(
                    "{caption} · {} · {path}",
                    lang.text("Представление базы", "Base view")
                )
            } else if link_target.is_some_and(|c| c.draft_alias() || c.draft_fragment()) {
                format!(
                    "{caption} · {} · {path} · {text}",
                    lang.text("Черновик", "Draft")
                )
            } else {
                format!("{caption} · {path} · {text}")
            };
            panel = panel.child(
                div()
                    .id(("property-completion", i))
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .when(selected, |el| el.bg(hover).text_color(d.accent()))
                    .hover(move |el| el.bg(hover))
                    .truncate()
                    .child(label)
                    .on_mouse_down(MouseButton::Left, |_, w, cx| {
                        w.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        if marker.upgrade().is_some()
                            && !input.read(cx).is_composing()
                            && input.read(cx).value() == previous
                        {
                            choose(s, &text, w, cx);
                        }
                    })),
            );
        }
        Some(
            panel.child(
                div()
                    .text_color(d.muted_text())
                    .child(d.appearance.language.text(
                        "↑ ↓ Выбрать   Enter / Tab Подставить   Esc Снять выбор",
                        "↑ ↓ Select   Enter / Tab Insert   Esc Clear selection",
                    )),
            ),
        )
    }
}

impl Desk {
    pub(crate) fn property_completion_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(p) = &self.picker else {
            return false;
        };
        let picker::Mode::Property(edit) = &p.mode else {
            return false;
        };
        if !edit.confirm
            && let Some(action) =
                edit.draft
                    .shortcut(edit.op, edit.extra.as_ref().unwrap_or(&p.input), e, w, cx)
        {
            if !e.is_held {
                self.stage_property(action, w, cx);
            }
            w.prevent_default();
            cx.stop_propagation();
            return true;
        }
        if !edit.confirm
            && matches!(edit.op, Op::Add(_))
            && let Some(choice) = edit
                .completion
                .name_key(self, &edit.existing, &p.input, e, w, cx)
        {
            if let Some(name) = choice {
                self.set_property_name(name, w, cx);
            }
            w.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return true;
        }
        if edit.confirm
            || !matches!(
                edit.op,
                Op::Add(Format::Text | Format::List) | Op::Append | Op::Value(_)
            )
        {
            return false;
        }
        let input = edit.extra.as_ref().unwrap_or(&p.input);
        let Some(value) = edit.completion.key(self, input, e, w, cx) else {
            if e.keystroke.key == "escape"
                && edit.draft.editing.is_some()
                && !input.read(cx).is_composing()
            {
                if !e.is_held {
                    self.stage_property(DraftAction::CancelEdit, w, cx);
                }
                w.prevent_default();
                cx.stop_propagation();
                return true;
            }
            return false;
        };
        if let Some(text) = value {
            self.choose_property_link(&text, w, cx);
        }
        w.prevent_default();
        cx.stop_propagation();
        cx.notify();
        true
    }

    pub(super) fn choose_property_link(
        &mut self,
        text: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = &self.picker else { return };
        let picker::Mode::Property(edit) = &p.mode else {
            return;
        };
        if !edit.confirm
            && self
                .tabs
                .get(self.active)
                .is_some_and(|t| edit.current(t, cx))
            && edit
                .completion
                .accepts(self, edit.extra.as_ref().unwrap_or(&p.input), text, cx)
        {
            self.choose_property_value(text, w, cx);
        } else {
            cx.notify();
        }
    }

    pub(crate) fn sync_property_completion(&self, cx: &mut Context<Self>) {
        let Some(p) = &self.picker else { return };
        let picker::Mode::Property(edit) = &p.mode else {
            return;
        };
        if !edit.confirm
            && matches!(
                edit.op,
                Op::Add(Format::Text | Format::List) | Op::Value(_) | Op::Append
            )
        {
            edit.completion.sync(
                self.v.clone(),
                self.workspace.links,
                self.workspace.search.excluded.clone(),
                &edit.path,
                &edit.snapshot,
                &edit.key,
                matches!(edit.op, Op::Add(_)).then_some(&p.input),
                self.wiki.cache.clone(),
                |query, cx| self.wiki_link_drafts(query, &edit.path, cx),
                &edit.draft,
                edit._names.is_some(),
                self.sidebar.catalog.names(&self.v).cloned(),
                self.sidebar.catalog.name_coverage(&self.v).is_none(),
                edit.extra.as_ref().unwrap_or(&p.input),
                cx,
            );
        }
    }
}
