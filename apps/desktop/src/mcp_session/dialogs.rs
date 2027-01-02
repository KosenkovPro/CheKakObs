//! Discover the main desk's active dialogs without exporting input values.
//! Tool names describe where to read availability, not permission to dispatch.
use super::*;
use crate::{picker::Mode, proposal::Review};

impl Desk {
    pub(super) fn dialog_routes(&self) -> Vec<Value> {
        let mut rows = Vec::new();
        let mut add = |kind: &str, read: Option<&str>, controls: &[&str], pending: bool| {
            rows.push(json!({"kind":kind,"read":read,"controls":controls,"pending":pending}));
        };
        if self.opening_vault.is_some() {
            add(
                "openingVault",
                Some("desktop_new_vault"),
                &["desktop_new_vault_control"],
                true,
            );
        }
        if let Some(form) = &self.new_vault {
            add(
                "creatingVault",
                Some("desktop_new_vault"),
                &["desktop_new_vault_control"],
                form.creating,
            );
        }
        if self.move_progress.is_some() {
            add("movingFiles", None, &[], true);
        }
        if self.recovery_in_progress() {
            add("recoveryInProgress", Some("desktop_recovery"), &[], true);
        }
        if self.preferences_pending || self.preferences_window.is_some() {
            add(
                "preferences",
                Some("desktop_preferences"),
                &["desktop_preferences_control"],
                self.preferences_pending,
            );
        }
        if self.review.is_some() {
            add(
                "conflict",
                Some("desktop_conflicts"),
                &["desktop_conflict_control"],
                false,
            );
        }
        if self.deleting.is_some() {
            add(
                "delete",
                Some("desktop_recovery"),
                &["desktop_recovery_control"],
                false,
            );
        }
        if self.trash.is_some() {
            add(
                "trash",
                Some("desktop_recovery"),
                &["desktop_recovery_control"],
                false,
            );
        }
        if self.drafts.is_some() {
            add(
                "drafts",
                Some("desktop_recovery"),
                &["desktop_recovery_control"],
                false,
            );
        }
        if self.history_blocks_dialogs() {
            add(
                "history",
                Some("desktop_recovery"),
                &["desktop_recovery_control"],
                false,
            );
        }
        if self.rename.is_some() {
            add(
                "rename",
                Some("desktop_rename"),
                &["desktop_rename_control"],
                false,
            );
        }
        if self.mark_edit.is_some() {
            add(
                "bookmark",
                Some("desktop_bookmarks"),
                &["desktop_bookmark_control"],
                false,
            );
        }
        if self.manager.is_some() {
            add(
                "layouts",
                Some("desktop_layouts"),
                &["desktop_layout_control"],
                false,
            );
        }
        if self.clip.is_some() {
            add(
                "webClip",
                Some("desktop_clip"),
                &["desktop_clip_control"],
                false,
            );
        }
        if let Some(panel) = &self.pairing {
            add(
                "sync",
                Some("desktop_pair"),
                &["desktop_pair_control"],
                panel.busy,
            );
        }
        if let Some(panel) = &self.publish {
            add(
                "publication",
                Some("desktop_publish"),
                &["desktop_publish_control"],
                panel.busy,
            );
        }
        if self.slides.is_some() {
            add(
                "slides",
                Some("desktop_slides"),
                &["desktop_slide_control"],
                false,
            );
        }
        match &self.proposal {
            Some(Review::Uri(_)) => add(
                "uriReview",
                Some("desktop_uri_review"),
                &["desktop_uri_control"],
                false,
            ),
            Some(Review::Edit(edit)) if edit.direct() => add(
                "editReview",
                Some("desktop_proposal"),
                &["desktop_dismiss_proposal"],
                false,
            ),
            Some(Review::Edit(_)) => add("clipboardReview", Some("desktop_proposal"), &[], false),
            None => (),
        }
        if let Some(p) = &self.picker {
            let basic: &[&str] = &["desktop_filter", "desktop_choose", "desktop_dismiss"];
            let (kind, read, controls): (&str, &str, &[&str]) = match &p.mode {
                Mode::Daily(..) => ("calendar", "desktop_picker", basic),
                Mode::GoTo(_) => ("goTo", "desktop_picker", basic),
                Mode::Property(_) => (
                    "property",
                    "desktop_property_form",
                    &["desktop_property_form_control"],
                ),
                Mode::PropertyList(_) => (
                    "propertyList",
                    "desktop_property_list",
                    &["desktop_property_list_control"],
                ),
                Mode::Destination { .. } => ("destination", "desktop_picker", basic),
                Mode::NewNote => (
                    "newNote",
                    "desktop_picker",
                    &["desktop_filter", "desktop_create", "desktop_dismiss"],
                ),
                Mode::NewFolder => (
                    "newFolder",
                    "desktop_picker",
                    &["desktop_filter", "desktop_create", "desktop_dismiss"],
                ),
                Mode::NewCanvas => (
                    "newCanvas",
                    "desktop_picker",
                    &["desktop_filter", "desktop_create", "desktop_dismiss"],
                ),
                Mode::Base { .. } => (
                    "newBase",
                    "desktop_picker",
                    &["desktop_filter", "desktop_create", "desktop_dismiss"],
                ),
                Mode::FileMenu(_) => ("fileMenu", "desktop_picker", basic),
                Mode::GraphSources(_) => ("graphSources", "desktop_picker", basic),
                Mode::Web => ("web", "desktop_picker", basic),
                Mode::Palette => ("palette", "desktop_picker", basic),
                Mode::OpenTabs(true) => ("recentTabs", "desktop_picker", basic),
                Mode::OpenTabs(false) => ("openTabs", "desktop_picker", basic),
                Mode::Slash(_) => ("slash", "desktop_picker", basic),
                Mode::Quick => (
                    "quick",
                    "desktop_quick",
                    &["desktop_quick_control", "desktop_dismiss"],
                ),
                Mode::Compose(_) => (
                    "composition",
                    "desktop_composition",
                    &["desktop_composition_control"],
                ),
                Mode::Links { .. } => ("links", "desktop_picker", basic),
                Mode::Templates { .. } if p.template.is_some() => (
                    "templateReview",
                    "desktop_picker",
                    &[
                        "desktop_template_back",
                        "desktop_confirm_template",
                        "desktop_dismiss",
                    ],
                ),
                Mode::Templates { .. } => (
                    "templates",
                    "desktop_picker",
                    &[
                        "desktop_filter",
                        "desktop_preview_template",
                        "desktop_dismiss",
                    ],
                ),
            };
            add(kind, Some(read), controls, p.pending);
        }
        rows
    }
}
