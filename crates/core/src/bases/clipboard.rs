use super::Table;

const MAX_BYTES: usize = 4 * 1024 * 1024;

impl Table {
    /// Copy the loaded result, independent of pagination, folds and presentation.
    pub fn clipboard_tsv(&self) -> Result<String, &'static str> {
        if self.headers.is_empty() {
            return Err("Base has no columns");
        }
        let records = std::iter::once(&self.headers).chain(self.rows.iter().map(|r| &r.cells));
        self.encode_tsv(records, 0..=self.headers.len() - 1)
    }

    /// A search result may span pages and collapsed groups. Preserve its
    /// absolute table order, with exactly one header and no summary rows.
    pub fn clipboard_results(
        &self,
        rows: &[usize],
        markdown: bool,
    ) -> Result<String, &'static str> {
        if self.headers.is_empty() || !self.valid_clipboard_rows(rows) {
            return Err("Invalid Base search results");
        }
        self.clipboard_range_with_headers(rows, 0..=self.headers.len() - 1, markdown)
    }

    /// The complete rendered view, including folded groups, without its definition.
    pub fn clipboard_markdown(&self) -> Result<String, &'static str> {
        if self.headers.is_empty() {
            return Err("Base has no columns");
        }
        let records = std::iter::once(&self.headers).chain(self.rows.iter().map(|r| &r.cells));
        self.encode_markdown(records, 0..=self.headers.len() - 1)
    }

    /// Selection callers pass only expanded rows in current table order.
    pub fn clipboard_range_with_headers(
        &self,
        rows: &[usize],
        columns: std::ops::RangeInclusive<usize>,
        markdown: bool,
    ) -> Result<String, &'static str> {
        if !self.valid_clipboard_rows(rows)
            || columns.is_empty()
            || *columns.end() >= self.headers.len()
        {
            return Err("Invalid Base selection");
        }
        let records =
            std::iter::once(&self.headers).chain(rows.iter().map(|&i| &self.rows[i].cells));
        if markdown {
            self.encode_markdown(records, columns)
        } else {
            self.encode_tsv(records, columns)
        }
    }

    fn encode_markdown<'a>(
        &self,
        records: impl Iterator<Item = &'a Vec<String>>,
        columns: std::ops::RangeInclusive<usize>,
    ) -> Result<String, &'static str> {
        let mut out = String::new();
        for (index, record) in records.enumerate() {
            if record.len() != self.headers.len() {
                return Err("Unexpected Base row width");
            }
            if index != 0 {
                out.push('\n');
            }
            out.push('|');
            for value in &record[columns.clone()] {
                out.push(' ');
                // Export displayed values as literal text. Do not activate
                // embeds, HTML or link markup when pasted in another note.
                let mut chars = value.chars().peekable();
                while let Some(c) = chars.next() {
                    match c {
                        '\0' => return Err("Base cell contains NUL"),
                        '\r' | '\n' => {
                            if c == '\r' && chars.peek() == Some(&'\n') {
                                chars.next();
                            }
                            out.push_str("<br>");
                        }
                        '\t' => out.push_str("&#9;"),
                        '&' => out.push_str("&amp;"),
                        '<' => out.push_str("&lt;"),
                        '>' => out.push_str("&gt;"),
                        '\\' | '|' | '[' | ']' | '*' | '_' | '\u{60}' | '~' | '#' | '$' | '='
                        | '%' | '^' => {
                            out.push('\\');
                            out.push(c);
                        }
                        _ => out.push(c),
                    }
                    if out.len() > MAX_BYTES {
                        return Err("Base result exceeds 4 MiB");
                    }
                }
                out.push_str(" |");
            }
            if index == 0 {
                out.push_str("\n|");
                for _ in columns.clone() {
                    out.push_str(" --- |");
                }
            }
            if out.len() > MAX_BYTES {
                return Err("Base result exceeds 4 MiB");
            }
        }
        Ok(out)
    }

    fn valid_clipboard_rows(&self, rows: &[usize]) -> bool {
        !rows.is_empty()
            && rows.last().is_some_and(|&i| i < self.rows.len())
            && rows.windows(2).all(|p| p[0] < p[1])
    }

    /// The caller supplies visible row indices in display order. No headers.
    pub fn clipboard_cells(
        &self,
        rows: &[usize],
        columns: std::ops::RangeInclusive<usize>,
    ) -> Result<String, &'static str> {
        if !self.valid_clipboard_rows(rows)
            || columns.is_empty()
            || *columns.end() >= self.headers.len()
        {
            return Err("Invalid Base selection");
        }
        self.encode_tsv(rows.iter().map(|&i| &self.rows[i].cells), columns)
    }

    fn encode_tsv<'a>(
        &self,
        records: impl Iterator<Item = &'a Vec<String>>,
        columns: std::ops::RangeInclusive<usize>,
    ) -> Result<String, &'static str> {
        self.encode_delimited(records, columns, None, |_, _| None)
    }

    pub fn csv_export(
        &self,
        rows: Option<&[usize]>,
        columns: Option<std::ops::RangeInclusive<usize>>,
    ) -> Result<CsvExport, &'static str> {
        self.csv_export_with_separator(rows, columns, CsvSeparator::Comma)
    }

    pub fn csv_export_with_separator(
        &self,
        rows: Option<&[usize]>,
        columns: Option<std::ops::RangeInclusive<usize>>,
        separator: CsvSeparator,
    ) -> Result<CsvExport, &'static str> {
        self.csv_export_formatted(rows, columns, separator, &[])
    }

    /// Formats are indexed by absolute column, even for an exported subrange.
    /// Keep headers and the clipboard literal. Apply spreadsheet escaping to
    /// the final text, including any formatted values.
    pub fn csv_export_formatted(
        &self,
        rows: Option<&[usize]>,
        columns: Option<std::ops::RangeInclusive<usize>>,
        separator: CsvSeparator,
        formats: &[super::CellFormat],
    ) -> Result<CsvExport, &'static str> {
        if !formats.is_empty()
            && (formats.len() != self.headers.len()
                || self.presentation != super::Presentation::Table)
        {
            return Err("Invalid Base export formats");
        }
        if self.headers.is_empty()
            || rows.is_some_and(|indices| !self.valid_clipboard_rows(indices))
        {
            return Err("Invalid Base export");
        }
        let columns = columns.unwrap_or(0..=self.headers.len() - 1);
        if columns.is_empty() || *columns.end() >= self.headers.len() {
            return Err("Invalid Base columns");
        }
        let count = rows.map_or(self.rows.len(), |indices| indices.len());
        let records = std::iter::once(&self.headers)
            .chain((0..count).map(|i| &self.rows[rows.map_or(i, |indices| indices[i])].cells));
        let width = columns.clone().count();
        let data = self.encode_delimited(records, columns, Some(separator), |record, column| {
            let format = formats.get(column)?;
            let index = record.checked_sub(1)?;
            let row = &self.rows[rows.map_or(index, |indices| indices[index])];
            format.display(row, column)
        })?;
        Ok(CsvExport {
            data,
            rows: count,
            columns: width,
        })
    }

    /// One record per group, including collapsed groups. This is separate
    /// from data export so ordinary CSV rows always correspond to real files.
    pub fn summary_csv(
        &self,
        separator: CsvSeparator,
        formats: &[super::CellFormat],
    ) -> Result<CsvExport, &'static str> {
        if self.summaries.is_empty()
            || self.presentation != super::Presentation::Table
            || (!formats.is_empty() && formats.len() != self.headers.len())
        {
            return Err("Missing Base summaries or invalid formats");
        }
        let columns = self
            .summary_rules
            .iter()
            .enumerate()
            .filter_map(|(i, rule)| rule.as_ref().map(|(name, _)| (i, name)))
            .collect::<Vec<_>>();
        if columns.is_empty() {
            return Err("Missing Base summary columns");
        }
        let mut data = String::from("\u{feff}");
        let mut first_record = true;
        let mut field = |first: bool, value: &str| {
            if !first {
                data.push(separator.symbol());
            } else if !first_record {
                data.push_str("\r\n");
            }
            first_record = false;
            write_field(&mut data, value, true)
        };
        let grouped = self.group_label.is_some();
        if let Some(label) = &self.group_label {
            field(true, label)?;
        }
        for (i, &(col, name)) in columns.iter().enumerate() {
            field(
                !grouped && i == 0,
                &format!("{} · {name}", self.headers[col]),
            )?;
        }
        for (&start, cells) in &self.summaries {
            if grouped {
                let row = self.rows.get(start);
                let text =
                    row.and_then(|r| self.group_display(r, *formats.get(self.group_column?)?));
                field(
                    true,
                    text.as_deref()
                        .or_else(|| row?.group.as_deref())
                        .unwrap_or_default(),
                )?;
            }
            for (i, &(col, _)) in columns.iter().enumerate() {
                let cell = cells.get(col).ok_or("Missing Base summary cell")?;
                let display = formats
                    .get(col)
                    .and_then(|&f| self.summary_override(col, cell, f));
                let value = display
                    .as_deref()
                    .or_else(|| self.summary_value(col, cell))
                    .ok_or("Invalid Base summary cell")?;
                field(!grouped && i == 0, value)?;
            }
        }
        Ok(CsvExport {
            data,
            rows: self.summaries.len(),
            columns: columns.len() + usize::from(grouped),
        })
    }

    fn encode_delimited<'a>(
        &self,
        records: impl Iterator<Item = &'a Vec<String>>,
        columns: std::ops::RangeInclusive<usize>,
        separator: Option<CsvSeparator>,
        display: impl Fn(usize, usize) -> Option<String>,
    ) -> Result<String, &'static str> {
        let csv = separator.is_some();
        let delimiter = separator.map_or('\t', CsvSeparator::symbol);
        let mut out = if csv {
            String::from("\u{feff}")
        } else {
            String::new()
        };
        for (i, record) in records.enumerate() {
            if record.len() != self.headers.len() {
                return Err("Unexpected Base row width");
            }
            if i != 0 {
                out.push_str("\r\n");
            }
            for (j, value) in record[columns.clone()].iter().enumerate() {
                if j != 0 {
                    out.push(delimiter);
                }
                let formatted = display(i, *columns.start() + j);
                let value = formatted.as_deref().unwrap_or(value.as_str());
                write_field(&mut out, value, csv)?;
            }
        }
        Ok(out)
    }
}

fn write_field(out: &mut String, value: &str, csv: bool) -> Result<(), &'static str> {
    let (limit, too_large) = if csv {
        (64 * 1024 * 1024, "CSV exceeds 64 MiB")
    } else {
        (MAX_BYTES, "Base result exceeds 4 MiB")
    };
    if value.len() > limit.saturating_sub(out.len()) {
        return Err(too_large);
    }
    if value.contains('\0') {
        return Err("Base cell contains NUL");
    }
    // Quote even empty cells to keep a final single-column blank row.
    let quote = csv || value.is_empty() || value.contains(['\t', '\n', '\r', '"']);
    write_spreadsheet_cell(out, value, quote);
    if out.len() > limit {
        return Err(too_large);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CsvSeparator {
    #[default]
    Comma,
    Semicolon,
}

impl CsvSeparator {
    pub fn symbol(self) -> char {
        match self {
            Self::Comma => ',',
            Self::Semicolon => ';',
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Comma => "comma",
            Self::Semicolon => "semicolon",
        }
    }
}

/// A fixed snapshot of the rendered values. No source YAML or hidden columns.
pub struct CsvExport {
    data: String,
    pub rows: usize,
    pub columns: usize,
}

impl CsvExport {
    /// Includes the UTF-8 BOM, headers and the same escaped values written by save().
    pub fn as_str(&self) -> &str {
        &self.data
    }

    pub fn bytes(&self) -> usize {
        self.data.len()
    }

    pub fn save(&self, vault: &crate::Vault, file: &std::path::Path) -> crate::Result<()> {
        use crate::{err, sync_file, write_bytes};
        if !file.is_absolute()
            || !file
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("csv"))
            || file
                .components()
                .any(|c| c.as_os_str().eq_ignore_ascii_case(".obsidian"))
        {
            return Err("Choose a new .csv file".into());
        }
        let name = file
            .file_name()
            .filter(|n| !n.to_string_lossy().contains(':'))
            .ok_or("Invalid CSV file name")?;
        let parent = file
            .parent()
            .ok_or("Missing export folder")?
            .canonicalize()
            .map_err(err)?;
        let root = vault.root.canonicalize().map_err(err)?;
        if parent.starts_with(&root)
            || parent
                .ancestors()
                .any(|dir| same_file::is_same_file(dir, &root).unwrap_or(true))
            || parent
                .components()
                .any(|c| c.as_os_str().eq_ignore_ascii_case(".obsidian"))
        {
            return Err("Choose a folder outside the vault".into());
        }
        let mut tmp = tempfile::NamedTempFile::new_in(&parent).map_err(err)?;
        write_bytes(&mut tmp, self.data.as_bytes())?;
        sync_file(tmp.as_file())?;
        if std::fs::read(tmp.path()).map_err(err)? != self.data.as_bytes() {
            return Err("CSV verification failed".into());
        }
        tmp.persist_noclobber(parent.join(name))
            .map_err(|e| err(e.error))?;
        Ok(())
    }
}

pub(crate) fn write_spreadsheet_cell(out: &mut String, value: &str, quote: bool) {
    if quote {
        out.push('"');
    }
    let trimmed = value.trim_start();
    // Imported note data and column names are untrusted spreadsheet text.
    if trimmed.starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠'])
        && !trimmed.parse::<f64>().is_ok_and(f64::is_finite)
    {
        out.push('\'');
    }
    if quote {
        let mut chars = value.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '"' => out.push_str("\"\""),
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    out.push('\n');
                }
                _ => out.push(c),
            }
        }
        out.push('"');
    } else {
        out.push_str(value);
    }
}
