use super::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::atomic::AtomicU64;

static NEXT: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy)]
pub(crate) enum Origin {
    Move(EntityId),
    Duplicate,
    New,
    Restore,
}

pub(crate) type Windows = BTreeMap<String, Link>;
pub(crate) struct Link {
    pub window: AnyWindowHandle,
    pub view: Entity<Desk>,
    pub session: Rc<RefCell<mcp::Session>>,
    _closed: Subscription,
}
pub(crate) struct Host {
    pub key: String,
    pub anchor: Option<String>,
    pub(super) parent: WeakEntity<Desk>,
    owner: AnyWindowHandle,
    epoch: Arc<()>,
}
impl Host {
    // Defer cross-window dispatch so an MCP call in the owner never tries
    // to re-enter that same Desk while updating the satellite.
    pub(super) fn route(
        &self,
        action: impl FnOnce(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
        cx: &mut Context<Desk>,
    ) {
        let key = self.key.clone();
        let epoch = self.epoch.clone();
        let owner = self.owner;
        let parent = self.parent.clone();
        let id = cx.entity_id();
        cx.defer(move |cx| {
            let _ = owner.update(cx, |_, w, cx| {
                parent.update(cx, |s, cx| {
                    if Arc::ptr_eq(&s.window_epoch, &epoch)
                        && s.graph_windows
                            .get(&key)
                            .is_some_and(|link| link.view.entity_id() == id)
                        && !s.jump_busy(cx)
                        && !s.mcp_dialog_open()
                    {
                        action(s, w, cx);
                    }
                })
            });
        });
    }
}
impl Desk {
    pub(crate) fn capture_graph_windows(&self, cx: &mut App) -> Vec<vault::GraphWindowState> {
        self.graph_windows
            .values()
            .filter_map(|link| {
                let placement = link
                    .window
                    .update(cx, |_, win, cx| placement::capture(win, cx))
                    .ok()?;
                let child = link.view.read(cx);
                Some(vault::GraphWindowState {
                    graph: child.graph.as_ref()?.state(true, cx),
                    panel: child.graph.as_ref()?.panel_open,
                    placement,
                })
            })
            .collect()
    }

    pub(crate) fn graph_watches(&self, cx: &App) -> Vec<Arc<vault::graph::Snapshot>> {
        self.graph_tabs()
            .filter(|g| self.graph_visible(g.query.entity_id()) && !g.loading && g.error.is_none())
            .filter_map(|g| g.snapshot.clone())
            .chain(
                self.graph_windows
                    .values()
                    .filter_map(|link| link.view.read(cx).graph_watch()),
            )
            .collect()
    }

    pub(crate) fn refresh_graph_watches(
        &mut self,
        stale: &[Arc<vault::graph::Snapshot>],
        cx: &mut Context<Self>,
    ) {
        if stale.is_empty() {
            return;
        }
        let changed = |s: &Desk| {
            s.graph_watch()
                .is_some_and(|current| stale.iter().any(|old| Arc::ptr_eq(old, &current)))
        };
        let redraw = self
            .graph_tabs()
            .filter(|g| {
                self.graph_visible(g.query.entity_id())
                    && !g.loading
                    && g.snapshot
                        .as_ref()
                        .is_some_and(|current| stale.iter().any(|old| Arc::ptr_eq(current, old)))
            })
            .map(|g| g.query.entity_id())
            .collect::<Vec<_>>();
        for id in redraw {
            self.build_graph_for(id, true, cx);
        }
        for link in self.graph_windows.values() {
            if changed(link.view.read(cx)) {
                link.view
                    .update(cx, |child, cx| child.build_graph(true, cx));
            }
        }
    }

    // A note or Canvas save can change edges without replacing the vault Arc. The
    // regular window poll detects index replacement, not this in-place edit.
    pub(crate) fn refresh_detached_graphs_after_save(&self, cx: &mut Context<Self>) {
        if self.graph_windows.is_empty() {
            return;
        }
        let owner = cx.weak_entity();
        let epoch = Arc::downgrade(&self.window_epoch);
        cx.defer(move |cx| {
            let _ = owner.update(cx, |desk, cx| {
                if !epoch.ptr_eq(&Arc::downgrade(&desk.window_epoch)) {
                    return;
                }
                for link in desk.graph_windows.values() {
                    link.view.update(cx, |child, cx| {
                        // A pending vault or exclusion switch owns its own rebuild.
                        if Arc::ptr_eq(&child.v, &desk.v)
                            && child.workspace.search.excluded == desk.workspace.search.excluded
                        {
                            child.build_graph(true, cx);
                            cx.notify();
                        }
                    });
                }
            });
        });
    }

    pub(crate) fn clear_graph_windows(&mut self, cx: &mut Context<Self>) {
        self.graph_opening = None;
        self.graph_pending.clear();
        for (_, link) in std::mem::take(&mut self.graph_windows) {
            let h = link.window;
            drop(link);
            let _ = h.update(cx, |_, win, _| win.remove_window());
        }
    }

    pub(crate) fn poll_graph_windows(&mut self, cx: &mut Context<Self>) {
        if self.graph_windows.is_empty() && !self.graph_tabs().any(|g| g.follow_note) {
            return;
        }
        let anchor = self.graph_bound_note(None).map(|t| t.n.path.clone());
        let mut sources = BTreeMap::new();
        // Resolve only the editors actually watched by graphs, once per tick.
        for graph in self.graph_tabs().chain(
            self.graph_windows
                .values()
                .filter_map(|link| link.view.read(cx).graph.as_ref()),
        ) {
            if let Some(id) = graph.follow_editor
                && !sources.contains_key(&id)
                && let Some((_, h)) = self.graph_sources().find(|(k, _)| *k == id)
            {
                sources.insert(id, self.graph_editor_note(h).map(|t| t.n.path.clone()));
            }
        }
        let opening = Rc::weak_count(&self.window_openings) != 0;
        if let Some(graph) = &mut self.graph
            && graph.follow_source(&sources, anchor.as_deref(), opening, cx)
        {
            self.build_graph(false, cx);
            cx.notify();
        }
        let mut updated = Vec::new();
        for graph in self.graph_tab.iter_mut().chain(&mut self.extra_graphs) {
            if graph.follow_source(&sources, anchor.as_deref(), opening, cx) {
                updated.push(graph.query.entity_id());
                cx.notify();
            }
        }
        for id in updated {
            if self.graph_visible(id) {
                self.build_graph_for(id, false, cx);
            }
        }
        for link in self.graph_windows.values() {
            link.view.update(cx, |child, cx| {
                let reload = !Arc::ptr_eq(&child.v, &self.v)
                    || child.workspace.search.excluded != self.workspace.search.excluded;
                if let Some(host) = &mut child.graph_host
                    && anchor.is_some()
                {
                    host.anchor.clone_from(&anchor);
                }
                if reload
                    || child.appearance != self.appearance
                    || child.workspace.search_enabled != self.workspace.search_enabled
                {
                    child.v = self.v.clone();
                    child.workspace = self.workspace.clone();
                    child.appearance = self.appearance.clone();
                    cx.notify();
                }
                let changed = child.graph.as_mut().is_some_and(|graph| {
                    graph.follow_source(&sources, anchor.as_deref(), opening, cx)
                });
                if reload || changed {
                    child.build_graph(reload, cx);
                    cx.notify();
                }
                child.poll_graph(cx);
            });
        }
    }

    pub(crate) fn spawn_graph_tab(
        &mut self,
        copy: bool,
        id: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, &'static str> {
        if self.graph_opening.is_some()
            || self.graph_host.is_some()
            || self.jump_busy(cx)
            || self.mcp_dialog_open()
            || !self.workspace.graph
        {
            return Err("Завершите текущую операцию перед переносом графа");
        }
        let g = self.graph_by_id(id).ok_or("Вкладка графа изменилась")?;
        if g.busy(cx) {
            return Err("Завершите редактирование графа");
        }
        self.open_graph_window(
            if copy {
                Origin::Duplicate
            } else {
                Origin::Move(id)
            },
            g.state(true, cx),
            g.panel_open,
            None,
            w,
            cx,
        )
    }

    pub(crate) fn open_graph_window(
        &mut self,
        origin: Origin,
        state: vault::GraphState,
        panel: bool,
        saved: Option<&vault::Placement>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, &'static str> {
        let source = match origin {
            Origin::Move(id) => Some(id),
            _ => None,
        };
        let (display_id, bounds) = placement::restore(
            saved,
            crate::placement::parent_display(w, cx),
            [900., 680.],
            cx,
        )
        .ok_or("Экран для графа недоступен")?;
        let key = format!("graph-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let options = WindowOptions {
            focus: !matches!(origin, Origin::Restore),
            app_id: Some(crate::APP_ID.into()),
            display_id,
            window_bounds: Some(bounds),
            titlebar: Some(TitlebarOptions {
                title: Some("Граф — CheKakObs".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let owner = w.window_handle();
        let epoch = self.window_epoch.clone();
        let host = Host {
            key: key.clone(),
            anchor: self
                .visible_note()
                .or_else(|| self.tabs.get(self.active))
                .map(|t| t.n.path.clone()),
            parent: cx.weak_entity(),
            owner,
            epoch: epoch.clone(),
        };
        let (vault, appearance, workspace) = (
            self.v.clone(),
            self.appearance.clone(),
            self.workspace.clone(),
        );
        let slot = Rc::new(RefCell::new(None));
        let out = slot.clone();
        self.graph_pending.insert(key.clone());
        if source.is_some() {
            self.graph_opening = source;
        }
        let lease = Rc::downgrade(&self.window_openings);
        let pending = cx.open_window(options, move |win, cx| {
            let view = cx.new(|cx| {
                let mut child = Desk::build(
                    vault,
                    appearance,
                    workspace,
                    "Открытие графа…".into(),
                    win,
                    cx,
                );
                child.graph_host = Some(host);
                child.right = panel;
                child
            });
            out.replace(Some(view.clone()));
            cx.new(|cx| Root::new(view, win, cx))
        });
        let result_key = key.clone();
        cx.spawn(async move |desk, cx| {
            let _lease = lease;
            let result = pending.await;
            let _ = owner.update(cx, |_, w, cx| {
                desk.update(cx, |s, cx| {
                    let current = s.graph_pending.remove(&key)
                        && Arc::ptr_eq(&s.window_epoch, &epoch)
                        && s.workspace.graph;
                    if current && source.is_some() && s.graph_opening == source {
                        s.graph_opening = None;
                    }
                    let Ok(handle) = result else {
                        if current {
                            s.status = "Не удалось открыть отдельное окно графа".into();
                            if matches!(origin, Origin::Restore) {
                                s.remember_closed(reopen::Closed::Graph(Box::new(state), None));
                            }
                            cx.notify();
                        }
                        return;
                    };
                    let window: AnyWindowHandle = handle.into();
                    let view = slot.take().unwrap();
                    // Use the latest graph parameters after the OS creates the window.
                    // Never remove a replacement tab, even if it has the same title.
                    let mut state = state;
                    if let Some(id) = source {
                        let Some(g) = s.graph_by_id(id).filter(|g| {
                            g.query.entity_id() == id
                                && !g.busy(cx)
                                && !s.jump_busy(cx)
                                && !s.mcp_dialog_open()
                        }) else {
                            let _ = window.update(cx, |_, win, _| win.remove_window());
                            return;
                        };
                        state = g.state(true, cx);
                    }
                    if !current {
                        let _ = window.update(cx, |_, win, _| win.remove_window());
                        return;
                    }
                    state.active = true;
                    if window
                        .update(cx, |_, win, cx| {
                            view.update(cx, |child, cx| {
                                child.v = s.v.clone();
                                child.restore_graph(state, win, cx);
                                cx.notify();
                            })
                        })
                        .is_err()
                    {
                        return;
                    }
                    let weak = cx.weak_entity();
                    let closing = key.clone();
                    let closed = cx.on_window_closed(move |cx, id| {
                        if id != window.window_id() {
                            return;
                        }
                        let weak = weak.clone();
                        let key = closing.clone();
                        cx.defer(move |cx| {
                            let _ = weak.update(cx, |s, cx| {
                                if let Some(link) = s.graph_windows.remove(&key) {
                                    if let Some(g) = &link.view.read(cx).graph {
                                        s.remember_closed(reopen::Closed::Graph(
                                            Box::new(g.state(true, cx)),
                                            None,
                                        ));
                                    }
                                    cx.notify();
                                }
                            });
                        });
                    });
                    s.graph_windows.insert(
                        key,
                        Link {
                            window,
                            view,
                            session: Default::default(),
                            _closed: closed,
                        },
                    );
                    if let Some(id) = source {
                        s.remove_graph_view(id, false, w, cx);
                    }
                    cx.notify();
                })
            });
        })
        .detach();
        Ok(result_key)
    }

    pub(crate) fn dock_graph(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.jump_busy(cx)
            || self.mcp_dialog_open()
            || !self.guard_file_edit(cx)
            || !self.sync(w, cx)
        {
            return Err("Завершите текущую операцию перед возвратом графа");
        }
        let link = self.graph_windows.get(key).ok_or("Окно графа закрыто")?;
        let child = link.view.read(cx);
        let g = child
            .graph
            .as_ref()
            .filter(|g| !g.busy(cx))
            .ok_or("Завершите редактирование графа")?;
        let state = g.state(true, cx);
        self.open_graph_tab(state, w, cx);
        if let Some(link) = self.graph_windows.remove(key) {
            let h = link.window;
            drop(link);
            let _ = h.update(cx, |_, win, _| win.remove_window());
        }
        w.activate_window();
        cx.notify();
        Ok(())
    }

    pub(crate) fn graph_window_view(&self, w: &mut Window, cx: &Context<Self>) -> Div {
        let mut area = div()
            .track_focus(&self.view_focus)
            .capture_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                if s.graph_navigation_key(e, w, cx) {
                    return;
                }
                let Some(host) = &s.graph_host else { return };
                let Some(chord) = hotkeys::chord(&e.keystroke) else {
                    return;
                };
                let Ok(Some(cmd)) = host.parent.read_with(cx, |owner, _| {
                    match hotkeys::resolve(&owner.workspace, &chord)? {
                        Cmd::Quick if owner.workspace.quick_switcher => Some(Cmd::Quick),
                        c @ (Cmd::Close
                        | Cmd::CloseWindow
                        | Cmd::Pin
                        | Cmd::ToggleRight
                        | Cmd::FindTabs
                        | Cmd::RecentTabs
                        | Cmd::Graph(_)) => Some(c),
                        _ => None,
                    }
                }) else {
                    return;
                };
                w.prevent_default();
                cx.stop_propagation();
                if e.is_held || s.graph.as_ref().is_some_and(|g| g.busy(cx)) {
                    return;
                }
                match cmd {
                    Cmd::Close | Cmd::CloseWindow => w.remove_window(),
                    Cmd::Pin | Cmd::ToggleRight => s.action(cmd, w, cx),
                    _ => host.route(
                        move |owner, w, cx| {
                            w.activate_window();
                            owner.action(cmd, w, cx);
                        },
                        cx,
                    ),
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .font_family(crate::fonts::ui())
            .text_sm()
            .bg(self.tab_surface())
            .text_color(self.css_color(
                "--text-normal",
                if self.appearance.light {
                    0x272433
                } else {
                    0xdad7e0
                },
            ));
        let Some(g) = self.graph.as_ref() else {
            return area.child(self.status.clone());
        };
        let lang = self.appearance.language;
        let title = g
            .options
            .local
            .as_ref()
            .map(|p| format!("{} · {p}", lang.text("Локальный граф", "Local graph")))
            .unwrap_or_else(|| lang.text("Граф", "Graph").into());
        w.set_window_title(&format!("{title} — CheKakObs"));
        let header = div()
            .flex()
            .items_center()
            .flex_none()
            .h(px(38.))
            .bg(self.panel())
            .px_2()
            .gap_2()
            .child(div().min_w_0().flex_1().truncate().child(title))
            .child(
                self.btn(
                    70095,
                    if g.tab_pinned {
                        lang.text("Открепить вкладку", "Unpin tab")
                    } else {
                        lang.text("Закрепить вкладку", "Pin tab")
                    }
                    .into(),
                    Cmd::Pin,
                    cx,
                ),
            )
            .when(g.options.local.is_some(), |header| {
                let label = if g.follow_note {
                    lang.text("Зафиксировать центр графа", "Lock graph center")
                } else {
                    lang.text("Следовать за заметкой", "Follow active note")
                };
                let enable = !g.follow_note;
                header.child(
                    self.link_tool("graph-follow", Icon::PinView, label, label.into())
                        .when(enable, |d| d.bg(self.panel_active()))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.graph_control(Control::FollowNote(enable), w, cx)
                        })),
                )
            })
            .child(
                div()
                    .id("dock-graph")
                    .cursor_pointer()
                    .rounded_sm()
                    .px_2()
                    .py_1()
                    .hover(|d| d.bg(rgb(0x7755ab)).text_color(rgb(0xffffff)))
                    .child(lang.text("Вернуть в главное окно", "Return to main window"))
                    .on_click(cx.listener(|child, _, _, cx| {
                        if let Some(host) = &child.graph_host {
                            let key = host.key.clone();
                            host.route(
                                move |owner, w, cx| {
                                    if let Err(message) = owner.dock_graph(&key, w, cx)
                                        && let Some(link) = owner.graph_windows.get(&key)
                                    {
                                        link.view.update(cx, |child, cx| {
                                            child.status = message.into();
                                            cx.notify();
                                        });
                                    }
                                },
                                cx,
                            )
                        }
                    })),
            )
            .child(self.tool(70094, Icon::Right, Cmd::ToggleRight, cx));
        area = area
            .child(header)
            .child(div().flex_1().min_h_0().child(self.graph_view(g, cx)));
        area.child(div().px_2().text_xs().truncate().child(self.status.clone()))
    }
}

impl Graph {
    pub(crate) fn busy(&self, cx: &App) -> bool {
        self.drag.is_some()
            || self.color_edit.is_some()
            || self.query.read(cx).is_composing()
            || self
                .inputs
                .iter()
                .any(|row| row.input.read(cx).is_composing())
    }
}
