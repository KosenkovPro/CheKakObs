//! Seed new notes from unambiguous requirements shared by the base and view.
use super::*;
use properties::{Action, Format};

#[derive(Default)]
struct Seed {
    folder: Option<String>,
    exact: bool,
    fields: BTreeMap<String, Value>,
    tags: Vec<String>,
    partial: bool,
}

impl Seed {
    fn collect(&mut self, expr: &Expr) -> Result<()> {
        let Expr::Call(op, args) = expr else {
            self.partial |= !matches!(expr, Expr::Const(Value::Bool(true)));
            return Ok(());
        };
        match (op.as_str(), args.as_slice()) {
            ("&&", terms) => {
                for term in terms {
                    self.collect(term)?;
                }
            }
            ("file.inFolder", [Expr::Const(Value::String(folder))]) => {
                self.folder(folder, false)?;
            }
            ("file.hasTag", [Expr::Const(Value::String(tag))]) => {
                let tag = tag.trim_start_matches('#').to_owned();
                if !self.tags.contains(&tag) {
                    self.tags.push(tag);
                }
            }
            ("==", [Expr::Key(k), Expr::Const(value)] | [Expr::Const(value), Expr::Key(k)]) => {
                if k == "file.ext" {
                    if value.as_str() != Some("md") {
                        return Err("Представление исключает заметки Markdown".into());
                    }
                } else if k == "file.folder" {
                    self.folder(
                        value.as_str().ok_or("Укажите строку для file.folder")?,
                        true,
                    )?;
                } else if k.starts_with("file.")
                    || k.starts_with("formula.")
                    || k.starts_with("this.")
                {
                    self.partial = true;
                } else {
                    let key = k.strip_prefix("note.").unwrap_or(k);
                    if let Some(old) = self.fields.insert(key.to_owned(), value.clone())
                        && old != *value
                    {
                        return Err(format!("Противоречивые условия для свойства {key}"));
                    }
                }
            }
            // Never guess which branch of OR should determine a property.
            _ => self.partial = true,
        }
        Ok(())
    }

    fn folder(&mut self, folder: &str, exact: bool) -> Result<()> {
        let folder = folder.trim_matches('/');
        let folder = if folder.is_empty() || folder == "." {
            "/"
        } else {
            folder
        };
        let inside = |child: &str, parent: &str| {
            parent == "/"
                || child
                    .strip_prefix(parent)
                    .is_some_and(|s| s.starts_with('/'))
        };
        if let Some(old) = self.folder.as_deref() {
            if old == folder {
                self.exact |= exact;
                return Ok(());
            }
            if !exact && inside(old, folder) {
                return Ok(());
            }
            if self.exact || !inside(folder, old) {
                return Err("Несовместимые папки в фильтрах базы и представления".into());
            }
        }
        self.exact = exact;
        self.folder = Some(folder.into());
        Ok(())
    }
}

impl Document {
    pub(crate) fn item_seed(
        &self,
        index: usize,
        ws: &crate::Workspace,
        content: &str,
    ) -> Result<(String, String, bool)> {
        self.table.as_ref().map_err(Clone::clone)?;
        if self.revision != position_revision(&self.source, index) {
            return Err("Представление изменилось. Обновите базу".into());
        }
        let def: Definition =
            serde_saphyr::from_str(self.source.trim_start_matches('\u{feff}')).map_err(err)?;
        let view = def.views.get(index).ok_or("Представление отсутствует")?;
        let mut seed = Seed::default();
        for filter in [&def.filters, &view["filters"]] {
            seed.collect(&Expr::filter(filter, 0)?)?;
        }
        let note = Vault::decode_note("", content, String::new())?;
        let mut text = note.text.clone();
        if !ws.properties && (!seed.fields.is_empty() || !seed.tags.is_empty()) {
            return Err("Включите свойства для создания заметки по фильтрам".into());
        }
        if !seed.tags.is_empty() {
            if ws.property_type("tags").is_some_and(|f| f != Format::List) {
                return Err("Для тегов нужно свойство типа список".into());
            }
            let (span, patch) = properties::change_staged(
                &text,
                Action::Add(Format::List),
                "tags",
                "",
                &seed.tags,
            )?;
            text.replace_range(span, &patch);
        }
        for (key, value) in seed.fields {
            if let Some((action, input)) = kanban::scalar_edit(None, value, ws.property_type(&key))?
            {
                let (span, patch) = properties::change(&text, action, &key, &input)?;
                text.replace_range(span, &patch);
            }
        }
        Ok((
            seed.folder.unwrap_or_else(|| ws.new_note_folder.clone()),
            note.encoded(&text)?,
            seed.partial,
        ))
    }
}
