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

    /// The caller supplies visible row indices in display order. No headers.
    pub fn clipboard_cells(
        &self,
        rows: &[usize],
        columns: std::ops::RangeInclusive<usize>,
    ) -> Result<String, &'static str> {
        if rows.is_empty()
            || rows.last().is_none_or(|&i| i >= self.rows.len())
            || rows.windows(2).any(|p| p[0] >= p[1])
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
        let mut out = String::new();
        for (i, record) in records.enumerate() {
            if record.len() != self.headers.len() {
                return Err("Unexpected Base row width");
            }
            if i != 0 {
                out.push_str("\r\n");
            }
            for (j, value) in record[columns.clone()].iter().enumerate() {
                if j != 0 {
                    out.push('\t');
                }
                if value.len() > MAX_BYTES.saturating_sub(out.len()) {
                    return Err("Base result exceeds 4 MiB");
                }
                if value.contains('\0') {
                    return Err("Base cell contains NUL");
                }
                // Quote even empty cells to keep a final single-column blank row.
                let quote = value.is_empty() || value.contains(['\t', '\n', '\r', '"']);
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
                if out.len() > MAX_BYTES {
                    return Err("Base result exceeds 4 MiB");
                }
            }
        }
        Ok(out)
    }
}
