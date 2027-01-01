//! A negative signature match is definitive. A positive always goes through
//! the normal reader and evaluator, including all path and field predicates.
mod regex;
use super::parser::{Expr, Scope};
use crate::index::{Fold, Mask};

pub(crate) struct CandidateExpr<'a>(pub(super) &'a Expr);

pub(crate) enum Filter {
    Required(Box<Mask>),
    All(Vec<Filter>),
    Any(Vec<Filter>),
}

impl CandidateExpr<'_> {
    /// Called lazily on the first usable cached document of a query.
    pub(crate) fn compile(self, fold: &mut Fold) -> Option<Filter> {
        Filter::compile(self.0, fold)
    }
}

impl Filter {
    fn compile(expr: &Expr, fold: &mut Fold) -> Option<Self> {
        match expr {
            Expr::Pattern {
                literal: Some(s), ..
            } => Self::run(s, fold),
            Expr::In(
                Scope::Line | Scope::Block | Scope::Task(_) | Scope::Content | Scope::Section,
                child,
            ) => Self::compile(child, fold),
            Expr::Pattern {
                literal: None,
                re,
                case,
            } => Self::regex(&re.body_hir(*case)?, fold),
            Expr::All(items) => Self::all(items.iter().filter_map(|e| Self::compile(e, fold))),
            // An unfilterable alternative can match any document.
            Expr::Any(items) => items
                .iter()
                .map(|e| Self::compile(e, fold))
                .collect::<Option<Vec<_>>>()
                .map(Self::Any),
            _ => None,
        }
    }

    fn all(filters: impl IntoIterator<Item = Self>) -> Option<Self> {
        // Union of required bits is equivalent to testing each mask.
        // Keep disjunctions separate to avoid expanding into DNF.
        let mut required: Option<Box<Mask>> = None;
        let mut clauses = Vec::new();
        for child in filters {
            match child {
                Self::Required(mask) => match &mut required {
                    Some(bits) => bits.merge(&mask),
                    None => required = Some(mask),
                },
                other => clauses.push(other),
            }
        }
        if let Some(bits) = required {
            clauses.insert(0, Self::Required(bits));
        }
        match clauses.len() {
            0 => None,
            1 => clauses.pop(),
            _ => Some(Self::All(clauses)),
        }
    }

    pub(crate) fn possible(&self, doc: &Mask) -> bool {
        match self {
            Self::Required(mask) => doc.contains(mask),
            Self::All(items) => items.iter().all(|e| e.possible(doc)),
            Self::Any(items) => items.iter().any(|e| e.possible(doc)),
        }
    }
}
