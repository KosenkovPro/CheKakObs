use super::*;
use crate::tree_selection::TreeAim;
use gpui_component::{
    button::{Button, ButtonVariants},
    menu::DropdownMenu,
};
use std::rc::Rc;

#[derive(Clone)]
pub(crate) struct DestinationBoard {
    pub window: Option<AnyWindowHandle>,
    pub path: String,
    pub revision: String,
    pub nodes: usize,
    viewport: std::rc::Weak<std::cell::Cell<Bounds<Pixels>>>,
}

impl DestinationBoard {
    pub(crate) fn files_token(
        &self,
        results: &vault::Results,
        input: EntityId,
        generation: u64,
        query: &str,
        case: bool,
    ) -> String {
        crate::mcp_session::digest_hex(
            &serde_json::json!([
                format!("{input:?}"),
                generation,
                query,
                case,
                self.path,
                self.revision,
                self.window.map(|h| format!("{:?}", h.window_id())),
                format!("{:p}", self.viewport.as_ptr()),
                results.path_digest,
                results.path_digest.is_none().then_some(&results.paths)
            ])
            .to_string(),
        )
    }

    pub(crate) fn collect(d: &Desk, cx: &App) -> Vec<Self> {
        let mut targets = Vec::new();
        let mut add = |window: Option<AnyWindowHandle>, desk: &Desk| {
            let Some(v) = desk.board.as_ref().filter(|v| v.accepts_file_cards()) else {
                return;
            };
            if v.data.nodes.len() >= 3000 || (window.is_none() && d.files_out.contains_key(&v.path))
            {
                return;
            }
            targets.push(Self {
                window,
                path: v.path.clone(),
                revision: v.data.file_revision().to_owned(),
                nodes: v.data.nodes.len(),
                viewport: Rc::downgrade(&v.bounds),
            });
        };
        add(None::<AnyWindowHandle>, d);
        for link in d.files_out.values() {
            add(Some(link.window), link.view.read(cx));
        }
        targets.sort_by(|a, b| a.path.cmp(&b.path));
        targets
    }

    pub(crate) fn accepts(&self, results: &vault::Results, file: Option<&str>) -> bool {
        match file {
            Some(path) => path != self.path,
            None => complete_batch(results, &self.path, self.nodes).is_some(),
        }
    }

    pub(crate) fn current(&self, d: &Desk, cx: &App) -> bool {
        let desk = match self.window {
            None if !d.files_out.contains_key(&self.path) => d,
            Some(window) => {
                let Some(link) = d.files_out.get(&self.path).filter(|l| l.window == window) else {
                    return false;
                };
                link.view.read(cx)
            }
            _ => return false,
        };
        desk.board.as_ref().is_some_and(|v| {
            v.path == self.path
                && v.accepts_file_cards()
                && self.viewport.ptr_eq(&Rc::downgrade(&v.bounds))
                && v.data.file_revision() == self.revision
        })
    }
}

#[derive(Clone)]
pub(crate) struct SearchCards {
    owner: EntityId,
    query: u64,
    targets: Rc<[DestinationBoard]>,
    file: Option<String>,
    count: usize,
    digest: Option<[u8; 32]>,
    label: String,
}

impl Render for SearchCards {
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

pub(crate) fn complete_batch<'a>(
    results: &'a vault::Results,
    canvas: &str,
    nodes: usize,
) -> Option<&'a [String]> {
    (results.error.is_none()
        && results.files > 0
        && results.paths.len() == results.files
        && results.files <= 3000usize.saturating_sub(nodes)
        && !results.paths.iter().any(|path| path == canvas))
    .then_some(&results.paths)
}

impl Desk {
    fn canvas_search_results(&self, cx: &App) -> Option<&vault::Results> {
        let results = self.results.as_ref()?;
        (self.workspace.canvas && self.search_ready(cx) && results.error.is_none())
            .then_some(results)
    }

    pub(crate) fn search_boards(&self, cx: &App) -> Rc<[DestinationBoard]> {
        if self.canvas_search_results(cx).is_none() {
            return Rc::from([]);
        }
        DestinationBoard::collect(self, cx).into()
    }

    fn result_token(&self, results: &vault::Results, board: &DestinationBoard) -> String {
        board.files_token(
            results,
            self.q.entity_id(),
            self.query_id,
            &self.term,
            self.case_sensitive,
        )
    }

    pub(crate) fn main_canvas_choices(&self, cx: &App) -> Vec<serde_json::Value> {
        let Some(results) = self.canvas_search_results(cx) else {
            return Vec::new();
        };
        self.search_boards(cx)
            .iter()
            .filter(|b| b.accepts(results, None))
            .map(|b| {
                serde_json::json!({"path":b.path,"revision":b.revision,
                "detached":b.window.is_some(),"canvasFilesToken":self.result_token(results,b)})
            })
            .collect()
    }

    pub(crate) fn resolve_canvas_search(
        &self,
        path: &str,
        revision: &str,
        token: &str,
        cx: &App,
    ) -> Result<Vec<String>, &'static str> {
        let results = self.canvas_search_results(cx).ok_or("Search unavailable")?;
        self.search_boards(cx)
            .iter()
            .find(|b| {
                b.path == path
                    && b.revision == revision
                    && b.accepts(results, None)
                    && self.result_token(results, b) == token
            })
            .map(|_| results.paths.clone())
            .ok_or("Refresh desktop_search and desktop_canvas before placing files")
    }

    fn search_cards(
        &self,
        file: Option<&str>,
        targets: &Rc<[DestinationBoard]>,
        cx: &Context<Self>,
    ) -> Option<SearchCards> {
        let results = self.results.as_ref()?;
        if !targets.iter().any(|b| b.accepts(results, file)) {
            return None;
        }
        let (count, label) = match file {
            Some(path) => (1, path.to_owned()),
            None => {
                results.path_digest?;
                (
                    results.files,
                    format!(
                        "{} · {}",
                        self.appearance.language.text("На холст", "Add to Canvas"),
                        results.files
                    ),
                )
            }
        };
        Some(SearchCards {
            owner: cx.entity_id(),
            query: self.query_id,
            targets: targets.clone(),
            file: file.map(str::to_owned),
            count,
            digest: results.path_digest,
            label,
        })
    }

    pub(crate) fn search_file_drag(
        &self,
        button: Stateful<Div>,
        path: &str,
        targets: &Rc<[DestinationBoard]>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let desk = cx.weak_entity();
        button.when_some(self.search_cards(Some(path), targets, cx), |b, drag| {
            b.on_drag(drag, move |item, _, w, cx| {
                tabs::begin_drag(item, desk.clone(), w.window_handle(), w, cx)
            })
        })
    }

    pub(super) fn search_canvas_button(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let targets = self.search_boards(cx);
        if targets.is_empty() {
            return None;
        }
        let all = self.search_cards(None, &targets, cx);
        let selected = self
            .selected_search_path()
            .and_then(|path| self.search_cards(Some(&path), &targets, cx));
        let drag = all.as_ref().or(selected.as_ref())?;
        let title = self
            .appearance
            .language
            .text("Добавить результаты на холст", "Add results to Canvas");
        let weak = cx.weak_entity();
        let label = all
            .as_ref()
            .map_or_else(|| "Canvas".to_owned(), |d| d.label.clone());
        let button = div()
            .id("search-canvas-files")
            .role(Role::Button)
            .cursor_pointer()
            .rounded_sm()
            .px_1()
            .py_1()
            .text_color(self.accent())
            .hover(|b| b.underline())
            .child(label)
            .on_drag(drag.clone(), move |item, _, w, cx| {
                tabs::begin_drag(item, weak.clone(), w.window_handle(), w, cx)
            });
        if targets.len() == 1
            && targets[0].window.is_none()
            && let Some(drag) = all
        {
            return Some(
                button
                    .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(title).build(w, cx))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.place_search_cards(&drag, None, None, w, cx)
                    }))
                    .into_any_element(),
            );
        }
        let weak = cx.weak_entity();
        let choices = selected
            .into_iter()
            .chain(all)
            .flat_map(|drag| {
                let mut rows = vec![];
                for board in targets.iter() {
                    if self
                        .results
                        .as_ref()
                        .is_some_and(|r| board.accepts(r, drag.file.as_deref()))
                    {
                        rows.push((
                            format!("{} → {}", drag.label, board.path),
                            board.window,
                            drag.clone(),
                        ));
                    }
                }
                rows
            })
            .collect::<Vec<_>>();
        Some(
            Button::new("search-canvas-destinations")
                .ghost()
                .compact()
                .child(button)
                .tooltip(title)
                .accessibility_label(title)
                .dropdown_menu_with_anchor(gpui::Anchor::BottomRight, move |mut menu, _, _| {
                    for (caption, target, drag) in choices.iter().cloned() {
                        let weak = weak.clone();
                        menu = menu.item(PopupMenuItem::new(caption).on_click(move |_, w, cx| {
                            let _ = weak.update(cx, |d, cx| {
                                d.place_search_cards(&drag, target, None, w, cx)
                            });
                        }));
                    }
                    menu
                })
                .into_any_element(),
        )
    }

    pub(crate) fn transfer_main_search_cards(
        &mut self,
        drag: &SearchCards,
        source: AnyWindowHandle,
        target: AnyWindowHandle,
        screen: Point<Pixels>,
        main: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if source == main.window_handle() && target != source {
            self.place_search_cards(drag, Some(target), Some(screen), main, cx);
        }
    }

    pub(crate) fn place_search_cards(
        &mut self,
        drag: &SearchCards,
        target: Option<AnyWindowHandle>,
        screen: Option<Point<Pixels>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(results) = self.canvas_search_results(cx) else {
            return;
        };
        let Some(board) = drag.targets.iter().find(|b| b.window == target) else {
            return;
        };
        if drag.owner != cx.entity_id()
            || drag.query != self.query_id
            || drag.digest != results.path_digest
            || !board.current(self, cx)
            || !board.accepts(results, drag.file.as_deref())
        {
            return;
        }
        let files = match &drag.file {
            Some(path) if results.groups.iter().any(|g| &g.path == path) => vec![path.clone()],
            None if results.files == drag.count => results.paths.clone(),
            _ => return,
        };
        let aim = screen
            .map(TreeAim::Pointer)
            .unwrap_or_else(|| TreeAim::Canvas {
                path: board.path.clone(),
                revision: board.revision.clone(),
            });
        self.receive_canvas_files(
            files,
            target.unwrap_or_else(|| w.window_handle()),
            aim,
            w,
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canvas_search_checks_each_destination_independently() {
        let board = |name: &str, nodes| DestinationBoard {
            window: None,
            path: name.into(),
            revision: String::new(),
            nodes,
            viewport: Default::default(),
        };
        let mut results = vault::Results::default();
        results.paths = vec!["Map.canvas".into(), "Note.md".into()];
        results.files = results.paths.len();
        let recursive = board("Map.canvas", 1);
        let small = board("Near limit.canvas", 2999);
        let available = board("Board.canvas", 2998);
        assert!(!recursive.accepts(&results, None));
        assert!(!recursive.accepts(&results, Some("Map.canvas")));
        assert!(recursive.accepts(&results, Some("Note.md")));
        assert!(!small.accepts(&results, None));
        assert!(small.accepts(&results, Some("Note.md")));
        assert!(available.accepts(&results, None));
    }

    #[test]
    fn canvas_search_batch_keeps_rank_and_rejects_partial_or_recursive_sets() {
        let mut results = vault::Results::default();
        results.files = 2;
        results.paths.push("Z.md".into());
        assert!(complete_batch(&results, "Map.canvas", 0).is_none());
        results.paths.push("A.pdf".into());
        let paths = complete_batch(&results, "Map.canvas", 2998).unwrap();
        assert_eq!(paths, ["Z.md", "A.pdf"]);
        assert!(complete_batch(&results, "Map.canvas", 2999).is_none());
        results.paths.push("Map.canvas".into());
        results.files += 1;
        assert!(complete_batch(&results, "Map.canvas", 0).is_none());
        results.error = Some("stale");
        assert!(complete_batch(&results, "Other.canvas", 0).is_none());
    }
}
