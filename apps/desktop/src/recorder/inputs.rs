use super::*;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(1);

pub(crate) struct Inputs {
    pub(crate) selected: Option<String>,
    pub(crate) items: Vec<(String, bool)>,
    pub(crate) pending: bool,
    pub(crate) message: Option<String>,
    pub(crate) version: u64,
}

impl Default for Inputs {
    fn default() -> Self {
        Self {
            selected: None,
            items: Vec::new(),
            pending: false,
            message: None,
            version: NEXT.fetch_add(1, Ordering::Relaxed),
        }
    }
}

impl Inputs {
    fn token(&self) -> String {
        mcp_session::digest_hex(&format!("microphones/{}", self.version))
    }
    pub(super) fn info(&self, available: bool) -> Value {
        json!({"selected":self.selected,"pending":self.pending,"message":self.message,
            "token":self.token(),"canChange":available && !self.pending,
            "items":self.items.iter().enumerate().map(|(index,(name,unique))|json!({"index":index,"name":name,"unique":unique})).collect::<Vec<_>>()})
    }
    fn finish(&mut self, result: vault::Result<Vec<String>>, lang: vault::UiLanguage) {
        self.pending = false;
        self.version = NEXT.fetch_add(1, Ordering::Relaxed);
        self.items.clear();
        let names = match result {
            Ok(names) => names,
            Err(error) => {
                self.message = Some(error);
                return;
            }
        };
        let mut counts = std::collections::BTreeMap::new();
        for name in names {
            *counts.entry(name).or_insert(0usize) += 1;
        }
        self.message = match counts.len() {
            0 => Some(
                lang.text(
                    "Нет доступных именованных входов",
                    "No named inputs available",
                )
                .into(),
            ),
            65.. => Some(
                lang.text("Показаны первые 64 входа", "Showing the first 64 inputs")
                    .into(),
            ),
            _ => None,
        };
        self.items = counts
            .into_iter()
            .take(64)
            .map(|(name, n)| (name, n == 1))
            .collect();
    }
}

impl Desk {
    pub(crate) fn change_microphone(
        &mut self,
        version: u64,
        action: Microphone,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if !self.workspace.recorder || self.audio.busy() || self.v.name().is_none() {
            return Err("Диктофон занят или выключен".into());
        }
        let state = &mut self.audio.inputs;
        if state.version != version || state.pending {
            return Err("Обновите список микрофонов".into());
        }
        match action {
            Microphone::Scan => {
                state.pending = true;
                state.message = None;
                state.version = NEXT.fetch_add(1, Ordering::Relaxed);
                let ticket = state.version;
                let job = cx
                    .background_executor()
                    .spawn(async { device::input_names() });
                cx.spawn(async move |this, cx| {
                    let result = job.await;
                    let _ = this.update(cx, |desk, cx| {
                        if desk.audio.inputs.version == ticket {
                            desk.audio.inputs.finish(result, desk.appearance.language);
                            cx.notify();
                            cx.refresh_windows();
                        }
                    });
                })
                .detach();
            }
            Microphone::Select(index) => {
                state.selected = index
                    .map(|i| {
                        state
                            .items
                            .get(i)
                            .filter(|(_, unique)| *unique)
                            .map(|(name, _)| name.clone())
                            .ok_or("Выберите микрофон с уникальным именем")
                    })
                    .transpose()?;
                state.version = NEXT.fetch_add(1, Ordering::Relaxed);
            }
        }
        cx.notify();
        cx.refresh_windows();
        Ok(())
    }

    pub(crate) fn mcp_microphone(
        &mut self,
        args: &Value,
        cx: &mut Context<Self>,
    ) -> Result<Value, &'static str> {
        let state = &self.audio.inputs;
        if args["token"] != state.token() {
            return Err("Refresh desktop_recorder");
        }
        let action = match args["operation"].as_str() {
            Some("scan") if args.get("index").is_none() => Microphone::Scan,
            Some("system") if args.get("index").is_none() => Microphone::Select(None),
            Some("select") => Microphone::Select(Some(
                args["index"].as_u64().ok_or("Missing microphone index")? as usize,
            )),
            _ => return Err("Choose scan, system or select with index"),
        };
        self.change_microphone(state.version, action, cx)
            .map_err(|_| "Check recorder availability and unique microphone name")?;
        Ok(self.recorder_state())
    }

    pub(crate) fn recorder_state(&self) -> Value {
        let mut state = self.audio.recording_info(self.workspace.recorder);
        state["outputFormat"] = json!(self.workspace.recording_format);
        state["canSetFormat"] = json!(
            self.v.name().is_some()
                && self.workspace.recorder
                && !self.audio.capturing()
                && !self.audio.saving
        );
        state["formatToken"] = json!(mcp_session::digest_hex(&format!(
            "{:p}/{:p}/{:?}/{}",
            Arc::as_ptr(&self.vault_session),
            self.audio.capture_stamp().as_ptr(),
            self.workspace.recording_format,
            self.audio.inputs.version
        )));
        state
    }

    pub(crate) fn mcp_recording_format(
        &mut self,
        args: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Value, &'static str> {
        let state = self.recorder_state();
        if args["token"] != state["formatToken"]
            || state["canSetFormat"] != true
            || self.jump_busy(cx)
            || self.mcp_dialog_open()
        {
            return Err("Refresh desktop_recorder or finish recording");
        }
        let format = match args["format"].as_str() {
            Some("wav") => vault::RecordingFormat::Wav,
            Some("flac") => vault::RecordingFormat::Flac,
            _ => return Err("Use wav or flac"),
        };
        self.change_setting(crate::settings::Setting::RecorderFormat(format), w, cx)
            .map_err(|_| "Cannot save recording format")?;
        cx.refresh_windows();
        Ok(self.recorder_state())
    }
}
#[derive(Clone, Copy)]
pub(crate) enum Microphone {
    Scan,
    Select(Option<usize>),
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_invalidates_stale_choices_without_replacing_an_unplugged_input() {
        let mut state = Inputs {
            selected: Some("USB".into()),
            pending: true,
            ..Default::default()
        };
        let initial = state.token();
        state.finish(
            Ok(vec!["B".into(), "A".into(), "A".into()]),
            vault::UiLanguage::Ru,
        );
        assert_ne!(initial, state.token());
        assert_eq!(state.selected.as_deref(), Some("USB"));
        assert_eq!(state.items, vec![("A".into(), false), ("B".into(), true)]);
        assert_eq!(state.info(false)["canChange"], false);
        state.finish(Err("offline".into()), vault::UiLanguage::Ru);
        assert!(state.items.is_empty());
        assert_eq!(state.selected.as_deref(), Some("USB"));
    }
}
