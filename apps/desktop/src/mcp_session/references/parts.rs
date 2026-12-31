use super::*;
use crate::search_navigation::MatchRead;

impl Data<'_> {
    // All ranges come from the panel snapshot, including unsaved edits. Do
    // not re-open the file on disk or mix filtered and original indices.
    pub(super) fn read_part(
        &self,
        i: usize,
        start: Option<usize>,
        query: &str,
        args: &Value,
    ) -> Reply {
        if args.get("itemOffset").is_some()
            || args.get("limit").is_some()
            || args
                .get("chunkBytes")
                .is_some_and(|n| !n.as_u64().is_some_and(|v| (4..=49152).contains(&v)))
        {
            return Err(
                "Use offset in UTF-8 bytes and chunkBytes from 4 to 49152 without list pagination",
            );
        }
        let occurrence = || {
            let first = start.unwrap_or(0);
            args["occurrence"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|j| (first..first + USES).contains(j))
                .ok_or(INVALID)
        };
        let part = args["part"].as_str().ok_or(INVALID)?;
        if args.get("occurrence").is_some() && !matches!(part, "fullMatch" | "value" | "reference")
        {
            return Err(INVALID);
        }
        match self {
            Data::Links(text, links, ..) => {
                let row = links.get(i).ok_or(INVALID)?;
                let value = match part {
                    "label" => row.label.as_str(),
                    "target" => row.target.as_str(),
                    "fullMatch" if start.is_some() => {
                        row.spelling(text, occurrence()?).ok_or(STALE)?
                    }
                    _ => return Err(INVALID),
                };
                MatchRead::byte_page(value, args)
            }
            Data::Properties(fields, ..) if part == "key" => {
                MatchRead::byte_page(&fields.get(i).ok_or(INVALID)?.key, args)
            }
            Data::Properties(fields, ..) if part == "value" => {
                let field = fields.get(i).ok_or(INVALID)?;
                let index = props::items(field, query)
                    .nth(occurrence()?)
                    .ok_or(INVALID)?;
                let mut page = MatchRead::byte_page(&field.values[index].text, args)?;
                page["item"] = json!(index);
                Ok(page)
            }
            Data::Notes(entries, text) => {
                let note = &entries.data.get(i).ok_or(INVALID)?.note;
                let at = args.get("occurrence").map(|_| occurrence()).transpose()?;
                let range = crate::footnotes::rows::part_range(note, part, at).ok_or(INVALID)?;
                let offset = args["offset"].as_u64().unwrap_or(0) as usize;
                if offset > range.len() {
                    return Err(INVALID);
                }
                let tail = text
                    .try_slice(range.start + offset..range.end)
                    .map_err(|_| "Expected a UTF-8 byte boundary in the footnote")?;
                MatchRead::page_from_chars(tail.chars(), offset, range.len(), args)
            }
            _ => Err(INVALID),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outgoing_part_requires_expanded_occurrence_and_preserves_spelling() {
        let link = format!("[[Маяк#Зал|{}]]", "я".repeat(90));
        let text = format!("🦀 {link}");
        let links = vault::outgoing(&text);
        let data = Data::Links(&text, &links, &[0], false, Value::Null);
        let args = json!({"part":"fullMatch","occurrence":0});
        assert!(data.read_part(0, None, "", &args).is_err());
        assert!(data.read_part(0, Some(USES), "", &args).is_err());
        let page = data.read_part(0, Some(0), "", &args).unwrap();
        assert_eq!(page["text"], link);
        assert!(page["nextOffset"].is_null());
    }

    #[test]
    fn footnote_parts_distinguish_label_reference_and_body() {
        let text = "См. [^а]\n\n[^а]: 🦀текст\n";
        let entries = crate::footnotes::rows::parse(text);
        let rope = Rope::from(text);
        let notes = Data::Notes(&entries, &rope);
        let read = |args: Value| notes.read_part(0, None, "", &args);
        assert_eq!(read(json!({"part":"label"})).unwrap()["text"], "а");
        assert_eq!(
            read(json!({"part":"reference","occurrence":0})).unwrap()["text"],
            "[^а]"
        );
        let page = read(json!({"part":"body","chunkBytes":4})).unwrap();
        assert_eq!(page["text"], "🦀");
        assert_eq!(page["nextOffset"], 4);
        assert!(read(json!({"part":"body","offset":1})).is_err());
    }

    #[test]
    fn footnote_markup_preserves_continuations_and_missing_markers() {
        let definition = "[^ёж]:  первая\n  вторая\n\n    третий абзац";
        let text = format!("🦀 [^ёж] ^[внутри] [^нет]\n\n{definition}\n\nДальше");
        let entries = crate::footnotes::rows::parse(&text);
        let rope = Rope::from(text.as_str());
        let notes = Data::Notes(&entries, &rope);
        let read = |i, part: &str| notes.read_part(i, None, "", &json!({"part":part}));
        assert_eq!(read(0, "marker").unwrap()["text"], "[^ёж]");
        assert_eq!(read(0, "definition").unwrap()["text"], definition);
        assert_eq!(read(1, "marker").unwrap()["text"], "^[внутри]");
        assert!(read(1, "definition").is_err());
        assert_eq!(read(2, "marker").unwrap()["text"], "[^нет]");
        assert!(read(2, "definition").is_err());
        assert!(read(2, "body").is_err());
        assert!(
            notes
                .read_part(
                    0,
                    Some(USES),
                    "",
                    &json!({"part":"reference","occurrence":0})
                )
                .is_err()
        );
    }

    #[test]
    fn property_read_uses_filtered_occurrence_and_original_item() {
        let fields = vault::properties::fields("---\nместа:\n  - Лес\n  - Озеро\n---\n").unwrap();
        let data = Data::Properties(&fields, &[0], false);
        let read = |args: Value| data.read_part(0, None, "озер", &args);
        assert_eq!(read(json!({"part":"key"})).unwrap()["text"], "места");
        let page = read(json!({"part":"value","occurrence":0})).unwrap();
        assert_eq!(page["item"], 1);
        assert_eq!(page["text"], "Озеро");
        assert!(read(json!({"part":"value","occurrence":1})).is_err());
        assert!(read(json!({"part":"key","occurrence":0})).is_err());
    }
}
