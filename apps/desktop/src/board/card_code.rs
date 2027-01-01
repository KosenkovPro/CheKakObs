use super::*;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};
use vault::board::{CardCode, CardStyle};

pub(super) type BaseSources =
    std::collections::HashMap<String, std::collections::BTreeMap<usize, vault::bases::Embed>>;
pub(super) type Unwrapped =
    std::collections::HashMap<String, std::collections::BTreeMap<usize, LineScroll>>;
pub(super) struct LineScroll {
    contents: Arc<str>,
    width: std::cell::Cell<Option<(u64, Pixels, usize, Pixels)>>,
    handle: ScrollHandle,
}

impl Clone for LineScroll {
    fn clone(&self) -> Self {
        // Bounds, font metrics and the scroll handle belong to one window.
        let handle = ScrollHandle::default();
        handle.set_offset(self.handle.offset());
        Self {
            contents: self.contents.clone(),
            width: Default::default(),
            handle,
        }
    }
}

impl View {
    pub(crate) fn request_card_syntax(&self, cx: &mut Context<Desk>) {
        let pending = self.code_queue.take();
        if pending.is_empty() {
            return;
        }
        let job = cx.background_executor().spawn(async move {
            syntax::prepare(
                pending
                    .iter()
                    .filter(|code| Arc::strong_count(&code.identity) > 1),
            );
        });
        cx.spawn(async move |this, cx| {
            job.await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    pub(super) fn restore_code_wrap(&mut self) {
        self.base_sources.retain(|id, entries| {
            let Some(card) = self.previews.get_mut(id) else {
                return false;
            };
            entries.retain(|i, definition| {
                let Some(block) = card.blocks.get_mut(*i) else {
                    return false;
                };
                if !block
                    .objects
                    .iter()
                    .any(|o| o.base_definition() == Some(&*definition))
                {
                    return false;
                }
                let CardStyle::Code(code) = &mut block.style else {
                    return false;
                };
                code.base_source = Some(true);
                true
            });
            !entries.is_empty()
        });
        self.unwrapped.retain(|id,entries|{
            let Some(card)=self.previews.get(id) else {return false};
            entries.retain(|i,entry|matches!(card.blocks.get(*i).map(|b|&b.style),Some(CardStyle::Code(c)) if !c.info.diagram && c.info.contents==entry.contents));
            !entries.is_empty()
        });
    }

    fn line_scroll(&self, id: &str, index: usize) -> Option<&LineScroll> {
        self.unwrapped.get(id)?.get(&index)
    }

    pub(super) fn code_body(
        &self,
        node: &Node,
        index: usize,
        text: &str,
        content: AnyElement,
        cx: &App,
    ) -> AnyElement {
        let face = crate::fonts::mono();
        let size = px(14. * self.scale().min(4.));
        let body = div()
            .min_w_0()
            .map(crate::fonts::code_style)
            .text_size(size)
            .child(content);
        let Some(entry) = self.line_scroll(&node.id, index) else {
            return body.into_any_element();
        };
        let generation = crate::fonts::generation();
        let width = if let Some((cached, font, len, width)) = entry.width.get()
            && cached == generation
            && font == size
            && len == text.len()
        {
            width
        } else {
            let system = gpui::WindowTextSystem::new(cx.text_system().clone());
            let style = TextStyle {
                font_family: face.into(),
                font_fallbacks: Some(crate::fonts::Family::Code.fallbacks()),
                ..TextStyle::default()
            };
            let width = text
                .lines()
                .filter(|s| !s.is_empty())
                .map(|s| {
                    system
                        .layout_line(s, size, &[style.to_run(s.len())], None)
                        .width
                        + px(8.)
                })
                .fold(px(1.), Pixels::max);
            entry.width.set(Some((generation, size, text.len(), width)));
            width
        };
        div()
            .id(SharedString::from(format!(
                "canvas-code-x-{index}-{}",
                node.id
            )))
            .min_w_0()
            .w_full()
            .overflow_x_scroll()
            .track_scroll(&entry.handle)
            .child(body.w(width).min_w_full().whitespace_nowrap())
            .into_any_element()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    fn code_action(
        &mut self,
        id: &str,
        index: usize,
        identity: &Arc<()>,
        op: &str,
        left: Option<f64>,
        vault: &Vault,
        cx: &mut Context<Desk>,
    ) -> Reply {
        if !self.mcp_idle()
            || (op.starts_with("copy")
                && (self.stale_sources(vault)
                    || !matches!(
                        vault.board_if_changed(&self.path, self.data.file_revision()),
                        Ok(None)
                    )))
        {
            return Err("Canvas busy or stale. Refresh codeFor");
        }
        let card = self.previews.get(id).ok_or("Missing card")?;
        let (_, block) = card
            .visible_blocks()
            .find(|(i, _)| *i == index)
            .ok_or("Block no longer visible")?;
        let CardStyle::Code(code) = &block.style else {
            return Err("Expected code block");
        };
        if !Arc::ptr_eq(identity, &code.info.identity) {
            return Err("Code changed");
        }
        let partial = code.partial;
        match op {
            "copy" if !partial => {
                cx.write_to_clipboard(ClipboardItem::new_string(code.info.contents.to_string()));
            }
            "copyExcerpt" if partial => {
                cx.write_to_clipboard(ClipboardItem::new_string(code.info.contents.to_string()));
            }
            "unwrap" if !code.info.diagram => {
                self.unwrapped
                    .entry(id.to_owned())
                    .or_default()
                    .entry(index)
                    .or_insert_with(|| LineScroll {
                        contents: code.info.contents.clone(),
                        width: Default::default(),
                        handle: Default::default(),
                    });
            }
            "wrap" if !code.info.diagram => {
                if let Some(items) = self.unwrapped.get_mut(id) {
                    items.remove(&index);
                }
            }
            "left" | "right" | "scroll" => {
                let scroll = &self
                    .line_scroll(id, index)
                    .ok_or("Turn wrapping off first")?
                    .handle;
                let limit = f32::from(scroll.max_offset().x).max(0.);
                let current = -f32::from(scroll.offset().x);
                let next = match op {
                    "left" => current - 160.,
                    "right" => current + 160.,
                    _ => left
                        .filter(|x| x.is_finite() && *x >= 0. && *x <= limit as f64)
                        .ok_or("Check left against maxLeft")? as f32,
                };
                scroll.set_offset(point(px(-next.clamp(0., limit)), px(0.)));
            }
            "baseSource" | "basePreview" if code.base_source.is_some() && !code.folded => {
                let definition = block
                    .objects
                    .first()
                    .and_then(|o| o.base_definition())
                    .ok_or("Missing base source")?
                    .clone();
                let Some(CardStyle::Code(active)) = self
                    .previews
                    .get_mut(id)
                    .and_then(|card| card.blocks.get_mut(index))
                    .map(|block| &mut block.style)
                else {
                    return Err("Refresh codeFor");
                };
                let source = op == "baseSource";
                active.base_source = Some(source);
                if source {
                    self.base_sources
                        .entry(id.to_owned())
                        .or_default()
                        .insert(index, definition);
                } else if let Some(entries) = self.base_sources.get_mut(id) {
                    entries.remove(&index);
                    if entries.is_empty() {
                        self.base_sources.remove(id);
                    }
                }
                self.invalidate_find_display();
            }
            "collapse" | "expand" if code.foldable() => {
                self.set_card_fold(id, index, op == "collapse")
            }
            _ => return Err("Unsupported code action. Check partial and foldable"),
        }
        cx.notify();
        Ok(json!({"node":id,"index":index,"action":op,"partial":partial,"applied":true}))
    }

    pub(super) fn card_code_report(
        &mut self,
        a: &Value,
        control: bool,
        vault: &Vault,
        cx: &mut Context<Desk>,
    ) -> Reply {
        mcp_session::check_parameters(
            a,
            if control {
                &["codeFor", "codeToken", "index", "action", "left"]
            } else {
                &["codeFor", "codeToken", "offset", "limit", "itemOffset"]
            },
        )?;
        if a["revision"] != self.data.file_revision()
            || a.get("token").is_some()
            || a.get("operation").is_some()
        {
            return Err("Supply current Canvas revision");
        }
        let id = a["codeFor"].as_str().ok_or("Missing node ID")?;
        let card = self.previews.get(id).ok_or("Missing preview")?;
        let offset = a["offset"].as_u64().unwrap_or_default() as usize;
        let mut records = Vec::new();
        let mut selected = None;
        for (index, block) in card.visible_blocks() {
            let CardStyle::Code(code) = &block.style else {
                continue;
            };
            let info = &code.info;
            if control && a["index"].as_u64() == Some(index as u64) {
                selected = Some((index, info.identity.clone()));
            }
            let scroll = self.line_scroll(id, index).map(|entry| &entry.handle);
            records.push(json!({"wrap":scroll.is_none(),"left":scroll.map_or(0.,|s|-f32::from(s.offset().x)),
                "maxLeft":scroll.map_or(0.,|s|f32::from(s.max_offset().x)),"index":index,"previewLine":info.start+1,"language":info.language.as_ref(),
                "grammar":syntax::grammar(info),"contents":info.contents.as_ref(),"fenced":info.fenced,"diagram":info.diagram,
                "partial":code.partial,"foldable":code.foldable(),"folded":code.folded,
                "baseSource":code.base_source,"baseReady":self.inline_base_ready(block)}));
        }
        let token = mcp_session::digest_hex(
            &json!([self.path, self.data.file_revision(), id, card.text, records]).to_string(),
        );
        if (control || offset > 0 || a.get("codeToken").is_some() || a.get("itemOffset").is_some())
            && a["codeToken"] != token
        {
            return Err("Refresh desktop_canvas codeFor from offset zero");
        }
        if control {
            if (a["action"] == "scroll") != a.get("left").is_some() {
                return Err("Use left only with scroll");
            }
            let (index, identity) = selected.ok_or("Choose a visible block index")?;
            return self.code_action(
                id,
                index,
                &identity,
                a["action"].as_str().ok_or("Missing code action")?,
                a["left"].as_f64(),
                vault,
                cx,
            );
        }
        let total = records.len();
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let (items, next) = mcp_session::record_page(
            a,
            offset,
            total,
            records.into_iter().skip(offset).take(limit),
        )?;
        Ok(
            json!({"path":self.path,"revision":self.data.file_revision(),"codeFor":id,"codeToken":token,"collection":"code","total":total,"items":items,"nextOffset":next}),
        )
    }
}

impl Desk {
    pub(super) fn card_code_header(
        &self,
        view: &View,
        node: &Node,
        index: usize,
        code: &CardCode,
        cx: &Context<Self>,
    ) -> Div {
        let scale = view.scale().min(4.);
        let lang = self.appearance.language;
        let partial = code.partial;
        let action = |op: &'static str, label: &'static str, icon: AnyElement| {
            let bounds = view.bounds.clone();
            let id = node.id.clone();
            let identity = code.info.identity.clone();
            div()
                .id(SharedString::from(format!("canvas-code-{index}-{op}-{id}")))
                .role(Role::Button)
                .aria_label(label)
                .cursor_pointer()
                .flex_none()
                .flex()
                .justify_center()
                .items_center()
                .size(px(23. * scale))
                .rounded_sm()
                .hover(|d| d.bg(rgba(0x88888838)))
                .child(icon)
                .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |s, _, _, cx| {
                    cx.stop_propagation();
                    let Some(v) = s
                        .board
                        .as_mut()
                        .filter(|v| std::rc::Rc::ptr_eq(&v.bounds, &bounds))
                    else {
                        return;
                    };
                    if v.code_action(&id, index, &identity, op, None, &s.v, cx)
                        .is_err()
                    {
                        s.status = lang.text("Обновите холст", "Refresh Canvas").into();
                    } else if op.starts_with("copy") {
                        s.status = lang.text("Код скопирован", "Code copied").into();
                    }
                    cx.notify();
                }))
        };
        let mut header = div()
            .flex()
            .items_center()
            .gap(px(4. * scale))
            .text_size(px(12. * scale))
            .line_height(px(23. * scale))
            .text_color(rgb(if self.appearance.light {
                0x666274
            } else {
                0xb3afc0
            }));
        if code.foldable() {
            let (op, title, glyph) = if code.folded {
                ("expand", lang.text("Развернуть код", "Expand code"), "▸")
            } else {
                ("collapse", lang.text("Свернуть код", "Collapse code"), "▾")
            };
            header = header.child(action(op, title, div().child(glyph).into_any_element()));
        }
        let mut title = if code.info.language.is_empty() {
            lang.text("Код", "Code").to_owned()
        } else {
            code.info.language.chars().take(64).collect()
        };
        if partial {
            title.push_str(lang.text(" · фрагмент", " · excerpt"))
        }
        if code.folded {
            title.push_str(&format!(
                " · +{}",
                code.info.contents.lines().count().saturating_sub(1)
            ))
        }
        let (op, label) = if partial {
            (
                "copyExcerpt",
                lang.text("Скопировать фрагмент", "Copy excerpt"),
            )
        } else {
            ("copy", lang.text("Скопировать код", "Copy code"))
        };
        header = header.child(div().flex_1().min_w_0().truncate().child(title));
        let inline = code
            .base_source
            .filter(|_| self.workspace.bases && !code.folded);
        if let Some(source) = inline {
            let (op, label, glyph) = if source {
                ("basePreview", lang.text("Показать базу", "Show base"), "▦")
            } else {
                ("baseSource", lang.text("Показать YAML", "Show YAML"), "<>")
            };
            header = header.child(action(op, label, div().child(glyph).into_any_element()));
        }
        if !code.info.diagram && inline != Some(false) {
            if view.line_scroll(&node.id, index).is_some() {
                for (op, label, symbol) in [
                    ("left", lang.text("Прокрутить влево", "Scroll left"), "‹"),
                    ("right", lang.text("Прокрутить вправо", "Scroll right"), "›"),
                    ("wrap", lang.text("Переносить строки", "Wrap lines"), "↩"),
                ] {
                    header =
                        header.child(action(op, label, div().child(symbol).into_any_element()));
                }
            } else {
                header = header.child(action(
                    "unwrap",
                    lang.text("Отключить перенос строк", "Disable wrapping"),
                    div().child("↔").into_any_element(),
                ));
            }
        }
        header.child(action(
            op,
            label,
            self.glyph(Icon::CopyBlock, 15. * scale).into_any_element(),
        ))
    }
}
