use super::*;

pub struct TargetDraft {
    path: String,
    rev: String,
    index: usize,
    id: String,
    value: String,
    subpath: Option<String>,
    file: bool,
}
impl TargetDraft {
    pub(super) fn source(&self) -> (&str, &str, usize) {
        (&self.path, &self.rev, self.index)
    }
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn value(&self) -> &str {
        &self.value
    }
    pub fn file(&self) -> bool {
        self.file
    }
    pub fn subpath(&self) -> &str {
        self.subpath.as_deref().unwrap_or_default()
    }
    pub fn description(&self) -> String {
        format!("{}{}", self.value, self.subpath())
    }
}

impl Board {
    pub fn target_draft(&self, path: &str, id: &str) -> Option<TargetDraft> {
        let index = *self.index.get(id)?;
        let (value, subpath, file) = match &self.nodes.get(index)?.kind {
            Kind::File { file, subpath } => (file.clone(), subpath.clone(), true),
            Kind::Link { url } => (url.clone(), None, false),
            _ => return None,
        };
        Some(TargetDraft {
            path: path.into(),
            rev: self.revision.clone(),
            index,
            id: id.into(),
            value,
            subpath,
            file,
        })
    }
}

impl Vault {
    pub(super) fn check_card_file(&self, path: &str, file: &str) -> Result<()> {
        if file == path
            || !(self.paths.contains(file)
                || self.assets.contains(file)
                || self.bases.contains(file)
                || self.canvases.contains(file))
        {
            return Err("Укажите путь к существующему файлу относительно хранилища".into());
        }
        self.canonical_file(file)?;
        Ok(())
    }

    pub(super) fn check_card_fragment(&self, file: &str, part: &str) -> Result<()> {
        if part.is_empty() {
            return Ok(());
        }
        if !part.starts_with('#')
            || part[1..].trim().is_empty()
            || part.chars().any(char::is_control)
            || part.chars().count() > 4096
        {
            return Err("Укажите фрагмент с # в одну строку или очистите поле".into());
        }
        if !(self.paths.contains(file)
            || self.bases.contains(file)
            || file.to_ascii_lowercase().ends_with(".pdf"))
        {
            return Err("Для этого типа файла очистите поле фрагмента".into());
        }
        Ok(())
    }

    pub fn plan_target(
        &self,
        d: &TargetDraft,
        input: &str,
        fragment: Option<&str>,
    ) -> Result<CardPlan> {
        let value = if d.file { input } else { input.trim() };
        let part = fragment.unwrap_or_else(|| d.subpath());
        let (kind, key) = if d.file {
            self.check_card_file(&d.path, value)?;
            if value != d.value || part != d.subpath() {
                self.check_card_fragment(value, part)?;
            }
            ("file", "file")
        } else {
            if fragment.is_some() {
                return Err("Укажите фрагмент в составе адреса".into());
            }
            crate::web::address(value)?;
            ("link", "url")
        };
        let raw = self.read_canvas_revision(&d.path, &d.rev)?;
        let (mut cursor, mut expected) = Cursor::parse(&raw, "nodes", HashSet::from([d.index]))?;
        let node = expected["nodes"].get_mut(d.index).ok_or("Нет карточки")?;
        if node["id"] != d.id
            || node["type"] != kind
            || node[key] != d.value
            || (d.file
                && node.get("subpath")
                    != d.subpath
                        .as_ref()
                        .map(|s| Value::String(s.clone()))
                        .as_ref())
        {
            return Err("Проверьте исходную ссылку карточки".into());
        }
        let mut edits = Vec::new();
        if value != d.value {
            let span = cursor
                .spans
                .remove(&(d.index, key.into()))
                .ok_or("Нет границы ссылки")?;
            node[key] = value.into();
            edits.push((span, node[key].to_string()));
        }
        if d.file
            && fragment.is_some()
            && (part != d.subpath() || (part.is_empty() && d.subpath.is_some()))
        {
            if part.is_empty() {
                cursor.remove_members(&mut edits)?;
                node.as_object_mut().ok_or("Нет полей")?.remove("subpath");
            } else {
                node["subpath"] = part.into();
                let encoded = node["subpath"].to_string();
                if let Some(span) = cursor.spans.remove(&(d.index, "subpath".into())) {
                    edits.push((span, encoded));
                } else {
                    let end = *cursor.ends.get(&d.index).ok_or("Нет границы карточки")?;
                    edits.push((end..end, format!(r#","subpath":{encoded}"#)));
                }
            }
        }
        let preview = if d.file {
            format!(
                "file · {}\nsubpath · {}",
                node[key],
                node.get("subpath")
                    .map(Value::to_string)
                    .unwrap_or_else(|| "без фрагмента".into())
            )
        } else {
            format!("url · {}", node[key])
        };
        let mut plan = cursor.finish(&d.path, &d.rev, edits, expected, preview)?;
        if d.file {
            plan.file_target(value, part);
        }
        plan.targets.push(crate::CanvasMatch::Node(d.id.clone()));
        Ok(plan)
    }
}
