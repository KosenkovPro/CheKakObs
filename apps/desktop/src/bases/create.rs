use super::*;
use gpui_component::input::Rope;

pub(crate) struct InsertTarget {
    editor: EntityId,
    path: String,
    source: Rope,
    range: std::ops::Range<usize>,
}
impl Desk {
    pub(crate) fn start_base_picker(
        &mut self,
        insert: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.enabled(if insert {
            &Cmd::InsertBase
        } else {
            &Cmd::NewBase
        }) {
            return;
        }
        let note = self.tabs.get(self.active);
        let path = self.active_file_path().or_else(|| {
            note.filter(|_| !self.special_view())
                .map(|t| t.n.path.clone())
        });
        let folder = path
            .as_deref()
            .and_then(|name| name.rsplit_once('/'))
            .map(|(dir, _)| format!("{dir}/"))
            .unwrap_or_default();
        let target = if insert {
            let Some(t) = note else { return };
            let editor = t.e.read(cx);
            if editor.is_composing() || editor.selections().len() != 1 {
                self.status = "Завершите ввод и оставьте один курсор".into();
                cx.notify();
                return;
            }
            Some(Box::new(InsertTarget {
                editor: t.e.entity_id(),
                path: t.n.path.clone(),
                source: editor.text().clone(),
                range: editor.selected_range(),
            }))
        } else {
            None
        };
        self.start_picker(picker::Mode::Base { folder, target }, w, cx)
    }
    pub(crate) fn finish_base_picker(
        &mut self,
        mut path: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if path.is_empty() || path.ends_with('/') {
            return Err("Введите название базы".into());
        }
        if !path.to_ascii_lowercase().ends_with(".base") {
            path.push_str(".base")
        }
        let Some(picker::Mode::Base { target, .. }) = self.picker.as_ref().map(|p| &p.mode) else {
            return Ok(());
        };
        if !self.workspace.bases || self.move_progress.is_some() {
            return Err("Создание базы сейчас недоступно".into());
        }
        let contextual = self
            .picker
            .as_ref()
            .is_some_and(|p| p.parent_folder.is_some());
        let inserted = if let Some(target) = target {
            let changed = "Заметка или курсор изменились. Откройте команду заново";
            if !self.enabled(&Cmd::InsertBase) {
                return Err(changed.into());
            }
            let t = self.tabs.get(self.active).ok_or(changed)?;
            let e = t.e.read(cx);
            if target.path != t.n.path
                || target.editor != t.e.entity_id()
                || e.is_composing()
                || e.selections().len() != 1
                || e.selected_range() != target.range
                || !ropey::extra::esoterica::ropes_are_instances(e.text(), &target.source)
            {
                return Err(changed.into());
            }
            // Preserve any selected prose by placing the block after it.
            let at = target.range.end;
            let block = Arc::make_mut(&mut self.v).create_embedded_base(
                &path,
                &t.n,
                &e.value(),
                at,
                self.workspace.links,
            )?;
            Some((t.e.clone(), at, block))
        } else {
            Arc::make_mut(&mut self.v).create_base(&path)?;
            None
        };
        self.dismiss_picker(w, cx);
        for (i, _) in path.match_indices('/') {
            self.collapsed.remove(&path[..=i]);
        }
        self.offset = 0;
        let reveal = contextual.then(|| path.clone());
        if contextual {
            self.selection = Default::default();
        }
        if let Some((editor, at, block)) = inserted {
            editor.update(cx, |e, cx| {
                e.focus(w, cx);
                e.set_selected_range(at..at, cx);
                e.replace(block, w, cx)
            });
            self.status = if self.sync(w, cx) {
                format!("{path} · Ctrl+Z отменяет вставку ссылки")
            } else {
                format!("{path} создан · проверьте сохранение заметки")
            };
        } else {
            self.action(Cmd::Open(path), w, cx)
        }
        self.refresh_at(self.v.clone(), reveal, cx);
        Ok(())
    }
}
