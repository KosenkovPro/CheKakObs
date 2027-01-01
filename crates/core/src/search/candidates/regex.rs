//! Extract mandatory trigrams from the same parsed regex used for matching.
//! Never expand repetitions or synthesize combinations of alternatives.
use super::{Filter, Fold, Mask};
use regex_syntax::hir::{Class, Hir, HirKind};

impl Filter {
    pub(super) fn regex(hir: &Hir, fold: &mut Fold) -> Option<Self> {
        match hir.kind() {
            HirKind::Capture(group) => Self::regex(&group.sub, fold),
            HirKind::Repetition(rep) if rep.min > 0 => Self::regex(&rep.sub, fold),
            HirKind::Alternation(branches) => branches
                .iter()
                .map(|branch| Self::regex(branch, fold))
                .collect::<Option<Vec<_>>>()
                .map(Self::Any),
            HirKind::Concat(parts) => {
                let mut run = String::new();
                let mut clauses = Vec::new();
                for part in parts {
                    match part.kind() {
                        HirKind::Literal(bytes) => {
                            if let Ok(s) = std::str::from_utf8(&bytes.0) {
                                run.push_str(s);
                                continue;
                            }
                        }
                        HirKind::Class(Class::Unicode(class)) => {
                            // A case-insensitive literal usually appears as a
                            // class per letter. Join only equivalent spellings.
                            if let Some(ch) = folded_letter(class, fold) {
                                run.push(ch);
                                continue;
                            }
                        }
                        HirKind::Empty | HirKind::Look(_) => continue,
                        _ => {}
                    }
                    clauses.extend(Self::run(&run, fold));
                    run.clear();
                    clauses.extend(Self::regex(part, fold));
                }
                clauses.extend(Self::run(&run, fold));
                Self::all(clauses)
            }
            HirKind::Literal(bytes) => Self::run(std::str::from_utf8(&bytes.0).ok()?, fold),
            _ => None,
        }
    }

    pub(super) fn run(text: &str, fold: &mut Fold) -> Option<Self> {
        // The reader normalizes CRLF before matching. The raw signature
        // therefore cannot be used to exclude across a line boundary.
        Self::all(
            text.split(['\r', '\n'])
                .filter(|s| s.chars().nth(2).is_some())
                .map(|s| Self::Required(Box::new(Mask::new(s, fold)))),
        )
    }
}

fn folded_letter(class: &regex_syntax::hir::ClassUnicode, fold: &mut Fold) -> Option<char> {
    let first = class.ranges().first()?.start();
    let mut chars = class.ranges().iter().flat_map(|r| r.start()..=r.end());
    let code = fold.code(first);
    for c in chars.by_ref().take(8) {
        if fold.code(c) != code {
            return None;
        }
    }
    chars.next().is_none().then_some(first)
}
