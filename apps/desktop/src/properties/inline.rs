use super::*;

#[derive(Default)]
pub(super) struct PropertyLinks {
    vault: std::sync::Weak<Vault>,
    paths: std::collections::HashMap<
        String,
        std::collections::HashMap<String, Option<yaml::PropertyLink>>,
    >,
    dates: std::collections::HashMap<String, Option<yaml::PropertyLink>>,
    journal: Option<vault::Journal>,
    count: usize,
}

impl Desk {
    // Cache only presentation. Dispatch and MCP resolve against the live index.
    pub(crate) fn rendered_property_link(
        &self,
        from: &str,
        value: &yaml::Value,
    ) -> Option<yaml::PropertyLink> {
        let date = matches!(value.kind, Kind::Date | Kind::DateTime);
        if !date {
            value.link_text()?;
        }
        let mut cache = self.sidebar.properties.property_links.borrow_mut();
        let vault = std::sync::Arc::downgrade(&self.v);
        if !cache.vault.ptr_eq(&vault) {
            *cache = PropertyLinks {
                vault,
                ..Default::default()
            };
        }
        if date {
            let journal = &self.workspace.journal;
            if !journal.daily {
                return None;
            }
            if cache.journal.as_ref() != Some(journal) {
                cache.dates.clear();
                cache.journal = Some(journal.clone());
            }
            if let Some(hit) = cache.dates.get(&value.text) {
                return hit.clone();
            }
            let link = self.v.journal_property_link(journal, from, value);
            if cache.dates.len() >= 512 {
                cache.dates.clear();
            }
            cache.dates.insert(value.text.clone(), link.clone());
            return link;
        }
        if let Some(hit) = cache
            .paths
            .get(from)
            .and_then(|values| values.get(&value.text))
        {
            return hit.clone();
        }
        let link = self.v.property_link(from, value);
        if cache.count < 512 && value.text.len() <= 4096 {
            cache
                .paths
                .entry(from.to_owned())
                .or_default()
                .insert(value.text.clone(), link.clone());
            cache.count += 1;
        }
        link
    }

    pub(crate) fn property_type_hint(&self, field: &yaml::Field) -> String {
        let lang = self.appearance.language;
        let Some(actual) = field.format() else {
            return field.key.clone();
        };
        match field.type_mismatch(&self.workspace) {
            Some(target) => format!(
                "{} · {} {} · {} {}",
                field.key,
                lang.text("В заметке", "In note"),
                type_label(actual, lang),
                lang.text("В настройках", "Configured"),
                type_label(target, lang)
            ),
            None => format!("{} · {}", field.key, type_label(actual, lang)),
        }
    }

    pub(crate) fn property_type_glyph(&self, field: &yaml::Field, size: f32) -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .child(self.glyph(property_icon(&field.key, field.format()), size))
            .when(field.type_mismatch(&self.workspace).is_some(), |el| {
                el.child(
                    div()
                        .flex_none()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(if self.appearance.light {
                            0x945000
                        } else {
                            0xffc36b
                        }))
                        .child("!"),
                )
            })
    }

    pub(crate) fn inline_type_button(&self, field: &yaml::Field, index: usize) -> Stateful<Div> {
        let lang = self.appearance.language;
        let label = format!(
            "{} · {}",
            self.property_type_hint(field),
            lang.text("Изменить тип", "Change type")
        );
        let hover = self.selected();
        div()
            .id(("property-format", index))
            .role(Role::Button)
            .aria_label(label.clone())
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(26.))
            .rounded_sm()
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label.clone()).build(w, cx))
            .child(self.property_type_glyph(field, 16.))
    }

    pub(crate) fn property_web_button(&self, id: usize, url: &str) -> Stateful<Div> {
        let label = format!(
            "{} · {url}",
            self.appearance
                .language
                .text("Открыть веб-страницу", "Open web page")
        );
        let hover = self.selected();
        div()
            .id(("property-web", id))
            .role(Role::Button)
            .tab_index(0)
            .aria_label(label.clone())
            .flex_none()
            .ml_1()
            .px_1()
            .rounded_sm()
            .text_color(crate::reading::colors::link(
                self.appearance.light,
                url,
                self.accent(),
            ))
            .cursor_pointer()
            .hover(move |d| d.bg(hover).underline())
            .focus_visible(|d| d.underline())
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label.clone()).build(w, cx))
            .on_mouse_down(MouseButton::Left, |_, w, cx| {
                cx.stop_propagation();
                w.prevent_default();
            })
            .child("↗")
    }

    pub(crate) fn property_link_control(
        &self,
        id: usize,
        link: &yaml::PropertyLink,
        compact: bool,
    ) -> Stateful<Div> {
        let lang = self.appearance.language;
        let label = format!(
            "{} · {}",
            match link.kind {
                vault::FileKind::MissingNote if link.daily.is_some() =>
                    lang.text("Подготовить ежедневную заметку", "Prepare daily note"),
                vault::FileKind::Note if link.daily.is_some() =>
                    lang.text("Открыть ежедневную заметку", "Open daily note"),
                vault::FileKind::MissingNote =>
                    lang.text("Подготовить новую заметку", "Prepare new note"),
                vault::FileKind::Note => lang.text("Перейти к заметке", "Follow note link"),
                vault::FileKind::Audio => lang.text("Воспроизвести аудио", "Play audio"),
                vault::FileKind::Video => lang.text("Открыть видео", "Open video"),
                _ => lang.text("Открыть файл", "Open file"),
            },
            link.path
        );
        let hover = self.selected();
        div()
            .id(("property-follow", id))
            .role(Role::Button)
            .aria_label(label.clone())
            .flex_none()
            .ml_1()
            .px_1()
            .rounded_sm()
            .cursor_pointer()
            .hover(move |d| d.bg(hover).underline())
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label.clone()).build(w, cx))
            .on_mouse_down(MouseButton::Left, |_, w, cx| {
                cx.stop_propagation();
                w.prevent_default();
            })
            .when(link.daily.is_some(), |el| {
                el.text_color(self.accent()).underline()
            })
            .child(
                if let Some(date) = link.daily.as_ref().filter(|_| !compact) {
                    if link.kind == vault::FileKind::MissingNote {
                        format!("{date} +")
                    } else {
                        date.clone()
                    }
                } else if link.kind == vault::FileKind::MissingNote {
                    "+".to_owned()
                } else {
                    "↗".to_owned()
                },
            )
    }

    pub(crate) fn property_tag_button(
        &self,
        id: usize,
        key: &str,
        value: &yaml::Value,
    ) -> Option<(String, Stateful<Div>)> {
        if !self.workspace.search_enabled {
            return None;
        }
        let name = vault::tags::property_tag(key, &value.text)?.to_owned();
        let lang = self.appearance.language;
        let label = format!(
            "{} #{} · {}",
            lang.text("Найти", "Search"),
            name,
            lang.text(
                "Shift — переключить фильтр тега",
                "Shift to toggle tag filter"
            )
        );
        let hover = self.selected();
        let button = div()
            .id(("property-tag", id))
            .role(Role::Button)
            .aria_label(label.clone())
            .flex_none()
            .px_1()
            .rounded_sm()
            .cursor_pointer()
            .text_color(self.accent())
            .hover(move |d| d.bg(hover).underline())
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label.clone()).build(w, cx))
            .on_mouse_down(MouseButton::Left, |_, w, cx| {
                cx.stop_propagation();
                w.prevent_default();
            })
            .child("#");
        Some((name, button))
    }

    pub(crate) fn property_search_hint(
        &self,
        mut label: String,
        key: &str,
        value: Option<&str>,
    ) -> String {
        if self.workspace.search_enabled && yaml::searchable(key, value) {
            let shortcut = if cfg!(target_os = "macos") {
                "⌘"
            } else {
                "Ctrl"
            };
            let hint = self
                .appearance
                .language
                .text("клик для поиска по свойству", "click to search by property");
            label.push_str(&format!(" · {shortcut}+{hint}"));
        }
        label
    }

    pub(crate) fn property_mark(&self, checked: bool) -> Div {
        div()
            .size(px(16.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .border_1()
            .border_color(self.accent())
            .when(checked, |d| {
                d.bg(rgb(crate::accent::themed(&self.appearance).button))
                    .text_color(rgb(0xffffff))
                    .text_xs()
                    .child("✓")
            })
    }

    pub(crate) fn inline_value_button(
        &self,
        id: usize,
        key: &str,
        value: &yaml::Value,
        link: Option<&yaml::PropertyLink>,
        web: Option<&(String, &str)>,
        tag: Option<Stateful<Div>>,
    ) -> Stateful<Div> {
        let lang = self.appearance.language;
        let hover = self.selected();
        let text = if value.text.is_empty() {
            lang.text("Пусто", "Empty").to_owned()
        } else if value.text.len() > 512 {
            format!("{}…", &value.text[..value.text.floor_char_boundary(512)])
        } else {
            value.text.clone()
        };
        let description = match value.kind {
            Kind::DateTime if link.is_some_and(|l| l.daily.is_some()) => {
                format!(
                    "{} · {text}",
                    lang.text("Изменить дату и время", "Edit date and time")
                )
            }
            Kind::Date if link.is_some_and(|l| l.daily.is_some()) => {
                format!("{} · {text}", lang.text("Изменить дату", "Edit date"))
            }
            Kind::Boolean if value.text == "true" => lang.text("Установлен", "Checked").to_owned(),
            Kind::Boolean => lang.text("Снят", "Unchecked").to_owned(),
            _ => text.clone(),
        };
        let label =
            self.property_search_hint(format!("{key} · {description}"), key, Some(&value.text));
        // Themed links install their own hover style. GPUI permits only
        // one hover refinement per element, including in debug builds.
        let themed_link = link.map_or(web.is_some(), |link| link.daily.is_none());
        let button = div()
            .id(("prop", id))
            .role(Role::Button)
            .aria_label(label.clone())
            .max_w_full()
            .min_w_0()
            .px_2()
            .py_1()
            .cursor_pointer()
            .rounded_md()
            .when(!themed_link, |d| d.hover(move |d| d.bg(hover)))
            .tooltip(move |w, cx| {
                gpui_component::tooltip::Tooltip::new(label.clone()).build(w, cx)
            });
        if let Some(tag) = tag {
            let name = text
                .trim()
                .strip_prefix('#')
                .unwrap_or(text.trim())
                .to_owned();
            return button
                .flex()
                .items_center()
                .pl_0()
                .text_color(self.accent())
                .child(tag)
                .child(div().min_w_0().truncate().child(name));
        }
        if value.kind == Kind::Boolean {
            let checked = value.text == "true";
            return button
                .role(Role::CheckBox)
                .aria_toggled(if checked {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .flex()
                .items_center()
                .child(self.property_mark(checked));
        }
        if let Some(link) = link {
            if link.daily.is_some() && value.kind == Kind::DateTime {
                return button.truncate().child(text.replacen('T', " ", 1));
            }
            if link.daily.is_some() {
                return button
                    .flex()
                    .items_center()
                    .child(div().text_color(self.muted_text()).child("✎"));
            }
            let caption = if link.label.len() > 512 {
                format!("{}…", &link.label[..link.label.floor_char_boundary(512)])
            } else {
                link.label.clone()
            };
            return crate::reading::colors::property_link(
                button,
                self.appearance.light,
                false,
                link.kind == vault::FileKind::MissingNote,
                self.accent(),
                f32::from(self.appearance.note_font()),
            )
            .flex()
            .items_center()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .when(
                        link.kind == vault::FileKind::MissingNote
                            && !crate::reading::colors::custom_missing_opacity(
                                self.appearance.light,
                            ),
                        |d| d.opacity(0.58),
                    )
                    .child(caption),
            );
        }
        if let Some((_, label)) = web {
            let caption = if label.len() > 512 {
                format!("{}…", &label[..label.floor_char_boundary(512)])
            } else {
                (*label).to_owned()
            };
            return crate::reading::colors::property_link(
                button,
                self.appearance.light,
                true,
                false,
                self.accent(),
                f32::from(self.appearance.note_font()),
            )
            .flex()
            .items_center()
            .child(div().min_w_0().truncate().child(caption));
        }
        let visible = if value.kind == Kind::DateTime {
            text.replacen('T', " ", 1)
        } else {
            text
        };
        button
            .truncate()
            .when(value.text.is_empty(), |el| el.opacity(0.65))
            .child(visible)
    }
}
