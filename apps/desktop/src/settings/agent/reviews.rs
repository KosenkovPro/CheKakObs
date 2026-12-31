use super::*;
use hotkeys::import::Plan as Keys;

pub(super) enum Pending {
    Journal(Entity<Preferences>, usize, Box<vault::Journal>),
    Font(font_picker::Choice),
    Shortcut(Entity<Preferences>, Box<super::capture::Edit>),
    Import(Entity<Preferences>, &'static str, Box<Commit>),
}

pub(super) enum Commit {
    Setting(Setting, usize),
    Types(type_import::Plan),
    Bookmarks(bookmark_import::Plan),
    Ribbon(ribbon_import::Plan),
    Sidebars(sidebar_import::Plan),
    Keys(String, Keys),
}

impl Commit {
    pub(super) fn apply(
        self,
        desk: &mut Desk,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Result<usize, &'static str> {
        match self {
            Self::Setting(change, count) => {
                desk.change_setting(change, w, cx)
                    .map_err(|_| "Import rejected. Check current settings and active operations")?;
                Ok(count)
            }
            Self::Sidebars(plan) => plan.commit(desk, w, cx),
            Self::Bookmarks(plan) => plan.commit(desk, cx),
            Self::Ribbon(plan) => plan.commit(desk, cx),
            Self::Types(plan) => {
                plan.apply(desk, cx)
                    .map_err(|_| "Property types changed or unavailable. Review again")?;
                Ok(plan.preview.count())
            }
            Self::Keys(source, plan) => plan.commit(desk, &source, cx),
        }
    }
}

const MISSING: &str = "Choose an open import from reviews";
const INVALID: &str = "Select a supported review row";
const STALE: &str = "Bindings changed. Open the import again";

impl Preferences {
    // Parse before changing the page, so rejected input leaves search and drafts intact.
    pub(super) fn open_review(
        &mut self,
        args: &Value,
        desk: &Desk,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let kind = args["kind"].as_str().ok_or(MISSING)?;
        check_parameters(
            args,
            if kind == "css" {
                &["kind", "source", "fromClipboard", "cssMode"]
            } else {
                &["kind", "source", "fromClipboard"]
            },
        )?;
        let operation = if kind == "css" {
            Some(match args["cssMode"].as_str() {
                Some("replace") => css::Operation::Replace,
                Some("merge") if !desk.appearance.theme_colors.is_empty() => css::Operation::Merge,
                Some("reset")
                    if !desk.appearance.theme_colors.is_empty()
                        || desk.appearance.css_snippets.is_some() =>
                {
                    css::Operation::Reset
                }
                _ => return Err("Use an available cssMode from cssModes"),
            })
        } else {
            None
        };
        let reset = operation == Some(css::Operation::Reset);
        let source = match (args.get("source"), args.get("fromClipboard"), reset) {
            (None, None, true) => String::new(),
            (Some(Value::String(text)), None, false) => text.clone(),
            (None, Some(Value::Bool(true)), false) => cx
                .read_from_clipboard()
                .and_then(|item| item.text())
                .ok_or("Clipboard has no text")?,
            _ => return Err("Use source or fromClipboard=true, neither for CSS reset"),
        };
        let limit = if operation.is_some() {
            512 * 1024
        } else {
            64 * 1024
        };
        if !reset && (source.is_empty() || source.len() > limit) {
            return Err("Supply nonempty text up to 64 KiB for JSON or 512 KiB for CSS");
        }
        let digest = (!reset).then(|| digest_hex(&source));
        match kind {
            "hotkeys" => {
                let plan = Keys::build(desk, &source, false, None)?;
                self.select_page(5, w, cx);
                self.shortcut_import = Some((source, plan));
            }
            "sidebars" => {
                let plan = sidebar_import::Plan::build(desk, &source, cx)?;
                self.select_page(2, w, cx);
                self.sidebar_import = Some(plan);
            }
            "bookmarks" => {
                let plan = bookmark_import::Plan::build(desk, &source)?;
                self.select_page(2, w, cx);
                self.bookmark_import = Some(plan);
            }
            "ribbon" => {
                let plan = ribbon_import::Plan::build(desk, &source)?;
                self.select_page(2, w, cx);
                self.ribbon_import = Some(plan);
            }
            "appearance" => {
                let plan = appearance_import::Plan::build(desk, &source)?;
                self.select_page(1, w, cx);
                self.appearance_import = Some(plan);
            }
            "propertyTypes" => {
                let plan = type_import::Plan::build(desk, &source)?;
                self.select_page(3, w, cx);
                self.type_import = Some(plan);
            }
            "editor" | "corePlugins" => {
                let modules = kind == "corePlugins";
                let plan = editor_import::Plan::build(desk, &source, modules)?;
                self.select_page(if modules { 6 } else { 3 }, w, cx);
                self.editor_import = Some(plan);
            }
            "css" => {
                let operation = operation.ok_or(MISSING)?;
                self.select_page(1, w, cx);
                self.begin_css_review(
                    css::Baseline::capture(desk),
                    operation,
                    (!reset).then_some(source),
                    cx,
                );
            }
            _ => return Err("Expected an import kind"),
        }
        w.activate_window();
        cx.notify();
        Ok(
            json!({"accepted":true,"page":self.page,"kind":kind,"sourceSha256":digest,"loading":kind=="css"}),
        )
    }

    pub(super) fn review_rows(
        &self,
        args: &Value,
        desk: &Desk,
    ) -> Result<Vec<Value>, &'static str> {
        let kind = args["kind"].as_str().ok_or(MISSING)?;
        let mut rows: Vec<Value> = match kind {
            "editor" | "corePlugins" => self.editor_import.as_ref().filter(|p| p.review_kind() == kind)
                .ok_or(MISSING)?.preview.items.iter().map(|item| json!({
                    "source":item.source,"setting":item.setting,"before":item.before.value(),
                    "after":item.after.as_ref().map(|v|v.value()),"selected":item.selected,
                    "selectable":item.after.as_ref().is_some_and(|v|v!=&item.before)
                })).collect(),
            "sidebars" => self.sidebar_import.as_ref().ok_or(MISSING)?.rows(),
            "bookmarks" => self.bookmark_import.as_ref().ok_or(MISSING)?.rows(),
            "ribbon" => self.ribbon_import.as_ref().ok_or(MISSING)?.rows(),
            "appearance" => self.appearance_import.as_ref().ok_or(MISSING)?.describe()["items"]
                .as_array().ok_or(MISSING)?.clone(),
            "propertyTypes" => self.type_import.as_ref().ok_or(MISSING)?.preview.0.iter().map(|item|json!({
                "name":item.name,"before":item.before,"after":item.after,"selected":item.selected,"selectable":item.selectable()
            })).collect(),
            "hotkeys" => {
                let (_,plan)=self.shortcut_import.as_ref().ok_or(MISSING)?;
                plan.rows.iter().map(|r|plan.describe_row(r,desk)).collect()
            }
            "css" => {
                let mut report=self.css_review.as_ref().ok_or(MISSING)?.describe();
                let mut rows=report["items"].as_array_mut().map(std::mem::take).unwrap_or_default();
                if let Some(issues)=report["issues"].as_array_mut(){
                    rows.extend(issues.drain(..).map(|issue|json!({"issue":issue})));
                }
                rows.insert(0,json!({"summary":report}));
                rows
            }
            _ => return Err(MISSING)
        };
        for (index, row) in rows.iter_mut().enumerate() {
            row["row"] = json!(index);
        }
        Ok(rows)
    }

    pub(super) fn edit_review(
        &mut self,
        op: &str,
        args: &Value,
        desk: &Desk,
        cx: &mut Context<Self>,
    ) -> Result<Option<Pending>, &'static str> {
        let kind = args["kind"].as_str().ok_or(MISSING)?;
        if op == "applyReview" {
            if kind == "css" {
                check_parameters(args, &["kind", "reviewed", "discardSnippets"])?;
                if self
                    .css_review
                    .as_ref()
                    .is_some_and(|p| p.discards_snippets())
                    && args["discardSnippets"] != true
                {
                    return Err(
                        "Applying this static profile removes stored snippets. Confirm discardSnippets=true",
                    );
                }
            } else {
                check_parameters(args, &["kind", "reviewed"])?;
            }
            if args["reviewed"] != true {
                return Err("Review the selected changes and confirm reviewed=true");
            }
            if kind == "editor"
                && self
                    .editor_import
                    .as_ref()
                    .is_some_and(|plan| !self.import_exclusions_ready(plan, cx))
            {
                return Err("Save your exclusion edits first or deselect userIgnoreFilters");
            }
            let (kind, commit) = self.prepare_review(kind, desk)?;
            return Ok(Some(Pending::Import(cx.entity(), kind, Box::new(commit))));
        }
        if matches!(op, "previousTypes" | "nextTypes") {
            check_parameters(args, &["kind"])?;
            if kind != "propertyTypes" {
                return Err(MISSING);
            }
            let plan = self.type_import.as_mut().ok_or(MISSING)?;
            let offset = if op == "previousTypes" {
                plan.offset.checked_sub(type_import::PAGE)
            } else {
                plan.offset.checked_add(type_import::PAGE)
            };
            plan.offset = offset
                .filter(|i| *i < plan.preview.0.len())
                .ok_or("Page unavailable")?;
            return Ok(None);
        }
        if op == "selectReviewAll" {
            check_parameters(args, &["kind", "selected"])?;
            let selected = args["selected"].as_bool().ok_or("Expected selected")?;
            match kind {
                "sidebars" => self
                    .sidebar_import
                    .as_mut()
                    .ok_or(MISSING)?
                    .select_all(selected),
                "bookmarks" => self
                    .bookmark_import
                    .as_mut()
                    .ok_or(MISSING)?
                    .select_all(selected),
                "ribbon" => self
                    .ribbon_import
                    .as_mut()
                    .ok_or(MISSING)?
                    .select_all(selected),
                "propertyTypes" => {
                    let plan = self.type_import.as_mut().ok_or(MISSING)?;
                    for row in &mut plan.preview.0 {
                        row.selected = selected && row.selectable();
                    }
                }
                "hotkeys" => {
                    let (source, plan) = self.shortcut_import.as_mut().ok_or(MISSING)?;
                    if !plan.current(desk, source) {
                        return Err(STALE);
                    }
                    let keys = plan.bulk_selection(selected);
                    *plan = Keys::mapped(
                        desk,
                        source,
                        plan.merge,
                        Some(&keys),
                        &plan.mappings,
                        &plan.omitted,
                    )?;
                }
                _ => return Err(MISSING),
            }
        } else if op == "selectReviewKey" {
            check_parameters(args, &["kind", "row", "chord", "selected"])?;
            if kind != "hotkeys" {
                return Err(MISSING);
            }
            let index = args["row"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or(INVALID)?;
            let (source, plan) = self.shortcut_import.as_mut().ok_or(MISSING)?;
            plan.select_key(
                desk,
                source,
                index,
                args["chord"].as_str().ok_or(INVALID)?,
                args["selected"].as_bool().ok_or(INVALID)?,
            )?;
        } else if op == "mapHotkey" {
            check_parameters(args, &["kind", "row", "targetId"])?;
            if kind != "hotkeys" || self.mapping_query.read(cx).is_composing() {
                return Err(MISSING);
            }
            let index = args["row"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or(INVALID)?;
            let target = args["targetId"].as_str().ok_or(INVALID)?;
            let (source, plan) = self.shortcut_import.as_mut().ok_or(MISSING)?;
            plan.assign(desk, source, index, (!target.is_empty()).then_some(target))?;
        } else if op == "mergeHotkeys" {
            check_parameters(args, &["kind", "merge"])?;
            if kind != "hotkeys" {
                return Err(MISSING);
            }
            let merge = args["merge"].as_bool().ok_or("Expected merge")?;
            let (source, plan) = self.shortcut_import.as_mut().ok_or(MISSING)?;
            if !plan.current(desk, source) {
                return Err(STALE);
            }
            *plan = Keys::mapped(
                desk,
                source,
                merge,
                Some(&plan.selected),
                &plan.mappings,
                &plan.omitted,
            )?;
        } else {
            check_parameters(args, &["kind", "row", "selected"])?;
            let index = args["row"]
                .as_u64()
                .and_then(|i| usize::try_from(i).ok())
                .ok_or(INVALID)?;
            let selected = args["selected"].as_bool().ok_or("Expected selected")?;
            match kind {
                "editor" | "corePlugins" => {
                    let plan = self
                        .editor_import
                        .as_mut()
                        .filter(|p| p.review_kind() == kind)
                        .ok_or(MISSING)?;
                    let item = plan.preview.items.get_mut(index).ok_or(INVALID)?;
                    if !item.after.as_ref().is_some_and(|v| v != &item.before) {
                        return Err(INVALID);
                    }
                    item.selected = selected;
                }
                "sidebars" => self
                    .sidebar_import
                    .as_mut()
                    .ok_or(MISSING)?
                    .set_row(index, selected)?,
                "bookmarks" => self
                    .bookmark_import
                    .as_mut()
                    .ok_or(MISSING)?
                    .set_row(index, selected)?,
                "ribbon" => self
                    .ribbon_import
                    .as_mut()
                    .ok_or(MISSING)?
                    .set_row(index, selected)?,
                "appearance" => self
                    .appearance_import
                    .as_mut()
                    .ok_or(MISSING)?
                    .set_row(index, selected)?,
                "propertyTypes" => {
                    let plan = self.type_import.as_mut().ok_or(MISSING)?;
                    plan.preview
                        .0
                        .get_mut(index)
                        .filter(|r| r.selectable())
                        .ok_or(INVALID)?
                        .selected = selected;
                    plan.offset = index / type_import::PAGE * type_import::PAGE;
                }
                "hotkeys" => {
                    let (source, plan) = self.shortcut_import.as_mut().ok_or(MISSING)?;
                    if !plan.current(desk, source) {
                        return Err(STALE);
                    }
                    let row = plan
                        .rows
                        .get(index)
                        .filter(|r| r.selectable())
                        .ok_or(INVALID)?;
                    let mut keys = plan.selected.clone();
                    if selected {
                        keys.insert(row.source.clone());
                    } else {
                        keys.remove(&row.source);
                    }
                    *plan = Keys::mapped(
                        desk,
                        source,
                        plan.merge,
                        Some(&keys),
                        &plan.mappings,
                        &plan.omitted,
                    )?;
                }
                _ => return Err(MISSING),
            }
        }
        self.error.clear();
        Ok(None)
    }

    fn prepare_review(
        &self,
        kind: &str,
        desk: &Desk,
    ) -> Result<(&'static str, Commit), &'static str> {
        match kind {
            "editor" | "corePlugins" => {
                let plan = self
                    .editor_import
                    .as_ref()
                    .filter(|p| p.review_kind() == kind && p.preview.count() > 0)
                    .ok_or(MISSING)?;
                Ok((
                    plan.review_kind(),
                    Commit::Setting(
                        Setting::ImportEditor(Box::new(plan.clone())),
                        plan.preview.count(),
                    ),
                ))
            }
            "sidebars" => {
                let plan = self
                    .sidebar_import
                    .as_ref()
                    .filter(|p| p.count() > 0)
                    .ok_or(MISSING)?;
                Ok(("sidebars", Commit::Sidebars(plan.clone())))
            }
            "bookmarks" => {
                let plan = self
                    .bookmark_import
                    .as_ref()
                    .filter(|p| p.count() > 0)
                    .ok_or(MISSING)?;
                Ok(("bookmarks", Commit::Bookmarks(plan.clone())))
            }
            "ribbon" => {
                let plan = self
                    .ribbon_import
                    .as_ref()
                    .filter(|p| p.count() > 0)
                    .ok_or(MISSING)?;
                Ok(("ribbon", Commit::Ribbon(plan.clone())))
            }
            "appearance" => {
                let plan = self
                    .appearance_import
                    .as_ref()
                    .filter(|p| p.count() > 0)
                    .ok_or(MISSING)?;
                Ok((
                    "appearance",
                    Commit::Setting(
                        Setting::ImportAppearance(Box::new(plan.clone())),
                        plan.count(),
                    ),
                ))
            }
            "css" => {
                let plan = self
                    .css_review
                    .as_ref()
                    .filter(|p| p.changed())
                    .ok_or(MISSING)?;
                Ok((
                    "css",
                    Commit::Setting(Setting::ImportColors(Box::new(plan.clone())), 1),
                ))
            }
            "propertyTypes" => {
                let plan = self
                    .type_import
                    .as_ref()
                    .filter(|p| p.preview.count() > 0)
                    .ok_or(MISSING)?;
                Ok(("propertyTypes", Commit::Types(plan.clone())))
            }
            "hotkeys" => {
                let (source, plan) = self
                    .shortcut_import
                    .as_ref()
                    .filter(|(_, p)| p.count() > 0)
                    .ok_or(MISSING)?;
                if !plan.current(desk, source) {
                    return Err(STALE);
                }
                let next = Keys::mapped(
                    desk,
                    source,
                    plan.merge,
                    Some(&plan.selected),
                    &plan.mappings,
                    &plan.omitted,
                )?;
                if next.token != plan.token {
                    return Err(STALE);
                }
                Ok(("hotkeys", Commit::Keys(source.clone(), next)))
            }
            _ => Err(MISSING),
        }
    }
}
