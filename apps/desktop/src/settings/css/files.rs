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
            .set_title(self.language.text(
                "Выберите тему и фрагменты CSS",
                "Select a theme and CSS snippets",
            ))
            .add_filter("CSS", &["css"])
            .pick_files();
        cx.spawn(async move |this, cx| {
            let selection = dialog.await;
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
                let paths = files.iter().map(|f| f.path().to_owned()).collect();
                s.load_css(
                    stamp,
                    baseline,
                    move |base| {
                        let files = theme_colors::files::read_files(paths)?;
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
