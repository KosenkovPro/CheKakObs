use super::{Index, Kind, Layout, Options};
use crate::{Exclusions, Result, Vault, search::GraphExpr};
use std::{
    collections::HashMap,
    sync::{Arc, Weak},
};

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
// Existing layouts also allow unquoted path fragments containing spaces.
pub fn is_path_filter(query: &str) -> bool {
    let q = query.trim();
    if let Some(path) = q.strip_prefix("path:") {
        return !path.contains([':', '"', '(', ')'])
            && !path.starts_with('/')
            && !path.contains(" OR ")
            && !path.contains(" -")
            && !path.contains(" [");
    }
    !q.starts_with(['[', '-', '('])
        && !q.starts_with("![[")
        && !q.contains(':')
        && !q.contains(" OR ")
}

impl Predicate {
    fn parse(query: &str) -> std::result::Result<Self, (&'static str, std::ops::Range<usize>)> {
        let q = query.trim();
        if is_path_filter(q) {
            Ok(Self::Path(
                q.strip_prefix("path:").unwrap_or(q).trim().to_lowercase(),
            ))
        } else {
            Ok(Self::Search(GraphExpr::parse(query)?))
        }
    }

    fn matches(
        &self,
        v: &Vault,
        kind: Kind,
        path: &str,
        tags: &[&str],
        lower: &mut Option<String>,
        text: &mut Option<Option<crate::search::GraphText>>,
    ) -> bool {
        match self {
            Self::Path(q) => {
                q.is_empty() || lower.get_or_insert_with(|| path.to_lowercase()).contains(q)
            }
            Self::Search(expr) => {
                // Canvas edges cover links, not the searchable text of cards and labels.
                let indexed_tags = (kind != Kind::Canvas).then_some(tags);
                if let Some(hit) = expr.indexed(path, indexed_tags) {
                    return hit;
                }
                if !matches!(kind, Kind::Note | Kind::Canvas) {
                    return false;
                }
                text.get_or_insert_with(|| v.search_document(path, false).map(Into::into))
                    .as_mut()
                    .is_some_and(|s| expr.matches(path, s))
            }
        }
    }
}

// One bit per distinct query, including the main filter. The first matching
// rule stops evaluation, so a failed match and an untested rule must differ.
const _: () = assert!(Group::LIMIT < u32::BITS as usize);

#[derive(Default, Clone, Copy)]
struct Answers {
    tested: u32,
    matched: u32,
}

struct History {
    index: Weak<Index>,
    vault: Weak<Vault>,
    slots: HashMap<String, u32>,
    answers: Vec<Answers>,
}

impl History {
    fn belongs_to(&self, index: &Arc<Index>, vault: &Arc<Vault>) -> bool {
        self.index.ptr_eq(&Arc::downgrade(index)) && self.vault.ptr_eq(&Arc::downgrade(vault))
    }
}

struct Reuse<'a> {
    previous: Option<&'a History>,
    current: History,
    retained: u32,
    bits: Vec<u32>,
}

impl<'a> Reuse<'a> {
    fn new(
        index: &Arc<Index>,
        vault: &Arc<Vault>,
        query: &str,
        groups: &[Group],
        previous: Option<&'a Selection>,
    ) -> Self {
        let previous = previous
            .and_then(|s| s.history.as_ref())
            .filter(|h| h.belongs_to(index, vault));
        let queries = std::iter::once(query).chain(groups.iter().map(|g| g.query.as_str()));
        let mut slots = HashMap::new();
        let mut retained = 0u32;
        // Reserve surviving slots before allocating any new ones. A recycled
        // bit must not expose the result of a deleted or edited expression.
        if let Some(old) = previous {
            for q in queries.clone() {
                if let Some(&bit) = old.slots.get(q) {
                    slots.insert(q.to_owned(), bit);
                    retained |= bit;
                }
            }
        }
        let mut used = retained;
        let bits = queries
            .map(|q| {
                *slots.entry(q.to_owned()).or_insert_with(|| {
                    let bit = 1u32 << used.trailing_ones();
                    used |= bit;
                    bit
                })
            })
            .collect();
        Self {
            previous,
            retained,
            bits,
            current: History {
                index: Arc::downgrade(index),
                vault: Arc::downgrade(vault),
                slots,
                answers: vec![Answers::default(); index.nodes.len()],
            },
        }
    }
}

pub struct Selection {
    visible: Vec<bool>,
    pub group_ids: Vec<Option<usize>>,
    pub skipped: usize,
    pub document_attempts: usize,
    pub reused_predicates: usize,
    history: Option<History>,
}

impl Selection {
    pub fn same_visibility(&self, other: &Self) -> bool {
        self.visible == other.visible
    }

    pub fn belongs_to(&self, index: &Arc<Index>, vault: &Arc<Vault>) -> bool {
        self.history
            .as_ref()
            .is_some_and(|h| h.belongs_to(index, vault))
    }
}
#[derive(Clone, Debug, serde::Serialize)]
pub struct FilterIssue {
    pub group: Option<usize>,
    pub message: String,
    #[serde(rename = "errorRange")]
    pub error_range: Option<std::ops::Range<usize>>,
}

impl FilterIssue {
    pub fn summary(&self) -> String {
        match self.group {
            Some(i) => format!("Группа {} · {}", i + 1, self.message),
            None => format!("Фильтр графа · {}", self.message),
        }
    }
}

/// Keep parsed predicates tied to the exact queries used for cache keys.
pub struct FilterPlan<'a> {
    query: &'a str,
    groups: &'a [Group],
    predicates: Vec<Predicate>,
}

impl<'a> FilterPlan<'a> {
    pub fn compile(
        query: &'a str,
        groups: &'a [Group],
    ) -> std::result::Result<Self, Vec<FilterIssue>> {
        if groups.len() > Group::LIMIT {
            return Err(vec![FilterIssue {
                group: None,
                error_range: None,
                message: "Слишком много групп графа".into(),
            }]);
        }
        let mut predicates = Vec::with_capacity(groups.len() + 1);
        let mut issues = Vec::new();
        for (slot, text) in std::iter::once(query)
            .chain(groups.iter().map(|g| g.query.as_str()))
            .enumerate()
        {
            match Predicate::parse(text) {
                Ok(predicate) => predicates.push(predicate),
                Err((message, range)) => issues.push(FilterIssue {
                    group: slot.checked_sub(1),
                    message: message.to_owned(),
                    error_range: Some(range),
                }),
            }
        }
        if issues.is_empty() {
            Ok(Self {
                query,
                groups,
                predicates,
            })
        } else {
            Err(issues)
        }
    }

    fn parse(query: &'a str, groups: &'a [Group]) -> Result<Self> {
        Self::compile(query, groups).map_err(|issues| {
            if groups.len() > Group::LIMIT {
                issues[0].message.clone()
            } else {
                issues[0].summary()
            }
        })
    }

    pub fn select_cached(
        &self,
        index: &Arc<Index>,
        v: &Arc<Vault>,
        excluded: &Exclusions,
        previous: Option<&Selection>,
        cancel: impl Fn() -> bool,
    ) -> Result<Selection> {
        let reuse = Reuse::new(index, v, self.query, self.groups, previous);
        index.evaluate(v, self, excluded, Some(reuse), cancel)
    }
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
        self.evaluate(
            v,
            &FilterPlan::parse(query, groups)?,
            excluded,
            None,
            cancel,
        )
    }

    pub fn select_cached(
        self: &Arc<Self>,
        v: &Arc<Vault>,
        query: &str,
        groups: &[Group],
        excluded: &Exclusions,
        previous: Option<&Selection>,
        cancel: impl Fn() -> bool,
    ) -> Result<Selection> {
        FilterPlan::parse(query, groups)?.select_cached(self, v, excluded, previous, cancel)
    }

    fn evaluate(
        &self,
        v: &Vault,
        plan: &FilterPlan<'_>,
        excluded: &Exclusions,
        mut reuse: Option<Reuse<'_>>,
        cancel: impl Fn() -> bool,
    ) -> Result<Selection> {
        let hidden = self
            .excluded_nodes(excluded, &cancel)
            .ok_or("Фильтрация графа отменена")?;
        let groups = plan.groups;
        let (filter, rules) = plan.predicates.split_first().expect("main predicate");
        // Build tag lists only on the first uncached rule that consumes them.
        let needs_tags = plan
            .predicates
            .iter()
            .map(|p| matches!(p, Predicate::Search(expr) if expr.needs_tags()))
            .collect::<Vec<_>>();
        let mut tags: Option<Vec<Vec<&str>>> = None;
        let mut result = Selection {
            visible: vec![false; self.nodes.len()],
            group_ids: vec![None; self.nodes.len()],
            skipped: 0,
            document_attempts: 0,
            reused_predicates: 0,
            history: None,
        };
        for (i, node) in self.nodes.iter().enumerate() {
            if cancel() {
                return Err("Фильтрация графа отменена".into());
            }
            if hidden.get(i) == Some(&true) {
                continue;
            }
            let mut lower = None;
            let mut text = None;
            let mut answers = Answers::default();
            if let Some(cache) = &reuse
                && let Some(old) = cache.previous
            {
                answers.tested = old.answers[i].tested & cache.retained;
                answers.matched = old.answers[i].matched & cache.retained;
            }
            let mut matches = |slot: usize, p: &Predicate| -> Result<bool> {
                let bit = reuse.as_ref().map_or(0, |cache| cache.bits[slot]);
                if answers.tested & bit != 0 {
                    result.reused_predicates += 1;
                    return Ok(answers.matched & bit != 0);
                }
                if needs_tags[slot] && tags.is_none() {
                    let mut lists = vec![Vec::<&str>::new(); self.nodes.len()];
                    for (n, edge) in self.links.iter().enumerate() {
                        if n % 4096 == 0 && cancel() {
                            return Err("Фильтрация графа отменена".into());
                        }
                        if self.nodes[edge.to].kind == Kind::Tag {
                            lists[edge.from].push(&edge.raw);
                        }
                    }
                    for (n, item) in self.nodes.iter().enumerate() {
                        if item.kind == Kind::Tag {
                            lists[n].push(&item.path);
                        }
                    }
                    for (&id, variants) in &self.tag_variants {
                        lists[id].extend(variants.iter().map(|name| name.as_ref()));
                    }
                    tags = Some(lists);
                }
                let labels = tags.as_ref().map_or(&[][..], |all| &all[i][..]);
                let hit = p.matches(v, node.kind, &node.path, labels, &mut lower, &mut text);
                answers.tested |= bit;
                if hit {
                    answers.matched |= bit;
                }
                Ok(hit)
            };
            result.visible[i] = matches(0, filter)?;
            if result.visible[i] {
                for (j, p) in rules.iter().enumerate() {
                    if !groups[j].query.trim().is_empty() && matches(j + 1, p)? {
                        result.group_ids[i] = Some(j);
                        break;
                    }
                }
            }
            result.document_attempts += usize::from(text.is_some());
            if matches!(text, Some(None)) {
                // A failed read is not a negative match. Retry this node next time.
                result.skipped += 1
            } else if let Some(cache) = &mut reuse {
                cache.current.answers[i] = answers;
            }
        }
        result.history = reuse.map(|cache| cache.current);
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
            false,
            |id, _| selection.visible.get(id) == Some(&true),
            cancel,
        )
    }
}
