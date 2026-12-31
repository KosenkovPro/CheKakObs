use super::*;
use crate::{composer, defined_links::Defined, references, rename};
use std::collections::BTreeSet;

pub(super) struct NewNote {
    path: String,
    text: String,
    links: Option<LinkReview>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct LinkReview {
    changes: Vec<(String, String)>,
    unresolved: Vec<String>,
    #[serde(skip)]
    index: blake3::Hash,
    #[serde(skip)]
    targets: BTreeSet<String>,
}

impl Vault {
    fn card_link_index(&self) -> blake3::Hash {
        let mut hash = blake3::Hasher::new();
        for paths in [&self.paths, &self.assets, &self.canvases] {
            for path in paths {
                hash.update(path.as_bytes());
                hash.update(&[0]);
            }
            hash.update(&[255]);
        }
        hash.finalize()
    }
}

impl CardPlan {
    pub fn new_note_path(&self) -> Option<&str> {
        self.extract.as_ref().map(|note| note.path.as_str())
    }

    pub fn note_link_review(&self) -> Option<Value> {
        let links = self
            .extract
            .as_ref()
            .and_then(|n| n.links.as_ref())
            .or_else(|| self.inline.as_ref().and_then(|n| n.links.as_ref()));
        links.map(|links| serde_json::json!(links))
    }
}

impl Vault {
    fn check_new_card_note(&self, file: &str) -> Result<()> {
        if file.contains(['#', '^', '|']) || file.len() > 4096 || file.trim() != file {
            return Err("Проверьте путь новой заметки".into());
        }
        if self.paths.contains(file) {
            return Err("Путь занят или недоступен. Выберите другое имя".into());
        }
        self.require_recovery_name(file)
    }

    pub fn plan_card_note(&self, card: &CardDraft, file: &str) -> Result<CardPlan> {
        self.plan_card_note_with_links(card, file, false)
    }

    pub fn plan_card_note_with_links(
        &self,
        card: &CardDraft,
        file: &str,
        update_links: bool,
    ) -> Result<CardPlan> {
        self.check_new_card_note(file)?;
        let raw = self.read_canvas_revision(&card.path, &card.rev)?;
        let index = card.index;
        let (cursor, mut expected) = Cursor::parse(&raw, "nodes", HashSet::from([index]))?;
        let node = expected["nodes"].get_mut(index).ok_or("Нет карточки")?;
        if card.group
            || node["id"] != card.id
            || node["type"] != "text"
            || node["text"] != card.text
            || node.get("file").is_some()
            || node.get("subpath").is_some()
        {
            return Err("Проверьте исходную текстовую карточку и её поля".into());
        }
        let text = &card.text;
        let lf = text.bytes().filter(|&b| b == b'\n').count();
        let crlf = text.matches("\r\n").count();
        if text.contains('\0')
            || (text.contains('\r')
                && (crlf != lf || crlf != text.bytes().filter(|&b| b == b'\r').count()))
        {
            return Err("Неподдерживаемые символы или смешанные окончания строк".into());
        }
        let span = |name: &str| {
            cursor
                .spans
                .get(&(index, name.to_owned()))
                .cloned()
                .ok_or("Нет поля карточки")
        };
        let edits = vec![
            (span("type")?, "\"file\"".into()),
            (
                cursor.content_key.clone().ok_or("Нет ключа текста")?,
                "\"file\"".into(),
            ),
            (span("text")?, serde_json::to_string(file).map_err(err)?),
        ];
        let fields = node.as_object_mut().ok_or("Нет объекта карточки")?;
        fields.remove("text");
        fields.insert("file".into(), Value::String(file.into()));
        fields.insert("type".into(), Value::String("file".into()));
        let (text, links) = if update_links {
            let (output, review) = self.rebase_card_links(&card.path, file, text)?;
            (output, Some(review))
        } else {
            (text.clone(), None)
        };
        let mut token = format!(
            "Новая заметка · {file:?} · {} байт UTF-8\nКарточка {:?} станет ссылкой на файл. Отмена на холсте не удаляет заметку.\nТекст в JSON · {}",
            text.len(),
            card.id,
            serde_json::to_string(&text).map_err(err)?
        );
        describe_links(&mut token, &links);
        let mut plan = cursor.finish(&card.path, &card.rev, edits, expected, token)?;
        plan.extract = Some(Box::new(NewNote {
            path: file.into(),
            text,
            links,
        }));
        plan.targets.push(crate::CanvasMatch::Node(card.id.clone()));
        Ok(plan)
    }

    /// The note is published first, without clobbering. Never remove a note
    /// after a conflict: another editor may already have modified it.
    pub fn apply_reviewed_card(
        &mut self,
        plan: &CardPlan,
        reviewed: bool,
    ) -> Result<Option<CanvasStep>> {
        let Some(NewNote {
            path: file,
            text,
            links,
        }) = plan.extract.as_deref()
        else {
            return self.apply_card_with_undo(plan, reviewed);
        };
        if !reviewed {
            return Err("Проверьте новую заметку и дополнительные поля JSON".into());
        }
        self.check_new_card_note(file)?;
        self.read_canvas_revision(&plan.path, &plan.rev)?;
        self.check_card_links(links)?;
        let claim = self.create_checked(file, text, None, |v, staged| {
            v.check_new_card_note(file)?;
            v.read_canvas_revision(&plan.path, &plan.rev)?;
            crate::NoteLock::acquire(staged)
        })?;
        let finish = || {
            let path = self.checked_entry(file)?;
            let (bytes, held) = crate::access::read_pinned(&path, text.len() as u64)?;
            claim.verify_file(&held)?;
            if bytes != text.as_bytes() {
                return Err("Текст заметки изменился".into());
            }
            self.write_canvas_step(&plan.path, &plan.rev, &plan.replacement, None)
        };
        finish()
            .map_err(|e| format!("Создана заметка {file:?}. Запись холста не подтверждена · {e}"))
    }
}

impl Vault {
    fn rebase_card_links(
        &self,
        origin: &str,
        file: &str,
        text: &str,
    ) -> Result<(String, LinkReview)> {
        let src = text.strip_prefix('\u{feff}').unwrap_or(text);
        let start = crate::note_body_start(src).ok_or("Проверьте границы свойств заметки")?;
        let body = &src[start..];
        let defined = Defined::parse(body);
        if defined.addresses.len() != defined.definitions.len() {
            return Err(
                "Проверьте сложные определения ссылок или перенесите текст без изменений".into(),
            );
        }
        let visible = references::mask_code(body);
        let mut review = LinkReview {
            index: self.card_link_index(),
            targets: BTreeSet::new(),
            changes: Vec::new(),
            unresolved: Vec::new(),
        };
        // Include the new note when testing for an otherwise invisible name collision.
        let mut next = self.clone();
        if !self.canvases.contains(file) {
            next.paths.insert(file.into());
        }
        let prefix = text.len() - body.len();
        let mut output = text[..prefix].to_owned();
        let mut cursor = 0;
        let addresses = defined.merge(body, &visible, true);
        let mut updated = std::collections::BTreeMap::new();
        for (range, pos, raw) in addresses.iter().cloned() {
            let path = references::path_part(raw);
            let local_fragment =
                path.is_empty() && raw.starts_with('#') && self.paths.contains(origin);
            if (path.is_empty() && !local_fragment) || path.contains(':') || path.starts_with('/') {
                continue;
            }
            let wiki = body[range].starts_with("[[");
            let (target, asset) = if local_fragment {
                (origin.to_owned(), false)
            } else {
                match (
                    self.link_targets(origin, path).as_slice(),
                    self.attachment_target(origin, path),
                ) {
                    ([one], None) => (one.clone(), false),
                    ([], Some(Ok(one))) => (one, true),
                    _ => {
                        review.unresolved.push(path.to_owned());
                        continue;
                    }
                }
            };
            let same = if asset {
                next.attachment_target(file, path) == Some(Ok(target.clone()))
                    && next.resolve(file, path).is_none()
            } else {
                next.attachment_target(file, path).is_none()
                    && next.link_targets(file, path) == [target.as_str()]
            };
            // Markdown needs an actual relative path even when a vault-wide
            // fallback would happen to locate the same basename.
            let relative = !wiki || path.starts_with('.');
            if same
                && (!relative
                    || rename::relative(origin, &target) == rename::relative(file, &target))
            {
                continue;
            }
            if target.contains(['#', '|', '[', ']', '<', '>', '\\'])
                || target.chars().any(char::is_control)
            {
                review
                    .unresolved
                    .push(if local_fragment { raw } else { path }.to_owned());
                continue;
            }
            let Ok(new) = composer::address_for(&next, file, &target, path, wiki, asset) else {
                review
                    .unresolved
                    .push(if local_fragment { raw } else { path }.to_owned());
                continue;
            };
            if new == path {
                continue;
            }
            if pos < cursor || body.get(pos..pos + path.len()) != Some(path) {
                return Err("Не удалось проверить границы ссылки".into());
            }
            output.push_str(&body[cursor..pos]);
            updated.insert(pos, review.changes.len());
            output.push_str(&new);
            cursor = pos + path.len();
            review.targets.insert(target);
            review.changes.push((path.to_owned(), new));
            if output.len() > LIMIT {
                return Err("Заметка после обновления ссылок превышает 8 МиБ".into());
            }
        }
        output.push_str(&body[cursor..]);
        if output.len() > LIMIT {
            return Err("Заметка после обновления ссылок превышает 8 МиБ".into());
        }
        if !updated.is_empty() {
            // Validate every address in sequence, including untouched links,
            // fragments, aliases and destinations of nested images.
            let after = &output[prefix..];
            let parsed = Defined::parse(after);
            let links = parsed.merge(after, &references::mask_code(after), true);
            let invalid = "После изменения путей изменилась разметка ссылок. Проверьте карточку";
            if parsed.definitions.len() != defined.definitions.len()
                || addresses.len() != links.len()
            {
                return Err(invalid.into());
            }
            let mut delta = 0isize;
            for ((before_range, pos, raw), (after_range, at, actual)) in
                addresses.into_iter().zip(links)
            {
                if pos.checked_add_signed(delta) != Some(at)
                    || body[before_range].starts_with("[[") != after[after_range].starts_with("[[")
                {
                    return Err(invalid.into());
                }
                if let Some(&i) = updated.get(&pos) {
                    let (old, new) = &review.changes[i];
                    if references::path_part(actual) != new
                        || actual.strip_prefix(new) != raw.strip_prefix(old)
                    {
                        return Err(invalid.into());
                    }
                    delta += new.len() as isize - old.len() as isize;
                } else if raw != actual {
                    return Err(invalid.into());
                }
            }
        }
        Ok((output, review))
    }
}

fn describe_links(token: &mut String, links: &Option<LinkReview>) {
    if let Some(review) = links {
        use std::fmt::Write;
        let _ = write!(
            token,
            "\nИзменено ссылок · {} · Требуют проверки · {}",
            review.changes.len(),
            review.unresolved.len()
        );
        for (before, after) in &review.changes {
            let _ = write!(token, "\n{before:?} → {after:?}");
        }
        for path in &review.unresolved {
            let _ = write!(token, "\nОставлено без изменений · {path:?}");
        }
    }
}

impl Vault {
    fn check_card_links(&self, links: &Option<LinkReview>) -> Result<()> {
        if let Some(review) = links {
            if review.index != self.card_link_index() {
                return Err("Список файлов изменился. Обновите предпросмотр ссылок".into());
            }
            for path in &review.targets {
                self.canonical_file(path)?;
            }
        }

        Ok(())
    }
}

pub(super) struct InlineNote {
    path: String,
    revision: String,
    part: String,
    lines: Option<(usize, usize)>,
    definitions: Vec<dependencies::Copied>,
    links: Option<LinkReview>,
}

impl CardPlan {
    pub fn copied_definitions(&self) -> usize {
        self.inline.as_ref().map_or(0, |n| n.definitions.len())
    }

    pub fn inline_source(&self) -> Option<Value> {
        let n = self.inline.as_ref()?;
        Some(
            serde_json::json!({"path": n.path, "revision": n.revision, "subpath":n.part,
            "firstLine":n.lines.map(|r| r.0), "lastLine":n.lines.map(|r| r.1), "keepsFile":true,"definitions":n.definitions}),
        )
    }

    pub(super) fn check_inline_source(&self, v: &Vault) -> Result<Option<fs::File>> {
        if let Some(n) = &self.inline {
            v.check_card_links(&n.links)?;
            if !v.paths.contains(&n.path) {
                return Err("Исходная заметка недоступна".into());
            }
            let held = v.pin_canvas_input(&n.path)?;
            let bytes = fragment::read_note_bytes(&held)?;
            if v.revision(&n.path, &bytes) != n.revision {
                return Err("Исходная заметка изменилась. Обновите предпросмотр".into());
            }
            return Ok(Some(held));
        }
        Ok(None)
    }
}

impl Vault {
    /// Copy the saved source only. The original note is never a write target.
    pub fn plan_inline_note(&self, draft: &TargetDraft, update_links: bool) -> Result<CardPlan> {
        let (path, rev, index) = draft.source();
        let file = draft.value();
        let part = draft.subpath();
        if !draft.file() || !self.paths.contains(file) {
            return Err("Выберите карточку существующей заметки Markdown".into());
        }
        let raw = self.read_canvas_revision(path, rev)?;
        let (cursor, mut expected) = Cursor::parse(&raw, "nodes", HashSet::from([index]))?;
        let node = expected["nodes"].get_mut(index).ok_or("Нет карточки")?;
        if node["type"] != "file"
            || node["id"] != draft.id()
            || node["file"] != file
            || node.get("text").is_some()
            || node
                .get("subpath")
                .is_some_and(|v| v.as_str() != Some(part))
        {
            return Err("Проверьте исходную ссылку и поля карточки".into());
        }
        self.check_card_fragment(file, part)?;
        let bytes = fragment::note_bytes(self, file)?;
        let revision = self.revision(file, &bytes);
        let source = String::from_utf8(bytes).map_err(err)?;
        let note = Self::decode_note(file, &source, revision.clone())?;
        let mut definitions = Vec::new();
        let (text, lines) = if part.is_empty() {
            (source, None)
        } else {
            let rows =
                crate::resolve_fragment(&note.text, part).into_range(crate::UiLanguage::Ru)?;
            let text = if update_links {
                let (excerpt, copied) = dependencies::excerpt(&note.text, rows.clone())?;
                definitions = copied;
                if note.crlf {
                    excerpt.replace('\n', "\r\n")
                } else {
                    excerpt
                }
            } else {
                // Literal copies never pull in definitions outside the requested rows.
                source
                    .strip_prefix('\u{feff}')
                    .unwrap_or(&source)
                    .split_inclusive('\n')
                    .skip(rows.start)
                    .take(rows.len())
                    .collect()
            };
            if text.is_empty() {
                return Err("Пустой фрагмент заметки".into());
            }
            (text, Some((rows.start + 1, rows.end)))
        };
        let (text, links) = if update_links {
            let (output, review) = self.rebase_card_links(file, path, &text)?;
            (output, Some(review))
        } else {
            (text, None)
        };
        let encoded = serde_json::to_string(&text).map_err(err)?;
        let span = |key: &str| {
            cursor
                .spans
                .get(&(index, key.into()))
                .cloned()
                .ok_or("Нет поля карточки")
        };
        let mut edits = vec![
            (span("type")?, "\"text\"".into()),
            (
                cursor.content_key.clone().ok_or("Нет ключа пути")?,
                "\"text\"".into(),
            ),
            (span("file")?, encoded.clone()),
        ];
        let fields = node.as_object_mut().ok_or("Нет объекта карточки")?;
        if fields.remove("subpath").is_some() {
            cursor.remove_members(&mut edits)?;
        }
        fields.remove("file");
        fields.insert("type".into(), Value::String("text".into()));
        fields.insert("text".into(), Value::String(text));
        let location = lines
            .map(|(a, b)| format!(" · Строки {a}–{b}"))
            .unwrap_or_default();
        let mut token = format!(
            "Сохранённая версия · {file:?}{location}\nИсходный файл останется на месте. Карточка станет независимой копией.\nТекст в JSON · {encoded}"
        );
        for def in &definitions {
            use std::fmt::Write;
            let name = if def.kind == "link" {
                "Определение ссылки"
            } else {
                "Сноска"
            };
            let _ = write!(
                token,
                "\n{name} · добавлены строки {}–{}",
                def.first_line, def.last_line
            );
        }
        describe_links(&mut token, &links);
        let mut plan = cursor.finish(path, rev, edits, expected, token)?;
        plan.inline = Some(Box::new(InlineNote {
            path: file.into(),
            revision,
            part: part.into(),
            lines,
            definitions,
            links,
        }));
        plan.targets
            .push(crate::CanvasMatch::Node(draft.id().into()));
        Ok(plan)
    }
}
