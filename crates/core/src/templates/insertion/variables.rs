use super::{Result, header, properties};
use regex::{Captures, Regex};

// Resolve variables only after locating the scalar in the original template.
// The mask keeps byte offsets even for localized format strings containing
// quotes, commas or brackets. Replacement text is never parsed as a variable.
pub(crate) fn expand_header(
    raw: &str,
    pattern: &Regex,
    resolve: impl Fn(&Captures<'_>) -> Result<String>,
) -> Result<String> {
    const INVALID: &str = "Размещайте переменные шаблона в простых значениях YAML";
    if raw.len() > properties::MAX_HEADER {
        return Err("Слишком большой блок свойств шаблона".into());
    }
    let mut mask = String::with_capacity(raw.len());
    let mut last = 0;
    for m in pattern.find_iter(raw) {
        mask.push_str(&raw[last..m.start()]);
        mask.extend(std::iter::repeat_n('x', m.len()));
        last = m.end();
    }
    mask.push_str(&raw[last..]);
    let parsed = header(&mask)?.ok_or(INVALID)?;
    let mut out = String::with_capacity(raw.len());
    // Between parsed scalars only a YAML comment can contain a variable.
    // In particular a variable must never manufacture a property name.
    let gap = |out: &mut String, s: &str| -> Result<()> {
        let mut start = 0;
        for cap in pattern.captures_iter(s) {
            let m = cap.get(0).unwrap();
            let prefix = &s[..m.start()];
            if !prefix.rsplit('\n').next().unwrap_or("").contains('#') {
                return Err(INVALID.into());
            }
            out.push_str(&s[start..m.start()]);
            let text = resolve(&cap)?;
            if text.chars().any(char::is_control) {
                return Err(INVALID.into());
            }
            out.push_str(&text);
            start = m.end();
        }
        out.push_str(&s[start..]);
        Ok(())
    };
    let mut pos = 0;
    for field in &parsed.fields {
        for value in &field.values {
            let span = value.span.clone();
            let original = &raw[span.clone()];
            gap(&mut out, &raw[pos..span.start])?;
            pos = span.end;
            if !pattern.is_match(original) {
                out.push_str(original);
                continue;
            }
            let mut expanded = String::new();
            let mut offset = 0;
            let mut has_title = false;
            for cap in pattern.captures_iter(original) {
                let m = cap.get(0).unwrap();
                expanded.push_str(&original[offset..m.start()]);
                let text = resolve(&cap)?;
                has_title |= &cap[1] == "title";
                match original.as_bytes()[0] {
                    b'\'' => expanded.push_str(&text.replace('\'', "''")),
                    b'"' => {
                        let escaped = serde_json::to_string(&text).map_err(crate::err)?;
                        expanded.push_str(&escaped[1..escaped.len() - 1]);
                    }
                    _ => expanded.push_str(&text),
                }
                offset = m.end();
            }
            expanded.push_str(&original[offset..]);
            if original.starts_with(['\'', '"']) || (!has_title && calendar_scalar(&expanded)) {
                out.push_str(&expanded);
            } else {
                out.push_str(&properties::edit_value(&mask, value, &expanded)?.1);
            }
        }
    }
    gap(&mut out, &raw[pos..])?;
    if out.len() > properties::MAX_HEADER {
        return Err("Слишком большой блок свойств после подстановки".into());
    }
    let checked = header(&out)?.ok_or(INVALID)?;
    if checked.raw.len() != out.len()
        || checked.fields.len() != parsed.fields.len()
        || checked
            .fields
            .iter()
            .zip(&parsed.fields)
            .any(|(a, b)| a.key != b.key || a.list != b.list || a.values.len() != b.values.len())
    {
        return Err(INVALID.into());
    }
    Ok(out)
}

fn calendar_scalar(text: &str) -> bool {
    (!text.is_empty() && text.bytes().all(|c| c.is_ascii_digit()))
        || (text.len() == 10 && text.parse::<jiff::civil::Date>().is_ok())
        || (matches!(text.len(), 16 | 19)
            && text.as_bytes()[10] == b'T'
            && text.parse::<jiff::civil::DateTime>().is_ok())
}
