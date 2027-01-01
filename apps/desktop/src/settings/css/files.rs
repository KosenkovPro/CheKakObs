use super::*;
pub(super) use vault::theme_colors::files::READ_ERROR;

impl Preferences {
    pub(super) fn choose_css_files(&mut self, operation: Operation, cx: &mut Context<Self>) {
        let Some(owner) = self.desk.upgrade() else {
            return;
        };
        let desk = owner.read(cx);
        if self.css_pending.is_some()
            || self.css_review.is_some()
            || !Arc::ptr_eq(&desk.vault_session, &self.vault_session)
        {
            return;
        }
        let baseline = Baseline::capture(desk);
        let stamp = Arc::new(());
        self.css_pending = Some(stamp.clone());
        self.error.clear();
        let dialog = rfd::AsyncFileDialog::new()
            .set_title(if operation == Operation::Catalog {
                self.language
                    .text("Выберите тему CSS", "Select a CSS theme")
            } else {
                self.language.text(
                    "Выберите тему и фрагменты CSS",
                    "Select a theme and CSS snippets",
                )
            })
            .add_filter("CSS", &["css"]);
        cx.spawn(async move |this, cx| {
            let selection = if operation == Operation::Catalog {
                dialog.pick_file().await.map(|file| vec![file])
            } else {
                dialog.pick_files().await
            };
            let _ = this.update(cx, |s, cx| {
                if !s
                    .css_pending
                    .as_ref()
                    .is_some_and(|p| Arc::ptr_eq(p, &stamp))
                {
                    return;
                }
                let Some(files) = selection else {
                    s.css_pending = None;
                    cx.notify();
                    return;
                };
                let paths: Vec<_> = files.iter().map(|f| f.path().to_owned()).collect();
                s.load_css(
                    stamp,
                    baseline,
                    move |base| {
                        let folder = paths
                            .first()
                            .and_then(|path| path.parent()?.file_name()?.to_str())
                            .filter(|s| !s.starts_with('.'))
                            .map(str::to_owned);
                        let files = theme_colors::files::read_files(paths)?;
                        if operation == Operation::Catalog {
                            let [(filename, text)] = files.as_slice() else {
                                return Err(READ_ERROR);
                            };
                            let stem = &filename[..filename.len() - 4];
                            let name = if stem.eq_ignore_ascii_case("theme") {
                                folder.as_deref().unwrap_or(stem)
                            } else {
                                stem
                            };
                            let mut plan =
                                Review::catalog_edit(base, name, Some(text), None, false)?;
                            plan.files.push(filename.clone());
                            return Ok(plan);
                        }
                        if operation == Operation::Snippets {
                            return Review::add_snippets(base, files);
                        }
                        let sources = files
                            .iter()
                            .map(|(_, text)| text.as_str())
                            .collect::<Vec<_>>();
                        let mut review = Review::build_sources(base, operation, &sources)?;
                        review.files = files.into_iter().map(|(name, _)| name).collect();
                        Ok(review)
                    },
                    cx,
                );
            });
        })
        .detach();
        cx.notify();
    }
}
