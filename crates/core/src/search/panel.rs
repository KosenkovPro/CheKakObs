use super::{
    Results,
    parser::{Expr, Scope},
};
use crate::{Vault, index::Scan};
use serde::{Deserialize, Serialize};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchOrder {
    #[default]
    Name,
    NameDescending,
    ModifiedNewest,
    ModifiedOldest,
    CreatedNewest,
    CreatedOldest,
}
impl SearchOrder {
    pub const ALL: [Self; 6] = [
        Self::Name,
        Self::NameDescending,
        Self::ModifiedNewest,
        Self::ModifiedOldest,
        Self::CreatedNewest,
        Self::CreatedOldest,
    ];
    pub fn label(self) -> &'static str {
        match self {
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
        let mut scan = Scan::default();
        let by_name = matches!(self, Self::Name | Self::NameDescending);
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
}
impl SearchPreferences {
    pub fn remember(&mut self, query: &str) {
        let s = query.trim();
        if self.history_off || s.is_empty() || s.len() > 4096 || s.contains(['\n', '\r']) {
            return;
        }
        self.recent.retain(|entry| entry != s);
        self.recent.insert(0, s.to_owned());
        self.recent.truncate(20)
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
        }
    }
    pub fn with_position(mut self, position: Option<&'a super::SearchPosition>) -> Self {
        self.position = position;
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
        }
    }
}

impl Results {
    pub fn copy_text(&self, wiki: bool) -> Option<String> {
        if self.error.is_some() || self.paths.is_empty() || self.files != self.paths.len() {
            return None;
        }
        let mut output = String::new();
        for path in &self.paths {
            if !output.is_empty() {
                output.push('\n')
            }
            if wiki {
                output.push_str("- [[");
                output.push_str(path.strip_suffix(".md").unwrap_or(path));
                output.push_str("]]")
            } else {
                output.push_str(path)
            }
        }
        Some(output)
    }
}

impl Expr {
    pub(super) fn describe(&self) -> String {
        match self {
            Self::All(terms) | Self::Any(terms) => {
                let join = if matches!(self, Self::All(_)) {
                    " и "
                } else {
                    " или "
                };
                format!(
                    "({})",
                    terms
                        .iter()
                        .map(Self::describe)
                        .collect::<Vec<_>>()
                        .join(join)
                )
            }
            Self::Not(expr) => format!("исключить {}", expr.describe()),
            Self::In(scope, expr) => {
                let label = match scope {
                    Scope::Content => "в тексте",
                    Scope::File => "в имени файла",
                    Scope::Path => "в пути",
                    Scope::Line => "в одной строке",
                    Scope::Section => "в одном разделе",
                    Scope::Block => "в одном блоке",
                    Scope::Task(None) => "в задаче",
                    Scope::Task(Some(true)) => "в выполненной задаче",
                    Scope::Task(Some(false)) => "в открытой задаче",
                    Scope::Tag => "метка",
                };
                format!("{label} {}", expr.describe())
            }
            Self::Field(key, value) => {
                let key = key.describe();
                match value {
                    Some(v) => format!("свойство {key} со значением {}", v.describe()),
                    None => format!("есть свойство {key}"),
                }
            }
            Self::Wiki {
                target,
                embed,
                case,
            } => {
                let kind = if *embed {
                    "вложение"
                } else {
                    "ссылка"
                };
                let suffix = if *case {
                    " с учётом регистра"
                } else {
                    ""
                };
                format!("{kind} [[{target}]]{suffix}")
            }
            Self::Pattern { literal, re, case } => {
                let text = literal.as_ref().map_or_else(
                    || format!("выражение /{}/", re.as_str()),
                    |s| format!("«{s}»"),
                );
                if *case {
                    format!("{text} с учётом регистра")
                } else {
                    text
                }
            }
            Self::Exists => "любое содержимое".into(),
            Self::Null => "без значения".into(),
            Self::Compare(op, n) => format!("{op} {n}"),
        }
    }
}
