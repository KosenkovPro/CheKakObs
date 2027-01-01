use super::*;
use properties::{Action, Format};

#[derive(PartialEq, Eq)]
pub struct KanbanCard {
    base: String,
    revision: String,
    path: String,
    text: String,
    partial: bool,
    route: Vec<(String, String)>,
}
impl KanbanCard {
    pub fn partial_filters(&self) -> bool {
        self.partial
    }
    pub fn bind_route(&mut self, route: &[(String, String)]) {
        self.route.extend_from_slice(route);
    }
    pub fn path(&self) -> &str {
        &self.path
    }
    pub fn text(&self) -> &str {
        &self.text
    }
}

// Only called for new, empty cards. Indent a freshly encoded field without
// touching existing notes, then validate the complete key and type below.
fn card_header(key: &str, encoded: String) -> Result<String> {
    let Some((parents, _)) = key.rsplit_once('.') else {
        return Ok(encoded);
    };
    let inner = encoded
        .strip_prefix("---\n")
        .and_then(|s| s.strip_suffix("---\n"))
        .ok_or("Проверьте заголовок новой карточки")?;
    let mut result = String::from("---\n");
    let mut indent = String::new();
    for parent in parents.split('.') {
        result.push_str(&indent);
        result.push_str(&serde_json::to_string(parent).map_err(crate::err)?);
        result.push_str(":\n");
        indent.push_str("  ");
    }
    for line in inner.lines() {
        result.push_str(&indent);
        result.push_str(line);
        result.push('\n');
    }
    result.push_str("---\n");
    Ok(result)
}

impl Table {
    pub fn list_lane(&self, choice: usize) -> bool {
        self.group_choices
            .values
            .get(choice)
            .is_some_and(|(value, _)| value.is_array())
    }

    pub fn can_create_in_lane(&self, choice: usize, workspace: &crate::Workspace) -> bool {
        let Some((value, _)) = self.group_choices.values.get(choice) else {
            return false;
        };
        if self.kanban_folder() {
            return value.as_str().is_some_and(|s| !s.is_empty() && s != "./");
        }
        let Some(key) = self.kanban_key().filter(|_| workspace.properties) else {
            return false;
        };
        let configured = workspace.property_type(key);
        if let Value::Array(items) = value {
            return configured.is_none_or(|kind| kind == Format::List)
                && items
                    .iter()
                    .all(|v| v.as_str().is_some_and(|s| !s.chars().any(char::is_control)));
        }
        value.is_null() || scalar_edit(None, value.clone(), configured).is_ok()
    }

    pub fn kanban_folder(&self) -> bool {
        self.kanban && self.group_property.as_deref() == Some("file.folder")
    }
}

impl Document {
    pub fn lane_value(&self, index: usize) -> Result<&Value> {
        let t = self.table.as_ref().map_err(Clone::clone)?;
        let (value, _) = t
            .group_choices
            .values
            .get(index)
            .ok_or("Колонка недоступна")?;
        if !t.kanban || !t.group_choices.visible(index) {
            return Err("Колонка скрыта".into());
        }
        Ok(value)
    }
}

/// Bind the displayed row and all embedding notes to a deferred file
/// revision check. Large attachments must not be hashed on the UI thread.
pub struct KanbanMove {
    base: String,
    base_revision: String,
    route: Vec<(String, String)>,
    watch: std::sync::Arc<RowWatch>,
    path: String,
    destination: String,
}

impl KanbanMove {
    pub fn path(&self) -> &str {
        &self.path
    }
    pub fn destination(&self) -> &str {
        &self.destination
    }
    pub fn bind_route(&mut self, route: &[(String, String)]) {
        self.route.extend_from_slice(route);
    }
    pub fn revision(&self, v: &Vault) -> Result<String> {
        let rev = if v.contains_note(&self.path) {
            v.read(&self.path)?.rev
        } else {
            v.entry_revision(&self.path)?
        };
        if self.watch.row_changed(v, &self.path)
            || v.range_source_changed(&self.base, &self.base_revision)
            || self.route.iter().any(|(path, rev)| v.changed(path, rev))
        {
            return Err("Карточка или база изменилась. Обновите доску".into());
        }
        Ok(rev)
    }
}

impl Vault {
    /// Compute an explicit vault-relative destination for the ordinary move review.
    pub fn kanban_move_target(
        &self,
        base: &str,
        doc: &Document,
        row: usize,
        path: &str,
        choice: usize,
    ) -> Result<(String, String)> {
        let request = self.kanban_move_request(base, doc, row, path, choice)?;
        let revision = request.revision(self)?;
        Ok((request.destination, revision))
    }

    pub fn kanban_move_request(
        &self,
        base: &str,
        doc: &Document,
        row: usize,
        path: &str,
        choice: usize,
    ) -> Result<KanbanMove> {
        let t = doc.table.as_ref().map_err(Clone::clone)?;
        let base_revision = self.range_revision(base, doc)?;
        if !t.kanban_folder()
            || t.rows.get(row).is_none_or(|r| r.path != path)
            || !doc.rows_watch.has_file_stamp(path)
            || path.ends_with('/')
            || !(self.contains_note(path) || self.movable_entry(path))
            || self.range_source_changed(base, &base_revision)
        {
            return Err("Карточка или база изменилась".into());
        }
        let folder = doc
            .lane_value(choice)?
            .as_str()
            .filter(|s| !s.is_empty() && *s != "./")
            .ok_or("Выберите папку")?;
        let name = path.rsplit('/').next().ok_or("Нет имени файла")?;
        let dest = format!("{}{name}", self.new_note_prefix(folder, None)?);
        let free = if self.contains_note(path) {
            self.recovery_name_free(&dest)?
        } else {
            let target = self.entry_destination(&dest)?;
            matches!(target.symlink_metadata(), Err(e) if e.kind()==std::io::ErrorKind::NotFound)
        };
        if dest == path || dest.trim() != dest || !free {
            return Err("Путь занят или недоступен".into());
        }
        Ok(KanbanMove {
            base: base.into(),
            base_revision,
            route: Vec::new(),
            watch: doc.rows_watch.clone(),
            path: path.into(),
            destination: dest,
        })
    }

    /// The toolbar, desktop MCP and CLI derive the same note from a view.
    pub fn plan_base_item(
        &self,
        base: &str,
        (doc, index): (&Document, usize),
        workspace: &crate::Workspace,
        language: crate::UiLanguage,
        name: Option<&str>,
        content: &str,
    ) -> Result<KanbanCard> {
        if !workspace.bases || content.len() > 8 << 20 {
            return Err("Проверьте размер текста и доступность Bases".into());
        }
        let revision = self.range_revision(base, doc)?;
        if self.range_source_changed(base, &revision) {
            return Err("Обновите базу".into());
        }
        let (rule, text, partial) = doc.item_seed(index, workspace, content)?;
        if text.len() > 8 << 20 {
            return Err("Результат превышает 8 МиБ".into());
        }
        let path = match name {
            Some(s) if s.contains(['/', '\\']) => return Err("Укажите имя без пути".into()),
            Some(s) => self.available_note_path(s, &rule, Some(base))?,
            None => self.untitled_destination(&rule, Some(base), language)?,
        };
        if !crate::reader::safe_name(&path) {
            return Err("Недопустимый путь заметки".into());
        }
        self.validate_note_path(&path)?;
        self.require_recovery_name(&path)?;
        Ok(KanbanCard {
            base: base.into(),
            revision,
            route: Vec::new(),
            partial,
            path,
            text,
        })
    }

    pub fn plan_kanban_card(
        &self,
        base: &str,
        doc: &Document,
        index: usize,
        workspace: &crate::Workspace,
    ) -> Result<KanbanCard> {
        self.plan_kanban_card_localized(base, doc, index, workspace, crate::UiLanguage::Ru)
    }

    pub fn plan_kanban_card_localized(
        &self,
        base: &str,
        doc: &Document,
        index: usize,
        workspace: &crate::Workspace,
        lang: crate::UiLanguage,
    ) -> Result<KanbanCard> {
        let revision = self.range_revision(base, doc)?;
        if self.range_source_changed(base, &revision) {
            return Err("Обновите базу".into());
        }
        let t = doc.table.as_ref().map_err(Clone::clone)?;
        let target = doc.lane_value(index)?;
        let mut text = String::new();
        let rule = if t.kanban_folder() {
            target
                .as_str()
                .filter(|s| !s.is_empty() && *s != "./")
                .ok_or("Выберите папку")?
        } else {
            let key = t.kanban_key().ok_or("Свойство недоступно")?;
            let leaf = key.rsplit('.').next().ok_or("Не указан ключ")?;
            if !workspace.properties {
                return Err("Включите свойства".into());
            }
            let configured = workspace.property_type(key);
            if let Value::Array(items) = target {
                if configured.is_some_and(|kind| kind != Format::List) {
                    return Err("Тип свойства не соответствует списку".into());
                }
                let values = items
                    .iter()
                    .map(|item| {
                        item.as_str()
                            .map(str::to_owned)
                            .ok_or("Для новой карточки нужен список строк")
                    })
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                let (span, token) =
                    properties::change_staged("", Action::Add(Format::List), leaf, "", &values)?;
                text.replace_range(span, &token);
                text = card_header(key, text)?;
                let fields = properties::panel_fields(&text)?;
                let [field] = fields.as_slice() else {
                    return Err("Проверьте YAML свойства".into());
                };
                if field.key != key
                    || field.read_only
                    || !field.list
                    || !field.values.iter().map(|item| &item.text).eq(values.iter())
                {
                    return Err("Не удалось сохранить точный список".into());
                }
            } else if !target.is_null()
                && let Some((action, input)) = scalar_edit(None, target.clone(), configured)?
            {
                let (span, token) = properties::change("", action, leaf, &input)?;
                text.replace_range(span, &token);
                text = card_header(key, text)?;
                let fields = properties::panel_fields(&text)?;
                let [field] = fields.as_slice() else {
                    return Err("Проверьте YAML свойства".into());
                };
                if field.key != key
                    || field.read_only
                    || field.list
                    || field.values.len() != 1
                    || field.values[0].text != input
                    || field.format().map(Action::Add) != Some(action)
                {
                    return Err("Не удалось сохранить точное значение свойства".into());
                }
            }
            &workspace.new_note_folder
        };
        let path = self.untitled_destination(rule, Some(base), lang)?;
        Ok(KanbanCard {
            base: base.into(),
            revision,
            route: Vec::new(),
            partial: false,
            path,
            text,
        })
    }

    pub fn create_kanban_card(&mut self, plan: &KanbanCard) -> Result<()> {
        self.create_recovery_checked(&plan.path, &plan.text, |v| {
            if v.range_source_changed(&plan.base, &plan.revision)
                || plan.route.iter().any(|(path, rev)| v.changed(path, rev))
            {
                return Err("База изменилась".into());
            }
            Ok(())
        })
    }
}

// Keep the target scalar type. Never replace an entire list with one item.
pub fn lane_edit(
    draft: &CellDraft,
    target: serde_json::Value,
    configured: Option<Format>,
) -> Result<Option<(Action, String)>> {
    scalar_edit(draft.field.as_ref(), target, configured)
}
pub(super) fn scalar_edit(
    field: Option<&properties::Field>,
    target: Value,
    configured: Option<Format>,
) -> Result<Option<(Action, String)>> {
    let incompatible = "Тип свойства не соответствует колонке";
    if field.is_some_and(|f| f.list || f.values.len() > 1) || configured == Some(Format::List) {
        return Err(incompatible.into());
    }
    let existing = field.and_then(properties::Field::format);
    let (kind, input) = match target {
        Value::Null => return Ok(None),
        Value::String(s) => (
            match existing.or(configured) {
                Some(kind @ (Format::Date | Format::DateTime)) => kind,
                _ => Format::Text,
            },
            s,
        ),
        Value::Bool(v) => (Format::Boolean, v.to_string()),
        Value::Number(v) => (Format::Number, v.to_string()),
        _ => return Err(incompatible.into()),
    };
    if existing.into_iter().chain(configured).any(|k| k != kind) {
        return Err(incompatible.into());
    }
    let action = if existing.is_some() {
        Action::Value(0)
    } else {
        Action::Add(kind)
    };
    Ok(Some((action, input)))
}
