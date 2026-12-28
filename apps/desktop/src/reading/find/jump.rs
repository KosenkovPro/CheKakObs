use super::*;

impl Find {
    pub(super) fn match_counter<T: Host>(
        &self,
        label: String,
        lang: vault::UiLanguage,
        sources: &Arc<vault::ReadingSources>,
        cx: &Context<T>,
    ) -> AnyElement {
        let n = self.count.get();
        let properties = self.properties.count.get();
        let mut summary = format!(
            "{} · {properties}. {} · {}",
            lang.text("В свойствах", "Properties"),
            lang.text("В тексте", "Body"),
            n.saturating_sub(properties)
        );
        let counter = div()
            .id(("reading-find-count", self.input.entity_id()))
            .child(label);
        if n == 0 || self.awaiting_frame.get() {
            return counter
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(summary.clone()).build(w, cx)
                })
                .into_any_element();
        }
        summary.push_str(lang.text(
            ". Нажмите, чтобы показать совпадение. Правой кнопкой откройте переходы.",
            ". Click to show the match. Right-click for navigation.",
        ));
        let owner = self.owner;
        let version = Arc::downgrade(&self.version);
        let generation = Arc::downgrade(sources);
        let host = cx.weak_entity();
        let mut options = vec![(lang.text("Первое совпадение", "First match"), 0)];
        if properties > 0 && properties < n {
            if properties > 1 {
                options.push((
                    lang.text("Последнее в свойствах", "Last in properties"),
                    properties - 1,
                ));
            }
            if properties < n - 1 {
                options.push((lang.text("Первое в тексте", "First in body"), properties));
            }
        }
        if n > 1 {
            options.push((lang.text("Последнее совпадение", "Last match"), n - 1));
        }
        let select = self.shown.get().is_some() && !self.reveal.get();
        let jumps = options.len();
        if select {
            options.push((
                lang.text("Выделить совпадение", "Select match"),
                self.selected.get(),
            ));
        }
        let input = self.input.clone();
        counter
            .role(Role::Button)
            .aria_label(summary.clone())
            .rounded_md()
            .cursor_pointer()
            .hover(|d| d.bg(rgba(0x88888848)))
            .tooltip(move |w, cx| {
                gpui_component::tooltip::Tooltip::new(summary.clone()).build(w, cx)
            })
            .on_click(cx.listener(move |s, _, w, cx| {
                if s.find_slot(owner)
                    .as_ref()
                    .is_some_and(|f| f.input == input)
                {
                    s.find_action(owner, Op::Reveal, w, cx);
                }
            }))
            .context_menu(move |mut menu, _, _| {
                for (i, &(title, index)) in options.iter().enumerate() {
                    let host = host.clone();
                    let generation = generation.clone();
                    let version = version.clone();
                    menu = menu.item(
                        PopupMenuItem::new(format!("{title} · {}", index + 1)).on_click(
                            move |_, w, cx| {
                                let _ = host.update(cx, |s, cx| {
                                    if s.find_slot(owner).as_ref().is_some_and(|f| {
                                        f.owner == owner
                                            && f.count.get() == n
                                            && f.properties.count.get() == properties
                                            && version.ptr_eq(&Arc::downgrade(&f.version))
                                            && generation.strong_count() > 0
                                            && generation.as_ptr() as usize == f.generation.get()
                                    }) {
                                        if i == jumps {
                                            let _ = s.select_current(owner, w, cx);
                                        } else {
                                            s.find_action(owner, Op::Jump(index), w, cx);
                                        }
                                    }
                                });
                            },
                        ),
                    );
                }
                menu
            })
            .into_any_element()
    }
}
