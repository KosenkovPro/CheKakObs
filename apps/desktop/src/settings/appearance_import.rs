use super::*;
use crate::fonts::Family;
use crate::mcp_session::digest_hex;
use gpui_component::checkbox::Checkbox;
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq)]
enum Choice {
    Theme(Scheme),
    Font(u8, bool),
    Wheel(bool),
    Accent(String),
    Ribbon(bool),
    Family(Family, String, bool, Vec<String>),
}
impl Choice {
    fn label(&self, l: vault::UiLanguage) -> &'static str {
        match self {
            Self::Theme(_) => l.text("Тема", "Theme"),
            Self::Wheel(_) => l.text("Размер текста колесом", "Adjust font size with mouse wheel"),
            Self::Font(..) => l.text("Размер текста", "Font size"),
            Self::Accent(_) => l.text("Акцент", "Accent"),
            Self::Family(f, ..) => f.label(l),
            Self::Ribbon(_) => l.text("Лента", "Ribbon"),
        }
    }
    fn value(&self, l: vault::UiLanguage) -> String {
        match self {
            Self::Theme(mode) => mode.label(l).into(),
            Self::Font(n, true) => format!("{} · {n} px", l.text("Авто", "Auto")),
            Self::Font(n, false) => format!("{n} px"),
            Self::Accent(id) if id.is_empty() => l.text("По умолчанию", "Default").into(),
            Self::Accent(id) => id.clone(),
            Self::Family(_, _, true, _) => {
                l.text("Моноширинный режим", "Monospace override").into()
            }
            Self::Family(_, name, ..) if name.is_empty() => {
                l.text("Системный", "System default").into()
            }
            Self::Family(_, name, ..) => name.clone(),
            Self::Ribbon(true) | Self::Wheel(true) => l.text("Вкл.", "On").into(),
            Self::Ribbon(false) | Self::Wheel(false) => l.text("Выкл.", "Off").into(),
        }
    }
}
#[derive(Clone, Debug)]
struct Row {
    key: &'static str,
    before: Choice,
    after: Option<Choice>,
    selected: bool,
    skipped_fonts: usize,
}
impl Row {
    fn selectable(&self) -> bool {
        self.after.as_ref().is_some_and(|v| v != &self.before)
    }
}
#[derive(Clone)]
pub(crate) struct Plan {
    pub(super) session: Arc<()>,
    source: String,
    original: vault::Appearance,
    rows: Vec<Row>,
    ignored: usize,
}
impl Plan {
    pub(crate) fn build(d: &Desk, source: &str) -> Result<Self, &'static str> {
        if source.len() > 65536 {
            return Err("appearance.json exceeds 64 KiB");
        }
        let vault::shortcut_import::UniqueEntries(mut map) =
            serde_json::from_str::<vault::shortcut_import::UniqueEntries<Value>>(
                source.trim_start_matches('\u{feff}'),
            )
            .map_err(|_| "Expected appearance.json with up to 512 unique fields")?;
        let a = &d.appearance;
        let mut rows = Vec::new();
        for (key, before) in [
            ("theme", Choice::Theme(Scheme::current(a))),
            (
                "baseFontSize",
                Choice::Font(a.note_font(), a.manual_font().is_none()),
            ),
            ("baseFontSizeAction", Choice::Wheel(a.font_wheel)),
            ("accentColor", Choice::Accent(a.accent.clone())),
            ("showRibbon", Choice::Ribbon(a.ribbon)),
        ]
        .into_iter()
        .chain(Family::ALL.map(|f| {
            (
                f.key(),
                Choice::Family(
                    f,
                    f.current(a).to_owned(),
                    f == Family::Text && a.mono,
                    f.order(a).to_vec(),
                ),
            )
        })) {
            let Some(v) = map.remove(key) else { continue };
            let mut skipped_fonts = 0;
            let after = match &before {
                Choice::Wheel(_) => v.as_bool().map(Choice::Wheel),
                Choice::Theme(_) => match v.as_str() {
                    Some("obsidian") => Some(Choice::Theme(Scheme::Dark)),
                    Some("moonstone") => Some(Choice::Theme(Scheme::Light)),
                    Some("system") => Some(Choice::Theme(Scheme::System)),
                    _ => None,
                },
                Choice::Font(..) => v
                    .as_u64()
                    .filter(|n| (10..=32).contains(n))
                    .map(|n| Choice::Font(n as u8, false)),
                Choice::Accent(_) => match v.as_str() {
                    Some("") => Some(Choice::Accent(String::new())),
                    Some(s) => accent::hex(s).map(|c| Choice::Accent(format!("#{c:06x}"))),
                    None => None,
                },
                Choice::Family(f, ..) => v.as_str().and_then(crate::fonts::from_list).and_then(
                    |(name, skipped, order)| {
                        skipped_fonts = skipped;
                        name.map(|n| Choice::Family(*f, n.into(), false, order))
                    },
                ),
                Choice::Ribbon(_) => v.as_bool().map(Choice::Ribbon),
            };
            let mut row = Row {
                key,
                before,
                after,
                selected: false,
                skipped_fonts,
            };
            // The gesture mapping requires explicit opt-in in the preview.
            row.selected = row.selectable() && !matches!(row.before, Choice::Wheel(_));
            rows.push(row);
        }
        Ok(Self {
            session: d.vault_session.clone(),
            source: digest_hex(source),
            original: a.persisted(),
            rows,
            ignored: map.len(),
        })
    }
    pub(super) fn set_row(&mut self, index: usize, selected: bool) -> Result<(), &'static str> {
        let row = self
            .rows
            .get_mut(index)
            .filter(|r| r.selectable())
            .ok_or("Unavailable appearance row")?;
        row.selected = selected;
        Ok(())
    }
    pub(crate) fn select(&mut self, only: &Value) -> Result<(), &'static str> {
        let mut keys = std::collections::BTreeSet::new();
        for v in only.as_array().ok_or("Expected source keys")? {
            if !keys.insert(v.as_str().ok_or("Expected key")?) {
                return Err("Duplicate selection");
            }
        }
        for r in &mut self.rows {
            r.selected = r.selectable() && keys.remove(r.key);
        }
        if !keys.is_empty() {
            return Err("Select only supported changes");
        }
        Ok(())
    }
    pub(crate) fn token(&self) -> String {
        digest_hex(&format!(
            "appearance/{:p}/{}/{:?}/{:?}",
            Arc::as_ptr(&self.session),
            self.source,
            self.original,
            self.rows
        ))
    }
    pub(crate) fn count(&self) -> usize {
        self.rows.iter().filter(|r| r.selected).count()
    }
    pub(crate) fn describe(&self) -> Value {
        let l = vault::UiLanguage::En;
        let rows = self
            .rows
            .iter()
            .map(|r| {
                let mut item = json!({"source":r.key,"before":r.before.value(l),
                "after":r.after.as_ref().map(|v|v.value(l)),
                "selectable":r.selectable(),"selected":r.selected});
                if let Choice::Family(_, _, _, before) = &r.before {
                    item["skippedFonts"] = json!(r.skipped_fonts);
                    item["beforeOrder"] = json!(before);
                    if let Some(Choice::Family(_, _, _, order)) = &r.after {
                        item["afterOrder"] = json!(order);
                    }
                }
                if matches!(r.before, Choice::Wheel(_)) {
                    item["setting"] = json!("fontWheel");
                    item["requiresSelection"] = json!(true);
                }
                item
            })
            .collect::<Vec<_>>();
        json!({"scope":"allVaults","token":self.token(),"changes":self.count(),"items":rows,"ignored":self.ignored})
    }
    pub(super) fn apply(&self, a: &mut vault::Appearance) -> vault::Result<()> {
        if a.persisted() != self.original || self.count() == 0 {
            return Err(a
                .language
                .text("Повторите просмотр оформления.", "Review appearance again.")
                .into());
        }
        for row in self.rows.iter().filter(|r| r.selected) {
            match row.after.as_ref().ok_or("Unsupported appearance setting")? {
                Choice::Theme(mode) => mode.set(a),
                Choice::Font(v, _) => a.set_note_font(Some(*v)),
                Choice::Wheel(v) => a.font_wheel = *v,
                Choice::Accent(v) => a.accent.clone_from(v),
                Choice::Family(f, name, _, order) => f.import(a, name, order),
                Choice::Ribbon(v) => a.ribbon = *v,
            }
        }
        Ok(())
    }
}

impl Preferences {
    pub(super) fn appearance_import_panel(&self, bg: Rgba, muted: Rgba, cx: &Context<Self>) -> Div {
        let l = self.language;
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .py_2()
            .border_b_1()
            .border_color(bg);
        let button = |id: &'static str, title: String| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(title.clone())
                .tab_index(0)
                .cursor_pointer()
                .rounded_md()
                .bg(bg)
                .px_2()
                .py_1()
                .child(title)
        };
        let Some(plan) = &self.appearance_import else {
            return panel
                .child(
                    button(
                        "appearance-paste",
                        l.text(
                            "Импортировать appearance.json из буфера обмена…",
                            "Import appearance.json from clipboard…",
                        )
                        .into(),
                    )
                    .on_click(cx.listener(|s, _, _, cx| {
                        let Some(owner) = s.desk.upgrade() else {
                            return;
                        };
                        let d = owner.read(cx);
                        if !Arc::ptr_eq(&s.vault_session, &d.vault_session) {
                            return;
                        }
                        let input = cx
                            .read_from_clipboard()
                            .and_then(|i| i.text())
                            .unwrap_or_default();
                        match Plan::build(d, &input) {
                            Ok(plan) => {
                                s.appearance_import = Some(plan);
                                s.error.clear();
                            }
                            Err(_) => s.error = s
                                .language
                                .text(
                                    "Нужен appearance.json до 64 КиБ и 512 полей без повторов.",
                                    "Supply appearance.json up to 64 KiB and 512 unique fields.",
                                )
                                .into(),
                        }
                        cx.notify();
                    })),
                )
                .child(div().text_xs().text_color(muted).child(l.text(
                    "Тема, шрифты, размер текста, акцент и лента для всех хранилищ. CSS не загружается.",
                    "Theme, fonts, size, accent and ribbon across all vaults. CSS is not loaded.",
                )));
        };
        let token = plan.token();
        panel = panel
            .child(l.text("Оформление для всех хранилищ", "Appearance for all vaults"))
            .child(div().text_xs().text_color(muted).child(format!(
                "{} {} · {} {}",
                l.text("Выбрано", "Selected"),
                plan.count(),
                l.text("Пропущено полей", "Ignored fields"),
                plan.ignored
            )));
        for (i, row) in plan.rows.iter().enumerate() {
            let label = row.before.label(l);
            let before = row.before.value(l);
            if let Choice::Family(_, _, _, old) = &row.before
                && let Some(Choice::Family(_, _, _, new)) = &row.after
                && old != new
            {
                let show = |names: &[String]| {
                    if names.is_empty() {
                        l.text("Без списка", "No list").to_owned()
                    } else {
                        names.join(" → ")
                    }
                };
                panel = panel.child(div().text_xs().text_color(muted).child(format!(
                    "{label} · {} {}\n{} {}",
                    l.text("Было", "Previous"),
                    show(old),
                    l.text("Станет", "New"),
                    show(new)
                )));
            }
            if row.skipped_fonts > 0 {
                panel = panel.child(div().text_xs().text_color(muted).child(format!(
                    "{label} · {} {}",
                    l.text("Пропущено недоступных шрифтов", "Unavailable fonts skipped"),
                    row.skipped_fonts
                )));
            }
            if matches!(row.before, Choice::Wheel(_)) && row.selectable() {
                panel = panel.child(div().text_xs().text_color(muted).child(l.text(
                    "baseFontSizeAction · выберите для переноса жеста Ctrl/Cmd + колесо.",
                    "baseFontSizeAction · select to import Ctrl/Cmd + wheel.",
                )));
            }
            if !row.selectable() {
                let status = if row.after.is_some() {
                    before.as_str()
                } else {
                    if matches!(row.before, Choice::Family(..)) {
                        l.text("Нет подходящего шрифта", "No matching installed font")
                    } else {
                        l.text("Не поддерживается", "Unsupported")
                    }
                };
                panel = panel.child(div().text_color(muted).child(format!("{label} · {status}")));
                continue;
            }
            let expected = token.clone();
            let after = row.after.as_ref().unwrap().value(l);
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Checkbox::new(("appearance-choice", i))
                            .checked(row.selected)
                            .label(format!("{label} · {before} → {after}"))
                            .on_click(cx.listener(move |s, v: &bool, _, cx| {
                                if let Some(plan) = &mut s.appearance_import
                                    && plan.token() == expected
                                {
                                    plan.rows[i].selected = *v;
                                    cx.notify();
                                }
                            })),
                    )
                    .when_some(accent::hex(&after), |el, color| {
                        el.child(
                            div()
                                .size(px(16.))
                                .rounded_full()
                                .bg(rgb(color))
                                .border_1()
                                .border_color(muted),
                        )
                    }),
            );
        }
        let mut controls = div().flex().gap_2().child(
            button("appearance-cancel", l.text("Отмена", "Cancel").into()).on_click(cx.listener(
                |s, _, _, cx| {
                    s.cancel_review("appearance");
                    cx.notify();
                },
            )),
        );
        if plan.count() > 0 {
            controls = controls.child(
                button(
                    "appearance-apply",
                    l.text("Применить для всех хранилищ", "Apply to all vaults")
                        .into(),
                )
                .on_click(cx.listener(move |s, _, _, cx| {
                    let Some(plan) = &s.appearance_import else {
                        return;
                    };
                    if plan.token() != token {
                        return;
                    }
                    s.apply(Setting::ImportAppearance(Box::new(plan.clone())), cx);
                    if s.error.is_empty() {
                        s.appearance_import = None;
                    }
                    cx.notify();
                })),
            );
        }
        panel.child(controls)
    }
}
