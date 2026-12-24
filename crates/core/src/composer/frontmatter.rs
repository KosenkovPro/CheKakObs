use super::*;

impl Rewriter<'_> {
    // Only the quoted scalar token can change. Keep keys, separators,
    // comments, list indentation and unrelated escape sequences verbatim.
    pub(super) fn rewrite_fields(
        &mut self,
        origin: &str,
        parent: &str,
        yaml: &str,
        mut fields: Vec<properties::Field>,
    ) -> Result<String> {
        let mut out = String::new();
        let mut cursor = 0;
        for field in &mut fields {
            for value in &mut field.values {
                let text = &value.text;
                if !text.contains('[') {
                    continue;
                }
                let mut expected = None;
                for (range, pos, raw) in crate::graph::visible_links(text, text) {
                    let wiki = text[range.clone()].starts_with("[[");
                    let Some((len, replacement)) =
                        self.redirect_address(origin, parent, raw, wiki)?
                    else {
                        continue;
                    };
                    let fail = || format!("Проверьте ссылку в свойстве «{}» · {origin}", field.key);
                    if !wiki
                        || range.end != text.len()
                        || !matches!(&text[..range.start], "" | "!")
                        || !yaml[value.span.clone()].starts_with(['\'', '"'])
                        || cursor > value.span.start
                    {
                        return Err(fail());
                    }
                    let mut updated = text.clone();
                    updated.replace_range(pos..pos + len, &replacement);
                    let mut links = crate::graph::visible_links(&updated, &updated);
                    if !links
                        .next()
                        .is_some_and(|(r, _, _)| r.start == range.start && r.end == updated.len())
                        || links.next().is_some()
                    {
                        return Err(fail());
                    }
                    let (span, token) = properties::edit_value(yaml, value, &updated)?;
                    if span != value.span {
                        return Err(fail());
                    }
                    out.push_str(&yaml[cursor..span.start]);
                    out.push_str(&token);
                    cursor = span.end;
                    self.details.push(format!(
                        "{origin} · YAML · {} · {text} → {updated}",
                        field.key
                    ));
                    expected = Some(updated);
                    break;
                }
                if let Some(updated) = expected {
                    value.text = updated;
                }
            }
        }
        out.push_str(&yaml[cursor..]);
        if cursor != 0 {
            let actual = properties::fields(&out)?;
            if actual.len() != fields.len()
                || actual.iter().zip(&fields).any(|(a, b)| {
                    a.key != b.key
                        || a.row != b.row
                        || a.list != b.list
                        || a.values.len() != b.values.len()
                        || a.values
                            .iter()
                            .zip(&b.values)
                            .any(|(x, y)| x.kind != y.kind || x.text != y.text)
                })
            {
                return Err(format!(
                    "После пересчёта ссылок изменились свойства · {origin}"
                ));
            }
        }
        Ok(out)
    }
}
