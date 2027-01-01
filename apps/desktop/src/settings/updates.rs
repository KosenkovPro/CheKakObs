use crate::updates::{self, RELEASES, Report};
use gpui::Context;
use serde_json::{Value, json};
mod agent;

impl updates::Asset {
    pub(super) fn platform_label(&self, lang: vault::UiLanguage) -> &'static str {
        match self.compatible() {
            Some(true) => lang.text("Для этой сборки", "For this build"),
            Some(false) => lang.text("Другая платформа", "Other platform"),
            None => lang.text("Платформа не определена", "Unknown platform"),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Task {
    Check(bool),
    Visit,
    VisitPlatform,
    CopyName,
    CopyDigest,
    CopyDownloadUrl,
    Verify,
    InspectInstall,
}
#[derive(Default)]
pub(crate) struct Panel {
    revision: u64,
    preview: Option<bool>,
    phase: Phase,
    verification: Option<Value>,
    pub(super) installation: Option<updates::installation::Installation>,
    pub report: Option<Report>,
    pub busy: bool,
    pub message: String,
}
#[derive(Default, Clone, Copy)]
enum Phase {
    #[default]
    Idle,
    InspectingInstall,
    InstallReport,
    Checking,
    Ready,
    Failed,
    Picking,
    Verifying,
    Verified,
    Rejected,
    Cancelled,
}

impl Panel {
    pub(super) fn inspecting_install(&self) -> bool {
        matches!(self.phase, Phase::InspectingInstall)
    }

    pub(super) fn update_task(
        &mut self,
        task: Task,
        lang: vault::UiLanguage,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.revision = self.revision.wrapping_add(1);
        match task {
            Task::InspectInstall => {
                self.busy = true;
                self.installation = None;
                self.phase = Phase::InspectingInstall;
                cx.notify();
                let job = cx
                    .background_executor()
                    .spawn(async { updates::installation::inspect() });
                cx.spawn(async move |this, cx| {
                    let result = job.await;
                    let _ = this.update(cx, |panel, cx| {
                        panel.busy = false;
                        panel.installation = Some(result);
                        panel.phase = Phase::InstallReport;
                        cx.notify();
                    });
                })
                .detach();
            }
            Task::CopyName | Task::CopyDigest => {
                if let Some(asset) = self
                    .report
                    .as_ref()
                    .and_then(Report::platform_update)
                    .and_then(|r| r.recommended())
                {
                    let digest = matches!(task, Task::CopyDigest);
                    let value = if digest { &asset.digest } else { &asset.name };
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(value.clone()));
                    let label = if digest {
                        lang.text("Скопирован SHA-256", "SHA-256 copied")
                    } else {
                        lang.text("Имя файла скопировано", "File name copied")
                    };
                    self.message = format!("{label} · {}", asset.name);
                    cx.notify();
                }
            }
            Task::CopyDownloadUrl => {
                if let Some(url) = self
                    .report
                    .as_ref()
                    .and_then(Report::platform_update)
                    .and_then(updates::Release::recommended_url)
                {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(url.clone()));
                    self.message = format!("✓ {url}");
                    cx.notify();
                }
            }
            Task::VisitPlatform => {
                if let Some(release) = self.report.as_ref().and_then(Report::platform_update) {
                    cx.open_url(&release.url());
                }
            }
            Task::Visit => {
                let url = self
                    .report
                    .as_ref()
                    .map(Report::url)
                    .unwrap_or_else(|| RELEASES.into());
                cx.open_url(&url);
            }
            Task::Check(preview) => {
                self.report = None;
                self.preview = Some(preview);
                self.verification = None;
                self.phase = Phase::Checking;
                self.busy = true;
                self.message = lang
                    .text("Проверяем выпуски на GitHub…", "Checking GitHub releases…")
                    .into();
                let job = cx
                    .background_executor()
                    .spawn(async move { updates::check(preview) });
                cx.spawn(async move |this, cx| {
                    let result = job.await;
                    let _ = this.update(cx, |s, cx| {
                        s.busy = false;
                        match result {
                            Ok(report) => {
                                s.phase = Phase::Ready;
                                s.message = report.status_in(lang);
                                s.report = Some(report);
                            }
                            Err(e) => {
                                s.phase = Phase::Failed;
                                s.message = updates::localized_error(e, lang);
                            }
                        }
                        cx.notify()
                    });
                })
                .detach();
            }
            Task::Verify => {
                if self.report.is_none() {
                    return;
                }
                let dialog = rfd::AsyncFileDialog::new()
                    .set_title(lang.text(
                        "Сверить файл выпуска с SHA-256 GitHub",
                        "Verify package against GitHub SHA-256",
                    ))
                    .pick_file();
                self.phase = Phase::Picking;
                self.busy = true;
                self.verification = None;
                self.message = lang
                    .text("Выберите файл выпуска…", "Choose a release file…")
                    .into();
                cx.spawn(async move |this, cx| {
                    let file = dialog.await;
                    let _ = this.update(cx, |panel, cx| {
                        panel.verify_selected(file.as_ref().map(|f| f.path()), lang, cx);
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    fn verify_selected(
        &mut self,
        file: Option<&std::path::Path>,
        lang: vault::UiLanguage,
        cx: &mut Context<Self>,
    ) {
        self.busy = false;
        cx.notify();
        let Some(file) = file else {
            self.phase = Phase::Cancelled;
            self.message = lang
                .text("Сверка отменена", "Verification cancelled")
                .into();
            return;
        };
        let Some(report) = &self.report else { return };
        let (tag, asset) = match report.asset_for(file) {
            Ok((release, asset)) => (release.tag.clone(), asset.clone()),
            Err(message) => {
                self.phase = Phase::Rejected;
                self.message = updates::localized_error(message, lang);
                return;
            }
        };
        let file = file.to_owned();
        self.busy = true;
        self.phase = Phase::Verifying;
        self.message = format!(
            "{} · {}",
            lang.text("Вычисляем SHA-256", "Computing SHA-256"),
            asset.name
        );
        let mut verification = json!({"tag":tag,"name":asset.name,"compatible":asset.compatible()});
        let job = cx.background_executor().spawn(async move {
            asset.verify(&file).map(|_| {
                format!(
                    "{} · {tag} · {} · {}",
                    lang.text(
                        "Размер и SHA-256 совпадают с данными GitHub",
                        "Size and SHA-256 match GitHub"
                    ),
                    asset.platform_label(lang),
                    asset.name
                )
            })
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |s, cx| {
                s.busy = false;
                s.phase = if result.is_ok() {
                    Phase::Verified
                } else {
                    Phase::Rejected
                };
                verification["matches"] = json!(result.is_ok());
                s.verification = Some(verification);
                s.message = result.unwrap_or_else(|e| updates::localized_error(e, lang));
                cx.notify()
            });
        })
        .detach();
    }
}
