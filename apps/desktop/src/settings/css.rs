use super::*;
use crate::mcp_session::digest_hex;
use serde_json::{Value, json};
use vault::theme_colors::{self, Colors, keys};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Operation {
    Replace,
    Merge,
    Reset,
}
impl Operation {
    fn name(self) -> &'static str {
        match self {
            Self::Replace => "replace",
            Self::Merge => "merge",
            Self::Reset => "reset",
        }
    }
}

#[derive(Clone)]
pub(crate) struct Review {
    pub(super) session: Arc<()>,
    pub(super) before: Colors,
    pub(super) accent: String,
    pub(super) after: Colors,
    review_token: String,
    operation: Operation,
    imported: usize,
    imported_styles: usize,
    skipped: usize,
    issues: Vec<theme_colors::Issue>,
}

#[derive(Clone)]
pub(crate) struct Baseline {
    session: Arc<()>,
    colors: Colors,
    accent: String,
}

impl Baseline {
    pub(crate) fn capture(d:&Desk)->Self {
        Self {
            session:d.vault_session.clone(),
            colors:d.appearance.theme_colors.clone(),
            accent:d.appearance.accent.clone(),
        }
    }

    pub(crate) fn current(&self,d:&Desk)->bool {
        Arc::ptr_eq(&self.session,&d.vault_session)
            && self.colors==d.appearance.theme_colors && self.accent==d.appearance.accent
    }
}

impl Review {
    pub(crate) fn build(
        baseline: &Baseline,
        operation: Operation,
        source: Option<&str>,
    ) -> Result<Self, &'static str> {
        let parsed = match (operation, source) {
            (Operation::Reset, None) => theme_colors::Import::default(),
            (Operation::Merge | Operation::Replace, Some(css)) => theme_colors::parse(css)?,
            _ => return Err("Supply CSS for merge or replace and omit it for reset"),
        };
        let imported = parsed.colors.light.len() + parsed.colors.dark.len();
        let imported_styles = parsed.colors.light_tasks.count() + parsed.colors.dark_tasks.count()
            + parsed.colors.light_callouts.count() + parsed.colors.dark_callouts.count();
        let mut after = parsed.colors;
        if operation == Operation::Merge || (operation != Operation::Reset && imported == 0 && imported_styles == 0) {
            let mut merged = baseline.colors.clone();
            merged.light_tasks.merge(after.light_tasks);
            merged.dark_tasks.merge(after.dark_tasks);
            merged.light_callouts.merge(after.light_callouts);
            merged.dark_callouts.merge(after.dark_callouts);
            merged.light.extend(after.light);
            merged.dark.extend(after.dark);
            after = merged;
        }
        if after.selector_count() > theme_colors::CALLOUT_LIMIT {
            return Err("Too many callout selectors (maximum 64)");
        }
        // The review is immutable. Compute its fingerprint once on the worker,
        // never on each GPUI frame while the preview is open.
        let review_token = digest_hex(&format!(
            "theme-css/{}/{:p}/{}/{:?}/{:?}/{:?}",
            operation.name(),
            Arc::as_ptr(&baseline.session),
            source.map(digest_hex).unwrap_or_default(),
            baseline.colors,
            baseline.accent,
            after
        ));
        Ok(Self {
            session: baseline.session.clone(),
            before: baseline.colors.clone(),
            accent: baseline.accent.clone(),
            after,
            operation,
            imported,
            imported_styles,
            review_token,
            skipped: parsed.skipped_rules,
            issues: parsed.issues,
        })
    }
    pub(crate) fn token(&self) -> String {
        self.review_token.clone()
    }
    fn empty_import(&self) -> bool {
        self.operation != Operation::Reset && self.imported == 0 && self.imported_styles == 0
    }
    pub(crate) fn changed(&self) -> bool {
        !self.empty_import() && self.before != self.after
    }
    pub(crate) fn tree_preview(&self) -> Value {
        let resolve = |colors: &Colors| {
            let mut a = vault::Appearance {
                accent: self.accent.clone(),
                theme_colors: colors.clone(),
                light: true,
                ..Default::default()
            };
            let light = crate::tree_style::Style::from_appearance(&a).describe();
            a.light = false;
            let dark = crate::tree_style::Style::from_appearance(&a).describe();
            json!({"light":light, "dark":dark})
        };
        json!({"before":resolve(&self.before), "after":resolve(&self.after)})
    }

    pub(crate) fn describe(&self) -> Value {
        let mut rows = Vec::new();
        for light in [true, false] {
            for key in theme_colors::TASK_KEYS {
                let old = self.before.tasks(light).css(key);
                let new = self.after.tasks(light).css(key);
                if old.is_some() || new.is_some() {
                    rows.push(json!({"mode":if light{"light"}else{"dark"},"variable":key,"before":old,"after":new}));
                }
            }
            for key in self.before.callout_style_keys(&self.after) {
                let old=self.before.callout_styles(light).css(key);
                let new=self.after.callout_styles(light).css(key);
                if old.is_some() || new.is_some() {
                    let mut row=json!({"mode":if light{"light"}else{"dark"},"variable":key,"before":old,"after":new});
                    if key.ends_with(theme_colors::ICON) {
                        row["beforeIcon"]=json!(self.before.callout_styles(light).icon_rule(key).as_ref().map(|i|i.name()));
                        row["afterIcon"]=json!(self.after.callout_styles(light).icon_rule(key).as_ref().map(|i|i.name()));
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
        let unresolved_styles = self.issues.iter().filter(|i| theme_colors::TASK_KEYS.contains(&i.variable.as_str()) || theme_colors::callout_style_key(&i.variable)).count();
        json!({"scope":"allVaults","operation":self.operation.name(),"importedColors":self.imported,"importedStyles":self.imported_styles,"canApply":self.changed(),"token":(!self.empty_import()).then(||self.token()),"changed":self.changed(),"items":rows,"skippedRules":self.skipped,"unresolvedColors":self.issues.len()-unresolved_styles,"unresolvedStyles":unresolved_styles,"issues":self.issues})
    }
}

impl Preferences {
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
            return panel.child(l.text("Разбор стилей CSS…","Reading CSS styles…"))
                .child(button("css-cancel-load",l.text("Отмена","Cancel")).on_click(cx.listener(|s,_,_,cx|{
                    s.css_pending=None;
                    cx.notify();
                })));
        }
        let Some(plan) = &self.css_review else {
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
                if operation != Operation::Replace && a.theme_colors.is_empty() {
                    continue;
                }
                controls=controls.child(button(id,label).on_click(cx.listener(move|s,_,_,cx|{
                    let Some(owner)=s.desk.upgrade() else{return};
                    let d=owner.read(cx);
                    if !Arc::ptr_eq(&s.vault_session,&d.vault_session){return}
                    let input=(operation!=Operation::Reset).then(||cx.read_from_clipboard().and_then(|i|i.text()).unwrap_or_default());
                    if s.css_pending.is_some() || s.css_review.is_some() {return}
                    let baseline=Baseline::capture(d);
                    let stamp=Arc::new(());
                    s.css_pending=Some(stamp.clone());
                    s.error.clear();
                    let job=cx.background_executor().spawn(async move {
                        let result=Review::build(&baseline,operation,input.as_deref());
                        (baseline,result)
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
                                    Err(_)=>s.error=s.language.text("Не удалось прочитать стили. Проверьте CSS, размер до 512 КиБ и лимит 64 селекторов выносок.","Check CSS syntax, 512 KiB size and 64 callout selector limits.").into(),
                                }
                            }
                            cx.notify();
                        });
                    }).detach();
                    cx.notify();
                })));
            }
            return panel
                .child(controls)
                .child(div().text_xs().text_color(muted).child(format!(
                    "{} {} · {} {}",
                    l.text("Светлая", "Light"),
                    a.theme_colors.light.len() + a.theme_colors.light_tasks.count() + a.theme_colors.light_callouts.count(),
                    l.text("Тёмная", "Dark"),
                    a.theme_colors.dark.len() + a.theme_colors.dark_tasks.count() + a.theme_colors.dark_callouts.count()
                )));
        };
        let heading = match plan.operation {
            Operation::Replace => l.text(
                "Замена стилей CSS для всех хранилищ",
                "Replace CSS styles for all vaults",
            ),
            Operation::Merge => l.text(
                "Дополнение стилей CSS для всех хранилищ",
                "Merge CSS styles for all vaults",
            ),
            Operation::Reset => l.text(
                "Сброс стилей CSS для всех хранилищ",
                "Reset CSS styles for all vaults",
            ),
        };
        panel = panel.child(heading);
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
            let palette = accent::themed(&preview);
            let custom = |key: &str, fallback: Rgba| {
                plan.after.get(light, key).map(rgba).unwrap_or(fallback)
            };
            let accent = custom("--text-accent", rgb(palette.text[usize::from(!light)]));
            let fg = rgba(get("--text-normal", 0x272433ff, 0xeeeaf9ff));
            let marker = custom("--list-marker-color", custom("--text-muted",
                rgb(if light { 0x707078 } else { 0x9996a3 })));
            let hover = custom("--list-marker-color-hover", marker);
            let folded = custom("--list-marker-color-collapsed", marker);
            let guide = custom("--indentation-guide-color",
                rgba(if light { 0x00000022 } else { 0xffffff24 }));
            let active = custom("--indentation-guide-color-active", accent);
            let list_style = plan.after.tasks(light);
            let number = list_style.numbering.map_or_else(|| "1.".to_owned(), |v| v.label(1));
            let stride = crate::reading::lists::step(list_style, a.font as f32, 23.);
            let gap = crate::reading::lists::spacing(list_style, a.font as f32);
            let dot = |depth| crate::reading::lists::bullet(list_style, a.font as f32)
                .map_or_else(|| div().text_color(marker).hover(move |el| el.text_color(hover))
                    .child(vault::list_bullet(depth).to_string()), |b| b.render(a.font as f32, marker, hover));
            let list = div().flex().flex_col().gap(px(gap))
                .child(div().flex().gap_2()
                .child(dot(1))
                .child(l.text("Багаж", "Luggage")))
                .child(div().flex().gap_2().ml(px(stride))
                .child(div().pl_2().border_l_1().border_color(guide).text_color(folded)
                    .hover(move |el| el.text_color(hover)).child(format!("▸ {number}")))
                .child(l.text("Одежда", "Clothes")))
                .child(div().flex().gap_2().ml(px(stride * 2.))
                .child(div().pl_2().border_l_1().border_color(active).child(dot(2)))
                .child(l.text("Карта", "Map")));
            let doc = div()
                .flex()
                .flex_col()
                .gap_1()
                .px_2()
                .py_2()
                .rounded_md()
                .font_family(crate::fonts::note(a.mono))
                .bg(rgba(get("--background-primary", 0xffffffff, 0x1e1e20ff)))
                .text_color(fg)
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(custom("--h1-color", accent))
                        .child(l.text("План поездки", "Trip plan")),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            div()
                                .text_color(custom("--link-color", accent))
                                .underline()
                                .child(l.text("Маршрут", "Route")),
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
                                .font_family(crate::fonts::mono())
                                .px_1()
                                .rounded_sm()
                                .text_color(custom("--code-normal", fg))
                                .bg(rgba(get("--code-background", 0xddd4efff, 0x414044ff)))
                                .child("A-104"),
                        ),
                );
            let tabs = stack::TabPalette::new(&preview, true);
            let strip = div().flex().items_center().pt_1().px_1()
                .bg(rgba(tabs.strip))
                .child(div().rounded_t_md().px_2().py_1()
                    .bg(rgba(tabs.selected)).text_color(rgba(tabs.text[1]))
                    .child(l.text("План поездки", "Trip plan")))
                .child(div().px_2().py_1().border_r_1().border_color(rgba(tabs.divider))
                    .text_color(rgba(tabs.text[0])).child(l.text("Маршрут", "Route")));
            let faint = custom("--text-faint", custom("--text-muted",
                rgb(if light { 0x707078 } else { 0x9996a3 })));
            let selection = custom("--text-selection",
                rgba(if light { 0x7755cc38 } else { 0xa184ff55 }));
            let gutter = custom(theme_colors::GUTTER,
                rgba(get("--background-primary", 0xffffffff, 0x1e1e20ff)));
            let active_line = custom(theme_colors::ACTIVE_LINE, rgba(0));
            let active_gutter = custom(theme_colors::ACTIVE_GUTTER, active_line);
            let editor = div().flex().flex_col()
                .child(div().flex().gap_2()
                    .child(div().font_family(crate::fonts::mono()).bg(gutter)
                        .text_color(custom(theme_colors::NUMBER, faint)).child("12"))
                    .child(l.text("Отправление", "Departure")))
                .child(div().flex().gap_2().bg(active_line)
                    .child(div().bg(gutter).child(div().font_family(crate::fonts::mono())
                        .bg(active_gutter).text_color(custom(theme_colors::ACTIVE_NUMBER, custom(theme_colors::NUMBER, fg))).child("13")))
                    .child(div().bg(selection).border_r_2()
                        .border_color(custom(theme_colors::CURSOR, custom("--caret-color", fg)))
                        .child(l.text("Прибытие", "Arrival"))));
            let has_table = keys().any(|key| key.starts_with("--table-")
                && (plan.after.get(light, key).is_some() || a.theme_colors.get(light, key).is_some()));
            let mut list = list;
            for (live, label) in [(true, "Live Preview"), (false, l.text("Исходный текст", "Source mode"))] {
                if let Some(step) = list_style.editor_step(live, a.font as f32) {
                    list = list.child(div().flex().gap_1().ml(px(step)).pl_1()
                        .border_l_1().border_color(guide).text_sm()
                        .child(if live { vault::list_bullet(2).to_string() } else { "-".to_owned() })
                        .child(format!("{label} · {step:.1} px")));
                }
            }
            let doc = doc.child(list).child(editor).when(has_table, |d| {
                d.child(table_sample(&plan.after, light, l, fg))
            });
            let checks = |s: theme_colors::TaskStyle| s.size.is_some() || s.radius.is_some()
                || s.margin.is_some() || s.strike.is_some();
            let has_tasks = checks(plan.after.tasks(light)) || checks(plan.before.tasks(light)) || keys().any(|key| (key.starts_with("--checkbox-") || key == "--checklist-done-color")
                && (plan.after.get(light, key).is_some() || a.theme_colors.get(light, key).is_some()));
            let doc = doc.when(has_tasks, |mut doc| {
                let pending = Arc::new(plan.after.clone());
                for (done, caption) in [(false, l.text("Купить билеты", "Buy tickets")),
                    (true, l.text("Выбрать маршрут", "Choose a route"))] {
                    let em = a.font as f32;
                    let (width, height) = crate::reading::task_box::slot(pending.tasks(light), em);
                    let icon = crate::reading::task_box::icon(done, light, em, Some(pending.clone()));
                    doc = doc.child(div().flex().items_center().gap_1()
                        .child(div().flex_none().w(width).h(height).child(icon))
                        .when(done && plan.after.tasks(light).strike == Some(true), |d| d.line_through())
                        .when(done, |d| d.text_color(custom("--checklist-done-color",
                            rgb(if light {0x6a6a73} else {0x9b9ba6}))))
                        .child(caption));
                }
                doc
            });
            let mut doc = doc;
            for (id, value) in plan.after.callout_samples(light).take(4) {
                let color = value.map(rgba).unwrap_or_else(||rgb(if light {0x2563bd} else {0x79baff}));
                let border=crate::reading::colors::CalloutBorder::from_theme(&plan.after,light,id,color,a.font as f32);
                let caption = if id.is_empty() {
                    l.text("Выноска", "Callout").to_owned()
                } else {
                    format!("[!{id}]")
                };
                doc = doc.child(border.apply(div())
                    .bg(Rgba { a: 0.1, ..color }).p_2()
                    .child(div().flex().gap_2().items_center().text_color(color).font_weight(FontWeight::SEMIBOLD)
                        .child(crate::reading::callout_icons::sample(
                            plan.after.callout_styles(light).icon(id,vault::callout_kind(id)),color,a.font as f32))
                        .child(caption))
                    .child(l.text("Проверьте время отправления.", "Check the departure time.")));
            }
            let has_navigation = keys().any(|key| key.starts_with("--nav-")
                && (plan.before.get(light, key).is_some() || plan.after.get(light, key).is_some()))
                || theme_colors::TASK_KEYS.into_iter().any(|key| key.starts_with("--nav-")
                    && (plan.before.tasks(light).css(key).is_some() || plan.after.tasks(light).css(key).is_some()));
            panel = panel.child(sample).when(has_navigation, |panel| {
                panel.child(crate::tree_style::Style::from_appearance(&preview).sample(light, l)
                    .bg(rgba(get("--background-secondary", 0xf6f6f6ff, 0x262626ff))).rounded_md())
            }).child(strip).child(doc);
            let mode = if light { "light" } else { "dark" };
            for issue in plan.issues.iter().filter(|i| i.mode == mode) {
                let reason = match issue.reason {
                    "unsupportedSvg" => l.text("Нужна статическая SVG-иконка без ссылок, стилей и скриптов", "Use a static SVG icon without links, styles or scripts"),
                    "unsupportedIcon" => l.text("Укажите имя иконки Lucide, например lucide-star", "Use a Lucide icon name such as lucide-star"),
                    "unsupportedOpacity" => l.text("Укажите число от 0 до 1 или процент", "Use a value from 0 to 1 or a percentage"),
                    "unsupportedLength" => l.text("Проверьте размер и единицу измерения", "Check length and unit"),
                    "unsupportedBulletBorder" => l.text("Укажите none или сплошную рамку, например 1px solid currentColor", "Use none or a solid border such as 1px solid currentColor"),
                    "unsupportedBulletTransform" => l.text("Проверьте двумерные преобразования маркера", "Check the bullet’s 2D transforms"),
                    "unsupportedNumbering" => l.text("Выберите десятичную, буквенную, римскую нумерацию или none", "Use decimal, alphabetic, Roman numbering or none"),
                    "unsupportedDecoration" => l.text("Укажите line-through или none", "Use line-through or none"),
                    "alphaNotSupported" => {
                        l.text("Нужен непрозрачный цвет", "Opaque color required")
                    }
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
            for key in theme_colors::TASK_KEYS {
                let old = plan.before.tasks(light).css(key);
                let new = plan.after.tasks(light).css(key);
                if old.is_some() || new.is_some() {
                    let auto = || l.text("Авто", "Auto").to_owned();
                    panel = panel.child(div().text_xs().child(format!("{}  {} → {}",
                        key, old.unwrap_or_else(auto), new.unwrap_or_else(auto))));
                }
            }
            for key in plan.before.callout_style_keys(&plan.after) {
                let old=plan.before.callout_styles(light).css(key);
                let new=plan.after.callout_styles(light).css(key);
                if old.is_some() || new.is_some() {
                    if key.ends_with(theme_colors::ICON) {
                        let id=key.split_once("data-callout=\"")
                            .and_then(|(_,end)|end.split_once('"')).map_or("",|(id,_)|id);
                        let sample=|theme:&Colors| {
                            let shown=div().flex().gap_1().items_center();
                            let Some(icon)=theme.callout_styles(light).icon_rule(key) else {
                                return shown.child(l.text("Авто","Auto"));
                            };
                            let ink=theme.callout(light,id).map(rgba).unwrap_or(fg);
                            let name=match &icon {
                                theme_colors::CalloutIcon::Svg(_)=>format!("SVG · {}",&icon.name()[4..12]),
                                _=>icon.name().to_owned(),
                            };
                            shown.child(div().p_1().bg(bg)
                                .child(crate::reading::callout_icons::sample(icon,ink,22.))).child(name)
                        };
                        panel=panel.child(div().text_xs().child(key.to_owned()))
                            .child(div().flex().flex_wrap().gap_2().items_center().text_xs()
                                .child(sample(&plan.before)).child("→").child(sample(&plan.after)));
                        continue;
                    }
                    let auto = || l.text("Авто", "Auto").to_owned();
                    panel=panel.child(div().text_xs().child(format!("{}  {} → {}",key,
                        old.unwrap_or_else(auto),new.unwrap_or_else(auto))));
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
                s.css_review = None;
                s.error.clear();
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
    let border = rgb(if light {0xd6d2df} else {0x47454f});
    let mut table = div().flex().flex_col().mt_1().text_sm();
    for (index, labels) in [
        [lang.text("Город", "City"), lang.text("День", "Day"), lang.text("Время", "Time")],
        [lang.text("Казань", "Kazan"), lang.text("Пн", "Mon"), "09:00"],
        [lang.text("Самара", "Samara"), lang.text("Вт", "Tue"), "14:30"],
    ].into_iter().enumerate() {
        let header = index == 0;
        let palette = TablePalette::resolve(header, index == 2, css);
        let stroke = palette.border.unwrap_or(border);
        let mut row = div().flex().group("css-preview-row")
            .text_color(palette.text.unwrap_or(fg))
            .border_l_1().border_b_1().border_color(stroke)
            .when(header, |d| d.border_t_1().font_weight(FontWeight::SEMIBOLD));
        for (column,label) in labels.into_iter().enumerate() {
            let background = palette.cell(column).or_else(|| {
                header.then(|| rgb(if light {0xf0edf6} else {0x2d2b34}))
            });
            let cell = div().flex_1().min_w_0().px_2().py_1().overflow_hidden()
                .border_r_1().border_color(stroke)
                .when_some(background, |d, c| d.bg(c))
                .when_some(palette.hover, |d, c| d.group_hover("css-preview-row", move |s| s.bg(c)))
                .child(label);
            row = row.child(cell);
        }
        table = table.child(row);
    }
    table
}
