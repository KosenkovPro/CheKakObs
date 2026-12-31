use super::*;
use card::{Destination, Navigation};

impl Navigation {
    pub(super) fn canvas_panel(
        &self,
        panel: Div,
        overview: Arc<board::thumbnail::Overview>,
        lang: vault::UiLanguage,
    ) -> AnyElement {
        let bounds = std::rc::Rc::new(std::cell::Cell::new(None));
        let layout = bounds.clone();
        let menu_bounds = bounds.clone();
        let menu_overview = overview.clone();
        let hit = move |p| bounds.get().and_then(|area| overview.hits(area, p).next());
        let tip_hit = hit.clone();
        let tip_overview = menu_overview.clone();
        let describe = move |hit, overview: &board::thumbnail::Overview| {
            use board::thumbnail::Hit;
            let i = match hit {
                Hit::Node(i) => i,
                Hit::Edge(i) => {
                    let edge = &overview.edges[i];
                    return format!(
                        "{} · {}  {} – {}  {}",
                        i + 1,
                        lang.text("Связь", "Connection"),
                        edge.from + 1,
                        edge.to + 1,
                        edge.caption
                    );
                }
            };
            let region = &overview.nodes[i];
            let kind = match region.kind {
                "group" => lang.text("Группа", "Group"),
                "file" => lang.text("Файл", "File"),
                "link" => lang.text("Ссылка", "Link"),
                _ => lang.text("Текст", "Text"),
            };
            format!("{} · {kind}  {}", i + 1, region.caption)
        };
        let click = self.clone();
        let menu_nav = self.clone();
        let hint = lang.text(
            "Щелчок · Перейти к карточке или связи. Правая кнопка · Выбрать слой",
            "Click to reveal a card or connection. Right-click to choose a layer",
        );
        panel
            .on_children_prepainted(move |children, _, _| {
                layout.set(children.first().copied());
            })
            .id("preview-canvas")
            .cursor_pointer()
            .tooltip(move |w, cx| {
                let text = tip_hit(w.mouse_position()).map_or_else(
                    || hint.to_owned(),
                    |i| format!("{}\n{hint}", describe(i, &tip_overview)),
                );
                gpui_component::tooltip::Tooltip::new(text).build(w, cx)
            })
            .on_click(move |e: &ClickEvent, w, cx| {
                let ClickEvent::Mouse(mouse) = e else { return };
                let Some(i) = hit(e.position()) else { return };
                if hit(mouse.down.position) != Some(i) {
                    return;
                }
                cx.stop_propagation();
                click.visit(Destination::Canvas(i), e.modifiers(), w, cx);
            })
            .context_menu(move |mut menu, w, _| {
                menu = menu.scrollable(true).max_h(px(320.)).max_w(px(400.));
                if let Some(area) = menu_bounds.get() {
                    for i in menu_overview.hits(area, w.mouse_position()) {
                        let label = describe(i, &menu_overview);
                        let nav = menu_nav.clone();
                        menu = menu.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
                            // Wait for the popup to return focus before recording navigation state.
                            let nav = nav.clone();
                            w.defer(cx, move |w, cx| {
                                nav.visit(Destination::Canvas(i), Modifiers::default(), w, cx)
                            });
                        }));
                    }
                }
                menu
            })
            .into_any_element()
    }
}
