use super::*;
use theme_colors::snippets::Action;

pub(crate) fn snippet_report(set: Option<&Snippets>) -> Value {
    let Some(set) = set else {
        return json!({"revision":null,"items":[]});
    };
    let count = set.rows().len();
    let items = set
        .rows()
        .enumerate()
        .map(|(index, (name, enabled, bytes))| {
            json!({"index":index,"name":name,"enabled":enabled,"bytes":bytes,
            "canMoveEarlier":index>0,"canMoveLater":index+1<count})
        })
        .collect::<Vec<_>>();
    json!({"revision":set.revision(),"items":items})
}

impl Review {
    pub(crate) fn discards_snippets(&self) -> bool {
        self.operation != Operation::Snippets && self.previous_snippets.is_some() && self.changed()
    }

    pub(crate) fn add_snippets(
        base: &Baseline,
        files: Vec<(String, String)>,
    ) -> Result<Self, &'static str> {
        let next = Snippets::add(base.snippets.as_ref(), &base.colors, files)?;
        Self::review_set(base, Some(next))
    }

    pub(crate) fn change_snippet(
        base: &Baseline,
        index: usize,
        action: Action,
        revision: Option<&str>,
    ) -> Result<Self, &'static str> {
        let old = base.snippets.as_ref().ok_or("No CSS snippets")?;
        if revision.is_some_and(|r| r != old.revision()) {
            return Err("CSS snippets changed. Refresh desktop_css_colors");
        }
        Self::review_set(base, old.change(index, action)?)
    }

    fn review_set(base: &Baseline, next: Option<Snippets>) -> Result<Self, &'static str> {
        let parsed = next
            .as_ref()
            .map(Snippets::parse_enabled)
            .transpose()?
            .unwrap_or_default();
        Self::resolved(base, Operation::Snippets, parsed, String::new(), next)
    }

    pub(super) fn snippet_summary(&self, l: vault::UiLanguage, muted: Rgba) -> Div {
        let mut panel = div().flex().flex_col().gap_1().text_xs().text_color(muted);
        if let Some(set) = &self.snippets {
            panel=panel.child(l.text(
                "Тексты CSS, включая комментарии, сохранятся в локальных настройках. Изменения файлов не отслеживаются.",
                "CSS sources including comments will be saved in local settings. File changes are not tracked.",
            ));
            for (index, (name, enabled, _)) in set.rows().enumerate() {
                let state = if enabled {
                    l.text("Вкл", "On")
                } else {
                    l.text("Выкл", "Off")
                };
                let change = match self.previous_snippets.as_ref() {
                    Some(old) if old.has_name(name) && old.same_source(set, name) => "",
                    Some(old) if old.has_name(name) => l.text(" · обновлён", " · updated"),
                    _ => l.text(" · добавлен", " · added"),
                };
                panel =
                    panel.child(div().child(format!("{}. {name} · {state}{change}", index + 1)));
            }
        } else {
            panel = panel.child(l.text(
                "Восстановится оформление до добавления фрагментов.",
                "The original base styles will be restored.",
            ));
        }
        if let Some(old) = &self.previous_snippets {
            for (name, _, _) in old.rows() {
                if !self.snippets.as_ref().is_some_and(|set| set.has_name(name)) {
                    panel = panel.child(div().child(format!(
                        "{} · {name}",
                        l.text("Будет удалён", "Will remove")
                    )));
                }
            }
        }
        panel
    }
}

impl Preferences {
    fn request_snippet_change(
        &mut self,
        expected: &Snippets,
        index: usize,
        action: Action,
        cx: &mut Context<Self>,
    ) {
        let Some(owner) = self.desk.upgrade() else {
            return;
        };
        let desk = owner.read(cx);
        if self.css_pending.is_some()
            || self.css_review.is_some()
            || !Arc::ptr_eq(&desk.vault_session, &self.vault_session)
            || desk.appearance.css_snippets.as_ref() != Some(expected)
        {
            return;
        }
        let baseline = Baseline::capture(desk);
        let stamp = Arc::new(());
        self.css_pending = Some(stamp.clone());
        self.error.clear();
        self.load_css(
            stamp,
            baseline,
            move |base| Review::change_snippet(base, index, action, None),
            cx,
        );
    }

    pub(super) fn snippet_controls(
        &self,
        a: &vault::Appearance,
        bg: Rgba,
        muted: Rgba,
        cx: &Context<Self>,
    ) -> Div {
        let l = self.language;
        let add = l.text(
            "Добавить или обновить фрагменты CSS…",
            "Add or update CSS snippets…",
        );
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .id("css-snippets-add")
                    .role(Role::Button)
                    .aria_label(add)
                    .tab_index(0)
                    .cursor_pointer()
                    .rounded_md()
                    .bg(bg)
                    .px_2()
                    .py_1()
                    .child(add)
                    .on_click(
                        cx.listener(|s, _, _, cx| s.choose_css_files(Operation::Snippets, cx)),
                    ),
            )
            .child(div().text_xs().text_color(muted).child(l.text(
                "Файлы с тем же именем обновятся на месте. Нижние правила применяются позже.",
                "Matching file names update in place. Lower rules apply later.",
            )));
        let Some(set) = &a.css_snippets else {
            return panel;
        };
        let count = set.rows().len();
        for (i, (name, enabled, _)) in set.rows().enumerate() {
            let mut row = div().flex().items_center().gap_1().child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(format!("{}. {name}", i + 1))
                    .when(!enabled, |d| d.text_color(muted)),
            );
            for (id, action, text, label, show) in [
                (
                    "snippet-switch",
                    if enabled {
                        Action::Disable
                    } else {
                        Action::Enable
                    },
                    if enabled {
                        l.text("Вкл", "On")
                    } else {
                        l.text("Выкл", "Off")
                    },
                    if enabled {
                        l.text("Отключить", "Disable")
                    } else {
                        l.text("Включить", "Enable")
                    },
                    true,
                ),
                (
                    "snippet-up",
                    Action::Earlier,
                    "↑",
                    l.text("Выше", "Move earlier"),
                    i > 0,
                ),
                (
                    "snippet-down",
                    Action::Later,
                    "↓",
                    l.text("Ниже", "Move later"),
                    i + 1 < count,
                ),
                (
                    "snippet-remove",
                    Action::Remove,
                    "×",
                    l.text("Удалить из настроек", "Remove from settings"),
                    true,
                ),
            ] {
                if !show {
                    continue;
                }
                let expected = set.clone();
                row = row.child(
                    div()
                        .id((id, i))
                        .role(Role::Button)
                        .aria_label(format!("{label} · {name}"))
                        .tab_index(0)
                        .cursor_pointer()
                        .rounded_md()
                        .bg(bg)
                        .px_2()
                        .py_1()
                        .child(text)
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(label).build(w, cx)
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.request_snippet_change(&expected, i, action, cx)
                        })),
                );
            }
            panel = panel.child(row);
        }
        panel
    }
}
