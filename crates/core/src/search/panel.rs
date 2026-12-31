use super::{
    Results,
    parser::{Expr, Scope},
};
use crate::{Vault, index::Scan};
use serde::{Deserialize, Serialize};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchOrder {
    #[default]
    Relevance,
    Name,
    NameDescending,
    ModifiedNewest,
    ModifiedOldest,
    CreatedNewest,
    CreatedOldest,
}
impl SearchOrder {
    pub const SEARCH: [Self; 7] = [
        Self::Relevance,
        Self::Name,
        Self::NameDescending,
        Self::ModifiedNewest,
        Self::ModifiedOldest,
        Self::CreatedNewest,
        Self::CreatedOldest,
    ];
    // Backlinks only sort by file metadata.
    pub const ALL: [Self; 6] = [
        Self::Name,
        Self::NameDescending,
        Self::ModifiedNewest,
        Self::ModifiedOldest,
        Self::CreatedNewest,
        Self::CreatedOldest,
    ];
    pub fn label_in(self, lang: crate::UiLanguage) -> &'static str {
        lang.text(
            self.label(),
            match self {
                Self::Relevance => "Relevance",
                Self::Name => "Name · A → Z",
                Self::NameDescending => "Name · Z → A",
                Self::ModifiedNewest => "Modified · Newest first",
                Self::ModifiedOldest => "Modified · Oldest first",
                Self::CreatedNewest => "Created · Newest first",
                Self::CreatedOldest => "Created · Oldest first",
            },
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Relevance => "По релевантности",
            Self::Name => "Имя · А → Я",
            Self::NameDescending => "Имя · Я → А",
            Self::ModifiedNewest => "Изменены · новые сверху",
            Self::ModifiedOldest => "Изменены · старые сверху",
            Self::CreatedNewest => "Созданы · новые сверху",
            Self::CreatedOldest => "Созданы · старые сверху",
        }
    }
    pub(crate) fn sorted<'a>(
        self,
        v: &'a Vault,
        paths: impl Iterator<Item = &'a String>,
        cancel: &impl Fn() -> bool,
    ) -> Vec<&'a str> {
        self.sorted_with_scan(v, paths, cancel, &mut Scan::default())
    }

    pub(super) fn sorted_with_scan<'a>(
        self,
        v: &'a Vault,
        paths: impl Iterator<Item = &'a String>,
        cancel: &impl Fn() -> bool,
        scan: &mut Scan,
    ) -> Vec<&'a str> {
        let by_name = matches!(self, Self::Relevance | Self::Name | Self::NameDescending);
        let descending = matches!(
            self,
            Self::NameDescending | Self::ModifiedNewest | Self::CreatedNewest
        );
        let mut keys = Vec::with_capacity(v.paths.len());
        for path in paths {
            if cancel() {
                return vec![];
            }
            let time = if by_name {
                None
            } else {
                scan.time(
                    &v.root,
                    path,
                    matches!(self, Self::CreatedNewest | Self::CreatedOldest),
                )
            };
            let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
            keys.push((
                path.as_str(),
                name.strip_suffix(".md").unwrap_or(&name).to_owned(),
                time,
            ));
        }
        keys.sort_unstable_by(|(p, a, t), (q, b, u)| {
            let key = if by_name { a.cmp(b) } else { t.cmp(u) };
            t.is_none()
                .cmp(&u.is_none())
                .then(if descending { key.reverse() } else { key })
                .then_with(|| a.cmp(b))
                .then_with(|| p.cmp(q))
        });
        keys.into_iter().map(|(p, _, _)| p).collect()
    }
}

#[derive(Default, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct SearchPreferences {
    pub order: SearchOrder,
    pub explain: bool,
    pub collapsed: bool,
    pub extended: bool,
    pub history_off: bool,
    pub excluded: String,
    pub recent: Vec<String>,
    // Parallel prefix only. Older entries without a saved mode use the
    // receiving panel's current setting. Never store another copy of a query.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub recent_case: Vec<bool>,
}
impl SearchPreferences {
    pub fn remember(&mut self, query: &str) {
        self.remember_with_case(query, false);
    }
    pub fn forget_recent(&mut self, query: &str) {
        self.recent_case.truncate(self.recent.len());
        for i in (0..self.recent.len()).rev() {
            if self.recent[i] == query {
                self.recent.remove(i);
                if i < self.recent_case.len() {
                    self.recent_case.remove(i);
                }
            }
        }
    }
    pub fn remember_with_case(&mut self, query: &str, case: bool) {
        let s = query.trim();
        if self.history_off || s.is_empty() || s.len() > 4096 || s.contains(['\n', '\r']) {
            return;
        }
        self.forget_recent(s);
        self.recent.insert(0, s.to_owned());
        self.recent_case.insert(0, case);
        self.recent.truncate(20);
        self.recent_case.truncate(20);
    }
}
#[derive(Clone, Copy)]
pub struct SearchRequest<'a> {
    pub query: &'a str,
    pub offset: usize,
    pub case: bool,
    pub order: Option<SearchOrder>,
    pub extended: bool,
    pub embedded: bool,
    pub excluded: &'a str,
    pub position: Option<&'a super::SearchPosition>,
    pub viewport: Option<&'a crate::SearchViewport>,
}
impl<'a> SearchRequest<'a> {
    pub fn new(query: &'a str, offset: usize, case: bool) -> Self {
        Self {
            query,
            offset,
            case,
            order: None,
            extended: false,
            embedded: false,
            excluded: "",
            position: None,
            viewport: None,
        }
    }
    pub fn with_position(mut self, position: Option<&'a super::SearchPosition>) -> Self {
        self.position = position;
        self
    }
    pub fn with_viewport(mut self, viewport: Option<&'a crate::SearchViewport>) -> Self {
        self.viewport = viewport;
        self
    }
    pub const BLOCK_SIZE: usize = 10;
    pub fn block(query: &'a str, offset: usize) -> Self {
        Self {
            order: Some(SearchOrder::Name),
            embedded: true,
            ..Self::new(query, offset, false)
        }
    }
    pub fn panel(
        query: &'a str,
        offset: usize,
        case: bool,
        settings: &'a SearchPreferences,
    ) -> Self {
        Self {
            query,
            offset,
            case,
            order: Some(settings.order),
            extended: settings.extended,
            embedded: false,
            excluded: &settings.excluded,
            position: None,
            viewport: None,
        }
    }
}

impl Results {
    pub fn explanation_in(&self, lang: crate::UiLanguage) -> &str {
        lang.text(&self.explanation, &self.explanation_en)
    }

    pub fn explain_block(query: &str) -> Result<(String, String), &'static str> {
        let expr = Expr::parse(query.trim(), false)?;
        Ok((
            expr.describe(crate::UiLanguage::Ru),
            expr.describe(crate::UiLanguage::En),
        ))
    }
}

impl Expr {
    pub(super) fn describe(&self, lang: crate::UiLanguage) -> String {
        match self {
            Self::All(terms) | Self::Any(terms) => {
                let join = if matches!(self, Self::All(_)) {
                    lang.text(" и ", " and ")
                } else {
                    lang.text(" или ", " or ")
                };
                format!(
                    "({})",
                    terms
                        .iter()
                        .map(|item| item.describe(lang))
                        .collect::<Vec<_>>()
                        .join(join)
                )
            }
            Self::Not(expr) => format!(
                "{} {}",
                lang.text("исключить", "exclude"),
                expr.describe(lang)
            ),
            Self::In(scope, expr) => {
                let label = match scope {
                    Scope::Content => lang.text("в тексте", "in content"),
                    Scope::File => lang.text("в имени файла", "in filename"),
                    Scope::Path => lang.text("в пути", "in path"),
                    Scope::Line => lang.text("в одной строке", "on the same line"),
                    Scope::Section => lang.text("в одном разделе", "in the same section"),
                    Scope::Block => lang.text("в одном блоке", "in the same block"),
                    Scope::Task(None) => lang.text("в задаче", "in a task"),
                    Scope::Task(Some(true)) => {
                        lang.text("в выполненной задаче", "in a completed task")
                    }
                    Scope::Task(Some(false)) => {
                        lang.text("в открытой задаче", "in an incomplete task")
                    }
                    Scope::Tag => lang.text("метка", "tag"),
                };
                format!("{label} {}", expr.describe(lang))
            }
            Self::Field(key, value) => {
                let key = key.describe(lang);
                match value {
                    Some(v) => format!(
                        "{} {key} {} {}",
                        lang.text("свойство", "property"),
                        lang.text("со значением", "with value"),
                        v.describe(lang)
                    ),
                    None => format!("{} {key}", lang.text("есть свойство", "has property")),
                }
            }
            Self::Wiki {
                target,
                embed,
                case,
            } => {
                let kind = if *embed {
                    lang.text("вложение", "embed")
                } else {
                    lang.text("ссылка", "link")
                };
                let suffix = if *case {
                    lang.text(" с учётом регистра", " (case sensitive)")
                } else {
                    ""
                };
                format!("{kind} [[{target}]]{suffix}")
            }
            Self::Pattern { literal, re, case } => {
                let text = literal.as_ref().map_or_else(
                    || format!("{} /{}/", lang.text("выражение", "expression"), re.as_str()),
                    |s| format!("«{s}»"),
                );
                if *case {
                    format!(
                        "{text}{}",
                        lang.text(" с учётом регистра", " (case sensitive)")
                    )
                } else {
                    text
                }
            }
            Self::Exists => lang.text("любое содержимое", "any content").into(),
            Self::Null => lang.text("без значения", "no value").into(),
            Self::Compare(op, n) => format!("{op} {n}"),
            Self::Calendar(op, _, date) => format!("{op} {date}"),
        }
    }
}
