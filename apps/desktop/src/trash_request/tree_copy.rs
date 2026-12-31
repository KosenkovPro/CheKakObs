use super::*;
use std::collections::BTreeSet;

#[derive(Clone)]
pub(crate) struct Request {
    pub(crate) plan: Option<vault::Result<Arc<vault::TreeCopyPlan>>>,
}

impl Request {
    pub(crate) fn prompt(&self, lang: vault::UiLanguage) -> (String, &'static str) {
        let msg = match &self.plan {
            None => lang
                .text("Проверяем состав папок…", "Checking folder contents…")
                .to_owned(),
            Some(Err(e)) => e.clone(),
            Some(Ok(p)) => format!(
                "{} · {}/ · {} {} · {} {}. {}",
                lang.text("Копировать в", "Copy to"),
                p.destination(),
                lang.text("Файлов", "Files"),
                p.files(),
                p.bytes(),
                lang.text("байт", "bytes"),
                lang.text(
                    "Копируются сохранённые версии. Ссылки не изменятся.",
                    "Copies saved versions. Links stay unchanged."
                )
            ),
        };
        (msg, lang.text("Создать копию", "Duplicate"))
    }
}
impl TrashRequest {
    pub(crate) fn tree_copy(&self) -> Option<&Request> {
        if let Source::Tree(r) = &self.source {
            Some(r)
        } else {
            None
        }
    }
}
impl Desk {
    pub(crate) fn request_tree_copy(
        &mut self,
        paths: BTreeSet<String>,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        if self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || !self.workspace.files_enabled
            || paths.is_empty()
            || (paths.len() == 1 && !paths.first().unwrap().ends_with('/'))
            || paths.iter().any(|p| self.v.is_other_file(p))
        {
            return Err(
                "Choose one folder or multiple supported files and finish pending operations",
            );
        }
        let count = paths.len();
        let path = paths
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join(" · ");
        let path = if count > 3 {
            format!("{path} … (+{})", count - 3)
        } else {
            path
        };
        let stamp = Arc::new(());
        let ticket = Arc::downgrade(&stamp);
        self.deleting = Some(TrashRequest {
            path,
            revision: String::new(),
            window: None,
            stamp,
            source: Source::Tree(Request { plan: None }),
        });
        let v = self.v.clone();
        let lang = self.appearance.language;
        let cancel = ticket.clone();
        let job = cx.background_executor().spawn(async move {
            vault::TreeCopyPlan::review(&v, &paths, lang, || cancel.strong_count() == 0)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |d, cx| {
                let Some(r) = d
                    .deleting
                    .as_mut()
                    .filter(|r| ticket.ptr_eq(&Arc::downgrade(&r.stamp)))
                else {
                    return;
                };
                if let Ok(p) = &result {
                    r.revision = p.revision().into();
                }
                r.source = Source::Tree(Request {
                    plan: Some(result.map(Arc::new)),
                });
                r.stamp = Arc::new(());
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        Ok(serde_json::json!({"dispatched":true,"panel":"treeCopy","count":count}))
    }

    pub(super) fn confirm_tree_copy(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(r) = self.deleting.as_ref().filter(|r| r.current(self, cx)) else {
            return false;
        };
        let Some(Ok(p)) = r.tree_copy().and_then(|r| r.plan.as_ref()) else {
            return false;
        };
        let plan = p.clone();
        self.submit_explorer_write(true, move |v| plan.commit(v), cx)
    }
}
