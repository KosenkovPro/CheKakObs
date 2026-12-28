use super::palette::Target;
use super::*;
use gpui_component::input::Rope;

// Selecting a window updates the desk first. Its linked editor and reading
// surface are synchronized on the next render, before we can focus a picker.
pub(super) struct Pending {
    target: Target,
    source: EntityId,
    visit: Option<u64>,
    text: Rope,
    choice: crate::navigation::BlockQuery,
}

impl Pending {
    pub(super) fn capture(
        d: &Desk,
        h: AnyWindowHandle,
        source: EntityId,
        choice: crate::navigation::BlockQuery,
        cx: &App,
    ) -> vault::Result<Self> {
        let changed = d
            .appearance
            .language
            .text("Вкладка изменилась", "Tab changed");
        let target = Target::current(d, h).ok_or(changed)?;
        let (tab, visit) = target.note(d, h).ok_or(changed)?;
        let writer = tab.e.read(cx);
        if tab.e.entity_id() != source || tab.opening || writer.is_composing() {
            return Err(changed.into());
        }
        Ok(Self {
            target,
            source,
            visit,
            text: writer.text().clone(),
            choice,
        })
    }
}

impl Desk {
    pub(super) fn queue_block_choice(
        &self,
        h: AnyWindowHandle,
        source: EntityId,
        choice: crate::navigation::BlockQuery,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let pending = Pending::capture(self, h, source, choice, cx)?;
        h.update(cx, |_, w, cx| {
            let view = Root::read(w, cx)
                .view()
                .clone()
                .downcast::<Popout>()
                .map_err(|_| "Окно закрыто")?;
            view.update(cx, |p, cx| {
                p.block_choice = Some(pending);
                cx.notify();
            });
            Ok(())
        })
        .map_err(|_| "Окно закрыто")?
    }
}

impl Popout {
    pub(super) fn resume_block_choice(
        &mut self,
        parent: &Entity<Desk>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.block_choice.take() else {
            return;
        };
        let d = parent.read(cx);
        let h = w.window_handle();
        let target = pending.target;
        if Target::current(d, h) != Some(target) {
            return;
        }
        let Some((tab, visit)) = target.note(d, h) else {
            return;
        };
        if visit != pending.visit || tab.e.entity_id() != pending.source {
            return;
        }
        let Some(editor) = target.navigation_editor(d, h, cx) else {
            return;
        };
        if tab.opening
            || tab.e.read(cx).is_composing()
            || editor.read(cx).is_composing()
            || !ropey::extra::esoterica::ropes_are_instances(tab.e.read(cx).text(), &pending.text)
            || (visit.is_some() && editor.read(cx).text() != &pending.text)
        {
            self.format_error = Some(
                d.appearance
                    .language
                    .text(
                        "Заметка изменилась. Повторите переход",
                        "Note changed. Follow the link again",
                    )
                    .into(),
            );
            return;
        }
        if self.palette.is_some()
            || self.blank.quick.is_some()
            || self.link_choice.is_some()
            || self.field_sheet.is_some()
            || self.picture.is_some()
            || self.search.input.read(cx).is_composing()
            || d.mcp_dialog_open()
        {
            self.format_error = Some(pending.choice.message);
            return;
        }
        self.format_error = None;
        self.open_block_choice(target, &editor, pending.choice.query, w, cx);
    }
}
