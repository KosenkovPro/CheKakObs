use super::*;
use crate::composer::{Changes, ReviewAction};

pub(super) fn pair(
    plan: &vault::RenamePlan,
    file: usize,
) -> Option<(&str, Option<&str>, Option<&str>)> {
    let (path, a, b) = plan.link_change(file)?;
    Some((path, Some(a), Some(b)))
}

pub(super) fn total(plan: &vault::RenamePlan) -> usize {
    plan.warnings().len()
        + plan.document_links().len()
        + plan.batch_moves().len()
        + plan.files().len()
        + plan.details().len()
        + plan.name_matches().len()
}

impl Desk {
    pub(super) fn show_rename_versions(
        &mut self,
        file: usize,
        page: usize,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let r = self.rename.as_mut().ok_or("Rename closed")?;
        let plan = r.plan.as_ref().ok_or("No rename plan")?;
        let (_, a, b) = plan.link_change(file).ok_or("Unknown file")?;
        if page >= a.len().max(b.len()).div_ceil(composer::PART).max(1) {
            return Err("Unknown comparison page");
        }
        r.versions = Some((file, page));
        r.changes = None;
        r.review_page =
            (plan.warnings().len() + plan.document_links().len() + plan.batch_moves().len() + file)
                / PAGE;
        cx.notify();
        Ok(())
    }

    pub(super) fn show_rename_change(
        &mut self,
        file: Option<usize>,
        change: usize,
        page: usize,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let r = self.rename.as_mut().ok_or("Rename closed")?;
        let plan = r.plan.as_ref().ok_or("No rename plan")?;
        if let Some(file) = file {
            Changes::show(
                &mut r.changes,
                pair(plan, file),
                file,
                change,
                page,
                |desk| desk.rename.as_mut()?.changes.as_mut(),
                cx,
            )?;
            r.review_page = (plan.warnings().len()
                + plan.document_links().len()
                + plan.batch_moves().len()
                + file)
                / PAGE;
        } else {
            if page >= total(plan).div_ceil(PAGE).max(1) {
                return Err("Unknown summary page");
            }
            r.changes = None;
            r.review_page = page;
        }
        r.versions = None;
        cx.notify();
        Ok(())
    }

    pub(crate) fn turn_rename_page(&mut self, forward: bool, files: bool, cx: &mut Context<Self>) {
        let Some(r) = &mut self.rename else { return };
        let Some(plan) = &r.plan else { return };
        if files {
            let count = plan.files().len();
            let next = match r
                .changes
                .as_ref()
                .map(|c| c.file)
                .or(r.versions.map(|v| v.0))
            {
                Some(i) if forward => (i + 1 < count).then_some(i + 1),
                Some(i) => i.checked_sub(1),
                None if forward => (count > 0).then_some(0),
                None => count.checked_sub(1),
            };
            if let Some(i) = next {
                if r.versions.is_some() {
                    let _ = self.show_rename_versions(i, 0, cx);
                } else {
                    let _ = self.show_rename_change(Some(i), 0, 0, cx);
                }
            }
        } else {
            if let Some((file, page)) = r.versions {
                let next = if forward {
                    page + 1
                } else {
                    page.saturating_sub(1)
                };
                let _ = self.show_rename_versions(file, next, cx);
                return;
            }
            if let Some(changes) = &mut r.changes {
                changes.turn(forward);
            } else if forward {
                r.review_page = (r.review_page + 1).min(total(plan).saturating_sub(1) / PAGE);
            } else {
                r.review_page = r.review_page.saturating_sub(1);
            }
            cx.notify();
        }
    }

    pub(super) fn rename_review_button(
        &self,
        r: &Rename,
        id: impl Into<ElementId>,
        label: String,
        action: ReviewAction,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let identity = (r.input.entity_id(), r.plan_generation);
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label.clone())
            .text_sm()
            .text_color(self.accent())
            .cursor_pointer()
            .py_1()
            .hover(|d| d.underline())
            .child(label)
            .on_click(cx.listener(move |desk, _, _, cx| {
                let Some(r) = desk.rename.as_ref().filter(|r| {
                    (r.input.entity_id(), r.plan_generation) == identity
                        && r.plan.is_some()
                        && !r.input.read(cx).is_composing()
                }) else {
                    return;
                };
                let (file, index, page) = match action {
                    ReviewAction::Part(file, page) => {
                        let _ = desk.show_rename_versions(file, page, cx);
                        return;
                    }
                    ReviewAction::Summary => (None, 0, r.review_page),
                    ReviewAction::Open(file) => (Some(file), 0, 0),
                    ReviewAction::Region(file, index, page) => (Some(file), index, page),
                    _ => return,
                };
                let _ = desk.show_rename_change(file, index, page, cx);
            }))
    }
}
