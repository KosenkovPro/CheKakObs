use super::*;
use crate::mcp_session::record_page;
use serde_json::{Value, json};

pub(crate) struct TemplatePage<'a> {
    pub query: &'a str,
    pub token: &'a str,
    pub busy: bool,
    pub error: &'a str,
    pub rows: &'a [(String, Cmd)],
    pub viewport: hotkeys::PickerViewport<'a>,
    pub review: Value,
    pub review_scroll: Option<Value>,
}

impl TemplatePage<'_> {
    pub fn read(self, a: &Value) -> chekakobs_mcp::Reply {
        if a.get("section").is_some_and(|s| s != "rows") {
            return Err("Templates only have rows");
        }
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        if (offset > 0 || a.get("token").is_some() || a.get("itemOffset").is_some())
            && a["token"] != self.token
        {
            return Err("Refresh desktop_picker before continuing");
        }
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let total = self.rows.len();
        if offset > total {
            return Err("Invalid template offset");
        }
        let reviewing = !self.review.is_null();
        let template = if reviewing {
            let (mut parts, _) = record_page(a, 0, 1, std::iter::once(self.review))?;
            parts.pop().ok_or("Missing template review")?
        } else {
            Value::Null
        };
        let records =
            self.rows
                .iter()
                .enumerate()
                .skip(offset)
                .take(limit)
                .map(|(index, (label, cmd))| {
                    let mut item =
                        json!({"index":index,"label":label,"available":!self.busy,"pinned":null});
                    if let Cmd::InsertTemplate(path, target, ..) = cmd {
                        item["path"] = json!(path);
                        item["target"] = json!(target);
                        let matched = vault::quick::path_match(path, self.query);
                        item["matchField"] = json!(matched.as_ref().map(|m| m.field));
                        item["matchKind"] = json!(matched.as_ref().map(|m| m.kind));
                        item["ranges"] = json!(
                            matched
                                .into_iter()
                                .flat_map(|m| m.spans)
                                .map(|r| [r.start, r.end])
                                .collect::<Vec<_>>()
                        );
                    }
                    item
                });
        let (rows, next) = if reviewing {
            (vec![], None)
        } else {
            record_page(a, offset, total, records)?
        };
        let viewport = if reviewing {
            self.review_scroll.unwrap_or(Value::Null)
        } else {
            self.viewport.describe()
        };
        Ok(
            json!({"templatePicker":true,"reviewing":reviewing,"template":template,
            "token":self.token,"pending":self.busy,"error":self.error,"query":self.query,
            "selected":viewport["selectedRow"],"viewport":viewport,"canCreate":false,
            "rows":rows,"total":total,"nextOffset":next}),
        )
    }
}

pub(crate) fn result(closed: bool, reviewing: bool) -> chekakobs_mcp::Reply {
    if closed {
        Ok(json!({"dispatched":true,"state":"inserted"}))
    } else if reviewing {
        Ok(json!({"dispatched":true,"state":"review"}))
    } else {
        Err("Template action refused. Inspect desktop_picker for the current error.")
    }
}

pub(crate) fn label(path: &str, query: &str, d: &Desk) -> Div {
    let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
    let split = path.len() - file.len();
    let mut titles = Vec::new();
    let mut folders = Vec::new();
    for span in vault::quick::path_match(path, query)
        .into_iter()
        .flat_map(|m| m.spans)
    {
        if span.start < dir.len() {
            folders.push(span.start..span.end.min(dir.len()));
        }
        if span.end > split {
            titles.push(span.start.saturating_sub(split)..span.end - split);
        }
    }
    let stem = file.strip_suffix(".md").unwrap_or(file);
    let shown = if stem.is_empty() || titles.iter().any(|r| r.end > stem.len()) {
        file
    } else {
        stem
    };
    let (title, details) =
        QuickLabel::paint_fields(shown, dir, &titles, &folders, d.appearance.light);
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .child(div().truncate().child(title))
        .when(!dir.is_empty(), |r| {
            r.child(
                div()
                    .text_xs()
                    .text_color(d.muted_text())
                    .truncate()
                    .child(details),
            )
        })
}

impl journal::TemplateReview {
    pub(crate) fn scroll_info(&self) -> Value {
        let height = f32::from(self.scroll.bounds().size.height);
        json!({"height":height,"measured":height>0.,"scrollY":f32::from(-self.scroll.offset().y),
            "maxScrollY":f32::from(self.scroll.max_offset().y)})
    }

    fn set_position(&self, y: f32) -> f32 {
        let y = y.clamp(0., f32::from(self.scroll.max_offset().y).max(0.));
        self.scroll.set_offset(point(px(0.), -px(y)));
        y
    }

    pub(crate) fn scroll_key(&self, key: &str) {
        let page = f32::from(self.scroll.bounds().size.height);
        let y = f32::from(-self.scroll.offset().y);
        self.set_position(match key {
            "home" => 0.,
            "end" => f32::MAX,
            "up" => y - 28.,
            "down" => y + 28.,
            "pageup" => y - page,
            "pagedown" => y + page,
            _ => return,
        });
    }

    pub(crate) fn scroll_request(&self, a: &Value) -> chekakobs_mcp::Reply {
        if self.scroll.bounds().size.height <= px(0.) {
            return Err("Wait for template layout");
        }
        let y = a["scrollY"]
            .as_f64()
            .filter(|n| n.is_finite() && *n >= 0.)
            .ok_or("Invalid scrollY")?;
        Ok(json!({"dispatched":true,"scrollY":self.set_position(y as f32)}))
    }
}

pub(crate) fn preview_button(d: &Desk, index: usize) -> Stateful<Div> {
    let title = d
        .appearance
        .language
        .text("Просмотр шаблона", "Preview template");
    let hint = format!("{title} · {}", hotkeys::display_chord("Shift+Enter"));
    div()
        .id(("preview-template", index))
        .role(Role::Button)
        .aria_label(title)
        .flex_none()
        .size(px(26.))
        .rounded_md()
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .text_color(d.muted_text())
        .hover(|row| row.bg(rgba(0x98989a44)))
        .child(d.glyph(Icon::Read, 16.))
        .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx))
        .on_mouse_down(MouseButton::Left, |_, w, cx| {
            w.prevent_default();
            cx.stop_propagation();
        })
}
