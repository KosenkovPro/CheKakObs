use super::*;
use crate::{search_panel::canvas::complete_batch, tree_selection::TreeAim};
use gpui_component::{
    button::{Button, ButtonVariants},
    menu::DropdownMenu,
};

use crate::search_panel::canvas::DestinationBoard;

#[derive(Clone)]
pub(crate) struct WindowSearchDrag {
    source: WeakEntity<Popout>,
    generation: u64,
    stamp: Weak<()>,
    file: Option<String>,
    targets: std::rc::Rc<[DestinationBoard]>,
    label: String,
}

impl Render for WindowSearchDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .bg(rgb(0x413b56))
            .text_color(rgb(0xffffff))
            .px_3()
            .py_1()
            .max_w(px(360.))
            .truncate()
            .child(self.label.clone())
    }
}

impl Popout {
    fn card_search(&self, d: &Desk, cx: &App) -> Option<&vault::Results> {
        let s = &self.search;
        let r = s.results.as_ref()?;
        (s.visible
            && !s.pending
            && !s.waiting
            && s.turning_group().is_none()
            && s.scope.as_ref()?.current(d)
            && !s.input.read(cx).is_composing()
            && s.input.read(cx).value().trim() == s.last_query
            && !s.last_query.is_empty()
            && s.case == s.last_case
            && d.workspace.canvas
            && d.workspace.search_enabled
            && r.error.is_none()
            && self.palette.is_none()
            && self.picture.is_none()
            && self.field_sheet.is_none()
            && self.link_choice.is_none())
        .then_some(r)
    }

    fn search_destinations(&self, d: &Desk, file: Option<&str>, cx: &App) -> Vec<DestinationBoard> {
        let Some(results) = self.card_search(d, cx) else {
            return vec![];
        };
        DestinationBoard::collect(d, cx)
            .into_iter()
            .filter(|t| t.accepts(results, file))
            .collect()
    }

    fn batch_token(&self, results: &vault::Results, board: &DestinationBoard) -> String {
        board.files_token(
            results,
            self.search.input.entity_id(),
            self.search.generation,
            &self.search.last_query,
            self.search.case,
        )
    }

    pub(super) fn canvas_search_choices(&self, d: &Desk, cx: &App) -> Vec<serde_json::Value> {
        let Some(results) = self.card_search(d, cx) else {
            return vec![];
        };
        self.search_destinations(d, None, cx).iter().map(|board| serde_json::json!({
            "path":board.path,"revision":board.revision,"detached":board.window.is_some(),"canvasFilesToken":self.batch_token(results, board)
        })).collect()
    }

    pub(crate) fn window_search_files(
        &self,
        d: &Desk,
        path: &str,
        revision: &str,
        token: &str,
        cx: &App,
    ) -> Result<Vec<String>, &'static str> {
        let results = self
            .card_search(d, cx)
            .ok_or("Finish search in the source window")?;
        self.search_destinations(d, None, cx)
            .iter()
            .find(|board| {
                board.path == path
                    && board.revision == revision
                    && self.batch_token(results, board) == token
            })
            .map(|_| results.paths.clone())
            .ok_or("Refresh desktop_search paths in the source window and the destination Canvas")
    }

    fn cards_drag(
        &self,
        d: &Desk,
        file: Option<&str>,
        cx: &Context<Self>,
    ) -> Option<WindowSearchDrag> {
        let targets = self.search_destinations(d, file, cx);
        if targets.is_empty() {
            return None;
        }
        let label = file.map(str::to_owned).unwrap_or_else(|| {
            format!(
                "Canvas · {}",
                self.search.results.as_ref().map_or(0, |r| r.files)
            )
        });
        Some(WindowSearchDrag {
            source: cx.weak_entity(),
            generation: self.search.generation,
            stamp: self.search.groups.version(),
            file: file.map(str::to_owned),
            targets: targets.into(),
            label,
        })
    }

    pub(super) fn with_search_drag(
        &self,
        b: Stateful<Div>,
        file: Option<&str>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let drag = self
            .desk
            .read_with(cx, |d, _| self.cards_drag(d, file, cx))
            .ok()
            .flatten();
        let parent = self.desk.clone();
        let owner = self.owner;
        b.when_some(drag, |b, drag| {
            b.on_drag(drag, move |drag, _, w, cx| {
                tabs::begin_drag(drag, parent.clone(), owner, w, cx)
            })
        })
    }

    pub(super) fn search_canvas_targets(
        &self,
        d: &Desk,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let all = self.cards_drag(d, None, cx);
        let selected = self
            .search
            .item(self.search.selected)
            .and_then(|(path, _)| self.cards_drag(d, Some(&path), cx));
        let drag = all.as_ref().or(selected.as_ref())?;
        let label = all
            .as_ref()
            .map_or_else(|| "Canvas".to_owned(), |d| d.label.clone());
        let drag_parent = self.desk.clone();
        let parent = self.desk.clone();
        let owner = self.owner;
        let title = d.appearance.language.text(
            "Выбрать холст для результата или всей выдачи",
            "Choose a canvas for the selected file or all results",
        );
        Some(
            Button::new("window-search-canvas")
                .ghost()
                .compact()
                .child(
                    div().id("drag-window-search-cards").child(label).on_drag(
                        drag.clone(),
                        move |item, _, w, cx| {
                            tabs::begin_drag(item, drag_parent.clone(), owner, w, cx)
                        },
                    ),
                )
                .tooltip(title)
                .accessibility_label(title)
                .dropdown_menu_with_anchor(Anchor::BottomRight, move |mut menu, _, _| {
                    for drag in selected.iter().chain(all.iter()) {
                        for target in drag.targets.iter() {
                            let window = target.window.unwrap_or(owner);
                            let parent = parent.clone();
                            let drag = drag.clone();
                            let caption = format!("{} → {}", drag.label, target.path);
                            menu =
                                menu.item(PopupMenuItem::new(caption).on_click(move |_, w, cx| {
                                    let source = w.window_handle();
                                    let drag = drag.clone();
                                    let parent = parent.clone();
                                    cx.defer(move |cx| {
                                        let _ = owner.update(cx, |_, main, cx| {
                                            let _ = parent.update(cx, |d, cx| {
                                                d.deliver_search_cards(
                                                    &drag, source, window, None, main, cx,
                                                )
                                            });
                                        });
                                    });
                                }));
                        }
                    }
                    menu
                }),
        )
    }
}

impl Desk {
    pub(crate) fn transfer_search_cards(
        &mut self,
        drag: &WindowSearchDrag,
        source: AnyWindowHandle,
        target: AnyWindowHandle,
        screen: Point<Pixels>,
        main: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.deliver_search_cards(drag, source, target, Some(screen), main, cx);
    }

    fn deliver_search_cards(
        &mut self,
        drag: &WindowSearchDrag,
        source: AnyWindowHandle,
        target: AnyWindowHandle,
        screen: Option<Point<Pixels>>,
        main: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.has_window(source) || self.window_slides.contains_key(&source.window_id()) {
            return;
        }
        let Some(board) = drag
            .targets
            .iter()
            .find(|t| t.window.unwrap_or(main.window_handle()) == target)
        else {
            return;
        };
        if !board.current(self, cx) {
            return;
        }
        let Some(view) = drag.source.upgrade() else {
            return;
        };
        let p = view.read(cx);
        let Some(results) = p.card_search(self, cx) else {
            return;
        };
        if drag.generation != p.search.generation || !drag.stamp.ptr_eq(&p.search.groups.version())
        {
            return;
        }
        let files = match &drag.file {
            Some(path) if path != &board.path && results.groups.iter().any(|g| &g.path == path) => {
                vec![path.clone()]
            }
            Some(_) => return,
            None => {
                let Some(paths) = complete_batch(results, &board.path, board.nodes) else {
                    return;
                };
                paths.to_vec()
            }
        };
        let aim = screen
            .map(TreeAim::Pointer)
            .unwrap_or_else(|| TreeAim::Canvas {
                path: board.path.clone(),
                revision: board.revision.clone(),
            });
        self.receive_canvas_files(files, target, aim, main, cx);
    }
}
