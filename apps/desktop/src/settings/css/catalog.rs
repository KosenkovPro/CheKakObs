use super::*;

impl Review {
    pub(crate) fn catalog_edit(
        base: &Baseline,
        name: &str,
        css: Option<&str>,
        requested_version: Option<&str>,
        remove: bool,
    ) -> Result<Self, &'static str> {
        let old = vault::Appearance {
            themes: base.themes.clone(),
            theme_colors: base.colors.clone(),
            css_snippets: base.snippets.clone(),
            ..Default::default()
        };
        let (next, mut import) = if let Some(source) = css {
            old.preview_theme_css(name, requested_version, source, true)
        } else if remove {
            old.preview_theme_removal(name)
        } else {
            old.preview_theme(name)
        }
        .map_err(|_| "Invalid theme")?;
        import.colors = next.theme_colors;
        let fingerprint = digest_hex(&format!(
            "{:?}",
            (
                name,
                remove,
                requested_version,
                css.map(digest_hex),
                &base.themes,
                &next.themes
            )
        ));
        let mut review = Self::resolved(
            base,
            Operation::Catalog,
            import,
            fingerprint,
            next.css_snippets,
        )?;
        review.catalog = Some((base.themes.clone(), next.themes));
        Ok(review)
    }

    pub(crate) fn catalog_preview(&self) -> Option<Value> {
        let (old, next) = self.catalog.as_ref()?;
        let changes = old.changed_names(next).map(|name| {
            let action = match (old.version(name), next.version(name)) {
                (None, _) => "add",
                (_, None) => "remove",
                _ => "replace",
            };
            json!({"name":name, "action":action, "beforeVersion":old.version(name),
                "afterVersion":next.version(name), "sourceBytes":next.source_bytes(name), "stylesChanged":old.colors(name) != next.colors(name)})
        }).collect::<Vec<_>>();
        Some(json!({"beforeActive":old.active(), "afterActive":next.active(), "changes":changes}))
    }
}

impl Preferences {
    fn choose_theme(&mut self, name: String, remove: bool, cx: &mut Context<Self>) {
        let Some(owner) = self.desk.upgrade() else {
            return;
        };
        let base = Baseline::capture(owner.read(cx));
        if self.css_pending.is_some()
            || self.css_review.is_some()
            || !Arc::ptr_eq(&base.session, &self.vault_session)
        {
            return;
        }
        let stamp = Arc::new(());
        self.css_pending = Some(stamp.clone());
        self.error.clear();
        self.load_css(
            stamp,
            base,
            move |base| Review::catalog_edit(base, &name, None, None, remove),
            cx,
        );
    }

    pub(super) fn theme_controls(
        &self,
        a: &vault::Appearance,
        bg: Rgba,
        cx: &Context<Self>,
    ) -> Div {
        let l = self.language;
        let install = l.text("Установить тему из CSS…", "Install theme from CSS…");
        let mut panel = div().flex().flex_col().gap_1().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(l.text("Темы оформления", "Color themes"))
                .child(
                    div()
                        .id("theme-install")
                        .role(Role::Button)
                        .tab_index(0)
                        .aria_label(install)
                        .cursor_pointer()
                        .rounded_md()
                        .bg(bg)
                        .px_2()
                        .py_1()
                        .child(install)
                        .on_click(
                            cx.listener(|s, _, _, cx| s.choose_css_files(Operation::Catalog, cx)),
                        ),
                ),
        );
        if a.themes.active().is_empty() && !a.theme_base().is_empty() {
            panel = panel.child(div().text_xs().child(l.text(
                "Текущие стили сохранятся отдельной темой при переключении.",
                "Switching keeps your current styles as a separate theme.",
            )));
        }
        for (i, (name, version)) in std::iter::once(("", ""))
            .chain(a.themes.entries())
            .enumerate()
        {
            let active = if name.is_empty() {
                a.theme_base().is_empty()
            } else {
                a.themes.active() == name
            };
            let label = if name.is_empty() {
                l.text("Стандартная", "Default")
            } else {
                name
            };
            let mut row = div()
                .flex()
                .gap_2()
                .items_center()
                .min_w_0()
                .child(div().flex_1().min_w_0().truncate().child(label.to_owned()));
            if !version.is_empty() {
                row = row.child(div().text_xs().truncate().child(version.to_owned()));
            }
            if active {
                row = row.child(div().text_xs().child(l.text("Активна", "Active")));
            }
            for remove in [false, true] {
                if (remove && name.is_empty()) || (!remove && active) {
                    continue;
                }
                let verb = if remove {
                    l.text("Удалить", "Remove")
                } else {
                    l.text("Выбрать", "Use")
                };
                let id = if remove { "theme-remove" } else { "theme-use" };
                let target = name.to_owned();
                row = row.child(
                    div()
                        .id((id, i))
                        .role(Role::Button)
                        .tab_index(0)
                        .aria_label(format!("{verb} · {label}"))
                        .cursor_pointer()
                        .rounded_md()
                        .bg(bg)
                        .px_2()
                        .py_1()
                        .child(verb)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.choose_theme(target.clone(), remove, cx)
                        })),
                );
            }
            panel = panel.child(row);
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_review_binds_source_version_and_existing_catalog() {
        let mut base = Baseline {
            themes: Default::default(),
            session: Arc::new(()),
            colors: Default::default(),
            snippets: None,
            metrics: (None, None),
            accent: String::new(),
        };
        let css = "body { --text-normal: #123456; }";
        let install = |b: &Baseline, text: &str, version: &str| {
            Review::catalog_edit(b, "Night", Some(text), Some(version), false).unwrap()
        };
        let first = install(&base, css, "1");
        assert_eq!(
            first.catalog_preview().unwrap()["changes"][0]["action"],
            "add"
        );
        assert_ne!(
            first.token(),
            install(&base, &format!("{css} /* changed */"), "1").token()
        );
        assert_ne!(first.token(), install(&base, css, "2").token());
        let next = install(&base, css, "2");
        base.themes = first.catalog.unwrap().1;
        base.colors = first.after;
        let upgrade = install(&base, css, "2");
        assert_ne!(next.token(), upgrade.token());
        assert!(upgrade.changed());
        assert_eq!(
            upgrade.catalog_preview().unwrap()["changes"][0]["stylesChanged"],
            false
        );
        assert!(!install(&base, css, "1").changed());
        let remove = Review::catalog_edit(&base, "Night", None, None, true).unwrap();
        let report = remove.catalog_preview().unwrap();
        assert_eq!(report["afterActive"], "");
        assert_eq!(report["changes"][0]["action"], "remove");
    }
}
