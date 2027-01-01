use super::*;
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc};

pub(super) type State = Rc<RefCell<Value>>;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum CsvScope {
    View,
    Summaries,
    Selection,
    Search,
}

impl View {
    pub(super) fn csv_formatted(&self) -> bool {
        self.formatted_csv.contains(&self.index)
    }

    pub(super) fn set_csv_formatted(
        &mut self,
        enabled: bool,
        cx: &mut Context<Desk>,
    ) -> chekakobs_mcp::Reply {
        if self.csv.borrow()["busy"] == true
            || self.checking
            || self.source
            || self.external.is_some()
            || !self.data.as_ref().is_some_and(|doc| {
                doc.as_ref().is_ok_and(|doc| {
                    doc.table
                        .as_ref()
                        .is_ok_and(|t| t.presentation == Presentation::Table)
                })
            })
        {
            return Err("Wait for a ready Base table and finish the current export");
        }
        if enabled {
            self.formatted_csv.insert(self.index);
        } else {
            self.formatted_csv.remove(&self.index);
        }
        cx.notify();
        Ok(json!({"csvFormatted":enabled}))
    }

    pub(super) fn export_rows(
        &self,
        table: &vault::bases::Table,
        rows: Option<&[usize]>,
        columns: Option<std::ops::RangeInclusive<usize>>,
    ) -> Result<vault::bases::CsvExport, &'static str> {
        if !self.csv_formatted() {
            return table.csv_export_with_separator(rows, columns, self.csv_separator);
        }
        let formats: Vec<_> = (0..table.headers.len())
            .map(|column| self.column_format(table, column))
            .collect();
        table.csv_export_formatted(rows, columns, self.csv_separator, &formats)
    }

    pub(super) fn set_csv_separator(
        &mut self,
        separator: vault::bases::CsvSeparator,
        cx: &mut Context<Desk>,
    ) -> chekakobs_mcp::Reply {
        if self.csv.borrow()["busy"] == true
            || self.checking
            || self.source
            || self.external.is_some()
            || !self
                .data
                .as_ref()
                .is_some_and(|doc| doc.as_ref().is_ok_and(|doc| doc.table.is_ok()))
        {
            return Err("Wait for a ready Base table and finish the current export");
        }
        self.csv_separator = separator;
        cx.notify();
        Ok(json!({"csvSeparator":separator.name()}))
    }

    pub(super) fn csv_status(&self) -> Value {
        self.csv.borrow().clone()
    }

    fn csv_data(
        &self,
        vault: &Arc<Vault>,
        scope: CsvScope,
        cx: &App,
    ) -> Result<(&'static str, vault::bases::CsvExport), &'static str> {
        if self.csv.borrow()["busy"] == true
            || self.source
            || self.external.is_some()
            || self.checking
            || self.row_writes.pending()
            || !self.tree.ptr_eq(&Arc::downgrade(vault))
            || (scope != CsvScope::Search && !self.mcp_idle())
        {
            return Err("Base busy or changed. Refresh first");
        }
        let doc = self
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Base unavailable")?;
        let revision = doc.file_revision().map(str::to_owned);
        if revision
            .as_deref()
            .is_some_and(|r| vault.base_changed(&self.path, r))
        {
            return Err("Base changed. Refresh first");
        }
        let table = doc.table.as_ref().map_err(|_| "Table unavailable")?;
        let (kind, export) = match scope {
            CsvScope::View => ("view", self.export_rows(table, None, None)?),
            CsvScope::Summaries => {
                let formats = if self.csv_formatted() {
                    (0..table.headers.len())
                        .map(|i| self.column_format(table, i))
                        .collect::<Vec<_>>()
                } else {
                    Vec::new()
                };
                (
                    "summaries",
                    table.summary_csv(self.csv_separator, &formats)?,
                )
            }
            CsvScope::Search => ("search", self.search_csv(table, cx)?),
            CsvScope::Selection => ("selection", self.selection_csv(table)?),
        };
        Ok((kind, export))
    }

    pub(super) fn start_csv(
        &self,
        vault: Arc<Vault>,
        scope: CsvScope,
        cx: &mut Context<Desk>,
    ) -> chekakobs_mcp::Reply {
        let (kind, export) = self.csv_data(&vault, scope, cx)?;
        let doc = self
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Base unavailable")?;
        let revision = doc.file_revision().map(str::to_owned);
        let path = self.path.clone();
        let name = std::path::Path::new(&path)
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| {
                !s.is_empty() && !s.contains(['/', '\\', ':']) && !s.chars().any(char::is_control)
            })
            .unwrap_or("Base");
        let dialog = rfd::AsyncFileDialog::new()
            .add_filter("CSV", &["csv"])
            .set_file_name(if scope == CsvScope::Summaries {
                format!("{name}-summaries.csv")
            } else {
                format!("{name}.csv")
            })
            .save_file();
        let state = self.csv.clone();
        let ticket = self.mcp_token(revision.as_deref().unwrap_or_default());
        let generation = Arc::downgrade(&self.generation);
        let watch = doc.rows_watch.clone();
        let info = json!({"busy":true,"saved":false,"scope":kind,"formatted":self.csv_formatted(),"separator":self.csv_separator.name(),"rows":export.rows,"columns":export.columns,"bytes":export.bytes()});
        *state.borrow_mut() = info.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result: Result<bool, String> = async {
                let Some(file) = dialog.await else {
                    return Ok(false);
                };
                let target = file.path().to_owned();
                let check_vault = vault.clone();
                let check = generation.clone();
                let changed = cx
                    .background_executor()
                    .spawn(async move {
                        revision
                            .as_deref()
                            .is_some_and(|r| check_vault.base_changed(&path, r))
                            || watch.changed_for_export(&check_vault, || check.strong_count() == 0)
                    })
                    .await;
                let current = this
                    .update(cx, |d, cx| {
                        if changed || !Arc::ptr_eq(&d.v, &vault) || !d.workspace.bases {
                            return false;
                        }
                        d.watched_bases(true).any(|(v, _)| {
                            if !generation.ptr_eq(&Arc::downgrade(&v.generation))
                                || !Rc::ptr_eq(&state, &v.csv)
                                || v.external.is_some()
                                || v.row_writes.pending()
                                || v.source
                                || !v.tree.ptr_eq(&Arc::downgrade(&vault))
                            {
                                return false;
                            }
                            let Some(Ok(doc)) = &v.data else { return false };
                            if scope == CsvScope::Search {
                                if !v.row_query_current(cx) {
                                    return false;
                                }
                            } else if !v.mcp_idle() {
                                return false;
                            }
                            v.mcp_token(doc.file_revision().unwrap_or_default()) == ticket
                        })
                    })
                    .unwrap_or(false);
                if !current {
                    return Err("Base changed. Refresh first".into());
                }
                cx.background_executor()
                    .spawn(async move { export.save(&vault, &target) })
                    .await?;
                Ok(true)
            }
            .await;
            let mut status = state.borrow_mut();
            status["busy"] = json!(false);
            status["saved"] = json!(matches!(result, Ok(true)));
            status["cancelled"] = json!(matches!(result, Ok(false)));
            status["error"] = json!(result.as_ref().err());
            drop(status);
            let _ = this.update(cx, |d, cx| {
                // The dialog may outlive its view or the entire vault session.
                if !d
                    .watched_bases(true)
                    .any(|(v, _)| Rc::ptr_eq(&state, &v.csv))
                {
                    return;
                }
                let lang = d.appearance.language;
                d.status = match result {
                    Ok(true) => lang.text("CSV сохранён", "CSV saved").into(),
                    Ok(false) => lang.text("Экспорт отменён", "Export cancelled").into(),
                    Err(error) => format!(
                        "{} · {error}",
                        lang.text("Ошибка экспорта CSV", "CSV export failed")
                    ),
                };
                cx.notify()
            });
        })
        .detach();
        Ok(json!({"dispatched":true,"saveDialog":true,"csvExport":info}))
    }
}

impl CsvScope {
    pub(super) fn read(args: &Value) -> Option<Self> {
        match args["section"].as_str()? {
            "csv" => Some(Self::View),
            "csvSelection" => Some(Self::Selection),
            "csvSummaries" => Some(Self::Summaries),
            "csvResults" => Some(Self::Search),
            _ => None,
        }
    }
}

// One bounded snapshot across all standalone and embedded views. A page
// cursor is a UTF-8 byte position, not a row number or a JSON string offset.
#[derive(Default)]
pub(crate) struct CsvDownloads(Rc<RefCell<Option<Download>>>);

struct Download {
    generation: std::sync::Weak<()>,
    request: String,
    snapshot: String,
    digest: String,
    kind: &'static str,
    data: vault::bases::CsvExport,
    touched: std::time::Instant,
}

impl CsvDownloads {
    fn expire(&self, cx: &mut Context<Desk>) {
        let weak = Rc::downgrade(&self.0);
        cx.spawn(async move |_, cx| {
            const IDLE: std::time::Duration = std::time::Duration::from_secs(300);
            let mut delay = IDLE;
            loop {
                cx.background_executor().timer(delay).await;
                let Some(slot) = weak.upgrade() else { break };
                let mut saved = slot.borrow_mut();
                let Some(entry) = saved.as_ref() else { break };
                delay = IDLE.saturating_sub(entry.touched.elapsed());
                if delay.is_zero() || entry.generation.strong_count() == 0 {
                    *saved = None;
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn page(
        &self,
        view: &View,
        vault: &Arc<Vault>,
        scope: CsvScope,
        a: &Value,
        cx: &mut Context<Desk>,
    ) -> chekakobs_mcp::Reply {
        if ["filter", "formulaName", "issuesOnly", "itemOffset"]
            .iter()
            .any(|k| a.get(*k).is_some())
        {
            return Err(
                "CSV uses the current rendered data. Omit filter, formula options and itemOffset",
            );
        }
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(32).clamp(1, 32) as usize * 1024;
        // The caller has already checked the live desktop/blocks token. A
        // neighbouring embed can change that token while this table is stable.
        // Bind the stream to this exact table so a refreshed owner token can
        // resume it without accepting a change of search, selection or sort.
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Base unavailable")?;
        let source = view.mcp_token(doc.file_revision().unwrap_or_default());
        let request = mcp_session::digest_hex(
            &json!([source, a["section"], a["path"], a["view"], a["row"]]).to_string(),
        );
        let generation = Arc::downgrade(&view.generation);
        if view.external.is_some()
            || view.row_writes.pending()
            || view.source
            || !view.tree.ptr_eq(&Arc::downgrade(vault))
            || (scope == CsvScope::Search && !view.row_query_current(cx))
            || (scope != CsvScope::Search && !view.mcp_idle())
        {
            return Err("Base changed or busy. Restart CSV at offset zero");
        }
        let mut saved = self.0.borrow_mut();
        if offset == 0 && a.get("snapshot").is_none() {
            let (kind, data) = view.csv_data(vault, scope, cx)?;
            let digest = mcp_session::digest_hex(data.as_str());
            let snapshot = mcp_session::digest_hex(&format!("{request}/{digest}"));
            if saved.is_none() {
                self.expire(cx)
            }
            *saved = Some(Download {
                generation: generation.clone(),
                request: request.clone(),
                snapshot,
                digest,
                kind,
                data,
                touched: std::time::Instant::now(),
            });
        }
        let entry = saved
            .as_mut()
            .filter(|entry| entry.generation.ptr_eq(&generation) && entry.request == request)
            .ok_or("CSV snapshot changed or expired. Restart at offset zero")?;
        if entry.touched.elapsed() >= std::time::Duration::from_secs(300) {
            return Err("CSV snapshot expired. Restart at offset zero");
        }
        if (offset > 0 || a.get("snapshot").is_some()) && a["snapshot"] != entry.snapshot {
            return Err("Repeat the CSV snapshot and token for each page");
        }
        let text = entry.data.as_str();
        if offset >= text.len() || !text.is_char_boundary(offset) {
            return Err("Invalid CSV offset. Follow nextOffset");
        }
        // Bound serialized text as well as raw bytes for controls and quotes.
        let mut end = (offset + limit).min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        while json!(&text[offset..end]).to_string().len() > 60 * 1024 {
            end = offset + (end - offset) / 2;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
        }
        entry.touched = std::time::Instant::now();
        Ok(
            json!({"section":a["section"],"scope":entry.kind,"formatted":view.csv_formatted(),"separator":view.csv_separator.name(),"token":a["token"],"snapshot":entry.snapshot,
            "sha256":entry.digest,"encoding":"utf-8","bom":true,"bytes":text.len(),"rows":entry.data.rows,
            "columns":entry.data.columns,"headers":true,"offset":offset,"text":&text[offset..end],
            "nextOffset":(end<text.len()).then_some(end)}),
        )
    }
}
