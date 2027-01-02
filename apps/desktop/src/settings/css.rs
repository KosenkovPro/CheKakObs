use super::*;
mod catalog;
mod files;
mod snippets;
use crate::mcp_session::digest_hex;
use serde_json::{Value, json};
pub(crate) use snippets::snippet_report;
use theme_colors::snippets::Snippets;
use vault::theme_colors::{self, Colors, keys};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Operation {
    Replace,
    Merge,
    Reset,
    Catalog,
    Snippets,
}
impl Operation {
    fn name(self) -> &'static str {
        match self {
            Self::Replace => "replace",
            Self::Merge => "merge",
            Self::Reset => "reset",
            Self::Catalog => "catalog",
            Self::Snippets => "snippets",
        }
    }
}

#[derive(Clone)]
pub(crate) struct Review {
    pub(super) session: Arc<()>,
    pub(super) before: Colors,
    pub(super) catalog: Option<(vault::ThemeCatalog, vault::ThemeCatalog)>,
    pub(super) previous_themes: vault::ThemeCatalog,
    pub(super) previous_snippets: Option<Snippets>,
    pub(super) snippets: Option<Snippets>,
    pub(super) metrics: (Option<u8>, Option<u16>),
    pub(super) accent: String,
    pub(super) after: Colors,
    review_token: String,
    files: Vec<String>,
    stack_samples: Arc<[std::sync::OnceLock<Option<stack::CaptionImage>>; 2]>,
    operation: Operation,
    imported: usize,
    imported_styles: usize,
    skipped: usize,
    issues: Vec<theme_colors::Issue>,
}

#[derive(Clone)]
pub(crate) struct Baseline {
    themes: vault::ThemeCatalog,
    session: Arc<()>,
    colors: Colors,
    snippets: Option<Snippets>,
    metrics: (Option<u8>, Option<u16>),
    accent: String,
}

impl Baseline {
    pub(crate) fn capture(d: &Desk) -> Self {
        Self {
            session: d.vault_session.clone(),
            themes: d.appearance.themes.clone(),
            colors: d.appearance.theme_colors.clone(),
            snippets: d.appearance.css_snippets.clone(),
            metrics: (d.appearance.manual_font(), d.appearance.line_height_percent),
            accent: d.appearance.accent.clone(),
        }
    }

    pub(crate) fn current(&self, d: &Desk) -> bool {
        Arc::ptr_eq(&self.session, &d.vault_session)
            && self.metrics == (d.appearance.manual_font(), d.appearance.line_height_percent)
            && self.snippets == d.appearance.css_snippets
            && self.themes == d.appearance.themes
            && self.colors == d.appearance.theme_colors
            && self.accent == d.appearance.accent
    }
}

impl Review {
    pub(crate) fn build(
        baseline: &Baseline,
        operation: Operation,
        source: Option<&str>,
    ) -> Result<Self, &'static str> {
        Self::build_sources(baseline, operation, source.as_slice())
    }

    pub(crate) fn build_sources(
        baseline: &Baseline,
        operation: Operation,
        sources: &[&str],
    ) -> Result<Self, &'static str> {
        let parsed = match (operation, sources.is_empty()) {
            (Operation::Reset, true) => theme_colors::Import::default(),
            (Operation::Merge | Operation::Replace, false) => theme_colors::parse_sources(sources)?,
            _ => return Err("Supply CSS for merge or replace and omit it for reset"),
        };
        let fingerprint = sources
            .iter()
            .map(|s| digest_hex(s))
            .collect::<Vec<_>>()
            .join("/");
        Self::resolved(baseline, operation, parsed, fingerprint, None)
    }

    fn resolved(
        baseline: &Baseline,
        operation: Operation,
        parsed: theme_colors::Import,
        fingerprint: String,
        snippets: Option<Snippets>,
    ) -> Result<Self, &'static str> {
        let imported = parsed.colors.light.len() + parsed.colors.dark.len();
        let imported_styles = parsed.colors.font_count(true)
            + parsed.colors.font_count(false)
            + parsed.colors.light_tasks.count()
            + parsed.colors.dark_tasks.count()
            + parsed.colors.light_callouts.count()
            + parsed.colors.dark_callouts.count();
        let mut after = parsed.colors;
        if operation == Operation::Merge
            || (operation == Operation::Replace && imported == 0 && imported_styles == 0)
        {
            after = baseline.colors.clone().overlay(after);
        }
        if after.selector_count() > theme_colors::CALLOUT_LIMIT {
            return Err("Too many callout selectors (maximum 64)");
        }
        // An empty or redundant import must never erase the editable set.
        let snippets = if after == baseline.colors
            && matches!(operation, Operation::Replace | Operation::Merge)
        {
            baseline.snippets.clone()
        } else {
            snippets
        };
        // The review is immutable. Compute its fingerprint once on the worker,
        // never on each GPUI frame while the preview is open.
        let review_token = digest_hex(&format!(
            "theme-css/{}/{:p}/{:?}/{:?}/{:?}/{:?}",
            operation.name(),
            Arc::as_ptr(&baseline.session),
            (
                fingerprint,
                &baseline.themes,
                baseline.snippets.as_ref().map(Snippets::revision),
                snippets.as_ref().map(Snippets::revision)
            ),
            baseline.colors,
            (baseline.accent.as_str(), baseline.metrics),
            after
        ));
        Ok(Self {
            session: baseline.session.clone(),
            before: baseline.colors.clone(),
            catalog: None,
            previous_themes: baseline.themes.clone(),
            previous_snippets: baseline.snippets.clone(),
            snippets,
            metrics: baseline.metrics,
            accent: baseline.accent.clone(),
            after,
            operation,
            imported,
            imported_styles,
            review_token,
            files: Vec::new(),
            stack_samples: Default::default(),
            skipped: parsed.skipped_rules,
            issues: parsed.issues,
        })
    }
    pub(crate) fn token(&self) -> String {
        self.review_token.clone()
    }
    fn empty_import(&self) -> bool {
        !matches!(
            self.operation,
            Operation::Reset | Operation::Snippets | Operation::Catalog
        ) && self.imported == 0
            && self.imported_styles == 0
    }
    pub(crate) fn changed(&self) -> bool {
        !self.empty_import()
            && (self.before != self.after
                || self.previous_snippets != self.snippets
                || self.catalog.as_ref().is_some_and(|(a, b)| a != b))
    }
    pub(crate) fn status_preview(&self) -> Value {
        let describe = |colors: &Colors| {
            json!({
                "light":crate::status::BarStyle::new(colors, true).describe(),
                "dark":crate::status::BarStyle::new(colors, false).describe()
            })
        };
        json!({"before":describe(&self.before),"after":describe(&self.after)})
    }

    pub(crate) fn tree_preview(&self) -> Value {
        let resolve = |colors: &Colors| {
            let mut a = vault::Appearance {
                accent: self.accent.clone(),
                theme_colors: colors.clone(),
                light: true,
                ..Default::default()
            };
            let describe = |a: &vault::Appearance| {
                let mut tree = crate::tree_style::Style::from_appearance(a).describe();
                tree["tabLabels"] = a.theme_colors.tasks(a.light).sidebar_labels().into();
                tree["graph"] = crate::graph::style::Style::resolve(a).describe();
                tree["search"] = crate::search_panel::Style::resolve(a).describe();
                tree["ribbon"] = crate::ribbon::Style::resolve(a).describe();
                tree["vaultProfile"] =
                    crate::vault_menu::Profile::from_appearance(a).describe(true);
                tree
            };
            let light = describe(&a);
            a.light = false;
            let dark = describe(&a);
            json!({"light":light, "dark":dark})
        };
        json!({"before":resolve(&self.before), "after":resolve(&self.after)})
    }

    pub(crate) fn describe(&self) -> Value {
        let mut rows = Vec::new();
        for light in [true, false] {
            let font = |colors: &Colors| {
                self.metrics
                    .0
                    .or_else(|| colors.tasks(light).text_size())
                    .unwrap_or(16)
            };
            for (index, key) in theme_colors::FONT_KEYS.into_iter().enumerate() {
                let family = crate::fonts::Family::ALL.get(index).copied();
                let old = self.before.font_css(light, key);
                let new = self.after.font_css(light, key);
                if old.is_some() || new.is_some() {
                    rows.push(json!({"mode":if light{"light"}else{"dark"},"variable":key,
                        "before":old,"after":new, "slot":family.map_or(key, crate::fonts::Family::key),
                        "beforeFamilies":crate::fonts::theme_names(&self.before, light, key),
                        "afterFamilies":crate::fonts::theme_names(&self.after, light, key)}));
                }
            }
            for key in theme_colors::TASK_KEYS {
                let old = self.before.tasks(light).css(key);
                let new = self.after.tasks(light).css(key);
                if old.is_some() || new.is_some() {
                    let mut row = json!({"mode":if light{"light"}else{"dark"},"variable":key,"before":old,"after":new});
                    if theme_colors::FONT_WEIGHTS.contains(&key) {
                        let weights = |colors: &Colors| {
                            let style = colors.tasks(light);
                            let body = style.body_weight();
                            let headers = (1..=6).map(|level| {
                                let weight = style.heading_weight(level).unwrap_or_else(||style.semibold_weight());
                                json!({"level":level, "weight":weight, "strong":style.strong_weight(weight)})
                            }).collect::<Vec<_>>();
                            json!({"body":body, "strong":style.strong_weight(body), "headings":headers})
                        };
                        row["beforeWeights"] = weights(&self.before);
                        row["afterWeights"] = weights(&self.after);
                    }
                    if key == "--font-text-size" {
                        row["manualPx"] = json!(self.metrics.0);
                        row["beforePx"] = json!(font(&self.before));
                        row["afterPx"] = json!(font(&self.after));
                    }
                    if theme_colors::STACK_KEYS.contains(&key) {
                        row["beforeStack"] = json!(self.before.tasks(light).stack_metrics());
                        row["afterStack"] = json!(self.after.tasks(light).stack_metrics());
                    }
                    if theme_colors::TAB_KEYS.contains(&key) {
                        row["beforeTabs"] = json!(self.before.tasks(light).tab_metrics());
                        row["afterTabs"] = json!(self.after.tasks(light).tab_metrics());
                    }
                    if matches!(
                        key,
                        "--file-line-width" | "--file-margins" | "--file-folding-offset"
                    ) || key.starts_with("--file-header-")
                    {
                        let metrics = |colors: &Colors| {
                            let style = colors.tasks(light);
                            let (size, weight, justify) = style.file_header();
                            let size_px = font(colors);
                            json!({"border":style.css("--file-header-border"),"borderWidthPx":style.file_header_border().map(|b| b.0),"foldingOffsetPx":style.folding_offset(f32::from(size_px)),"marginsPx":style.file_margins(size_px),"widthPx":style.file_width(size_px),"widthCss":style.css("--file-line-width"),"widthFraction":style.file_width_fraction(),"widthNeedsPane":style.file_width_needs_pane(),"widthUsesZero":style.file_width_uses_zero(),"sizePx":size,"weight":weight,"justify":justify})
                        };
                        row["beforeFile"] = metrics(&self.before);
                        row["afterFile"] = metrics(&self.after);
                    }
                    if theme_colors::TITLE_KEYS.contains(&key) {
                        row["beforeTitle"] =
                            json!(self.before.tasks(light).inline_title(font(&self.before)));
                        row["afterTitle"] =
                            json!(self.after.tasks(light).inline_title(font(&self.after)));
                    }
                    if let Some(i) = theme_colors::HEADING_SIZES
                        .iter()
                        .position(|k| *k == key)
                        .or_else(|| theme_colors::HEADING_HEIGHTS.iter().position(|k| *k == key))
                    {
                        let level = i + 1;
                        let resolve = |colors: &Colors| {
                            let style = colors.tasks(light);
                            let em = f32::from(font(colors));
                            let reading = style
                                .heading_size(level, em)
                                .unwrap_or(em * crate::reading::lists::heading_scale(level));
                            let ratio = style.heading_line_height(level, reading);
                            json!({"readingPx":reading,
                                "headingLineHeight":ratio,
                                "headingLineHeightPx":ratio.map(|value| value * reading),
                                "editorLineHeightPx":crate::reading::lists::editor_heading_height(style, level, em),
                                "editorPercent":crate::reading::lists::editor_scale(style, level, em)})
                        };
                        row["fontSize"] = json!(font(&self.after));
                        row["beforeSize"] = resolve(&self.before);
                        row["afterSize"] = resolve(&self.after);
                    }
                    if key.starts_with("--blockquote-") {
                        let resolve = |theme: &Colors| {
                            let (width, italic) =
                                theme.tasks(light).blockquote(f32::from(font(theme)));
                            json!({"borderWidthPx":width, "italic":italic})
                        };
                        row["beforeBlockquote"] = resolve(&self.before);
                        row["afterBlockquote"] = resolve(&self.after);
                    }
                    if key == theme_colors::LINE_HEIGHT {
                        let manual = self.metrics.1;
                        let effective = |colors: &Colors| {
                            manual.map(f32::from).or_else(|| {
                                colors
                                    .tasks(light)
                                    .line_height(font(colors))
                                    .map(|ratio| (ratio * 10000.).round() / 100.)
                            })
                        };
                        row["fontSize"] = json!(font(&self.after));
                        row["manualPercent"] = json!(manual);
                        row["beforePercent"] = json!(effective(&self.before));
                        row["afterPercent"] = json!(effective(&self.after));
                    }
                    rows.push(row);
                }
            }
            for key in self.before.callout_style_keys(&self.after) {
                let old = self.before.callout_styles(light).css(key);
                let new = self.after.callout_styles(light).css(key);
                if old.is_some() || new.is_some() {
                    let mut row = json!({"mode":if light{"light"}else{"dark"},"variable":key,"before":old,"after":new});
                    if key.ends_with(theme_colors::ICON) {
                        row["beforeIcon"] = json!(
                            self.before
                                .callout_styles(light)
                                .icon_rule(key)
                                .as_ref()
                                .map(|i| i.name())
                        );
                        row["afterIcon"] = json!(
                            self.after
                                .callout_styles(light)
                                .icon_rule(key)
                                .as_ref()
                                .map(|i| i.name())
                        );
                    }
                    rows.push(row);
                }
            }
            for key in self.before.review_keys(&self.after) {
                let old = self.before.get(light, key);
                let new = self.after.get(light, key);
                if old.is_none() && new.is_none() {
                    continue;
                }
                let hex = |c: u32| format!("#{c:08x}");
                rows.push(json!({"mode":if light{"light"}else{"dark"},"variable":key,"before":old.map(hex),"after":new.map(hex)}));
            }
        }
        let unresolved_styles = self
            .issues
            .iter()
            .filter(|i| {
                theme_colors::TASK_KEYS.contains(&i.variable.as_str())
                    || theme_colors::FONT_KEYS.contains(&i.variable.as_str())
                    || theme_colors::callout_style_key(&i.variable)
            })
            .count();
        json!({"scope":"allVaults","platformClass":theme_colors::PLATFORM_CLASS,"operation":self.operation.name(),"snippets":snippet_report(self.snippets.as_ref()),"discardsSnippets":self.discards_snippets(),"importedColors":self.imported,"importedStyles":self.imported_styles,"canApply":self.changed(),"token":(!self.empty_import()).then(||self.token()),"changed":self.changed(),"items":rows,"skippedRules":self.skipped,"unresolvedColors":self.issues.len()-unresolved_styles,"unresolvedStyles":unresolved_styles,"issues":self.issues})
    }
}

impl Preferences {
    pub(super) fn begin_css_review(
        &mut self,
        baseline: Baseline,
        operation: Operation,
        input: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let stamp = Arc::new(());
        self.css_pending = Some(stamp.clone());
        self.error.clear();
        self.load_css(
            stamp,
            baseline,
            move |base| Review::build(base, operation, input.as_deref()),
            cx,
        );
    }

    fn load_css(
        &mut self,
        stamp: Arc<()>,
        baseline: Baseline,
        build: impl FnOnce(&Baseline) -> Result<Review, &'static str> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let job = cx.background_executor().spawn(async move {
            let result = build(&baseline);
            (baseline, result)
        });
        cx.spawn(async move|this,cx|{
            let (baseline,result)=job.await;
            let _=this.update(cx,|s,cx|{
                if !s.css_pending.as_ref().is_some_and(|p|Arc::ptr_eq(p,&stamp)){return}
                s.css_pending=None;
                if !s.desk.upgrade().is_some_and(|owner|baseline.current(owner.read(cx))) {
                    s.error=s.language.text("Хранилище или стили изменились. Откройте просмотр заново.","Vault or styles changed. Preview again.").into();
                } else {
                    match result {
                        Ok(plan)=>{s.css_review=Some(plan);s.error.clear();}
                        Err("Invalid theme")=>s.error=s.language.text("Проверьте имя темы, наличие поддерживаемых стилей и лимиты каталога (64 темы, профиль до 8 МиБ).","Check the theme name, supported styles and catalog limits (64 themes, 8 MiB profile).").into(),
                        Err(files::READ_ERROR)=>s.error=s.language.text("Выберите от 1 до 32 обычных файлов .css в UTF-8 общим размером до 512 КиБ.","Select 1–32 regular UTF-8 .css files totalling at most 512 KiB.").into(),
                        Err(_)=>s.error=s.language.text("Не удалось прочитать стили. Проверьте CSS, размер до 512 КиБ и лимит 64 селекторов выносок.","Check CSS syntax, 512 KiB size and 64 callout selector limits.").into(),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn css_panel(
        &self,
        a: &vault::Appearance,
        bg: Rgba,
        muted: Rgba,
        cx: &Context<Self>,
    ) -> Div {
        let l = self.language;
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .py_2()
            .border_b_1()
            .border_color(bg);
        let button = |id: &'static str, title: &'static str| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(title)
                .tab_index(0)
                .cursor_pointer()
                .rounded_md()
                .bg(bg)
                .px_2()
                .py_1()
                .child(title)
        };
        if self.css_pending.is_some() {
            return panel
                .child(l.text("Разбор стилей CSS…", "Reading CSS styles…"))
                .child(
                    button("css-cancel-load", l.text("Отмена", "Cancel")).on_click(cx.listener(
                        |s, _, _, cx| {
                            s.cancel_review("cssLoading");
                            cx.notify();
                        },
                    )),
                );
        }
        let Some(plan) = &self.css_review else {
            panel = panel
                .child(self.theme_controls(a, bg, cx))
                .child(self.snippet_controls(a, bg, muted, cx));
            let mut controls = div().flex().flex_wrap().gap_2();
            if !a.theme_colors.is_empty() {
                let css = a.theme_colors.to_css();
                controls = controls.child(
                    button(
                        "copy-css",
                        l.text("Скопировать стили CSS", "Copy CSS styles"),
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(css.clone()));
                    })),
                );
            }
            for (id, label, operation) in [
                (
                    "css-files-merge",
                    l.text("Добавить из файлов CSS…", "Merge CSS files…"),
                    Operation::Merge,
                ),
                (
                    "css-files-replace",
                    l.text("Заменить из файлов CSS…", "Replace from CSS files…"),
                    Operation::Replace,
                ),
            ] {
                if operation == Operation::Merge && a.theme_colors.is_empty() {
                    continue;
                }
                controls =
                    controls.child(button(id, label).on_click(cx.listener(move |s, _, _, cx| {
                        s.choose_css_files(operation, cx);
                    })));
            }
            for (id, label, operation) in [
                (
                    "merge-css",
                    l.text("Добавить стили из буфера…", "Merge clipboard styles…"),
                    Operation::Merge,
                ),
                (
                    "paste-css",
                    l.text(
                        "Заменить стили CSS из буфера…",
                        "Replace with clipboard CSS styles…",
                    ),
                    Operation::Replace,
                ),
                (
                    "reset-css",
                    l.text("Сбросить стили CSS…", "Reset CSS styles…"),
                    Operation::Reset,
                ),
            ] {
                if a.theme_colors.is_empty()
                    && (operation == Operation::Merge
                        || operation == Operation::Reset && a.css_snippets.is_none())
                {
                    continue;
                }
                controls =
                    controls.child(button(id, label).on_click(cx.listener(move |s, _, _, cx| {
                        let Some(owner) = s.desk.upgrade() else {
                            return;
                        };
                        let d = owner.read(cx);
                        if !Arc::ptr_eq(&s.vault_session, &d.vault_session) {
                            return;
                        }
                        let input = (operation != Operation::Reset).then(|| {
                            cx.read_from_clipboard()
                                .and_then(|i| i.text())
                                .unwrap_or_default()
                        });
                        if s.css_pending.is_some() || s.css_review.is_some() {
                            return;
                        }
                        s.begin_css_review(Baseline::capture(d), operation, input, cx);
                    })));
            }
            return panel
                .child(controls)
                .child(div().text_xs().text_color(muted).child(format!(
                    "{} {} · {} {}",
                    l.text("Светлая", "Light"),
                    a.theme_colors.light.len()
                        + a.theme_colors.font_count(true)
                        + a.theme_colors.light_tasks.count()
                        + a.theme_colors.light_callouts.count(),
                    l.text("Тёмная", "Dark"),
                    a.theme_colors.dark.len()
                        + a.theme_colors.font_count(false)
                        + a.theme_colors.dark_tasks.count()
                        + a.theme_colors.dark_callouts.count()
                )));
        };
        let heading = match plan.operation {
            Operation::Catalog => l.text("Темы всех хранилищ", "Themes for all vaults"),
            Operation::Replace => l.text(
                "Замена стилей CSS для всех хранилищ",
                "Replace CSS styles for all vaults",
            ),
            Operation::Merge => l.text(
                "Дополнение стилей CSS для всех хранилищ",
                "Merge CSS styles for all vaults",
            ),
            Operation::Snippets => l.text(
                "Фрагменты CSS для всех хранилищ",
                "CSS snippets for all vaults",
            ),
            Operation::Reset => l.text(
                "Сброс стилей CSS для всех хранилищ",
                "Reset CSS styles for all vaults",
            ),
        };
        panel = panel.child(heading);
        if let Some((old, new)) = &plan.catalog {
            for name in old.changed_names(new) {
                let action = match (old.version(name), new.version(name)) {
                    (None, _) => l.text("Добавить тему", "Add theme"),
                    (_, None) => l.text("Удалить тему", "Remove theme"),
                    _ => l.text("Заменить тему", "Replace theme"),
                };
                let before = old.version(name).unwrap_or_default();
                let after = new.version(name).unwrap_or_default();
                let versions = if before == after {
                    String::new()
                } else {
                    let missing = l.text("без версии", "unversioned");
                    let from = if before.is_empty() { missing } else { before };
                    let to = if after.is_empty() { missing } else { after };
                    format!(" · {from} → {to}")
                };
                panel = panel.child(format!("{action} · {name}{versions}"));
                if new.source_bytes(name) != 0 {
                    panel = panel.child(l.text(
                        "Исходный CSS темы, включая комментарии, сохранится в локальном профиле.",
                        "Theme CSS including comments will be saved in the local profile.",
                    ));
                }
            }
            let selected = if !new.active().is_empty() {
                new.active()
            } else if plan
                .snippets
                .as_ref()
                .map_or(&plan.after, |set| set.base())
                .is_empty()
            {
                l.text("Стандартная", "Default")
            } else {
                l.text("Своя", "Custom")
            };
            panel = panel.child(format!(
                "{} · {selected}",
                l.text("Активная тема", "Active theme")
            ));
        }
        if plan.operation == Operation::Snippets {
            panel = panel.child(plan.snippet_summary(l, muted));
        } else if plan.discards_snippets() {
            panel = panel.child(l.text(
                "При применении сохранённые фрагменты будут удалены из настроек. Файлы на диске останутся без изменений.",
                "Applying removes the saved snippets from settings. Your original files stay unchanged.",
            ));
        }
        if !plan.files.is_empty() {
            panel = panel.child(div().text_xs().text_color(muted).child(l.text(
                "Порядок применения файлов · сохранятся только распознанные стили",
                "File order · only recognized styles will be saved",
            )));
            for (i, name) in plan.files.iter().enumerate() {
                panel = panel.child(div().text_xs().child(format!("{}. {}", i + 1, name)));
            }
        }
        if plan.empty_import() {
            panel = panel.child(l.text("Нет подходящих стилей. Оформление сохранится. Проверьте переменные темы и правила цветов редактора.","No supported styles. Your theme will stay unchanged. Check theme variables and editor color rules."));
        } else if plan.operation == Operation::Replace && !plan.before.is_empty() {
            panel = panel.child(l.text(
                "Отсутствующие и пропущенные стили вернутся к значениям темы.",
                "Missing and skipped styles will revert to theme defaults.",
            ));
        }
        panel = panel.child(div().text_xs().text_color(muted).child(format!(
            "{} {} · {} {}",
            l.text("Пропущено правил", "Skipped rules"),
            plan.skipped,
            l.text("Не распознано значений", "Unresolved values"),
            plan.issues.len()
        )));
        for light in [true, false] {
            let get = |key, day, night| {
                plan.after
                    .get(light, key)
                    .unwrap_or(if light { day } else { night })
            };
            let sample = div()
                .flex()
                .items_center()
                .gap_2()
                .p_2()
                .rounded_md()
                .bg(rgba(get("--background-primary", 0xffffffff, 0x1e1e20ff)))
                .text_color(rgba(get("--text-normal", 0x272433ff, 0xeeeaf9ff)))
                .child(if light {
                    l.text("Светлая", "Light")
                } else {
                    l.text("Тёмная", "Dark")
                })
                .child(
                    div()
                        .flex_1()
                        .p_1()
                        .bg(rgba(get("--background-secondary", 0xf6f6f6ff, 0x262626ff)))
                        .text_color(rgba(get("--text-muted", 0x606060ff, 0xb3b3b3ff)))
                        .child(l.text("Панель", "Sidebar")),
                );
            let mut preview = a.clone();
            preview.light = light;
            preview.theme_colors = plan.after.clone();
            let note_font = preview.note_font();
            let palette = accent::themed(&preview);
            let custom = |key: &str, fallback: Rgba| {
                plan.after.get(light, key).map(rgba).unwrap_or(fallback)
            };
            let accent = custom("--text-accent", rgb(palette.text[usize::from(!light)]));
            let fg = rgba(get("--text-normal", 0x272433ff, 0xeeeaf9ff));
            let marker = custom(
                "--list-marker-color",
                custom("--text-muted", rgb(if light { 0x707078 } else { 0x9996a3 })),
            );
            let hover = custom("--list-marker-color-hover", marker);
            let folded = custom("--list-marker-color-collapsed", marker);
            let guide = custom(
                "--indentation-guide-color",
                rgba(if light { 0x00000022 } else { 0xffffff24 }),
            );
            let active = custom("--indentation-guide-color-active", accent);
            let list_style = plan.after.tasks(light);
            let number = list_style
                .numbering
                .map_or_else(|| "1.".to_owned(), |v| v.label(1));
            let stride = crate::reading::lists::step(list_style, note_font as f32, 23.);
            let gap = crate::reading::lists::spacing(list_style, note_font as f32);
            let dot = |depth| {
                crate::reading::lists::bullet(list_style, note_font as f32).map_or_else(
                    || {
                        div()
                            .text_color(marker)
                            .hover(move |el| el.text_color(hover))
                            .child(vault::list_bullet(depth).to_string())
                    },
                    |b| b.render(note_font as f32, marker, hover),
                )
            };
            let list = div()
                .flex()
                .flex_col()
                .gap(px(gap))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(dot(1))
                        .child(l.text("Багаж", "Luggage")),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .ml(px(stride))
                        .child(
                            div()
                                .pl_2()
                                .border_l_1()
                                .border_color(guide)
                                .text_color(folded)
                                .hover(move |el| el.text_color(hover))
                                .child(format!("▸ {number}")),
                        )
                        .child(l.text("Одежда", "Clothes")),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .ml(px(stride * 2.))
                        .child(div().pl_2().border_l_1().border_color(active).child(dot(2)))
                        .child(l.text("Карта", "Map")),
                );
            let show_header = [&plan.before, &plan.after].into_iter().any(|colors| {
                let style = colors.tasks(light);
                [
                    "--file-header-border",
                    "--file-folding-offset",
                    "--file-line-width",
                    "--file-margins",
                    "--file-header-font-weight",
                    "--file-header-font-size",
                    "--file-header-justify",
                ]
                .iter()
                .any(|key| style.css(key).is_some())
            });
            let show_title = [&plan.before, &plan.after].into_iter().any(|colors| {
                colors.get(light, "--inline-title-color").is_some()
                    || theme_colors::TITLE_KEYS
                        .iter()
                        .any(|key| colors.tasks(light).css(key).is_some())
            });
            let headings = (1..=6).filter_map(|level| {
                let key = format!("--h{level}-color");
                let relevant = |colors: &Colors| {
                    let style = colors.tasks(light);
                    style.heading_spacing.is_some()
                        || !colors.heading_font_stack(light, level).is_empty()
                        || style.heading_size(level, f32::from(note_font)).is_some()
                        || style.heading_weight(level).is_some()
                        || style.heading_italic(level).is_some()
                        || style
                            .heading_line_height(level, f32::from(note_font))
                            .is_some()
                        || colors.get(light, &key).is_some()
                };
                if level != 1 && !relevant(&plan.before) && !relevant(&plan.after) {
                    return None;
                }
                let em = f32::from(note_font);
                let label = match level {
                    1 => l.text("План поездки", "Trip plan"),
                    2 => l.text("Маршрут", "Route"),
                    3 => l.text("Первый день", "Day one"),
                    4 => l.text("Поезд", "Train"),
                    5 => l.text("Билеты", "Tickets"),
                    _ => l.text("Номер места", "Seat number"),
                };
                Some(
                    crate::reading::lists::heading_text_with_font(
                        div().mt(px(crate::reading::lists::heading_gap(
                            plan.after.tasks(light),
                            em,
                        )
                        .unwrap_or_default())),
                        plan.after.tasks(light),
                        level,
                        em,
                        em * crate::reading::lists::heading_scale(level),
                        crate::fonts::resolve_heading(&plan.after, light, level),
                    )
                    .text_color(custom(&key, accent))
                    .child(format!("H{level} · {label}")),
                )
            });
            let doc = div()
                .flex()
                .flex_col()
                .gap_1()
                .px_2()
                .py_2()
                .rounded_md()
                .map(crate::fonts::note_style(a.mono))
                .text_size(px(note_font as f32))
                .font_weight(FontWeight(list_style.body_weight()))
                .when_some(preview.note_line_height(), |d, ratio| {
                    d.line_height(relative(ratio))
                })
                .bg(rgba(get("--background-primary", 0xffffffff, 0x1e1e20ff)))
                .text_color(fg)
                .when(show_header, |d| {
                    let style = plan.after.tasks(light);
                    let bar = crate::note_path::styled_header(
                        div()
                            .flex()
                            .min_w_0()
                            .items_center()
                            .map(crate::fonts::ui_style),
                        style.file_header(),
                    )
                    .child(l.text("Путешествия / ", "Trips / "))
                    .child(l.text("Маршрут", "Route"));
                    d.child(crate::note_path::header_border(bar, style, fg))
                        .when_some(style.folding_offset(f32::from(note_font)), |d, width| {
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .child(div().w(px(width)).text_center().child("▾"))
                                    .child(div().text_xs().child(format!(
                                        "{} · {width} px",
                                        l.text("Поле сворачивания", "Fold column")
                                    ))),
                            )
                        })
                        .child(div().text_xs().child(format!(
                                "{} · {}",
                                l.text("Ширина темы", "Theme width"),
                                style
                                    .file_width(note_font)
                                    .map(|px| format!("{px} px"))
                                    .or_else(|| style.css("--file-line-width"))
                                    .unwrap_or_else(|| "760 px".into())
                            )))
                        .when_some(
                            style.file_margins(note_font),
                            |d, [top, right, bottom, left]| {
                                d.child(div().text_xs().child(format!(
                                    "{} · {top} / {right} / {bottom} / {left} px",
                                    l.text("Отступы", "Margins")
                                )))
                            },
                        )
                })
                .when(show_title, |d| {
                    d.child(
                        crate::note_path::styled_title(
                            div().pb_2().truncate(),
                            plan.after.tasks(light).inline_title(note_font),
                        )
                        .text_color(custom("--inline-title-color", fg))
                        .child(l.text("Путешествие", "Journey")),
                    )
                })
                .children(headings)
                .when_some(
                    crate::reading::lists::paragraph_gap(list_style, f32::from(note_font)),
                    |doc, gap| {
                        doc.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(gap))
                                .child(l.text(
                                    "Поезд отправляется утром.",
                                    "The train leaves in the morning.",
                                ))
                                .child(l.text(
                                    "К вечеру мы будем у моря.",
                                    "We will reach the sea by evening.",
                                )),
                        )
                    },
                )
                .when(
                    theme_colors::CODE_COLORS.iter().any(|key| {
                        plan.before.get(light, key).is_some()
                            || plan.after.get(light, key).is_some()
                    }),
                    |doc| {
                        let theme = if light {
                            gpui_component::highlighter::HighlightTheme::default_light()
                        } else {
                            gpui_component::highlighter::HighlightTheme::default_dark()
                        };
                        let tokens = [
                            ("keyword", "const "),
                            ("property", "trip"),
                            ("operator", " = "),
                            ("function", "route"),
                            ("punctuation", "("),
                            ("string", "\"A\""),
                            ("punctuation", ", "),
                            ("number", "2"),
                            ("punctuation", "); "),
                            ("comment", "// "),
                            ("preproc", "TODO "),
                            ("tag", "<map>"),
                        ];
                        doc.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .rounded_sm()
                                .px_2()
                                .py_1()
                                .map(crate::fonts::code_style)
                                .bg(rgba(get("--code-background", 0xddd4efff, 0x414044ff)))
                                .text_color(custom("--code-normal", fg))
                                .children(tokens.into_iter().map(|(capture, text)| {
                                    let color = crate::syntax::capture_key(capture)
                                        .and_then(|key| plan.after.get(light, key))
                                        .map(|value| gpui::Hsla::from(rgba(value)))
                                        .or_else(|| {
                                            theme
                                                .style
                                                .syntax
                                                .style(capture)
                                                .and_then(|style| style.color)
                                        });
                                    div().when_some(color, |el, c| el.text_color(c)).child(text)
                                })),
                        )
                    },
                )
                .when(
                    theme_colors::keys()
                        .chain(theme_colors::TASK_KEYS)
                        .any(|key| {
                            key.starts_with("--blockquote-")
                                && [&plan.before, &plan.after].iter().any(|theme| {
                                    theme.get(light, key).is_some()
                                        || theme.tasks(light).css(key).is_some()
                                })
                        }),
                    |doc| {
                        doc.child(
                            crate::reading::colors::QuoteStyle::from_theme(
                                &plan.after,
                                light,
                                f32::from(note_font),
                                accent,
                            )
                            .apply(div().py_1())
                            .child(l.text("Цитата из заметки", "Quotation from a note")),
                        )
                    },
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .children(
                            (0usize..3)
                                .filter(|&id| {
                                    id != 2
                                        || [&plan.before, &plan.after]
                                            .iter()
                                            .any(|theme| theme.styles_missing_links(light))
                                })
                                .map(|id| {
                                    let external = id == 1;
                                    crate::reading::colors::themed_link(
                                        div().id(("css-link-preview", id)),
                                        &plan.after,
                                        light,
                                        external,
                                        id == 2,
                                        accent,
                                        f32::from(note_font),
                                    )
                                    .child(if external {
                                        l.text("Сайт ↗", "Website ↗")
                                    } else if id == 2 {
                                        l.text("Будущая заметка", "Future note")
                                    } else {
                                        l.text("Маршрут", "Route")
                                    })
                                }),
                        )
                        .child(
                            div()
                                .bg(custom(
                                    "--tag-background",
                                    rgb(palette.selected[usize::from(!light)]),
                                ))
                                .text_color(custom("--tag-color", accent))
                                .rounded_sm()
                                .px_1()
                                .child(l.text("#поездка", "#travel")),
                        )
                        .child(
                            div()
                                .bg(rgba(get("--text-highlight-bg", 0xffec94ff, 0x65521bff)))
                                .child(l.text("Билеты", "Tickets")),
                        )
                        .child(
                            div()
                                .map(crate::fonts::code_style)
                                .px_1()
                                .rounded_sm()
                                .text_color(custom("--code-normal", fg))
                                .bg(rgba(get("--code-background", 0xddd4efff, 0x414044ff)))
                                .child("A-104"),
                        ),
                );
            let tabs = stack::TabPalette::new(&preview, true);
            let metrics = list_style.tab_metrics();
            let outline = preview
                .theme_colors
                .get(light, "--tab-outline-color")
                .unwrap_or(tabs.divider);
            let tab_sample = |active| {
                Desk::style_tab(div(), active, metrics, outline)
                    .px_2()
                    .py_1()
                    .flex_1()
                    .flex_basis(px(metrics.width))
                    .min_w_0()
                    .max_w(px(metrics.max_width))
            };
            let strip = div()
                .flex()
                .items_center()
                .pt_1()
                .px_1()
                .bg(rgba(tabs.strip))
                .child(
                    tab_sample(true)
                        .bg(rgba(tabs.selected))
                        .text_color(rgba(tabs.current_text))
                        .when(metrics.curve > 0., |d| {
                            d.child(crate::tabs::shoulders(metrics, tabs.selected, outline))
                        })
                        .child(div().truncate().child(l.text("План поездки", "Trip plan"))),
                )
                .child(
                    tab_sample(false)
                        .border_r_1()
                        .border_color(rgba(tabs.divider))
                        .text_color(rgba(tabs.text[0]))
                        .hover(move |d| d.text_color(rgba(tabs.highlighted_text)))
                        .child(div().truncate().child(l.text("Маршрут", "Route"))),
                );
            let faint = custom(
                "--text-faint",
                custom("--text-muted", rgb(if light { 0x707078 } else { 0x9996a3 })),
            );
            let selection = custom(
                "--text-selection",
                rgba(if light { 0x7755cc38 } else { 0xa184ff55 }),
            );
            let gutter = custom(
                theme_colors::GUTTER,
                rgba(get("--background-primary", 0xffffffff, 0x1e1e20ff)),
            );
            let active_line = custom(theme_colors::ACTIVE_LINE, rgba(0));
            let active_gutter = custom(theme_colors::ACTIVE_GUTTER, active_line);
            let editor = div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            div()
                                .map(crate::fonts::code_style)
                                .bg(gutter)
                                .text_color(custom(theme_colors::NUMBER, faint))
                                .child("12"),
                        )
                        .child(l.text("Отправление", "Departure")),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .bg(active_line)
                        .child(
                            div().bg(gutter).child(
                                div()
                                    .map(crate::fonts::code_style)
                                    .bg(active_gutter)
                                    .text_color(custom(
                                        theme_colors::ACTIVE_NUMBER,
                                        custom(theme_colors::NUMBER, fg),
                                    ))
                                    .child("13"),
                            ),
                        )
                        .child(
                            div()
                                .bg(selection)
                                .border_r_2()
                                .border_color(custom(
                                    theme_colors::CURSOR,
                                    custom("--caret-color", fg),
                                ))
                                .child(l.text("Прибытие", "Arrival")),
                        ),
                );
            let has_table = keys().any(|key| {
                key.starts_with("--table-")
                    && (plan.after.get(light, key).is_some()
                        || a.theme_colors.get(light, key).is_some())
            });
            let mut list = list;
            for (live, label) in [
                (true, "Live Preview"),
                (false, l.text("Исходный текст", "Source mode")),
            ] {
                if let Some(step) = list_style.editor_step(live, note_font as f32) {
                    list = list.child(
                        div()
                            .flex()
                            .gap_1()
                            .ml(px(step))
                            .pl_1()
                            .border_l_1()
                            .border_color(guide)
                            .text_sm()
                            .child(if live {
                                vault::list_bullet(2).to_string()
                            } else {
                                "-".to_owned()
                            })
                            .child(format!("{label} · {step:.1} px")),
                    );
                }
            }
            let doc = doc.child(list).child(editor).when(has_table, |d| {
                d.child(table_sample(&plan.after, light, l, fg))
            });
            let checks = |s: theme_colors::TaskStyle| {
                s.size.is_some() || s.radius.is_some() || s.margin.is_some() || s.strike.is_some()
            };
            let has_tasks = checks(plan.after.tasks(light))
                || checks(plan.before.tasks(light))
                || keys().any(|key| {
                    (key.starts_with("--checkbox-") || key == "--checklist-done-color")
                        && (plan.after.get(light, key).is_some()
                            || a.theme_colors.get(light, key).is_some())
                });
            let doc = doc.when(has_tasks, |mut doc| {
                let pending = Arc::new(plan.after.clone());
                for (done, caption) in [
                    (false, l.text("Купить билеты", "Buy tickets")),
                    (true, l.text("Выбрать маршрут", "Choose a route")),
                ] {
                    let em = note_font as f32;
                    let (width, height) = crate::reading::task_box::slot(pending.tasks(light), em);
                    let icon =
                        crate::reading::task_box::icon(done, light, em, Some(pending.clone()));
                    doc = doc.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(div().flex_none().w(width).h(height).child(icon))
                            .when(done && plan.after.tasks(light).strike == Some(true), |d| {
                                d.line_through()
                            })
                            .when(done, |d| {
                                d.text_color(custom(
                                    "--checklist-done-color",
                                    rgb(if light { 0x6a6a73 } else { 0x9b9ba6 }),
                                ))
                            })
                            .child(caption),
                    );
                }
                doc
            });
            let mut doc = doc;
            for (id, value) in plan.after.callout_samples(light).take(4) {
                let color = value
                    .map(rgba)
                    .unwrap_or_else(|| rgb(if light { 0x2563bd } else { 0x79baff }));
                let border = crate::reading::colors::CalloutBorder::from_theme(
                    &plan.after,
                    light,
                    id,
                    color,
                    note_font as f32,
                );
                let caption = if id.is_empty() {
                    l.text("Выноска", "Callout").to_owned()
                } else {
                    format!("[!{id}]")
                };
                doc = doc.child(
                    border
                        .apply(div())
                        .bg(Rgba { a: 0.1, ..color })
                        .p_2()
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .items_center()
                                .text_color(color)
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(crate::reading::callout_icons::sample(
                                    plan.after
                                        .callout_styles(light)
                                        .icon(id, vault::callout_kind(id)),
                                    color,
                                    note_font as f32,
                                ))
                                .child(caption),
                        )
                        .child(l.text("Проверьте время отправления.", "Check the departure time.")),
                );
            }
            let has_navigation = keys().any(|key| {
                key.starts_with("--nav-")
                    && (plan.before.get(light, key).is_some()
                        || plan.after.get(light, key).is_some())
            }) || theme_colors::TASK_KEYS.into_iter().any(|key| {
                key.starts_with("--nav-")
                    && (plan.before.tasks(light).css(key).is_some()
                        || plan.after.tasks(light).css(key).is_some())
            });
            let has_graph = keys().any(|key| {
                key.starts_with("--graph-")
                    && (plan.before.get(light, key).is_some()
                        || plan.after.get(light, key).is_some())
            }) || [plan.before.tasks(light), plan.after.tasks(light)]
                .iter()
                .any(|t| t.css("--graph-controls-width").is_some());
            let has_search = keys().any(|key| {
                (key.starts_with("--search-") || key == "--text-highlight-bg")
                    && (plan.before.get(light, key).is_some()
                        || plan.after.get(light, key).is_some())
            }) || theme_colors::TASK_KEYS.into_iter().any(|key| {
                key.starts_with("--search-")
                    && (plan.before.tasks(light).css(key).is_some()
                        || plan.after.tasks(light).css(key).is_some())
            });
            let has_ribbon = keys().any(|key| {
                key.starts_with("--ribbon-")
                    && (plan.before.get(light, key).is_some()
                        || plan.after.get(light, key).is_some())
            }) || theme_colors::TASK_KEYS.into_iter().any(|key| {
                key.starts_with("--ribbon-")
                    && (plan.before.tasks(light).css(key).is_some()
                        || plan.after.tasks(light).css(key).is_some())
            });
            let has_profile = keys().any(|key| {
                key.starts_with("--vault-profile-")
                    && (plan.before.get(light, key).is_some()
                        || plan.after.get(light, key).is_some())
            }) || theme_colors::TASK_KEYS.into_iter().any(|key| {
                key.starts_with("--vault-profile-")
                    && (plan.before.tasks(light).css(key).is_some()
                        || plan.after.tasks(light).css(key).is_some())
            });
            let has_status = keys().chain(theme_colors::TASK_KEYS).any(|key| {
                key.starts_with("--status-bar-")
                    && [&plan.before, &plan.after].iter().any(|colors| {
                        colors.get(light, key).is_some() || colors.tasks(light).css(key).is_some()
                    })
            });
            panel = panel
                .child(sample)
                .when(has_status, |panel| {
                    let style = crate::status::BarStyle::new(&plan.after, light);
                    panel.child(div().flex().flex_col().pt(px(40.)).child(style.layout(
                        div().px_4().py_1().child(l.text(
                            "Готово   ·   Строка 12   ·   84 слова",
                            "Ready   ·   Line 12   ·   84 words",
                        )),
                    )))
                })
                .when(has_navigation, |panel| {
                    panel.child(
                        crate::tree_style::Style::from_appearance(&preview)
                            .sample(light, l)
                            .bg(rgba(get("--background-secondary", 0xf6f6f6ff, 0x262626ff)))
                            .rounded_md(),
                    )
                })
                .when(
                    [&plan.before, &plan.after].iter().any(|colors| {
                        colors
                            .tasks(light)
                            .css("--sidebar-tab-text-display")
                            .is_some()
                    }),
                    |panel| {
                        let mut row = div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .items_center()
                            .bg(rgba(get("--background-secondary", 0xf6f6f6ff, 0x262626ff)))
                            .rounded_md();
                        for (icon, label) in [
                            (Icon::Folder, l.text("Файлы", "Files")),
                            (Icon::Search, l.text("Поиск", "Search")),
                            (Icon::Bookmark, l.text("Закладки", "Bookmarks")),
                        ] {
                            row = row.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .p_2()
                                    .gap_1()
                                    .text_color(fg)
                                    .child(Desk::colored_glyph(icon, 16., fg))
                                    .when(plan.after.tasks(light).sidebar_labels(), |item| {
                                        item.child(crate::panel_order::caption(label))
                                    }),
                            );
                        }
                        panel.child(row)
                    },
                )
                .when(has_graph, |panel| {
                    panel.child(crate::graph::style::Style::resolve(&preview).sample(l))
                })
                .when(has_search, |panel| {
                    panel.child(crate::search_panel::Style::resolve(&preview).sample(
                        l,
                        fg,
                        rgba(get("--background-secondary", 0xf6f6f6ff, 0x262626ff)),
                    ))
                })
                .when(has_ribbon, |panel| {
                    panel.child(crate::ribbon::Style::resolve(&preview).sample(l, fg))
                })
                .when(has_profile, |panel| {
                    panel.child(
                        crate::vault_menu::Profile::from_appearance(&preview).sample(&preview, l),
                    )
                })
                .when(
                    theme_colors::STACK_KEYS.iter().any(|key| {
                        plan.before.tasks(light).css(key).is_some()
                            || plan.after.tasks(light).css(key).is_some()
                    }),
                    |panel| {
                        let metrics = tabs.stack;
                        let title = l.text("План", "Plan");
                        // Use a fixed reference group so both modes can be compared
                        // even in a narrow settings window.
                        let sample_width = 640.;
                        let range = stack::visible(sample_width, 20, 10, metrics);
                        let body_width = metrics.stack_widths(sample_width, 20).editor;
                        let diagram = div()
                            .flex()
                            .w_full()
                            .h(px(18.))
                            .overflow_hidden()
                            .bg(rgba(tabs.strip))
                            .children(range.map(|index| {
                                div()
                                    .flex_none()
                                    .h_full()
                                    .w(relative(
                                        (metrics.header_width as f32
                                            + if index == 10 { body_width } else { 0. })
                                            / sample_width,
                                    ))
                                    .border_r_1()
                                    .border_color(rgba(tabs.divider))
                                    .when(index == 10, |d| {
                                        d.bg(rgba(tabs.selected)).child(
                                            div()
                                                .h_full()
                                                .w(relative(
                                                    metrics.header_width as f32
                                                        / (body_width
                                                            + metrics.header_width as f32),
                                                ))
                                                .border_r_1()
                                                .border_color(rgba(tabs.divider)),
                                        )
                                    })
                            }));
                        let image = plan.stack_samples[light as usize].get_or_init(|| {
                            stack::label(title, tabs.current_text, crate::fonts::ui(), metrics, 88)
                        });
                        panel.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .bg(rgba(tabs.strip))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .flex_none()
                                        .w(px(metrics.header_width as f32))
                                        .h(px(100.))
                                        .pt_2()
                                        .shadow(tabs.shadows(tabs.current_text))
                                        .overflow_hidden()
                                        .bg(rgba(tabs.selected))
                                        .border_r_1()
                                        .border_color(rgba(tabs.divider))
                                        .when(stack::caption_alignment(metrics) == "center", |d| {
                                            d.justify_center()
                                        })
                                        .when(stack::caption_alignment(metrics) == "end", |d| {
                                            d.justify_end()
                                        })
                                        .when_some(image.clone(), |d, caption| {
                                            d.child(
                                                img(caption.image)
                                                    .flex_none()
                                                    .w(px(stack::caption_width(metrics) as f32))
                                                    .h(px(caption.height as f32)),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .text_color(rgba(tabs.text[0]))
                                        .child(format!(
                                            "{} · {} px · {} px · {} · {}",
                                            l.text("Стопка вкладок", "Stacked tabs"),
                                            metrics.header_width,
                                            metrics.font_size,
                                            metrics.font_weight,
                                            metrics.writing_mode
                                        ))
                                        .child(diagram)
                                        .child(format!(
                                            "{} · {body_width:.0} / 640 px",
                                            l.text(
                                                "Редактор при 20 вкладках",
                                                "Editor with 20 tabs"
                                            )
                                        )),
                                ),
                        )
                    },
                )
                .child(strip)
                .child(doc);
            let mode = if light { "light" } else { "dark" };
            for issue in plan.issues.iter().filter(|i| i.mode == mode) {
                let reason = match issue.reason {
                    "unsupportedSvg" => l.text("Нужна статическая SVG-иконка без ссылок, стилей и скриптов", "Use a static SVG icon without links, styles or scripts"),
                    "unsupportedIcon" => l.text("Укажите имя иконки Lucide, например lucide-star", "Use a Lucide icon name such as lucide-star"),
                    "unsupportedOpacity" => l.text("Укажите число от 0 до 1 или процент", "Use a value from 0 to 1 or a percentage"),
                    "unsupportedDisplay" => l.text("Допустимы none, flex, inline-flex, inline, inline-block и block", "Use none, flex, inline-flex, inline, inline-block or block"),
                    "unsupportedStackShadow" => l.text(
                        "Укажите none или до трёх теней с двумя смещениями и неотрицательным размытием",
                        "Use none or up to three shadows with two offsets and nonnegative blur"),
                    "unsupportedStackWritingMode" => l.text(
                        "Укажите vertical-rl, vertical-lr, sideways-rl, sideways-lr или horizontal-tb",
                        "Use vertical-rl, vertical-lr, sideways-rl, sideways-lr or horizontal-tb"),
                    "unsupportedStackAlign" => l.text("Укажите start, center, end, left или right", "Use start, center, end, left or right"),
                    "unsupportedTextTransform" => l.text("Укажите none, uppercase или lowercase", "Use none, uppercase or lowercase"),
                    "unsupportedBoldModifier" => l.text("Укажите добавку к насыщенности от −1000 до 1000", "Use a weight adjustment from −1000 to 1000"),
                    "unsupportedFontFamily" => l.text("Укажите до 32 названий шрифтов через запятую", "Use up to 32 comma-separated font names"),
                    "unsupportedFontStyle" => l.text("Укажите normal или italic", "Use normal or italic"),
                    "unsupportedLineHeight" => l.text(
                        "Нужен положительный множитель или размер в %, px, em или rem",
                        "Use a positive ratio or a size in %, px, em or rem",
                    ),
                    "unsupportedLength" => l.text("Проверьте размер и единицу измерения", "Check length and unit"),
                    "unsupportedBulletBorder" => l.text("Укажите none или сплошную рамку, например 1px solid currentColor", "Use none or a solid border such as 1px solid currentColor"),
                    "unsupportedBulletTransform" => l.text("Проверьте двумерные преобразования маркера", "Check the bullet’s 2D transforms"),
                    "unsupportedNumbering" => l.text("Выберите десятичную, буквенную, римскую нумерацию или none", "Use decimal, alphabetic, Roman numbering or none"),
                    "unsupportedLinkFilter" => l.text("Укажите none или до восьми цветовых фильтров без URL, теней и размытия", "Use none or up to eight color filters without URLs, shadows or blur"),
                    "unsupportedLinkLine" => l.text("Укажите solid, wavy, dashed, dotted или double", "Use solid, wavy, dashed, dotted or double"),
                    "unsupportedLinkDecoration" => l.text("Укажите underline или none", "Use underline or none"),
                    "unsupportedDecoration" => l.text("Укажите line-through или none", "Use line-through or none"),
                    "alphaNotSupported" => {
                        l.text("Нужен непрозрачный цвет", "Opaque color required")
                    }
                    "missingCurrentColor" => l.text(
                        "Для currentColor задайте цвет текста элемента или темы",
                        "Set an element or theme text color for currentColor",
                    ),
                    "missingVariable" => l.text("Не задана переменная", "Missing variable"),
                    "variableCycle" => l.text("Циклическая ссылка", "Circular reference"),
                    "expressionLimit" => {
                        l.text("Слишком сложное выражение", "Expression too complex")
                    }
                    _ => l.text("Формат цвета не поддерживается", "Unsupported color format"),
                };
                panel = panel.child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(format!("{} · {}", issue.variable, reason)),
                );
            }
            if theme_colors::FONT_WEIGHTS
                .iter()
                .any(|key| list_style.css(key).is_some())
            {
                let body = list_style.body_weight();
                panel = panel.child(
                    div()
                        .flex()
                        .gap_2()
                        .map(crate::fonts::note_style(a.mono))
                        .text_size(px(note_font as f32))
                        .font_weight(FontWeight(body))
                        .child(l.text("Обычный", "Regular"))
                        .child(
                            div()
                                .font_weight(FontWeight(list_style.strong_weight(body)))
                                .child(l.text("Жирный", "Bold")),
                        ),
                );
            }
            for (index, key) in theme_colors::FONT_KEYS.into_iter().enumerate() {
                let family = crate::fonts::Family::ALL.get(index).copied();
                let old = plan.before.font_css(light, key);
                let new = plan.after.font_css(light, key);
                if old.is_none() && new.is_none() {
                    continue;
                }
                let auto = || l.text("Авто", "Auto").to_owned();
                let faces = crate::fonts::theme_names(&plan.after, light, key);
                let primary = faces.first().copied();
                let sample = div().text_sm().child(format!(
                    "{} · Aa Бб 0123",
                    family.map_or(key, |f| f.label(l))
                ));
                let sample = if let Some(face) = primary {
                    let mut sample = sample.font_family(face);
                    sample.text_style().font_fallbacks = Some(gpui::FontFallbacks::from_fonts(
                        faces
                            .iter()
                            .skip(1)
                            .map(|name| name.to_string())
                            .collect::<Vec<_>>(),
                    ));
                    sample
                } else {
                    sample
                };
                panel = panel
                    .child(div().text_xs().child(format!(
                        "{key}  {} → {}",
                        old.unwrap_or_else(auto),
                        new.unwrap_or_else(auto)
                    )))
                    .child(sample);
            }
            for key in theme_colors::TASK_KEYS {
                let old = plan.before.tasks(light).css(key);
                let new = plan.after.tasks(light).css(key);
                if old.is_some() || new.is_some() {
                    if key == theme_colors::LINE_HEIGHT {
                        let label = if a.line_height_percent.is_some() {
                            l.text("Ручной интервал", "Manual line height")
                        } else {
                            l.text("Интервал темы", "Theme line height")
                        };
                        let value = preview.note_line_height().map_or_else(
                            || l.text("Авто", "Auto").to_owned(),
                            |n| format!("{:.1}% · {} px", n * 100., note_font),
                        );
                        panel = panel.child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(format!("{label} · {value}")),
                        );
                    }
                    let auto = || l.text("Авто", "Auto").to_owned();
                    panel = panel.child(div().text_xs().child(format!(
                        "{}  {} → {}",
                        key,
                        old.unwrap_or_else(auto),
                        new.unwrap_or_else(auto)
                    )));
                }
            }
            for key in plan.before.callout_style_keys(&plan.after) {
                let old = plan.before.callout_styles(light).css(key);
                let new = plan.after.callout_styles(light).css(key);
                if old.is_some() || new.is_some() {
                    if key.ends_with(theme_colors::ICON) {
                        let id = key
                            .split_once("data-callout=\"")
                            .and_then(|(_, end)| end.split_once('"'))
                            .map_or("", |(id, _)| id);
                        let sample =
                            |theme: &Colors| {
                                let shown = div().flex().gap_1().items_center();
                                let Some(icon) = theme.callout_styles(light).icon_rule(key) else {
                                    return shown.child(l.text("Авто", "Auto"));
                                };
                                let ink = theme.callout(light, id).map(rgba).unwrap_or(fg);
                                let name = match &icon {
                                    theme_colors::CalloutIcon::Svg(_) => {
                                        format!("SVG · {}", &icon.name()[4..12])
                                    }
                                    _ => icon.name().to_owned(),
                                };
                                shown
                                    .child(div().p_1().bg(bg).child(
                                        crate::reading::callout_icons::sample(icon, ink, 22.),
                                    ))
                                    .child(name)
                            };
                        panel = panel.child(div().text_xs().child(key.to_owned())).child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_2()
                                .items_center()
                                .text_xs()
                                .child(sample(&plan.before))
                                .child("→")
                                .child(sample(&plan.after)),
                        );
                        continue;
                    }
                    let auto = || l.text("Авто", "Auto").to_owned();
                    panel = panel.child(div().text_xs().child(format!(
                        "{}  {} → {}",
                        key,
                        old.unwrap_or_else(auto),
                        new.unwrap_or_else(auto)
                    )));
                }
            }
            for key in plan.before.review_keys(&plan.after) {
                let old = plan.before.get(light, key);
                let new = plan.after.get(light, key);
                if old.is_none() && new.is_none() {
                    continue;
                }
                let swatch =
                    |value: Option<u32>| {
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .when_some(value, |el, color| {
                                el.child(
                                    div()
                                        .size(px(14.))
                                        .border_1()
                                        .border_color(muted)
                                        .bg(rgba(color)),
                                )
                            })
                            .child(value.map_or_else(
                                || l.text("Авто", "Auto").into(),
                                |c| format!("#{c:08x}"),
                            ))
                    };
                panel = panel.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .text_xs()
                        .gap_1()
                        .child(key.to_owned())
                        .child(swatch(old))
                        .child("→")
                        .child(swatch(new)),
                );
            }
        }
        let mut footer = div().flex().gap_2().flex_wrap().child(
            button("css-back", l.text("Отмена", "Cancel")).on_click(cx.listener(|s, _, _, cx| {
                s.cancel_review("css");
                cx.notify();
            })),
        );
        if plan.changed() {
            let expected = plan.token();
            footer = footer.child(
                button(
                    "css-apply",
                    l.text("Применить для всех хранилищ", "Apply to all vaults"),
                )
                .on_click(cx.listener(move |s, _, _, cx| {
                    let Some(plan) = &s.css_review else { return };
                    if plan.token() != expected {
                        return;
                    }
                    s.apply(Setting::ImportColors(Box::new(plan.clone())), cx);
                    if s.error.is_empty() {
                        s.css_review = None;
                    }
                    s.body_scroll.set_offset(Point::default());
                    cx.notify();
                })),
            );
        } else {
            footer = footer.child(l.text("Нет изменений", "No changes"));
        }
        panel.child(footer)
    }
}

// Resolve the pending palette without installing it in any open notes.
fn table_sample(colors: &Colors, light: bool, lang: vault::UiLanguage, fg: Rgba) -> Div {
    use crate::reading::colors::TablePalette;
    let css = |name: &str| colors.get(light, name).map(rgba);
    let border = rgb(if light { 0xd6d2df } else { 0x47454f });
    let mut table = div().flex().flex_col().mt_1().text_sm();
    for (index, labels) in [
        [
            lang.text("Город", "City"),
            lang.text("День", "Day"),
            lang.text("Время", "Time"),
        ],
        [
            lang.text("Казань", "Kazan"),
            lang.text("Пн", "Mon"),
            "09:00",
        ],
        [
            lang.text("Самара", "Samara"),
            lang.text("Вт", "Tue"),
            "14:30",
        ],
    ]
    .into_iter()
    .enumerate()
    {
        let header = index == 0;
        let palette = TablePalette::resolve(header, index == 2, css);
        let stroke = palette.border.unwrap_or(border);
        let mut row = div()
            .flex()
            .group("css-preview-row")
            .text_color(palette.text.unwrap_or(fg))
            .border_l_1()
            .border_b_1()
            .border_color(stroke)
            .when(header, |d| d.border_t_1().font_weight(FontWeight::SEMIBOLD));
        for (column, label) in labels.into_iter().enumerate() {
            let background = palette
                .cell(column)
                .or_else(|| header.then(|| rgb(if light { 0xf0edf6 } else { 0x2d2b34 })));
            let cell = div()
                .flex_1()
                .min_w_0()
                .px_2()
                .py_1()
                .overflow_hidden()
                .border_r_1()
                .border_color(stroke)
                .when_some(background, |d, c| d.bg(c))
                .when_some(palette.hover, |d, c| {
                    d.group_hover("css-preview-row", move |s| s.bg(c))
                })
                .child(label);
            row = row.child(cell);
        }
        table = table.child(row);
    }
    table
}
