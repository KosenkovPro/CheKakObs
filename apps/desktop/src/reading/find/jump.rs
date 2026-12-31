use super::*;

#[derive(Clone, Copy, PartialEq)]
enum Target {
    Match(usize),
    Select,
    Source,
}

impl Find {
    fn jump_options(&self, lang: vault::UiLanguage) -> Vec<(String, Target)> {
        let n = self.count.get();
        if n == 0 || self.awaiting_frame.get() {
            return Vec::new();
        }
        let properties = self.properties.count.get();
        let current = self.selected.get();
        let [visible, folded] = self.results.destinations(current, n);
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
        if folded.total > 0 {
            for (label, target) in [
                (
                    lang.text("Следующее в свёрнутом тексте", "Next in folded text"),
                    folded.next,
                ),
                (
                    lang.text("Предыдущее в свёрнутом тексте", "Previous in folded text"),
                    folded.previous,
                ),
                (
                    lang.text("Следующее в раскрытом тексте", "Next in unfolded text"),
                    visible.next,
                ),
                (
                    lang.text("Предыдущее в раскрытом тексте", "Previous in unfolded text"),
                    visible.previous,
                ),
            ] {
                if let Some(index) = target {
                    options.push((label, index));
                }
            }
        }
        let mut items: Vec<_> = options
            .into_iter()
            .map(|(title, index)| (format!("{title} · {}", index + 1), Target::Match(index)))
            .collect();
        if self.shown.get().is_some() && !self.reveal.get() {
            let text = lang.text("Выделить совпадение", "Select match");
            items.push((format!("{text} · {}", current + 1), Target::Select));
        }
        if self.can_open_source() {
            let text = lang.text(
                "Открыть в редакторе · Ctrl/Cmd+Enter",
                "Open in editor · Ctrl/Cmd+Enter",
            );
            items.push((format!("{text} · {}", current + 1), Target::Source));
        }
        items
    }

    pub(super) fn jump_menu(&self, lang: vault::UiLanguage) -> serde_json::Value {
        use serde_json::json;
        serde_json::Value::Array(
            self.jump_options(lang)
                .into_iter()
                .map(|(title, target)| match target {
                    Target::Match(i) => json!({"title":title,"operation":"goTo","matchNumber":i+1}),
                    Target::Select => json!({"title":title,"operation":"selectCurrent"}),
                    Target::Source => json!({"title":title,"operation":"openSource"}),
                })
                .collect(),
        )
    }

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
        let current = self.selected.get();
        let destinations = self.results.destinations(current, n);
        let [_, folded] = destinations;
        if folded.total > 0 {
            summary.push_str(&format!(
                ". {} · {}",
                lang.text("В свёрнутых блоках", "In folded blocks"),
                folded.total
            ));
        }
        summary.push_str(lang.text(
            ". Нажмите, чтобы показать совпадение. Правой кнопкой откройте переходы.",
            ". Click to show the match. Right-click for navigation.",
        ));
        let owner = self.owner;
        let version = Arc::downgrade(&self.version);
        let generation = Arc::downgrade(sources);
        let host = cx.weak_entity();
        let options = self.jump_options(lang);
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
                for (title, target) in &options {
                    let target = *target;
                    let host = host.clone();
                    let generation = generation.clone();
                    let version = version.clone();
                    menu =
                        menu.item(PopupMenuItem::new(title.clone()).on_click(move |_, w, cx| {
                            let _ = host.update(cx, |s, cx| {
                                if s.find_slot(owner).as_ref().is_some_and(|f| {
                                    f.owner == owner
                                        && !f.awaiting_frame.get()
                                        && f.selected.get() == current
                                        && f.count.get() == n
                                        && f.results.destinations(current, n) == destinations
                                        && f.properties.count.get() == properties
                                        && version.ptr_eq(&Arc::downgrade(&f.version))
                                        && generation.strong_count() > 0
                                        && generation.as_ptr() as usize == f.generation.get()
                                }) {
                                    match target {
                                        Target::Source => {
                                            let _ = s.open_find_source(owner, w, cx);
                                        }
                                        Target::Select => {
                                            let _ = s.select_current(owner, w, cx);
                                        }
                                        Target::Match(index) => {
                                            s.find_action(owner, Op::Jump(index), w, cx)
                                        }
                                    }
                                }
                            });
                        }));
                }
                menu
            })
            .into_any_element()
    }
}
