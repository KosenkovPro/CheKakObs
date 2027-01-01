use super::*;
use std::collections::BTreeMap;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Owner {
    Main,
    Editor(usize, String),
    Blank(usize),
    File(String, Option<usize>),
    Graph(usize),
    Page(usize),
    Media(String),
}

#[derive(Clone, PartialEq)]
pub(super) struct Entry {
    owner: Owner,
    saved: vault::Placement,
}

pub(super) fn rows(data: &Layout) -> Vec<Entry> {
    let mut result = Vec::new();
    let mut push = |owner, saved: &vault::Placement| {
        result.push(Entry {
            owner,
            saved: saved.clone(),
        })
    };
    if let Some(window) = &data.window {
        push(Owner::Main, window);
    }
    for (i, tab) in data.tabs.iter().enumerate() {
        if tab.detached
            && tab.window_tab.unwrap_or(i) == i
            && let Some(window) = &tab.window
        {
            push(Owner::Editor(i + 1, tab.path.clone()), window);
        }
    }
    for (i, blank) in data.blank_windows.iter().enumerate() {
        if let Some(window) = &blank.window {
            push(Owner::Blank(i + 1), window);
        }
    }
    for (path, slot, window) in data.file_window_slots() {
        push(
            Owner::File(path.clone(), slot.map(|i| data.visual_group(i))),
            window,
        );
    }
    for (i, graph) in data.graph_windows.iter().enumerate() {
        if let Some(window) = &graph.placement {
            push(Owner::Graph(i + 1), window);
        }
    }
    for (index, page) in data.pages.iter().enumerate() {
        if let Some(window) = &page.window {
            push(Owner::Page(index + 1), window);
        }
    }
    for (path, media) in &data.media_windows {
        push(Owner::Media(path.clone()), &media.window);
    }
    result
}

pub(super) fn differences(before: &Layout, after: &Layout) -> Vec<preview::Change> {
    let old = rows(before);
    let new = rows(after);
    let mut result = Vec::new();
    for (added, current, other) in [(false, &old, &new), (true, &new, &old)] {
        let index = other
            .iter()
            .map(|e| (&e.owner, &e.saved))
            .collect::<BTreeMap<_, _>>();
        for entry in current {
            // Graph and media records already include their own placement in the review.
            if !matches!(entry.owner, Owner::Graph(_) | Owner::Media(_))
                && index.get(&entry.owner).copied() != Some(&entry.saved)
            {
                result.push(preview::Change::Placement {
                    added,
                    state: Box::new(entry.clone()),
                });
            }
        }
    }
    result
}

use crate::placement::{self, Screen};

pub(super) fn screens(w: &Window, cx: &App) -> Vec<Screen> {
    let mut screens = placement::screens(placement::parent_display(w, cx), cx);
    let managed = placement::compositor_placed(w);
    for screen in &mut screens {
        screen.compositor_placed = managed;
    }
    screens
}

pub(super) fn current(screens: &[Screen]) -> Option<&Screen> {
    screens.iter().find(|s| s.current && s.allowed)
}

/// Only the transient restoration copy should follow the manager window.
/// Keep tab membership, saved offsets, sizes and maximization intact.
pub(super) fn follow_parent(data: &mut Layout) {
    redirect(data, None);
}

pub(super) fn on_display(data: &mut Layout, screen: &Screen) {
    // Older layouts may describe a detached group without its geometry.
    for tab in data.tabs.iter_mut().filter(|v| v.detached) {
        tab.window
            .get_or_insert_with(|| screen.centered([700., 590.]));
    }
    for blank in &mut data.blank_windows {
        blank
            .window
            .get_or_insert_with(|| screen.centered([700., 590.]));
    }
    for graph in &mut data.graph_windows {
        graph
            .placement
            .get_or_insert_with(|| screen.centered([900., 680.]));
    }
    redirect(data, screen.uuid.as_deref());
}

fn redirect(data: &mut Layout, display: Option<&str>) {
    for window in data
        .tabs
        .iter_mut()
        .filter(|v| v.detached)
        .filter_map(|v| v.window.as_mut())
        .chain(
            data.blank_windows
                .iter_mut()
                .filter_map(|v| v.window.as_mut()),
        )
        .chain(data.file_windows.values_mut())
        .chain(
            data.extra_file_windows
                .values_mut()
                .flatten()
                .map(|(_, pos)| pos),
        )
        .chain(
            data.graph_windows
                .iter_mut()
                .filter_map(|g| g.placement.as_mut()),
        )
        .chain(data.pages.iter_mut().filter_map(|p| p.window.as_mut()))
        .chain(data.media_windows.values_mut().map(|m| &mut m.window))
    {
        window.display = display.map(str::to_owned);
    }
}

struct Destination {
    number: usize,
    fitted: vault::Placement,
    adjusted: bool,
    compositor_placed: bool,
    area: [f32; 2],
}

impl Destination {
    fn record(self) -> serde_json::Value {
        serde_json::json!({"displayNumber": self.number, "placement": self.fitted, "geometryAdjusted": self.adjusted,
                       "workAreaSize":self.area, "rect":self.rect(),"compositorPlaced":self.compositor_placed})
    }

    fn rect(&self) -> [f32; 4] {
        if self.fitted.maximized {
            return [0., 0., 1., 1.];
        }
        let [w, h] = self.area;
        let x = (self.fitted.offset[0] as f32 / w).clamp(0., 1.);
        let y = (self.fitted.offset[1] as f32 / h).clamp(0., 1.);
        [
            x,
            y,
            (self.fitted.size[0] as f32 / w).min(1. - x),
            (self.fitted.size[1] as f32 / h).min(1. - y),
        ]
    }

    fn diagram(&self, desk: &Desk) -> Div {
        let [w, h] = self.area;
        let scale = (76. / w).min(42. / h);
        let [x, y, width, height] = self.rect();
        div()
            .relative()
            .flex_none()
            .w(px(w * scale))
            .h(px(h * scale))
            .rounded_sm()
            .overflow_hidden()
            .bg(desk.selected())
            .child(
                div()
                    .absolute()
                    .left(relative(x))
                    .top(relative(y))
                    .w(relative(width))
                    .h(relative(height))
                    .border_1()
                    .border_color(desk.accent())
                    .bg(desk.panel()),
            )
    }
}

impl Entry {
    pub(super) fn available(&self, screens: &[Screen]) -> Option<bool> {
        self.saved
            .display
            .as_ref()
            .map(|id| screens.iter().any(|s| s.allowed && s.matches(id)))
    }

    fn destination(&self, screens: &[Screen]) -> Option<Destination> {
        let target = placement::choose(
            screens,
            Some(&self.saved),
            matches!(self.owner, Owner::Main),
        )?;
        Some(self.on_screen(target))
    }

    fn on_screen(&self, target: &Screen) -> Destination {
        let fitted = target.fitted(&self.saved);
        let adjusted = fitted.size != self.saved.size || fitted.offset != self.saved.offset;
        Destination {
            number: target.number,
            compositor_placed: target.compositor_placed,
            fitted,
            adjusted,
            area: [target.work.size.width, target.work.size.height].map(|n| f32::from(n).max(1.)),
        }
    }

    pub(super) fn view(&self, screens: &[Screen], desk: &Desk) -> Div {
        let lang = desk.appearance.language;
        let target = self.destination(screens);
        let (forecast, warning) = self.forecast(screens, lang, target.as_ref());
        let line = div().text_xs().child(forecast);
        div()
            .flex()
            .items_center()
            .gap_2()
            .py_1()
            .child(
                div()
                    .w(px(76.))
                    .flex_none()
                    .flex()
                    .justify_center()
                    .children(target.map(|t| t.diagram(desk))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().text_sm().child(self.caption(lang)))
                    .child(if warning {
                        line.text_color(desk.accent())
                    } else {
                        line
                    }),
            )
    }

    fn forecast(
        &self,
        screens: &[Screen],
        lang: vault::UiLanguage,
        target: Option<&Destination>,
    ) -> (String, bool) {
        let Some(Destination {
            number,
            fitted,
            adjusted,
            compositor_placed,
            ..
        }) = target
        else {
            return (
                lang.text("Нет доступного экрана", "No available display")
                    .into(),
                true,
            );
        };
        let fallback = self.available(screens) == Some(false);
        let label = if fallback {
            lang.text(
                "Сохранённый экран недоступен → экран",
                "Saved display unavailable → display",
            )
        } else {
            lang.text("→ Экран", "→ Display")
        };
        let mut line = format!("{label} {number}");
        if *adjusted {
            let [w, h] = fitted.size;
            let [x, y] = fitted.offset;
            line.push_str(&format!(" · {w}×{h} ({x}, {y})"));
        }
        if *compositor_placed {
            line.push_str(lang.text(
                " · Экран и положение выбирает система",
                " · The system chooses the display and position",
            ));
        }
        (line, fallback || *adjusted)
    }

    pub(super) fn record(&self, screens: &[Screen]) -> serde_json::Value {
        use serde_json::json;
        let mut row = match &self.owner {
            Owner::Main => json!({"windowKind":"main"}),
            Owner::Editor(i, path) => json!({"windowKind":"editor","leaderTab":i,"path":path}),
            Owner::Blank(i) => json!({"windowKind":"blank","blankWindow":i}),
            Owner::File(path, slot) => {
                json!({"windowKind":"file","path":path,"group":slot})
            }
            Owner::Page(i) => json!({"windowKind":"page","pageSlot":i,"onExplicitLoad":true}),
            Owner::Graph(i) => json!({"windowKind":"graph","windowIndex":i}),
            Owner::Media(path) => json!({"windowKind":"media","path":path}),
        };
        row["kind"] = json!("windowPlacement");
        row["placement"] = json!(self.saved);
        row["displayAvailable"] = json!(self.available(screens));
        row["displayMatch"] = json!(self.saved.display.as_deref().map(|key| {
            match screens.iter().find(|s| s.allowed && s.matches(key)) {
                None => "unavailable",
                Some(s) if s.uuid.as_deref() == Some(key) => s.identity_kind(),
                Some(_) => "legacy",
            }
        }));
        row["restoreTarget"] = json!(self.destination(screens).map(Destination::record));
        if !matches!(self.owner, Owner::Main) {
            row["requestActivationOnRestore"] = json!(false);
            row["displayTargets"] = json!(
                screens
                    .iter()
                    .filter(|s| s.allowed && s.uuid.is_some())
                    .map(|s| self.on_screen(s).record())
                    .collect::<Vec<_>>()
            );
            row["currentDisplayTarget"] =
                json!(current(screens).map(|screen| self.on_screen(screen).record()));
        }
        row
    }

    pub(super) fn caption(&self, lang: vault::UiLanguage) -> String {
        let label = match &self.owner {
            Owner::Main => lang
                .text("Главное окно при запуске", "Main window at startup")
                .to_owned(),
            Owner::Editor(i, path) => format!(
                "{} {i} · {path}",
                lang.text("Окно заметки", "Editor window")
            ),
            Owner::Blank(i) => format!("{} {i}", lang.text("Окно без файла", "Blank window")),
            Owner::File(path, slot) => format!(
                "{} · {path}{}",
                lang.text("Окно файла", "File window"),
                slot.map_or_else(String::new, |s| format!(
                    " · {} {}",
                    lang.text("Группа", "Group"),
                    s
                ))
            ),
            Owner::Page(i) => format!(
                "{} {i}",
                lang.text("Окно после загрузки вкладки", "Window after loading tab")
            ),
            Owner::Graph(i) => format!("{} {i}", lang.text("Окно графа", "Graph window")),
            Owner::Media(path) => {
                format!("{} · {path}", lang.text("Окно вложения", "Media window"))
            }
        };
        let [w, h] = self.saved.size;
        let [x, y] = self.saved.offset;
        let mode = if self.saved.maximized {
            lang.text(" · развёрнуто", " · maximized")
        } else {
            ""
        };
        let screen = match self.saved.display.as_deref() {
            None => lang.text("авто", "automatic").to_owned(),
            Some(id) if id.is_ascii() && id.len() > 14 => {
                format!("{}…{}", &id[..8], &id[id.len() - 4..])
            }
            Some(id) => id.to_owned(),
        };
        format!(
            "{label} · {w}×{h} ({x}, {y}){mode} · {} {screen}",
            lang.text("экран", "display")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_display_load_only_redirects_the_transient_copy() {
        let saved = vault::Placement {
            display: Some("abc".into()),
            offset: [180, 95],
            size: [800, 600],
            maximized: true,
        };
        let mut layout = Layout {
            window: Some(saved.clone()),
            ..Default::default()
        };
        layout
            .file_windows
            .insert("A.pdf".to_owned(), saved.clone());
        let screens = [("abc", false), ("def", true)].map(|(id, current)| Screen {
            id: DisplayId::new(if current { 2 } else { 1 }),
            number: if current { 2 } else { 1 },
            uuid: Some(id.to_owned()),
            legacy_uuid: None,
            allowed: true,
            primary: !current,
            compositor_placed: false,
            preferred: current,
            current,
            work: bounds(point(px(0.), px(0.)), size(px(1280.), px(720.))),
        });
        let entries = rows(&layout);
        let preview = entries[1].record(&screens);
        assert_eq!(preview["restoreTarget"]["displayNumber"], 1);
        assert_eq!(preview["currentDisplayTarget"]["displayNumber"], 2);
        assert!(
            entries[0]
                .record(&screens)
                .get("currentDisplayTarget")
                .is_none()
        );
        let mut temporary = layout.clone();
        follow_parent(&mut temporary);
        assert_eq!(temporary.window, layout.window);
        assert_eq!(layout.file_windows["A.pdf"], saved);
        assert_eq!(temporary.file_windows["A.pdf"].display, None);
        let restored = rows(&temporary)[1].record(&screens);
        assert_eq!(restored["restoreTarget"], preview["currentDisplayTarget"]);
        assert_eq!(restored["restoreTarget"]["placement"]["maximized"], true);
        assert_eq!(
            restored["restoreTarget"]["placement"]["offset"],
            serde_json::json!([180, 95])
        );
    }

    #[test]
    fn one_placement_per_editor_window_and_review_on_move() {
        let saved = vault::Placement {
            display: Some("abc".into()),
            offset: [-20, 12],
            size: [800, 600],
            maximized: false,
        };
        let mut before = Layout::default();
        for path in ["A.md", "B.md"] {
            let view: vault::View = serde_json::from_value(serde_json::json!({
                "path":path, "revision":"rev", "selections":[], "scroll":[0,0],
                "detached":true, "window_tab":1, "window":saved, "pinned":false
            }))
            .unwrap();
            before.tabs.push(view);
        }
        let windows = rows(&before);
        assert_eq!(windows.len(), 1);
        let entry = &windows[0];
        let mut screen = Screen {
            id: DisplayId::new(1),
            number: 2,
            uuid: Some("abc".into()),
            legacy_uuid: None,
            allowed: true,
            primary: false,
            compositor_placed: false,
            preferred: true,
            current: true,
            work: bounds(point(px(-1280.), px(0.)), size(px(1280.), px(720.))),
        };
        let row = entry.record(std::slice::from_ref(&screen));
        assert_eq!(row["leaderTab"], 2);
        assert_eq!(row["path"], "B.md");
        assert_eq!(row["displayAvailable"], true);
        assert_eq!(row["restoreTarget"]["geometryAdjusted"], true);
        assert_eq!(
            row["restoreTarget"]["placement"]["offset"],
            serde_json::json!([8, 24])
        );
        screen.compositor_placed = true;
        let hint = entry.record(std::slice::from_ref(&screen));
        assert_eq!(hint["restoreTarget"]["compositorPlaced"], true);
        screen.allowed = false;
        assert!(entry.record(std::slice::from_ref(&screen))["currentDisplayTarget"].is_null());
        assert_eq!(entry.available(std::slice::from_ref(&screen)), Some(false));
        assert!(entry.record(std::slice::from_ref(&screen))["restoreTarget"].is_null());
        screen.allowed = true;
        screen.uuid = None;
        let fallback = entry.record(&[screen]);
        assert_eq!(fallback["displayAvailable"], false);
        assert_eq!(fallback["restoreTarget"]["displayNumber"], 2);
        assert_eq!(entry.available(&[]), Some(false));
        let mut transient = before.clone();
        follow_parent(&mut transient);
        assert!(
            transient
                .tabs
                .iter()
                .all(|v| v.window.as_ref().unwrap().display.is_none())
        );
        assert!(
            before
                .tabs
                .iter()
                .all(|v| v.window.as_ref() == Some(&saved))
        );
        let mut after = before.clone();
        for tab in &mut after.tabs {
            tab.window.as_mut().unwrap().offset[0] += 5;
        }
        assert!(differences(&before, &before).is_empty());
        let delta = differences(&before, &after);
        assert!(matches!(
            delta.as_slice(),
            [
                preview::Change::Placement { added: false, .. },
                preview::Change::Placement { added: true, .. }
            ]
        ));
        after.window = Some(vault::Placement {
            display: None,
            ..saved
        });
        assert_eq!(rows(&after)[0].available(&[]), None);
    }
}
