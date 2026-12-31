use crate::updates::{self, RELEASES, Report};
use gpui::Context;
use serde_json::{Value, json};
mod agent;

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
    CopyDigest,
    Verify,
    #[cfg(all(windows, target_arch = "x86_64"))]
    InspectInstall,
}
#[derive(Default)]
pub(crate) struct Panel {
    revision: u64,
    preview: Option<bool>,
    phase: Phase,
    verification: Option<Value>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    pub(super) installation: Option<updates::installation::Installation>,
    pub report: Option<Report>,
    pub busy: bool,
    pub message: String,
}
#[derive(Default, Clone, Copy)]
enum Phase {
    #[default]
    Idle,
    #[cfg(all(windows, target_arch = "x86_64"))]
    InspectingInstall,
    #[cfg(all(windows, target_arch = "x86_64"))]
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
    #[cfg(all(windows, target_arch = "x86_64"))]
    pub(super) fn inspecting_install(&self) -> bool {
        matches!(self.phase, Phase::InspectingInstall)
    }

    pub(super) fn update_task(&mut self, task: Task, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.revision = self.revision.wrapping_add(1);
        match task {
            #[cfg(all(windows, target_arch = "x86_64"))]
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
                        "Скопирован SHA-256"
                    } else {
                        "Имя файла скопировано"
                    };
                    self.message = format!("{label} · {}", asset.name);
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
                self.message = "Проверяем выпуски на GitHub…".into();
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
                                s.message = report.status();
                                s.report = Some(report);
                            }
                            Err(e) => {
                                s.phase = Phase::Failed;
                                s.message = e;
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
                    .set_title("Сверить файл выпуска с SHA-256 GitHub")
                    .pick_file();
                self.phase = Phase::Picking;
                self.busy = true;
                self.verification = None;
                self.message = "Выберите файл выпуска…".into();
                cx.spawn(async move |this, cx| {
                    let file = dialog.await;
                    let _ = this.update(cx, |panel, cx| {
                        panel.verify_selected(file.as_ref().map(|f| f.path()), cx);
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    fn verify_selected(&mut self, file: Option<&std::path::Path>, cx: &mut Context<Self>) {
        self.busy = false;
        cx.notify();
        let Some(file) = file else {
            self.phase = Phase::Cancelled;
            self.message = "Сверка отменена".into();
            return;
        };
        let Some(report) = &self.report else { return };
        let (tag, asset) = match report.asset_for(file) {
            Ok((release, asset)) => (release.tag.clone(), asset.clone()),
            Err(message) => {
                self.phase = Phase::Rejected;
                self.message = message;
                return;
            }
        };
        let file = file.to_owned();
        self.busy = true;
        self.phase = Phase::Verifying;
        self.message = format!("Вычисляем SHA-256 · {}", asset.name);
        let mut verification = json!({"tag":tag,"name":asset.name,"compatible":asset.compatible()});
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
                s.busy = false;
                s.phase = if result.is_ok() {
                    Phase::Verified
                } else {
                    Phase::Rejected
                };
                verification["matches"] = json!(result.is_ok());
                s.verification = Some(verification);
                s.message = result.unwrap_or_else(|e| e);
                cx.notify()
            });
        })
        .detach();
    }
}
