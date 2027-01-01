use super::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    cell::{Cell, OnceCell},
    rc::Rc,
};

// Fold only complete runs rendered as text. A truncated page, a footnote
// continuation, or a panel replacing the code must not swallow a later row.
pub(super) fn prepare_folds(rows: &mut [vault::ReadingLine]) {
    let mut first: Option<usize> = None;
    for i in 0..rows.len() {
        let Some(code) = &rows[i].code else {
            first = None;
            continue;
        };
        if let Some(header) = &code.header {
            first = (header.diagram.is_none()
                && !matches!(header.language.as_str(), "query" | "base"))
            .then_some(i);
        }
        if let Some(start) = first
            && !rows[start]
                .code
                .as_ref()
                .is_some_and(|head| Arc::ptr_eq(&head.info.identity, &code.info.identity))
        {
            first = None;
        }
        if code.last
            && let Some(start) = first.take()
            && start < i
        {
            rows[start].layout.fold_end = Some(i + 1);
        }
    }
}

pub(crate) fn fold_button<T: 'static>(
    index: usize,
    line: &vault::ReadingLine,
    lang: vault::UiLanguage,
    toggle: impl Fn(&mut T, &mut Context<T>) + 'static,
    cx: &Context<T>,
) -> Option<AnyElement> {
    let hidden = line.layout.fold_end?.checked_sub(index + 1)?;
    let closed = line.layout.folded;
    let title = if closed {
        lang.text("Развернуть код", "Expand code")
    } else {
        lang.text(
            "Свернуть код до первой строки",
            "Collapse code to first line",
        )
    };
    let label = if closed {
        format!("▸ +{hidden}")
    } else {
        "▾".to_owned()
    };
    Some(
        div()
            .id(("code-fold", index))
            .flex_none()
            .role(Role::Button)
            .aria_label(title)
            .cursor_pointer()
            .rounded_sm()
            .px_1()
            .hover(|d| d.bg(rgba(0x88888830)))
            .child(label)
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(title).build(w, cx))
            .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
            .on_click(cx.listener(move |s, _, _, cx| {
                cx.stop_propagation();
                toggle(s, cx);
            }))
            .into_any_element(),
    )
}

// One state per occurrence on this rendered page, even for repeated embeds.
#[derive(Clone, Default)]
pub(crate) struct Blocks(Rc<OnceCell<Vec<Option<Rc<Block>>>>>);
#[derive(Default)]
pub(crate) struct Block {
    first: usize,
    unwrapped: Cell<bool>,
    width: Cell<Option<(u64, u8, Pixels)>>,
    scroll: ScrollHandle,
}

impl Blocks {
    pub(crate) fn horizontal(&self, row: usize) -> Option<ScrollHandle> {
        let block = self.0.get()?.get(row)?.as_ref()?;
        block.unwrapped.get().then(|| block.scroll.clone())
    }

    // The positions are local to the shaped, unwrapped text. A single
    // horizontal handle serves all of the block's independently painted rows.
    pub(crate) fn reveal(&self, row: usize, start: Pixels, end: Pixels) -> bool {
        let Some(scroll) = self.horizontal(row) else {
            return false;
        };
        let width = scroll.bounds().size.width;
        let limit = scroll.max_offset().x;
        if width <= px(0.) || limit <= px(0.) {
            return false;
        }
        let left = -scroll.offset().x;
        let right = left + width;
        let a = start.min(end);
        let b = start.max(end);
        let margin = (width * 0.1).min(px(28.));
        let next = if b - a > width {
            // Keep the start of an oversized result readable.
            a
        } else if a < left {
            a - margin.min(width - (b - a))
        } else if b > right {
            b - width + margin.min(width - (b - a))
        } else {
            return false;
        }
        .clamp(px(0.), limit);
        if (next - left).abs() <= px(0.5) {
            return false;
        }
        scroll.set_offset(point(-next, px(0.)));
        true
    }

    pub(crate) fn at(&self, rows: &[vault::ReadingLine], i: usize) -> Option<Rc<Block>> {
        self.0
            .get_or_init(|| {
                let mut active = None;
                rows.iter()
                    .enumerate()
                    .map(|(i, row)| {
                        let Some(code) = &row.code else {
                            active = None;
                            return None;
                        };
                        if code.header.is_some() {
                            active = Some(Rc::new(Block {
                                first: i,
                                ..Default::default()
                            }));
                        }
                        let current = active.clone();
                        if code.last {
                            active = None;
                        }
                        current
                    })
                    .collect()
            })
            .get(i)
            .cloned()
            .flatten()
    }

    pub(crate) fn body(
        &self,
        rows: &[vault::ReadingLine],
        i: usize,
        font: u8,
        child: AnyElement,
        cx: &App,
    ) -> AnyElement {
        let family = crate::fonts::mono();
        let scale = f32::from(font) / 16.;
        let size = px(15. * scale);
        let height = px((22. * scale).ceil());
        let body = div()
            .map(crate::fonts::code_style)
            .text_size(size)
            .line_height(height)
            .min_h(height)
            .child(child);
        let Some(block) = self.at(rows, i).filter(|b| b.unwrapped.get()) else {
            return body.into_any_element();
        };
        let generation = crate::fonts::generation();
        let width = if let Some((cached, cached_font, width)) = block.width.get()
            && cached == generation
            && cached_font == font
        {
            width
        } else {
            let system = gpui::WindowTextSystem::new(cx.text_system().clone());
            let base = TextStyle {
                font_family: family.into(),
                font_fallbacks: Some(crate::fonts::Family::Code.fallbacks()),
                ..TextStyle::default()
            };
            let mut width = px(1.);
            for row in &rows[block.first..] {
                let Some(code) = &row.code else { break };
                if !row.text.is_empty() {
                    let layout =
                        system.layout_line(&row.text, size, &[base.to_run(row.text.len())], None);
                    width = width.max(layout.width + px(8.));
                }
                if code.last {
                    break;
                }
            }
            block.width.set(Some((generation, font, width)));
            width
        };
        div()
            .id(("code-horizontal", i))
            .w_full()
            .min_w_0()
            .overflow_x_scroll()
            .track_scroll(&block.scroll)
            .child(body.w(width).min_w_full().whitespace_nowrap())
            .into_any_element()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(crate) fn request(
        &self,
        id: EntityId,
        source: &Arc<vault::ReadingSources>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
        name: &str,
        a: &Value,
        w: &mut Window,
    ) -> chekakobs_mcp::Reply {
        let mut hash = Sha256::new();
        hash.update(format!("reading-code/{id:?}/{:p}", Arc::as_ptr(source)));
        let mut blocks = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            if hidden[i] {
                continue;
            }
            let Some(header) = row.code.as_ref().and_then(|c| c.header.as_ref()) else {
                continue;
            };
            let Some(block) = self.at(rows, i) else {
                continue;
            };
            let item = json!({"index":i,"sourceLine":header.source_row+1,"language":header.language.chars().take(64).collect::<String>(),
                "folded":row.layout.fold_end.map(|_|row.layout.folded),"endIndex":row.layout.fold_end,
                "wrap":!block.unwrapped.get(),"left":-f32::from(block.scroll.offset().x),"maxLeft":if block.unwrapped.get(){f32::from(block.scroll.max_offset().x)}else{0.}});
            hash.update(item.to_string());
            blocks.push(item);
        }
        let token: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        let read = name == "desktop_reading_code";
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        if (!read || offset > 0 || a.get("token").is_some()) && a["token"] != token {
            return Err("Reading code changed. Refresh desktop_reading_code");
        }
        if read {
            let total = blocks.len();
            let end = offset.saturating_add(100).min(total);
            let page = blocks.get(offset..end).ok_or("Invalid offset")?;
            return Ok(
                json!({"blocks":page,"total":total,"nextOffset":(end<total).then_some(end),"token":token}),
            );
        }
        let index = a["index"].as_u64().ok_or("Missing block index")? as usize;
        if !blocks.iter().any(|b| b["index"] == index) {
            return Err("Code block unavailable");
        }
        let b = self.at(rows, index).ok_or("Code block unavailable")?;
        match (a["wrap"].as_bool(), a["left"].as_f64()) {
            (Some(wrap), None) => b.set_wrap(wrap),
            (None, Some(x))
                if b.unwrapped.get()
                    && x >= 0.
                    && x <= f32::from(b.scroll.max_offset().x) as f64 =>
            {
                b.scroll.set_offset(point(px(-(x as f32)), px(0.)));
            }
            _ => return Err("Set wrap or supply left within the unwrapped block's range"),
        }
        w.refresh();
        Ok(json!({"index":index,"wrap":!b.unwrapped.get(),"left":-f32::from(b.scroll.offset().x)}))
    }
}
impl Block {
    fn set_wrap(&self, wrap: bool) {
        self.unwrapped.set(!wrap);
        if wrap {
            self.scroll.set_offset(point(px(0.), px(0.)));
        }
    }
}

impl Desk {
    pub(crate) fn reading_code_header<T: 'static>(
        &self,
        index: usize,
        header: &vault::CodeHeader,
        block: Option<Rc<Block>>,
        fold: Option<AnyElement>,
        current: impl Fn(&mut T, &mut Context<T>) -> bool + 'static,
        cx: &Context<T>,
    ) -> Div {
        let lang = self.appearance.language;
        let contents = header.contents.clone();
        let label = lang.text("Копировать код", "Copy code");
        let language = if self.workspace.search_enabled && header.language == "query" {
            let term = header
                .contents
                .trim()
                .chars()
                .take(100)
                .collect::<String>()
                .replace(['\n', '\r'], " ");
            format!("{} · {term}", lang.text("Поиск", "Search"))
        } else if header.language.is_empty() {
            lang.text("Код", "Code").to_owned()
        } else {
            header.language.clone()
        };
        let hover = self.chrome_hover();
        div()
            .flex()
            .items_center()
            .justify_between()
            .py_1()
            .gap_2()
            .text_sm()
            .text_color(self.accent())
            .children(fold)
            .child(div().min_w_0().truncate().child(language))
            .child(div().flex_1())
            .when_some(block, |row, b| {
                let wrap = b.unwrapped.get();
                let title = if wrap {
                    lang.text("Переносить строки", "Wrap lines")
                } else {
                    lang.text("Отключить перенос строк", "Disable line wrapping")
                };
                let mut row = row;
                if wrap {
                    for (key, symbol, direction, label) in [
                        (
                            "code-left",
                            "‹",
                            1.,
                            lang.text("Прокрутить код влево", "Scroll code left"),
                        ),
                        (
                            "code-right",
                            "›",
                            -1.,
                            lang.text("Прокрутить код вправо", "Scroll code right"),
                        ),
                    ] {
                        let scroll = b.scroll.clone();
                        row = row.child(
                            div()
                                .id((key, index))
                                .flex_none()
                                .role(Role::Button)
                                .aria_label(label)
                                .rounded_md()
                                .px_1()
                                .cursor_pointer()
                                .hover(move |v| v.bg(hover))
                                .child(symbol)
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(label).build(w, cx)
                                })
                                .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                                .on_click(cx.listener(move |_, e: &ClickEvent, w, cx| {
                                    cx.stop_propagation();
                                    let limit = scroll.max_offset().x.max(px(0.));
                                    let step = if e.modifiers().shift { limit } else { px(160.) };
                                    let x = (scroll.offset().x + step * direction)
                                        .clamp(-limit, px(0.));
                                    scroll.set_offset(point(x, px(0.)));
                                    w.refresh();
                                    cx.notify();
                                })),
                        );
                    }
                }
                row.child(
                    div()
                        .id(("code-wrap", index))
                        .flex_none()
                        .role(Role::Button)
                        .aria_label(title)
                        .rounded_md()
                        .px_1()
                        .cursor_pointer()
                        .hover(move |v| v.bg(hover))
                        .child(if wrap { "↩" } else { "↔" })
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(title).build(w, cx)
                        })
                        .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                        .on_click(cx.listener(move |_, _, w, cx| {
                            cx.stop_propagation();
                            b.set_wrap(wrap);
                            w.refresh();
                            cx.notify();
                        })),
                )
            })
            .child(
                div()
                    .id(("copy-code", index))
                    .flex_none()
                    .role(Role::Button)
                    .aria_label(label)
                    .cursor_pointer()
                    .rounded_md()
                    .size(px(26.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(move |b| b.bg(hover))
                    .child(self.glyph(Icon::CopyBlock, 16.))
                    .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                    .on_click(cx.listener(move |owner, _, _, cx| {
                        cx.stop_propagation();
                        if current(owner, cx) {
                            cx.write_to_clipboard(ClipboardItem::new_string(contents.to_string()));
                            cx.notify();
                        }
                    })),
            )
    }
}
