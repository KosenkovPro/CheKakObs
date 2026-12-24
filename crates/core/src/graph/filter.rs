use super::{Index, Kind, Layout, Options};
use crate::{Exclusions, Result, Vault, search::GraphExpr};

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub query: String,
    pub color: u32,
}
impl Group {
    pub const LIMIT: usize = 24;
}

enum Predicate {
    Path(String),
    Search(GraphExpr),
}
impl Predicate {
    fn parse(query: &str) -> Result<Self> {
        let q = query.trim();
        // Legacy path filters accepted unquoted names with spaces. Preserve
        // them unless the rest of the line contains another search clause.
        if let Some(path) = q.strip_prefix("path:")
            && !path.contains([':', '"', '(', ')'])
            && !path.starts_with('/')
            && !path.contains(" OR ")
            && !path.contains(" -")
            && !path.contains(" [")
        {
            return Ok(Self::Path(path.trim().to_lowercase()));
        }
        // Keep plain, multi-word path fragments from existing layouts.
        if q.starts_with(['[', '-', '('])
            || q.starts_with("![[")
            || q.contains(':')
            || q.contains(" OR ")
        {
            Ok(Self::Search(GraphExpr::parse(q)?))
        } else {
            Ok(Self::Path(q.to_lowercase()))
        }
    }

    fn matches(
        &self,
        v: &Vault,
        kind: Kind,
        path: &str,
        tags: &[&str],
        lower: &mut Option<String>,
        text: &mut Option<Option<String>>,
    ) -> bool {
        match self {
            Self::Path(q) => {
                q.is_empty() || lower.get_or_insert_with(|| path.to_lowercase()).contains(q)
            }
            Self::Search(expr) => {
                if let Some(hit) = expr.indexed(path, tags) {
                    return hit;
                }
                if !matches!(kind, Kind::Note | Kind::Canvas) {
                    return false;
                }
                text.get_or_insert_with(|| {
                    v.search_document(path, false).map(|d| {
                        let s = d.text.strip_prefix('\u{feff}').unwrap_or(&d.text);
                        if s.len() == d.text.len() && !s.contains("\r\n") {
                            d.text
                        } else {
                            s.replace("\r\n", "\n")
                        }
                    })
                })
                .as_ref()
                .is_some_and(|s| expr.matches(path, s))
            }
        }
    }
}

pub struct Selection {
    visible: Vec<bool>,
    pub group_ids: Vec<Option<usize>>,
    pub skipped: usize,
}
impl Index {
    pub fn select(
        &self,
        v: &Vault,
        query: &str,
        groups: &[Group],
        excluded: &Exclusions,
        cancel: impl Fn() -> bool,
    ) -> Result<Selection> {
        if groups.len() > Group::LIMIT {
            return Err("Слишком много групп графа".into());
        }
        let filter = Predicate::parse(query).map_err(|e| format!("Фильтр графа · {e}"))?;
        let rules = groups
            .iter()
            .enumerate()
            .map(|(i, g)| Predicate::parse(&g.query).map_err(|e| format!("Группа {} · {e}", i + 1)))
            .collect::<Result<Vec<_>>>()?;
        let mut tags = vec![Vec::<&str>::new(); self.nodes.len()];
        for edge in &self.links {
            if self.nodes[edge.to].kind == Kind::Tag {
                tags[edge.from].push(&edge.raw)
            }
        }
        let mut result = Selection {
            visible: vec![false; self.nodes.len()],
            group_ids: vec![None; self.nodes.len()],
            skipped: 0,
        };
        for (i, node) in self.nodes.iter().enumerate() {
            if cancel() {
                return Err("Фильтрация графа отменена".into());
            }
            if node.kind == Kind::Tag {
                tags[i].push(&node.path)
            } else if excluded.matches(&node.path) {
                continue;
            }
            let mut lower = None;
            let mut text = None;
            let mut matches = |p: &Predicate| {
                p.matches(v, node.kind, &node.path, &tags[i], &mut lower, &mut text)
            };
            result.visible[i] = matches(&filter);
            if result.visible[i] {
                for (j, p) in rules.iter().enumerate() {
                    if !groups[j].query.trim().is_empty() && matches(p) {
                        result.group_ids[i] = Some(j);
                        break;
                    }
                }
            }
            if matches!(text, Some(None)) {
                result.skipped += 1
            }
        }
        Ok(result)
    }

    pub fn layout_selected(
        &self,
        options: &Options,
        excluded: &Exclusions,
        selection: &Selection,
        cancel: impl Fn() -> bool,
    ) -> Layout {
        self.layout_matching(
            options,
            excluded,
            |id, _| selection.visible.get(id) == Some(&true),
            cancel,
        )
    }
}
