use super::Preferences;
use crate::updates::{self, RELEASES, Report};
use gpui::Context;

impl updates::Asset {
    pub(super) fn platform_label(&self) -> &str {
        match self.compatible() {
            Some(true) => "Для этой сборки",
            Some(false) => "Другая платформа",
            None => "Платформа не определена",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Task {
    Check(bool),
    Visit,
    VisitPlatform,
    CopyName,
    Verify,
}
#[derive(Default)]
pub(super) struct Panel {
    pub report: Option<Report>,
    pub busy: bool,
    pub message: String,
}
impl Preferences {
    pub(super) fn update_task(&mut self, task: Task, cx: &mut Context<Self>) {
        if self.updates.busy {
            return;
        }
        match task {
            Task::CopyName => {
                if let Some(asset) = self
                    .updates
                    .report
                    .as_ref()
                    .and_then(Report::platform_update)
                    .and_then(|r| r.recommended())
                {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(asset.name.clone()));
                    self.updates.message = format!("Имя файла скопировано · {}", asset.name);
                    cx.notify();
                }
            }
            Task::VisitPlatform => {
                if let Some(release) = self
                    .updates
                    .report
                    .as_ref()
                    .and_then(Report::platform_update)
                {
                    cx.open_url(&release.url());
                }
            }
            Task::Visit => {
                let url = self
                    .updates
                    .report
                    .as_ref()
                    .map(Report::url)
                    .unwrap_or_else(|| RELEASES.into());
                cx.open_url(&url);
            }
            Task::Check(preview) => {
                self.updates.report = None;
                self.updates.busy = true;
                self.updates.message = "Проверяем выпуски на GitHub…".into();
                let job = cx
                    .background_executor()
                    .spawn(async move { updates::check(preview) });
                cx.spawn(async move |this, cx| {
                    let result = job.await;
                    let _ = this.update(cx, |s, cx| {
                        s.updates.busy = false;
                        match result {
                            Ok(report) => {
                                s.updates.message = report.status();
                                s.updates.report = Some(report);
                            }
                            Err(e) => s.updates.message = e,
                        }
                        cx.notify()
                    });
                })
                .detach();
            }
            Task::Verify => {
                let Some(report) = self.updates.report.as_ref() else {
                    return;
                };
                let Some(file) = rfd::FileDialog::new()
                    .set_title("Сверить файл выпуска с SHA-256 GitHub")
                    .pick_file()
                else {
                    return;
                };
                let (tag, asset) = match report.asset_for(&file) {
                    Ok((release, asset)) => (release.tag.clone(), asset.clone()),
                    Err(message) => {
                        self.updates.message = message;
                        cx.notify();
                        return;
                    }
                };
                self.updates.busy = true;
                self.updates.message = format!("Вычисляем SHA-256 · {}", asset.name);
                let job = cx.background_executor().spawn(async move {
                    asset.verify(&file).map(|_| {
                        format!(
                            "Размер и SHA-256 совпадают с данными GitHub · {tag} · {} · {}",
                            asset.platform_label(),
                            asset.name
                        )
                    })
                });
                cx.spawn(async move |this, cx| {
                    let result = job.await;
                    let _ = this.update(cx, |s, cx| {
                        s.updates.busy = false;
                        s.updates.message = result.unwrap_or_else(|e| e);
                        cx.notify()
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }
}
