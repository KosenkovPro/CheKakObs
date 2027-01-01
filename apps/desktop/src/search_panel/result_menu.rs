use super::*;

#[derive(Clone, Copy)]
pub(crate) enum ResultAction {
    Open(SearchOpen),
    Copy(&'static str),
    Checked(MatchPart),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MatchPart {
    Text,
    Paragraph,
    Section,
    Embed,
    Block,
    BlockEmbed,
    SectionUri,
    BlockUri,
    ObsidianSectionUri,
    ObsidianBlockUri,
}

impl MatchPart {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Text => "fullMatch",
            Self::Paragraph => "fullParagraph",
            Self::Section => "sectionLink",
            Self::Embed => "sectionEmbed",
            Self::Block => "blockLink",
            Self::BlockEmbed => "blockEmbed",
            Self::SectionUri => "sectionUri",
            Self::BlockUri => "blockUri",
            Self::ObsidianSectionUri => "obsidianSectionUri",
            Self::ObsidianBlockUri => "obsidianBlockUri",
        }
    }

    pub(crate) fn needs_note(self) -> bool {
        !matches!(self, Self::Text | Self::Paragraph)
    }

    pub(crate) fn parse(part: &str) -> Option<Self> {
        match part {
            "fullMatch" => Some(Self::Text),
            "fullParagraph" => Some(Self::Paragraph),
            "sectionLink" => Some(Self::Section),
            "sectionEmbed" => Some(Self::Embed),
            "blockLink" => Some(Self::Block),
            "blockEmbed" => Some(Self::BlockEmbed),
            "sectionUri" => Some(Self::SectionUri),
            "blockUri" => Some(Self::BlockUri),
            "obsidianSectionUri" => Some(Self::ObsidianSectionUri),
            "obsidianBlockUri" => Some(Self::ObsidianBlockUri),
            _ => None,
        }
    }
}

// This is the displayed excerpt, including any clipping applied by search.
// Never re-read a possibly different file when copying a rendered result.
pub(crate) fn copy_result(
    v: &Vault,
    path: &str,
    hit: Option<&vault::SearchHit>,
    part: &str,
) -> Option<String> {
    let text = match part {
        "path" => path.to_owned(),
        "absolute" => v.tree_absolute_path(path)?,
        "uri" | "obsidianUri" => v.document_uri(path, part == "obsidianUri")?,
        "wiki" | "markdown" => vault::Results::checked_result_link(v, path, part == "wiki")?,
        "excerpt" => {
            let h = hit?;
            let clipped = if h.match_bytes() > h.matched.len() {
                "…"
            } else {
                ""
            };
            format!("{}{}{clipped}{}", h.before, h.matched, h.after)
        }
        "highlight" => hit?.matched.clone(),
        _ => return None,
    };
    (!text.is_empty() && !text.contains('\0')).then_some(text)
}

#[derive(Default)]
pub(crate) struct ResultSource {
    vault: std::sync::Weak<Vault>,
    tab: Option<&'static str>,
    split: bool,
    window: bool,
}

impl Desk {
    pub(crate) fn result_source(&self, path: &str) -> ResultSource {
        ResultSource {
            vault: Arc::downgrade(&self.v),
            tab: self.document_tab_behavior(path),
            split: self.can_split_document(path),
            window: self.tree_window_available(path),
        }
    }
}

#[derive(Clone, Copy)]
struct HitOptions {
    excerpt: bool,
    full: bool,
    highlighted: bool,
}

impl HitOptions {
    fn new(hit: Option<&vault::SearchHit>) -> Self {
        let full = hit.is_some_and(|h| h.match_bytes() > 0);
        Self {
            full,
            excerpt: full || hit.is_some_and(|h| !h.before.is_empty() || !h.after.is_empty()),
            highlighted: hit.is_some_and(|h| !h.matched.is_empty()),
        }
    }
}

type Entry = (&'static str, ResultAction);
enum Item {
    Separator,
    Action(Entry),
    Submenu(&'static str, Vec<Entry>),
}

impl ResultSource {
    fn entries(&self, lang: vault::UiLanguage, file: &str, hit: HitOptions) -> Vec<Item> {
        use Item::{Action, Separator, Submenu};
        use ResultAction::{Checked, Copy, Open};
        let Some(v) = self.vault.upgrade() else {
            return vec![];
        };
        let note = v.contains_note(file);
        let mut items = vec![Action((
            lang.text("Открыть", "Open"),
            Open(SearchOpen::Current),
        ))];
        if let Some(behavior) = self.tab {
            items.push(Action((
                if behavior == "new" {
                    lang.text("Открыть в новой вкладке", "Open in new tab")
                } else {
                    lang.text("Открыть во вкладке", "Open in tab")
                },
                Open(SearchOpen::Duplicate),
            )));
        }
        if self.window {
            items.push(Action((
                lang.text("Открыть в новом окне", "Open in new window"),
                Open(SearchOpen::WINDOW),
            )));
        }
        if self.split {
            items.push(Action((
                lang.text("Открыть справа", "Open to the right"),
                Open(SearchOpen::split(false)),
            )));
            items.push(Action((
                lang.text("Открыть снизу", "Open below"),
                Open(SearchOpen::split(true)),
            )));
        }
        if hit.excerpt {
            items.push(Separator);
            items.push(Action((
                lang.text("Скопировать фрагмент", "Copy excerpt"),
                Copy("excerpt"),
            )));
        }
        if hit.full {
            items.push(Action((
                lang.text("Скопировать совпадение целиком", "Copy full match"),
                Checked(MatchPart::Text),
            )));
            items.push(Action((
                lang.text("Скопировать абзац целиком", "Copy full paragraph"),
                Checked(MatchPart::Paragraph),
            )));
            if note {
                let links = [
                    (
                        lang.text("Скопировать ссылку на раздел", "Copy link to section"),
                        MatchPart::Section,
                    ),
                    (
                        lang.text("Скопировать встраивание раздела", "Copy section embed"),
                        MatchPart::Embed,
                    ),
                    (
                        lang.text(
                            "Скопировать ссылку на блок с ^id",
                            "Copy link to marked block",
                        ),
                        MatchPart::Block,
                    ),
                    (
                        lang.text(
                            "Скопировать встраивание блока с ^id",
                            "Copy marked block embed",
                        ),
                        MatchPart::BlockEmbed,
                    ),
                    (
                        lang.text("URI раздела CheKakObs", "CheKakObs section URI"),
                        MatchPart::SectionUri,
                    ),
                    (
                        lang.text("URI блока CheKakObs", "CheKakObs block URI"),
                        MatchPart::BlockUri,
                    ),
                    (
                        lang.text("URI раздела Obsidian", "Obsidian section URI"),
                        MatchPart::ObsidianSectionUri,
                    ),
                    (
                        lang.text("URI блока Obsidian", "Obsidian block URI"),
                        MatchPart::ObsidianBlockUri,
                    ),
                ]
                .into_iter()
                .map(|(label, part)| (label, Checked(part)))
                .collect();
                items.push(Submenu(
                    lang.text("Ссылка на фрагмент", "Link to fragment"),
                    links,
                ));
            }
        }
        if hit.highlighted {
            items.push(Action((
                lang.text("Скопировать подсвеченный текст", "Copy highlighted text"),
                Copy("highlight"),
            )));
        }
        items.push(Separator);
        items.push(Action((
            lang.text("Скопировать путь в хранилище", "Copy vault path"),
            Copy("path"),
        )));
        for (part, label) in [
            (
                "wiki",
                lang.text("Скопировать вики-ссылку", "Copy wikilink"),
            ),
            (
                "markdown",
                lang.text("Скопировать ссылку Markdown", "Copy Markdown link"),
            ),
        ] {
            if copy_result(&v, file, None, part).is_some() {
                items.push(Action((label, Copy(part))));
            }
        }
        let mut location = Vec::new();
        for (label, part, available) in [
            (
                lang.text("Копировать абсолютный путь", "Copy absolute path"),
                "absolute",
                v.tree_absolute_path(file).is_some(),
            ),
            (
                lang.text("Копировать URI CheKakObs", "Copy CheKakObs URI"),
                "uri",
                v.document_uri(file, false).is_some(),
            ),
            (
                lang.text("Копировать URI Obsidian", "Copy Obsidian URI"),
                "obsidianUri",
                v.document_uri(file, true).is_some(),
            ),
        ] {
            if available {
                location.push((label, Copy(part)));
            }
        }
        if !location.is_empty() {
            items.push(Submenu(lang.text("Адрес файла", "File location"), location));
        }
        items
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResultPanel {
    Search,
    Query,
    Backlinks,
}

impl Desk {
    pub(crate) fn describe_result_menu(
        &self,
        file: &str,
        hit: Option<&vault::SearchHit>,
        panel: ResultPanel,
    ) -> Vec<serde_json::Value> {
        use ResultAction::{Checked, Copy, Open};
        use serde_json::json;
        let entry = |(title, action): Entry| {
            let mut item = match action {
                Open(SearchOpen::Current) if panel == ResultPanel::Backlinks && hit.is_some() => {
                    json!({"operation":"go"})
                }
                Open(SearchOpen::Current) => json!({"operation":"open"}),
                Open(SearchOpen::Duplicate) if panel == ResultPanel::Query => {
                    json!({"operation":"open","separate":true})
                }
                Open(SearchOpen::Duplicate) => json!({"operation":"duplicate"}),
                Open(SearchOpen::Place(SearchPlace::Window)) => json!({"operation":"window"}),
                Open(SearchOpen::Place(SearchPlace::Split { down })) => {
                    json!({"operation":if down {"down"} else {"right"}})
                }
                Copy(part) => json!({"operation":"copyResult","part":part,"clipboard":true}),
                Checked(part) => {
                    json!({"operation":"copyResult","part":part.id(),"clipboard":true,"verifySource":true})
                }
            };
            item["title"] = json!(title);
            item
        };
        self.result_source(file).entries(self.appearance.language, file, HitOptions::new(hit))
            .into_iter().map(|item| match item {
                Item::Separator => json!({"separator":true}),
                Item::Action(action) => entry(action),
                Item::Submenu(title, entries) => json!({"title":title,"items":entries.into_iter().map(entry).collect::<Vec<_>>()}),
            }).collect()
    }
}

pub(crate) fn result_menu(
    button: Stateful<Div>,
    lang: vault::UiLanguage,
    source: ResultSource,
    file: String,
    hit: Option<&vault::SearchHit>,
    invoke: impl Fn(ResultAction, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let invoke = std::rc::Rc::new(invoke);
    let options = HitOptions::new(hit);
    button
        .context_menu(move |mut menu, w, cx| {
            let entry = |(label, action): Entry| {
                let invoke = invoke.clone();
                PopupMenuItem::new(label).on_click(move |_, w, cx| invoke(action, w, cx))
            };
            for item in source.entries(lang, &file, options) {
                menu = match item {
                    Item::Separator => menu.separator(),
                    Item::Action(action) => menu.item(entry(action)),
                    Item::Submenu(title, actions) => {
                        let invoke = invoke.clone();
                        menu.submenu(title, w, cx, move |mut sub, _, _| {
                            for &(label, action) in &actions {
                                let invoke = invoke.clone();
                                sub = sub.item(
                                    PopupMenuItem::new(label)
                                        .on_click(move |_, w, cx| invoke(action, w, cx)),
                                );
                            }
                            sub
                        })
                    }
                };
            }
            menu
        })
        .into_any_element()
}

impl ResultAction {
    pub(crate) fn dispatch(
        self,
        v: &Vault,
        path: &str,
        hit: Option<&vault::SearchHit>,
        cx: &mut App,
    ) -> Option<SearchOpen> {
        match self {
            Self::Open(open) => Some(open),
            Self::Checked(_) => None,
            Self::Copy(part) => {
                if let Some(text) = copy_result(v, path, hit, part) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                None
            }
        }
    }
}

impl Desk {
    pub(crate) fn search_result_menu(
        &self,
        button: Stateful<Div>,
        choice: usize,
        path: &str,
        hit: Option<&vault::SearchHit>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = self.query_id;
        let desk = cx.weak_entity();
        let path = path.to_owned();
        let saved = hit.cloned();
        result_menu(
            button,
            self.appearance.language,
            self.result_source(&path),
            path.clone(),
            hit,
            move |action, w, cx| {
                let _ = desk.update(cx, |d, cx| {
                    if d.query_id != id
                        || !d.search_ready(cx)
                        || d.q.read(cx).is_composing()
                        || d.mcp_dialog_open()
                    {
                        return;
                    }
                    let Some(results) = d.results.as_ref().or(d.partial_results.as_ref()) else {
                        return;
                    };
                    let Some(group) = results.groups.iter().find(|g| g.path == path) else {
                        return;
                    };
                    if saved
                        .as_ref()
                        .is_some_and(|h| d.search_closed(&path) || !group.lines.contains(h))
                    {
                        return;
                    }
                    if let ResultAction::Checked(part) = action {
                        if let Some(hit) = saved.clone() {
                            let _ = d.copy_search_match(
                                path.clone(),
                                hit,
                                preview::SearchSource::Panel(id),
                                d.q.clone(),
                                part,
                                cx,
                            );
                        }
                        return;
                    }
                    if matches!(action, ResultAction::Copy(_)) {
                        d.search_panel.match_copy = None;
                    }
                    if let Some(open) = action.dispatch(&d.v, &path, saved.as_ref(), cx) {
                        d.click_search_row(id, choice, &path, saved.as_ref(), open, w, cx);
                    }
                });
            },
        )
    }
}
